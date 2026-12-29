// SPDX-License-Identifier: GPL-3.0-only

//! New windows take Space definitions from the session store without taking another window's tabs.

use super::AppState;
use elaris_core::context::ProfileId;
use elaris_session::spaces::{SpaceId, Spaces};
use std::sync::Arc;

impl AppState {
    pub(super) fn sync_space_catalog(&mut self) -> bool {
        if self.session_persistence_blocked() || self.spaces_ui.editor.is_some() {
            return false;
        }
        let shared = self.session_shared();
        if Arc::ptr_eq(&shared.sessions().catalog, &self.browser.catalog) {
            return false;
        }
        // Merge unpublished edits against the last local snapshot before refreshing it.
        self.publish_spaces();
        let catalog = Arc::clone(&shared.sessions().catalog);
        let changed = catalog.entries() != self.browser.catalog.entries();
        self.browser.catalog = catalog;
        if changed {
            self.load_catalog_spaces(self.browser.active_profile(), false);
        }
        true
    }

    /// Called before snapshotting so the window stores the same keys as the catalog.
    pub(super) fn publish_spaces(&mut self) {
        if self.session_persistence_blocked() {
            return;
        }
        let active = self.browser.active_space();
        let spaces = self.browser.spaces();
        if let Some((last, id)) = &self.spaces_ui.published {
            if last == spaces && *id == active {
                return;
            }
        } else if spaces == &Spaces::starting_in(self.browser.active_profile().raw()) {
            return;
        }
        let shared = self.session_shared();
        let mut windows = shared.sessions();
        let current = Arc::ptr_eq(&windows.catalog, &self.browser.catalog);
        self.browser.publish_spaces(
            Arc::make_mut(&mut windows.catalog),
            self.spaces_ui.published.as_ref().map(|(spaces, _)| spaces),
        );
        // A save can precede the next poll. Leave unseen changes pending for sync.
        if current {
            self.browser.catalog = Arc::clone(&windows.catalog);
        }
        self.spaces_ui.published = Some((self.browser.spaces().clone(), active));
    }

    pub(super) fn preferred_space(&self, profile: ProfileId) -> Option<SpaceId> {
        self.browser
            .catalog
            .last_used(profile.raw())
            .and_then(|key| {
                self.browser
                    .spaces()
                    .all()
                    .iter()
                    .find(|space| space.profile == profile.raw() && space.catalog_id == Some(key))
                    .map(|space| space.id)
            })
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
        for entry in catalog.entries() {
            if self
                .browser
                .spaces()
                .all()
                .iter()
                .any(|s| s.catalog_id == entry.catalog_id && s.profile != entry.profile)
            {
                self.represent_profile(entry.profile);
            }
        }
        let placeholder =
            self.browser.spaces() == &Spaces::starting_in(self.browser.active_profile().raw());
        let replace = fresh && self.browser.tabs().is_empty() && placeholder;
        if placeholder && !replace {
            self.browser.refresh_space_definitions();
        }
        let deleted: Vec<_> = self
            .browser
            .spaces()
            .all()
            .iter()
            .filter(|space| catalog.was_deleted(space))
            .map(|space| space.id)
            .collect();
        // Free slots before adding replacements. The final Space needs a neighbour first.
        let mut deferred = None;
        for id in deleted {
            if self.browser.favourites_stranded_by(id).is_empty() {
                if self.browser.delete_space(id).is_none() {
                    deferred = Some(id);
                }
                self.spaces_ui.trail = None;
            }
        }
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
        let room = elaris_session::spaces::MAX_SPACES - self.browser.spaces().len()
            + usize::from(replace || deferred.is_some());
        if entries.len() > room {
            let last = catalog.last_used(profile.raw());
            entries.sort_by_key(|entry| (entry.profile != profile.raw(), entry.catalog_id != last));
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
            if let Some(id) = deferred.take() {
                self.browser.delete_space(id);
            }
        }
        if self
            .browser
            .spaces()
            .all()
            .iter()
            .all(|s| s.catalog_id.is_some())
        {
            self.browser.refresh_space_definitions();
            self.spaces_ui.published =
                Some((self.browser.spaces().clone(), self.browser.active_space()));
        }
    }
}
