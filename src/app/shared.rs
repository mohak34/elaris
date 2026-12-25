// SPDX-License-Identifier: GPL-3.0-only

//! Copies a profile's shared settings and permissions into the window that belongs to it.

use super::AppState;

impl AppState {
    pub(crate) fn sync_shared_settings(&mut self) -> bool {
        self.sync_represented_zoom();
        {
            let Some((settings, revision)) =
                self.shared.settings_since(self.shared_settings_revision)
            else {
                return false;
            };
            self.shared_settings_revision = revision;
            if self.settings == settings {
                return false;
            }
            if self.acting_as_page_owner() {
                // Another profile's settings never restyle the window or change its zoom.
                self.settings = settings;
                return true;
            }
            let previous = self.engine_download_directory();
            self.prepare_chrome(&settings);
            let changed = self.settings.content_blocking != settings.content_blocking;
            self.settings = settings;
            self.browser.set_zoom_preferences(
                self.window_profile(),
                self.settings.page_zoom,
                &self.settings.site_zoom,
            );
            if changed {
                self.send_shields_policy();
            }
            self.browser
                .set_split_view_limit(self.settings.split_view_limit);
            let current = self.engine_download_directory();
            if previous != current {
                self.browser.set_download_directory(current);
            }
            true
        }
    }

    /// Rezooms the tabs, and refits the splits, of the profiles this window browses with besides
    /// its own, when their settings changed. The window's own settings stay as they are.
    fn sync_represented_zoom(&mut self) {
        let window = self.window_profile();
        for (&profile, services) in &self.represented {
            if profile == window {
                continue;
            }
            let seen = self
                .represented_settings_revisions
                .entry(profile)
                .or_default();
            if let Some((settings, revision)) = services.shared().settings_since(*seen) {
                *seen = revision;
                self.browser
                    .set_zoom_preferences(profile, settings.page_zoom, &settings.site_zoom);
                self.browser
                    .set_other_split_limit(profile, settings.split_view_limit);
            }
        }
    }

    pub(crate) fn sync_shared_permissions(&mut self) -> bool {
        {
            let Some((permissions, revision)) = self
                .shared
                .permissions_since(self.shared_permissions_revision)
            else {
                return false;
            };
            self.shared_permissions_revision = revision;
            if self.permission_store == permissions {
                return false;
            }
            self.permission_store = permissions;
            true
        }
    }
}

impl AppState {
    /// Who this window's engine views belong to. A window without profile services is the default
    /// profile's, which is the only one that exists until profiles can be opened.
    #[cfg_attr(not(feature = "ladybird-bridge"), allow(dead_code))]
    pub(crate) fn engine_owner(&self) -> crate::engine::Owner {
        crate::engine::Owner {
            profile: self
                ._profile
                .as_ref()
                .map_or(elaris_core::context::ProfileId::DEFAULT, |profile| {
                    profile.id()
                }),
            container: elaris_core::context::ContainerId::DEFAULT,
            private: self.browser.private,
        }
    }
}
