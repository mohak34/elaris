// SPDX-License-Identifier: GPL-3.0-only

use super::AppState;
pub(crate) use crate::browser::opens_in_containers;
use crate::tab::TabSection;
use elaris_core::appearance::AccentColor;
use elaris_core::context::{ContainerId, ProfileId};
use elaris_core::profiles::ContainerInfo;
use elaris_session::spaces::SpaceId;
use elaris_ui::Tx;
use std::sync::atomic::{AtomicU64, Ordering};

static REVISION: AtomicU64 = AtomicU64::new(1);

pub(crate) struct SignIn<'a> {
    pub(crate) profile: ProfileId,
    pub(crate) container: ContainerId,
    pub(crate) space: Option<SpaceId>,
    pub(crate) label: &'a str,
    pub(crate) color: AccentColor,
}

#[derive(Default)]
pub(super) struct Directory {
    revision: u64,
    entries: Vec<(ProfileId, Result<Vec<ContainerInfo>, String>)>,
}

impl AppState {
    /// Space order determines menu order. A shared sign-in keeps the oldest Space's name.
    pub(crate) fn sign_ins(&self) -> Vec<SignIn<'_>> {
        let mut seen = std::collections::HashSet::new();
        let spaces = self
            .browser
            .spaces()
            .all()
            .iter()
            .filter_map(|s| self.browser.space_sign_in(s.id));
        let extras = self.openable_profiles().flat_map(|info| {
            let profile = info.id;
            std::iter::once((profile, ContainerId::DEFAULT)).chain(
                self.containers_of(profile)
                    .unwrap_or_default()
                    .iter()
                    .map(move |c| (profile, c.id)),
            )
        });
        spaces
            .chain(extras)
            .filter(|key| seen.insert(*key))
            .filter_map(|(profile, container)| self.sign_in(profile, container))
            .collect()
    }

    pub(crate) fn sign_in(&self, profile: ProfileId, container: ContainerId) -> Option<SignIn<'_>> {
        let owner = self.openable_profiles().find(|info| info.id == profile)?;
        let named = self
            .containers_of(profile)
            .unwrap_or_default()
            .iter()
            .find(|c| c.id == container);
        let space = self
            .browser
            .spaces()
            .all()
            .iter()
            .filter(|s| self.browser.space_sign_in(s.id) == Some((profile, container)))
            .min_by_key(|s| (s.catalog_id.unwrap_or(u64::MAX), s.id.raw()));
        let label = space
            .map(|s| &s.name)
            .or_else(|| named.map(|c| &c.name))
            .unwrap_or(&owner.name);
        let color = named
            .map(|c| c.color)
            .or_else(|| {
                space
                    .and_then(|s| s.color.as_deref())
                    .or(owner.color.as_deref())
                    .and_then(AccentColor::from_config_key)
            })
            .unwrap_or_default();
        Some(SignIn {
            profile,
            container,
            space: space.map(|s| s.id),
            label,
            color,
        })
    }

    pub(super) fn sync_containers(&mut self) -> bool {
        if self.browser.private {
            return false;
        }
        let revision = REVISION.load(Ordering::Acquire);
        if revision == self.containers.revision
            && self.openable_profiles().map(|info| info.id).eq(self
                .containers
                .entries
                .iter()
                .map(|entry| entry.0))
        {
            return false;
        }
        let host = crate::profiles::opened();
        self.containers.entries = self
            .openable_profiles()
            .map(|info| {
                let profile = info.id;
                // A sign-in can outlive the last Space that used its profile.
                let entries = match self.browser.profile_lease(profile) {
                    Some(lease) => lease.containers(),
                    None => host.as_ref().map_or(Ok(Vec::new()), |host| {
                        host.registry().acquire(profile)?.containers()
                    }),
                };
                (profile, entries.map_err(|error| error.to_string()))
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

    pub(super) fn containers_changed(&mut self) {
        REVISION.fetch_add(1, Ordering::Release);
        self.sync_profile_directory();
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
                self.containers_changed();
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
        self.profile_error = self.remove_container(profile, id).err();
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
        self.containers_changed();
    }

    fn remove_container(&mut self, profile: ProfileId, id: ContainerId) -> Result<(), String> {
        if super::transfer::in_progress() {
            return Err(super::transfer::WAIT.into());
        }
        self.publish_spaces();
        let shared = self.session_shared();
        let mut windows = shared.sessions();
        if !self.session_persistence_blocked() {
            windows.store(self.window_id, self.session_snapshot());
        }
        if windows.catalog.uses_container(profile.raw(), id.raw()) {
            return Err("Choose another container in Edit Space first.".into());
        }
        if windows
            .open()
            .chain(windows.skipped())
            .any(|session| session.uses_container(profile.raw(), id.raw()))
        {
            return Err(
                "Choose another default in Edit Space and close this container’s tabs, including in saved windows.".into(),
            );
        }
        // A queued save can still refer to the container if the app exits during deletion.
        if let Some(storage) = self.session_storage() {
            storage.commit_merged_session(&windows)?;
        }
        self.browser
            .profile_lease(profile)
            .ok_or("This profile is unavailable.")?
            .delete_container(id)
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::WouldBlock => {
                    "Close this container’s tabs and finish its downloads, then try again.".into()
                }
                _ => error.to_string(),
            })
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
