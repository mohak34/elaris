// SPDX-License-Identifier: GPL-3.0-only

//! The sign-ins that each extension works in, which the Extensions page lists and changes.

use super::AppState;
use crate::engine::Command;
use crate::profiles;
use elaris_core::context::{ContainerId, ProfileId};
use elaris_core::extension_access::ExtensionAccess;
use elaris_core::profiles::{ContainerInfo, ProfileInfo};
use elaris_core::settings::SettingsChange;

/// What the page calls a sign-in. The only place that decides it.
pub(crate) fn sign_in_label(profile: &ProfileInfo, container: Option<&ContainerInfo>) -> String {
    container
        .map_or(&profile.name, |container| &container.name)
        .clone()
}

/// What a tab can be signed in with: one container of one profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SignIn {
    pub(crate) profile: ProfileId,
    pub(crate) container: ContainerId,
    pub(crate) label: String,
}

impl SignIn {
    /// Whether this is where installed extensions always work.
    pub(crate) fn is_ordinary(&self) -> bool {
        (self.profile, self.container) == (ProfileId::DEFAULT, ContainerId::DEFAULT)
    }
}

/// Every sign-in, as last read for the page.
#[derive(Default)]
pub(super) struct SignIns {
    revision: Option<(u64, u64)>,
    list: Vec<SignIn>,
}

fn read_sign_ins() -> Vec<SignIn> {
    let Some(host) = profiles::opened() else {
        return Vec::new();
    };
    let listed = host.list().unwrap_or_else(|error| {
        elaris_core::log::warn!("storage", "could not list the profiles: {error}");
        Vec::new()
    });
    let mut list = Vec::new();
    for profile in listed {
        list.push((
            sign_in_label(&profile, None),
            profile.name.clone(),
            (profile.id, ContainerId::DEFAULT),
        ));
        // Dropped at once, since a held lease would keep the profile from being deleted.
        let containers = host
            .registry()
            .acquire(profile.id)
            .and_then(|lease| lease.containers())
            .unwrap_or_else(|error| {
                let id = profile.id.raw();
                elaris_core::log::warn!("storage", "could not read profile {id}: {error}");
                Vec::new()
            });
        for container in containers {
            list.push((
                sign_in_label(&profile, Some(&container)),
                profile.name.clone(),
                (profile.id, container.id),
            ));
        }
    }
    let shared = |label: &str| list.iter().filter(|entry| entry.0 == label).count() > 1;
    list.iter()
        .map(|(label, owner, (profile, container))| SignIn {
            profile: *profile,
            container: *container,
            label: if *container != ContainerId::DEFAULT && shared(label) {
                format!("{label} ({owner})")
            } else {
                label.clone()
            },
        })
        .collect()
}

impl AppState {
    /// Every sign-in, the ordinary one first.
    pub(crate) fn sign_ins(&self) -> &[SignIn] {
        &self.extensions_page.sign_ins.list
    }

    /// Reads the sign-ins again when any window changed them. Cheap when nothing did.
    pub(super) fn sync_sign_ins(&mut self) -> bool {
        let revision = Some((
            profiles::directory_revision(),
            crate::app::containers::revision(),
        ));
        let seen = &mut self.extensions_page.sign_ins;
        if std::mem::replace(&mut seen.revision, revision) == revision {
            return false;
        }
        let list = read_sign_ins();
        let changed = list != seen.list;
        seen.list = list;
        changed
    }

    pub(crate) fn extension_works_in(&self, extension: &str, sign_in: &SignIn) -> bool {
        self.app_setting(|settings| {
            settings
                .extension_access
                .allows(extension, sign_in.profile, sign_in.container)
        })
    }

    pub(crate) fn set_extension_works_in(&mut self, extension: &str, sign_in: &SignIn, on: bool) {
        self.change_extension_access(|access| {
            access.set(extension, sign_in.profile, sign_in.container, on)
        });
    }

    /// Saves what `change` does to the sign-ins that extensions work in, if it changes anything,
    /// and applies it to open pages.
    pub(in crate::app) fn change_extension_access(
        &mut self,
        change: impl FnOnce(&mut ExtensionAccess) -> bool,
    ) {
        self.sync_shared_settings();
        let mut access = self.app_setting(|settings| settings.extension_access.clone());
        if !change(&mut access) {
            return;
        }
        self.save_app_setting(
            SettingsChange::ExtensionAccess(access.clone()),
            |settings| settings.extension_access = access,
        );
        self.sync_extension_access();
    }

    /// Follows the sign-ins that extensions work in, which any window can change.
    pub(in crate::app) fn sync_extension_access(&mut self) -> bool {
        if self.browser.private {
            return false;
        }
        let Some(access) = self.app_setting(|settings| {
            (settings.extension_access != self.browser.extension_access)
                .then(|| settings.extension_access.clone())
        }) else {
            return false;
        };
        self.browser.extension_access = access.clone();
        if let Some(engine) = self.browser.engine() {
            engine
                .application()
                .send(Command::SetExtensionAccess(access));
        }
        true
    }
}
