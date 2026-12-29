// SPDX-License-Identifier: GPL-3.0-only

//! Creating, renaming, deleting and opening windows of profiles, from Settings.
//!
//! Every operation goes through the process's profiles.

use elaris_core::context::ProfileId;
use elaris_core::profiles::ProfileInfo;
use elaris_ui::Tx;
use std::time::{Duration, Instant};

use super::AppState;
use super::space_delete::{ERASE_RETRY, ERASE_TIMEOUT, EraseRefusal};
use crate::profiles;
use crate::toast::Toast;

impl AppState {
    pub(crate) fn profile_dialog(
        &self,
        action: impl FnOnce(&mut Self, elaris_ui::FileDialogResult, &mut Tx) + 'static,
    ) -> impl FnOnce(&mut Self, elaris_ui::FileDialogResult, &mut Tx) + 'static {
        let owner = self.window_profile();
        move |state, result, tx| {
            if state.window_profile() == owner {
                action(state, result, tx);
            }
        }
    }

    /// Every profile, the default first, as last read. Empty when profiles are not open.
    pub(crate) fn profile_list(&self) -> &[ProfileInfo] {
        &self.profile_directory
    }

    /// Reads the profiles again when any window changed them. Cheap when nothing did.
    pub(crate) fn sync_profile_directory(&mut self) -> bool {
        let containers_changed = self.sync_containers();
        let revision = profiles::directory_revision();
        if revision == self.profile_directory_revision && !self.profile_directory.is_empty() {
            return containers_changed;
        }
        let first_read = revision != self.profile_directory_revision;
        self.profile_directory_revision = revision;
        let listed = match profiles::opened().map(|host| host.list()) {
            Some(Ok(listed)) => listed,
            Some(Err(error)) => {
                // An empty list is read again on every poll.
                if first_read {
                    elaris_core::log::warn!("storage", "could not list the profiles: {error}");
                }
                return containers_changed;
            }
            None => return containers_changed,
        };
        let changed = listed != self.profile_directory;
        if changed {
            let present = |id| listed.iter().any(|profile| profile.id == id);
            self.profile_actions_menu = self.profile_actions_menu.filter(|id| present(*id));
            self.profile_delete_confirm = self.profile_delete_confirm.filter(|id| present(*id));
            if self.profile_editor && self.profile_target.is_some_and(|id| !present(id)) {
                self.close_profile_editor();
                self.profile_error = Some("This profile was removed in another window.".into());
            }
        }
        self.profile_directory = listed;
        changed || containers_changed
    }

    /// The registry's record of this window's own profile.
    pub(crate) fn window_profile_info(&self) -> Option<&ProfileInfo> {
        let own = self.window_profile();
        self.profile_directory
            .iter()
            .find(|profile| profile.id == own)
    }

    /// Whether `id` has an ordinary window open now.
    pub(crate) fn profile_has_windows(&self, id: ProfileId) -> bool {
        super::open_windows_of(id) > 0
    }

    /// Opens a separate window of `id`, whose settings, history and website data are its own.
    pub(crate) fn open_profile_window(&mut self, id: ProfileId) {
        match Self::new_window_for_profile(id) {
            Ok(window) => {
                crate::queue_browser_window(window, None);
                self.profile_error = None;
            }
            Err(error) => self.profile_error = Some(error),
        }
    }

    /// The profile of the space on screen, which the window's settings, history and data follow.
    pub(crate) fn window_profile(&self) -> ProfileId {
        self.engine_owner().profile
    }

    pub(crate) fn edit_profile(&mut self, profile: Option<ProfileInfo>) {
        self.container_editor = None;
        self.container_delete = None;
        self.profile_picker_open = profile.is_some();
        self.profile_actions_menu = None;
        self.profile_delete_confirm = None;
        self.profile_error = None;
        self.profile_target = profile.as_ref().map(|p| p.id);
        self.profile_name = elaris_ui::TextEdit::new(profile.as_ref().map_or("", |p| &p.name));
        self.profile_color = profile.as_ref().and_then(|p| p.color.clone());
        self.profile_icon = profile.and_then(|p| p.icon);
        self.profile_editor = true;
    }

    pub(crate) fn close_profile_editor(&mut self) {
        self.container_editor = None;
        self.profile_editor = false;
        self.profile_error = None;
        self.profile_name.clear();
    }

    pub(crate) fn save_profile(&mut self, tx: &mut Tx) {
        if let Some(profile) = self.container_editor {
            self.save_container(profile);
            return;
        }
        let name = self.profile_name.text.trim();
        if name.is_empty() {
            self.profile_error = Some("Enter a profile name.".into());
            return;
        }
        let result = profiles::opened()
            .ok_or_else(|| "Profiles are unavailable.".to_owned())
            .and_then(|host| {
                host.save_details(
                    self.profile_target,
                    name,
                    self.profile_color.as_deref(),
                    self.profile_icon.as_deref(),
                )
                .map_err(|error| error.to_string())?;
                Ok(host.take_sharing_issue())
            });
        match result {
            Ok(sharing_issue) => {
                self.close_profile_editor();
                // The profile is saved, so this is not an error of the editor's.
                if let Some(issue) = sharing_issue {
                    self.report_profile_sharing_issue(issue, tx);
                }
            }
            Err(error) => self.profile_error = Some(error),
        }
        self.sync_profile_directory();
    }

    pub(super) fn report_profile_sharing_issue(&mut self, issue: String, tx: &mut Tx) {
        let toast = Toast::new("Spaces don’t share settings yet");
        self.toasts.show(tx, toast.detail(issue.clone()));
        self.configuration_issue = Some(issue);
    }

    /// Asks to delete `id`: the settings page then says what goes and waits for confirmation.
    pub(crate) fn ask_delete_profile(&mut self, id: ProfileId) {
        self.profile_error = None;
        self.profile_actions_menu = None;
        self.profile_delete_confirm = Some(id);
    }

    pub(crate) fn cancel_delete_profile(&mut self) {
        self.profile_delete_confirm = None;
    }

    /// Deletes `id` as the user confirmed, once a storage that just closed has finished writing.
    /// Refused while another confirmed deletion still waits for that.
    pub(crate) fn confirm_delete_profile(&mut self, id: ProfileId, tx: &mut Tx) {
        self.profile_delete_confirm = None;
        if self
            .profile_deletion
            .is_some_and(|(pending, _)| pending != id)
        {
            self.profile_error =
                Some("Another profile is still being deleted. Try again in a moment.".into());
            return;
        }
        self.profile_error = None;
        // Closes the profile if only this window kept it open.
        self.retire_unused_profiles();
        self.profile_deletion = Some((id, Instant::now()));
        self.poll_profile_deletion(tx);
    }

    /// Carries out a confirmed deletion when the profile's last writes are done. When saved windows
    /// that are not open still use it, offers to reopen them, since nothing else can take it out of
    /// them. Whether the deletion was tried.
    pub(super) fn poll_profile_deletion(&mut self, tx: &mut Tx) -> bool {
        let Some((id, confirmed)) = self.profile_deletion else {
            return false;
        };
        if confirmed.elapsed() < ERASE_TIMEOUT
            && profiles::opened().is_some_and(|host| host.saving(id))
        {
            tx.wake_after(ERASE_RETRY);
            return false;
        }
        self.profile_deletion = None;
        self.delete_profile(id);
        let saved = !self.browser.private
            && self.profile_error.is_some()
            && self
                .session_shared()
                .sessions()
                .skipped()
                .any(|session| session.uses_profile(id.raw()));
        if !saved {
            return true;
        }
        self.offer_skipped_windows(
            "Saved windows still use this profile",
            "Reopen them to change their spaces and tabs",
            move |session| session.uses_profile(id.raw()),
            tx,
        );
        true
    }

    /// Offers to reopen the saved windows `wanted` picks that are not open.
    pub(super) fn offer_skipped_windows(
        &mut self,
        message: &'static str,
        detail: &'static str,
        wanted: impl Fn(&elaris_session::Session) -> bool + 'static,
        tx: &mut Tx,
    ) {
        let offer = Toast::new(message)
            .detail(detail)
            .action("Restore", move |state, tx| {
                let windows = state.reopen_skipped_windows(wanted);
                if windows.is_empty() {
                    state.toasts.show(tx, "Could not reopen the saved windows");
                }
                for window in windows {
                    crate::queue_browser_window(window, None);
                }
            });
        self.toasts.show(tx, offer);
    }

    /// Deletes `id` once nothing holds it. A profile that a space opens new tabs in, that owns
    /// a tab or favourite, open or saved, or that has an open window, says so and stays.
    pub(crate) fn delete_profile(&mut self, id: ProfileId) {
        self.profile_delete_confirm = None;
        self.profile_error = self.remove_profile(id).err().map(|error| error.to_string());
    }

    pub(super) fn remove_profile(&mut self, id: ProfileId) -> Result<(), EraseRefusal> {
        if id == ProfileId::DEFAULT {
            return Err(EraseRefusal::Protected);
        }
        self.publish_spaces();
        // A handle nothing uses would hold the profile's lease and block the deletion.
        self.retire_unused_profiles();
        let result = self.delete_unused_profile(id, || {
            profiles::opened()
                .ok_or(EraseRefusal::Unavailable)?
                .delete(id)
                .map_err(Into::into)
        });
        self.sync_profile_directory();
        result
    }
}
