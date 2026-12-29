// SPDX-License-Identifier: GPL-3.0-only

//! New windows take Space definitions from the session store without taking another window's tabs.

use super::AppState;
use elaris_core::context::ProfileId;
use elaris_session::spaces::{Space, SpaceId, Spaces};
use std::sync::Arc;

impl AppState {
    pub(super) fn sync_space_catalog(&mut self) -> bool {
        if !self.has_spaces() || self.spaces_ui.editor.is_some() {
            return false;
        }
        let shared = self.session_shared();
        let catalog = Arc::clone(&shared.sessions().catalog);
        if Arc::ptr_eq(&catalog, &self.browser.catalog) {
            return false;
        }
        let changed = catalog.entries() != self.browser.catalog.entries();
        self.browser.catalog = catalog;
        if changed {
            let profile = self.browser.active_profile();
            if let Some((previous, _)) = &self.spaces_ui.published {
                if previous != self.browser.spaces() {
                    return true;
                }
            } else if self.browser.spaces() == &Spaces::starting_in(profile.raw()) {
                self.browser.refresh_space_definitions();
            } else {
                return true;
            }
            self.load_catalog_spaces(profile, false);
        }
        true
    }

    /// Folder and tab omissions in the session refer to the first Space in saved order.
    /// Only reorder after both have been restored.
    pub(super) fn refresh_restored_spaces(&mut self) {
        if self
            .browser
            .spaces()
            .all()
            .iter()
            .all(|s| s.catalog_id.is_some())
        {
            self.browser.refresh_space_definitions();
            let last = self
                .spaces_ui
                .published
                .as_ref()
                .map_or(self.browser.active_space(), |(_, active)| *active);
            self.spaces_ui.published = Some((self.browser.spaces().clone(), last));
        }
    }

    /// Called before snapshotting so the window stores the same keys as the catalog.
    pub(super) fn publish_spaces(&mut self) {
        if self.spaces_ui.published.is_none()
            && self.browser.spaces() == &Spaces::starting_in(self.browser.active_profile().raw())
        {
            return;
        }
        self.publish_space_definitions();
    }

    fn publish_space_definitions(&mut self) {
        let active = self.browser.active_space();
        let spaces = self.browser.spaces();
        if let Some((last, id)) = &self.spaces_ui.published
            && last == spaces
            && *id == active
        {
            return;
        }
        let shared = self.session_shared();
        let mut windows = shared.sessions();
        self.browser.publish_spaces(
            Arc::make_mut(&mut windows.catalog),
            self.spaces_ui.published.as_ref().map(|(spaces, _)| spaces),
        );
        self.browser.catalog = Arc::clone(&windows.catalog);
        self.spaces_ui.published = Some((self.browser.spaces().clone(), active));
    }

    /// Another window may have deleted a Space this window still holds tabs in.
    pub(crate) fn start_space_choices(&self) -> impl Iterator<Item = &Space> {
        let entries = self.browser.catalog.entries();
        self.browser.spaces().all().iter().filter(|space| {
            space.catalog_id.is_none()
                || entries
                    .iter()
                    .any(|entry| entry.catalog_id == space.catalog_id)
        })
    }

    fn local_space(&self, profile: u64, key: u64) -> Option<SpaceId> {
        self.browser
            .spaces()
            .all()
            .iter()
            .find(|space| space.profile == profile && space.catalog_id == Some(key))
            .map(|space| space.id)
    }

    pub(crate) fn start_space(&self) -> Option<SpaceId> {
        let entry = self.browser.catalog.start_in()?;
        self.local_space(entry.profile, entry.catalog_id?)
    }

    pub(crate) fn set_start_space(&mut self, space: Option<SpaceId>) {
        if self.session_persistence_blocked() {
            return;
        }
        self.sync_space_catalog();
        // Even an untouched first Space needs a stable id once chosen explicitly.
        self.publish_space_definitions();
        let key = space.and_then(|id| self.browser.spaces().get(id)?.catalog_id);
        {
            let shared = self.session_shared();
            let mut windows = shared.sessions();
            Arc::make_mut(&mut windows.catalog).set_start_in(key);
            self.browser.catalog = Arc::clone(&windows.catalog);
        }
        self.persist_session();
    }

    pub(super) fn select_start_space(&mut self, restore_tabs: bool) {
        if !self.has_spaces() {
            return;
        }
        let fresh = self.browser.tabs().is_empty()
            && self.browser.spaces() == &Spaces::starting_in(self.browser.active_profile().raw());
        let start_profile = self.browser.catalog.start_in().map(|space| space.profile);
        let profile = start_profile
            .and_then(|raw| self.represent_profile(raw))
            .unwrap_or_else(|| self.browser.active_profile());
        if fresh || start_profile.is_some() || self.spaces_ui.published.is_some() {
            self.load_catalog_spaces(profile, fresh);
        }
        let mut space = self.start_space();
        if fresh && space.is_none() {
            space = self.preferred_space(profile);
        }
        if let Some(space) = space {
            if restore_tabs {
                self.browser.focus_space(space);
            } else {
                self.browser.enter_space(space);
            }
        }
        self.follow_space_profile();
    }

    pub(super) fn preferred_space(&self, profile: ProfileId) -> Option<SpaceId> {
        self.browser
            .catalog
            .last_used(profile.raw())
            .and_then(|key| self.local_space(profile.raw(), key))
            .or_else(|| self.browser.last_space_of(profile))
    }

    pub(super) fn enter_preferred_space(&mut self, profile: ProfileId) {
        self.load_catalog_spaces(profile, true);
        if let Some(space) = self.preferred_space(profile) {
            self.browser.enter_space(space);
        }
    }

    /// Fresh windows may replace only their untouched placeholder. Restored and live tabs retain
    /// their local ids, even when a different window used those numbers for something else.
    pub(super) fn load_catalog_spaces(&mut self, profile: ProfileId, fresh: bool) {
        if !self.has_spaces() {
            return;
        }
        let catalog = Arc::clone(&self.browser.catalog);
        let replace = fresh
            && self.browser.tabs().is_empty()
            && self.browser.spaces() == &Spaces::starting_in(self.browser.active_profile().raw());
        let clean = self
            .spaces_ui
            .published
            .as_ref()
            .is_none_or(|(previous, _)| previous == self.browser.spaces());
        let mut entries: Vec<_> = catalog
            .entries()
            .iter()
            .filter(|entry| {
                !self
                    .browser
                    .spaces()
                    .all()
                    .iter()
                    .any(|s| s.catalog_id == entry.catalog_id)
            })
            .collect();
        let room =
            elaris_session::spaces::MAX_SPACES - self.browser.spaces().len() + usize::from(replace);
        if entries.len() > room {
            let last = catalog.last_used(profile.raw());
            let start = catalog.start_in().and_then(|space| space.catalog_id);
            entries.sort_by_key(|entry| {
                (
                    entry.profile != profile.raw(),
                    entry.catalog_id != start,
                    entry.catalog_id != last,
                )
            });
        }
        let mut first = replace && entries.iter().any(|entry| entry.profile == profile.raw());
        for entry in entries {
            if !first && !self.browser.spaces().can_create() {
                break;
            }
            if self.represent_profile(entry.profile).is_none() {
                continue;
            }
            if first {
                let mut entry = entry.clone();
                entry.id = SpaceId::FIRST;
                let spaces = Spaces::from_saved([entry]);
                let id = spaces.first();
                self.browser.restore_spaces(spaces, id);
                first = false;
            } else {
                self.browser.add_saved_space(entry.clone());
            }
        }
        if clean {
            self.refresh_restored_spaces();
        }
    }
}
