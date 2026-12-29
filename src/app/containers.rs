// SPDX-License-Identifier: GPL-3.0-only

use super::AppState;
use super::space_delete::{EraseRefusal, SiteId, finishes_later};
pub(crate) use crate::browser::opens_in_containers;
use elaris_core::appearance::AccentColor;
use elaris_core::context::{ContainerId, ProfileId};
use elaris_core::profiles::ContainerInfo;
use elaris_session::spaces::SpaceId;
use elaris_ui::Tx;
use std::sync::atomic::{AtomicU64, Ordering};

static REVISION: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Hash)]
pub(crate) struct SignIn<'a> {
    pub(crate) profile: ProfileId,
    pub(crate) container: ContainerId,
    pub(crate) space: Option<SpaceId>,
    pub(crate) label: &'a str,
    pub(crate) color: AccentColor,
}

impl SignIn<'_> {
    pub(crate) fn key(&self) -> (ProfileId, ContainerId) {
        (self.profile, self.container)
    }
}

/// The New Sign-in dialog.
pub(crate) struct SignInEditor {
    pub(crate) profile: ProfileId,
    /// The page to load once the sign-in is made.
    pub(crate) url: Option<String>,
    pub(crate) name: elaris_ui::TextEdit,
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

    pub(crate) fn tab_sign_in(&self, tab: &crate::tab::Tab) -> Option<SignIn<'_>> {
        if !self.has_spaces() || !self.browser.differs_from_space(tab) {
            return None;
        }
        self.sign_in(tab.profile(), tab.container_id())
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

    /// Opens the New Sign-in dialog for `profile`, which then loads `url` with what it made.
    pub(crate) fn edit_sign_in(&mut self, profile: ProfileId, url: Option<String>) {
        if !self.browser.private && self.browser.profile_lease(profile).is_some() {
            self.profile_error = None;
            self.sign_in_delete = None;
            self.sign_in_editor = Some(SignInEditor {
                profile,
                url,
                name: elaris_ui::TextEdit::default(),
                color: AccentColor::Blue,
            });
        }
    }

    pub(crate) fn close_sign_in_editor(&mut self) {
        self.sign_in_editor = None;
        self.profile_error = None;
    }

    pub(super) fn containers_changed(&mut self) {
        REVISION.fetch_add(1, Ordering::Release);
        self.sync_profile_directory();
    }

    pub(crate) fn save_sign_in(&mut self, tx: &mut Tx) {
        let Some(editor) = &self.sign_in_editor else {
            return;
        };
        let profile = editor.profile;
        let Some(lease) = self
            .browser
            .profile_lease(profile)
            .filter(|_| !self.browser.private)
        else {
            self.profile_error = Some("These sign-ins are unavailable.".into());
            return;
        };
        match lease.create_container(&editor.name.text, editor.color.config_key()) {
            Ok(id) => {
                let url = self.sign_in_editor.take().and_then(|editor| editor.url);
                self.close_sign_in_editor();
                self.containers_changed();
                if let Some(url) = url {
                    self.open_in_container(profile, id, &url, tx);
                }
            }
            Err(error) => self.profile_error = Some(error.to_string()),
        }
    }

    /// Erases the extra sign-in Settings asked about, or says why it stays.
    pub(crate) fn delete_sign_in(&mut self, tx: &mut Tx) {
        let Some((profile, container)) = self.sign_in_delete.take() else {
            return;
        };
        self.profile_error = None;
        let site = SiteId { profile, container };
        let label = self.sign_in_name(site, "These sign-ins");
        self.erase_unused_site(profile, container, tx, move |state, tx, result| {
            let Err(refusal) = result else {
                state.profile_error = None;
                state.toasts.show(tx, "Sign-in deleted");
                return;
            };
            if state.finishes_erasing_later(site) {
                state.toasts.show(tx, finishes_later(&label));
                return;
            }
            state.profile_error = Some(refusal.to_string());
            // Nothing else can take the sign-in out of a saved window that is not open.
            if refusal == EraseRefusal::SavedWindow {
                state.offer_skipped_windows(
                    "Saved windows still use this sign-in",
                    "Reopen them to change their Spaces or close tabs",
                    move |session| {
                        if container == ContainerId::DEFAULT {
                            session.uses_profile(profile.raw())
                        } else {
                            session.uses_container(profile.raw(), container.raw())
                        }
                    },
                    tx,
                );
            }
        });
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
        let result = lease.delete_container(id);
        drop(windows);
        self.containers_changed();
        result.map_err(Into::into)
    }

    pub(crate) fn open_space_window(&mut self, space: SpaceId, tx: &mut Tx) {
        if let Some(window) = self.window_for_space(space) {
            crate::queue_browser_window(window, None);
        } else {
            self.toasts
                .show(tx, "Could not open this Space in a new window");
        }
    }

    pub(crate) fn window_for_space(&mut self, space: SpaceId) -> Option<Self> {
        if !self.has_spaces() {
            return None;
        }
        self.publish_spaces();
        self.sync_space_catalog();
        let key = self.browser.spaces().get(space)?.catalog_id;
        let profile = self.browser.space_profile(space);
        let mut window = self.empty_window_in(profile)?;
        window.enter_preferred_space(profile);
        let id = window
            .browser
            .spaces()
            .all()
            .iter()
            .find(|s| s.catalog_id == key && s.profile == profile.raw())
            .map(|s| s.id);
        if let Some(id) = id {
            window.browser.focus_space(id);
            if window
                .open_tab_in_front(elaris_session::internal::InternalPage::NewTab.address())
                .is_ok()
            {
                window.sync_omnibox_tab();
                return Some(window);
            }
        }
        super::unregister_window(window.window_id);
        None
    }

    fn dismiss_sign_in_menu(&mut self) {
        self.dismiss_context_menu();
        self.dismiss_page_menu();
        self.bookmarks.row_menu = None;
        self.bookmarks.close_bar_menus();
    }

    pub(crate) fn new_sign_in(&mut self, url: &str) {
        self.dismiss_sign_in_menu();
        if !self.has_spaces() || !opens_in_containers(url) {
            return;
        }
        let profile = self.browser.active_profile();
        self.edit_sign_in(profile, Some(url.to_owned()));
    }

    pub(crate) fn open_in_space(&mut self, space: SpaceId, url: &str, tx: &mut Tx) {
        self.dismiss_sign_in_menu();
        if !self.has_spaces() || !opens_in_containers(url) {
            return;
        }
        self.sync_space_catalog();
        if self.browser.space_site(space).is_none() {
            self.toasts.show(tx, "This Space is unavailable");
            return;
        }
        self.switch_space(space, tx);
        self.follow_space_profile();
        if let Err(error) = self.open_tab_in_front(url) {
            self.toasts.show(tx, error.to_string());
            return;
        }
        super::lifecycle::focus_opened_tab(self, tx);
    }

    pub(crate) fn open_in_container(
        &mut self,
        profile: ProfileId,
        id: ContainerId,
        url: &str,
        tx: &mut Tx,
    ) {
        self.dismiss_sign_in_menu();
        self.sync_profile_directory();
        let available = self.openable_profiles().any(|p| p.id == profile);
        if self.has_spaces()
            && opens_in_containers(url)
            && available
            && self.represent_profile(profile.raw()).is_some()
            && let Some(site) = self.browser.site(profile, id)
        {
            if url == elaris_session::internal::InternalPage::NewTab.address() {
                super::lifecycle::new_tab_as(self, Some(site), tx);
                return;
            }
            if self.open_tab_in_front_as(url, site).is_ok() {
                super::lifecycle::focus_opened_tab(self, tx);
                return;
            }
        }
        self.toasts
            .show(tx, "Could not open this page with the selected sign-in");
    }
}
