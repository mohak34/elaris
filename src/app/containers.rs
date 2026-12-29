// SPDX-License-Identifier: GPL-3.0-only

use super::AppState;
use super::space_delete::EraseRefusal;
pub(crate) use crate::browser::opens_in_containers;
use crate::tab::TabSection;
use elaris_core::context::{ContainerId, ProfileId};
use elaris_core::profiles::ContainerInfo;
use elaris_ui::Tx;
use std::sync::atomic::{AtomicU64, Ordering};

static REVISION: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
pub(super) struct Directory {
    revision: u64,
    entries: Vec<(ProfileId, Result<Vec<ContainerInfo>, String>)>,
}

impl AppState {
    pub(super) fn sync_containers(&mut self) -> bool {
        if self.browser.private {
            return false;
        }
        let revision = REVISION.load(Ordering::Acquire);
        if revision == self.containers.revision
            && self
                .browser
                .profiles()
                .eq(self.containers.entries.iter().map(|entry| entry.0))
        {
            return false;
        }
        self.containers.entries = self
            .browser
            .profiles()
            .map(|profile| {
                let entries = self
                    .browser
                    .profile_lease(profile)
                    .map_or(Ok(Vec::new()), |lease| {
                        lease.containers().map_err(|error| error.to_string())
                    });
                (profile, entries)
            })
            .collect();
        self.containers.revision = revision;
        true
    }

    pub(crate) fn containers_of(&self, profile: ProfileId) -> Result<&[ContainerInfo], &str> {
        self.containers
            .entries
            .iter()
            .find(|entry| entry.0 == profile)
            .map_or(Ok(&[]), |entry| entry.1.as_deref().map_err(String::as_str))
    }

    pub(crate) fn edit_container(&mut self, profile: ProfileId) {
        if !self.browser.private && self.browser.profile_lease(profile).is_some() {
            self.edit_profile(None);
            self.container_editor = Some(profile);
            self.profile_color = Some("blue".into());
        }
    }

    pub(super) fn save_container(&mut self, profile: ProfileId) {
        let Some(lease) = self
            .browser
            .profile_lease(profile)
            .filter(|_| !self.browser.private)
        else {
            self.profile_error = Some("This profile is unavailable.".into());
            return;
        };
        match lease.create_container(
            &self.profile_name.text,
            self.profile_color.as_deref().unwrap_or_default(),
        ) {
            Ok(_) => {
                self.close_profile_editor();
                REVISION.fetch_add(1, Ordering::Release);
                self.sync_containers();
            }
            Err(error) => self.profile_error = Some(error.to_string()),
        }
    }

    pub(crate) fn delete_container(&mut self, profile: ProfileId, id: ContainerId, tx: &mut Tx) {
        if self.container_delete.take() != Some((profile, id))
            || self.browser.private
            || self.window_profile() != profile
        {
            return;
        }
        self.profile_error = self
            .remove_container(profile, id)
            .err()
            .map(|error| error.to_string());
        let holds = move |session: &elaris_session::Session| {
            session.uses_container(profile.raw(), id.raw())
        };
        // Nothing else can take the container out of a saved window that is not open.
        let saved =
            self.profile_error.is_some() && self.session_shared().sessions().skipped().any(holds);
        if saved {
            self.offer_skipped_windows(
                "Saved windows still use this container",
                "Reopen them to change their defaults or close tabs",
                holds,
                tx,
            );
        }
    }

    pub(super) fn remove_container(
        &mut self,
        profile: ProfileId,
        id: ContainerId,
    ) -> Result<(), EraseRefusal> {
        if super::transfer::in_progress() {
            return Err(EraseRefusal::Transfer);
        }
        self.publish_spaces();
        let shared = self.session_shared();
        let mut windows = shared.sessions();
        if !self.session_persistence_blocked() {
            windows.store(self.window_id, self.session_snapshot());
        }
        if windows.catalog.uses_container(profile.raw(), id.raw()) {
            return Err(EraseRefusal::Space);
        }
        if windows
            .open()
            .chain(windows.skipped())
            .any(|session| session.uses_container(profile.raw(), id.raw()))
        {
            return Err(EraseRefusal::Window);
        }
        // A queued save can still refer to the container if the app exits during deletion.
        let storage = self.session_storage().ok_or(EraseRefusal::Unavailable)?;
        storage
            .commit_merged_session(&windows)
            .map_err(EraseRefusal::Failed)?;
        let lease = self
            .browser
            .profile_lease(profile)
            .cloned()
            .or_else(|| {
                crate::profiles::opened()?
                    .registry()
                    .acquire(profile)
                    .ok()
                    .map(std::sync::Arc::new)
            })
            .ok_or(EraseRefusal::Unavailable)?;
        lease.delete_container(id)?;
        drop(windows);
        REVISION.fetch_add(1, Ordering::Release);
        self.sync_containers();
        Ok(())
    }

    pub(crate) fn open_in_container(
        &mut self,
        profile: ProfileId,
        id: ContainerId,
        url: &str,
        tx: &mut Tx,
    ) {
        self.dismiss_context_menu();
        self.dismiss_page_menu();
        let space = self.browser.active_space();
        let opened = self
            .browser
            .site(profile, id)
            .filter(|_| !self.browser.private && !self.is_mini() && opens_in_containers(url))
            .and_then(|site| {
                self.browser
                    .restore_tab_into(url, "", false, TabSection::Regular, space, site)
                    .ok()
            })
            .and_then(|tab| self.bring_to_front(tab, true).ok());
        if opened.is_none() {
            self.toasts
                .show(tx, "Could not open this page in the selected container");
            return;
        }
        super::lifecycle::focus_opened_tab(self, tx);
    }
}
