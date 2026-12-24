// SPDX-License-Identifier: GPL-3.0-only

//! What each profile chose for its own native session. The engine keeps the choices, so a session
//! that retires while idle comes back with them when it next opens, and none of them is ever
//! another profile's or the engine's own.

use std::collections::{BTreeMap, BTreeSet};

use elaris::ladybird::Event;
use elaris_core::context::{ContainerId, ContextKey, ProfileId};
use elaris_core::permissions::{AutoplayPolicy, PermissionKind, PermissionState};

use super::Runtime;
use crate::engine::{SessionCommand, Update};
use crate::tab::TabId;

#[derive(Default)]
pub(super) struct SessionSettings {
    /// Permissions blocked for sites with no decision. Meaningful once `permissions_chosen`, and
    /// until then the session blocks every prompt.
    blocked: BTreeSet<&'static str>,
    permissions_chosen: bool,
    /// Decisions by site and permission.
    sites: BTreeMap<(String, &'static str), bool>,
    /// The decisions of prompts that no window has answered with the profile's own yet. A list
    /// without one was sent before its window heard of it, so it does not reset it.
    unconfirmed: BTreeSet<(String, &'static str)>,
    /// Whether the profile has handed over its whole list, so a decision only the session's own
    /// file still holds is one the profile no longer has.
    sites_complete: bool,
    /// Force dark and its host overrides, before they follow the colour scheme.
    force_dark: Option<(bool, Vec<(String, bool)>)>,
    autoplay: Option<(AutoplayPolicy, Vec<(String, AutoplayPolicy)>)>,
    content_blocking: Option<bool>,
}

/// What a session follows until its profile chooses: Elaris's own defaults, never the engine's
/// own session's settings, which belong to another profile.
const DEFAULT_AUTOPLAY: AutoplayPolicy = AutoplayPolicy::BlockAudio;
const DEFAULT_CONTENT_BLOCKING: bool = true;

impl Runtime {
    /// Records a session setting and applies it now if the session is open. A session that is not
    /// open takes it when it opens.
    pub(super) fn change_session_setting(
        &mut self,
        key: ContextKey,
        setting: SessionCommand,
    ) -> Option<Update> {
        // What prompts saved so far came before `setting`.
        self.keep_prompt_choices();
        let open = self.sessions.contains_key(&key);
        let settings = self.session_settings.entry(key).or_default();
        match setting {
            SessionCommand::RestoreSessionCookies => self.cookie_sessions.insert(key),
            SessionCommand::PermissionDefault(kind, blocked) => {
                settings.permissions_chosen = true;
                if blocked {
                    settings.blocked.insert(kind.key());
                } else {
                    settings.blocked.remove(kind.key());
                }
                let result = if open {
                    self.apply_permission_defaults(key)
                } else {
                    Ok(())
                };
                return self.permissions_changed(key, result);
            }
            SessionCommand::Permission(origin, kind, state) => {
                settings.permissions_chosen = true;
                let choice = state.choice();
                let site = (origin.clone(), kind.key());
                settings.unconfirmed.remove(&site);
                match choice {
                    Some(choice) => settings.sites.insert(site, choice),
                    None => settings.sites.remove(&site),
                };
                let result = if open {
                    self.ladybird
                        .set_context_permission(key, &origin, kind.key(), choice)
                } else {
                    Ok(())
                };
                return self.permissions_changed(key, result);
            }
            SessionCommand::Permissions(store) => {
                settings.permissions_chosen = true;
                settings.sites_complete = true;
                let unconfirmed = &settings.unconfirmed;
                settings.sites.retain(|site, _| unconfirmed.contains(site));
                for (origin, kind, state) in store.entries() {
                    settings
                        .sites
                        .entry((origin.to_owned(), kind.key()))
                        .or_insert(state.choice() == Some(true));
                }
                let result = if open {
                    self.apply_site_permissions(key)
                } else {
                    Ok(())
                };
                return self.permissions_changed(key, result);
            }
            SessionCommand::ForceDark(enabled, sites) => {
                settings.force_dark = Some((enabled, sites));
                if open {
                    return self.apply_session_force_dark(key).err().map(Update::Failed);
                }
            }
            SessionCommand::Autoplay(default, sites) => {
                settings.autoplay = Some((default, sites));
                if open {
                    return self.apply_session_autoplay(key).err().map(Update::Failed);
                }
            }
            SessionCommand::ContentBlocking(enabled) => {
                settings.content_blocking = Some(enabled);
                if open {
                    return self
                        .apply_session_content_blocking(key)
                        .err()
                        .map(Update::Failed);
                }
            }
            SessionCommand::Start(..)
            | SessionCommand::Action(..)
            | SessionCommand::Directory(_)
            | SessionCommand::ClearBrowsingData(..) => {
                unreachable!("downloads and clearing are handled before settings")
            }
        }
        None
    }

    /// Records the decisions that prompts had sessions keep, each for the session of the page that
    /// asked, so a session still has them when it next opens. Runs before anything that would lose
    /// one: closing the page's view, or its profile's next choice. The engine's own session and
    /// private ones keep theirs themselves.
    pub(super) fn keep_prompt_choices(&mut self) {
        let saved: Vec<_> = self
            .events
            .borrow_mut()
            .extract_if(.., |(_, event)| {
                matches!(event, Event::PermissionSaved { .. })
            })
            .collect();
        for (id, event) in saved {
            let Event::PermissionSaved {
                origin,
                key,
                allowed,
            } = event
            else {
                continue;
            };
            let (Some(kind), Some(view)) = (
                PermissionKind::from_key(&key),
                self.views.get(&TabId::from_raw(id)),
            ) else {
                continue;
            };
            let owner = view.view.context().key();
            if let Some(settings) = self.session_settings.get_mut(&owner) {
                let site = (origin.clone(), kind.key());
                settings.unconfirmed.insert(site.clone());
                settings.sites.insert(site, allowed);
            }
            let state = if allowed {
                PermissionState::Allow
            } else {
                PermissionState::Block
            };
            self.prompt_choices
                .push(Update::PermissionSaved(origin, kind, state, owner));
        }
    }

    /// Gives a session that has just opened everything its profile chose for it.
    pub(super) fn apply_session_settings(&mut self, key: ContextKey) -> Result<(), String> {
        // Autoplay and content blocking always apply, with a default when nothing was chosen, so a
        // session never inherits the engine's own settings.
        self.apply_session_autoplay(key)?;
        self.apply_session_content_blocking(key)?;
        self.apply_download_directory(key)?;
        let Some(settings) = self.session_settings.get(&key) else {
            return Ok(());
        };
        let (permissions, force_dark) =
            (settings.permissions_chosen, settings.force_dark.is_some());
        if permissions {
            self.apply_permission_defaults(key)?;
            self.apply_site_permissions(key)?;
        }
        if force_dark {
            self.apply_session_force_dark(key)?;
        }
        Ok(())
    }

    fn apply_session_autoplay(&mut self, key: ContextKey) -> Result<(), String> {
        let (default, sites) = self
            .session_settings
            .get(&key)
            .and_then(|settings| settings.autoplay.clone())
            .unwrap_or((DEFAULT_AUTOPLAY, Vec::new()));
        let sites: Vec<(String, i32)> = sites
            .into_iter()
            .map(|(site, policy)| (site, policy.engine_value()))
            .collect();
        self.ladybird
            .set_context_autoplay(key, default.engine_value(), &sites)
    }

    fn apply_session_content_blocking(&mut self, key: ContextKey) -> Result<(), String> {
        let enabled = self
            .session_settings
            .get(&key)
            .and_then(|settings| settings.content_blocking)
            .unwrap_or(DEFAULT_CONTENT_BLOCKING);
        self.ladybird
            .set_context_content_blocking(key, enabled, &[])
    }

    fn apply_permission_defaults(&mut self, key: ContextKey) -> Result<(), String> {
        let blocked: Vec<&str> = self
            .session_settings
            .get(&key)
            .map(|settings| settings.blocked.iter().copied().collect())
            .unwrap_or_default();
        self.ladybird.set_context_permission_defaults(key, &blocked)
    }

    /// Passes a change of `key`'s permissions, applied to its own session with `result`, on to the
    /// private session if that serves the same profile.
    fn permissions_changed(
        &mut self,
        key: ContextKey,
        mut result: Result<(), String>,
    ) -> Option<Update> {
        if self.private_views_open(key.profile()) {
            result = result.and(self.apply_private_permissions(key.profile()));
        }
        result.err().map(Update::Failed)
    }

    /// Has the open private session block what `profile`, which it serves, blocks by default and
    /// for a site, and every prompt until that is known. The profile's grants stay out of it. The
    /// default profile's follows the engine's own session.
    pub(super) fn apply_private_permissions(&mut self, profile: ProfileId) -> Result<(), String> {
        if profile == ProfileId::DEFAULT {
            return Ok(());
        }
        let ordinary = ContextKey::Persistent(profile, ContainerId::DEFAULT);
        let settings = self.session_settings.get(&ordinary);
        let blocked: Vec<&str> = match settings {
            Some(settings) if settings.permissions_chosen => {
                settings.blocked.iter().copied().collect()
            }
            _ => PermissionKind::ALL.map(PermissionKind::key).to_vec(),
        };
        let blocked_sites: Vec<_> = settings
            .into_iter()
            .flat_map(|settings| &settings.sites)
            .filter(|(_, allowed)| !**allowed)
            .map(|((origin, kind), _)| (origin.as_str(), *kind, 2))
            .collect();
        self.ladybird.set_private_permission_defaults(&blocked)?;
        self.ladybird.set_private_permissions(&blocked_sites)
    }

    /// Gives an open session its profile's decisions, in place of all it kept itself once the
    /// profile's whole list is known.
    fn apply_site_permissions(&mut self, key: ContextKey) -> Result<(), String> {
        let Some(settings) = self.session_settings.get(&key) else {
            return Ok(());
        };
        if settings.sites_complete {
            let rows: Vec<_> = settings
                .sites
                .iter()
                .map(|((origin, kind), allowed)| {
                    (origin.as_str(), *kind, if *allowed { 1 } else { 2 })
                })
                .collect();
            return self.ladybird.set_context_permissions(key, &rows);
        }
        for ((origin, kind), allowed) in &settings.sites {
            self.ladybird
                .set_context_permission(key, origin, kind, Some(*allowed))?;
        }
        Ok(())
    }

    /// Force dark follows the colour scheme, as the engine's own does: it only applies while pages
    /// see a dark scheme.
    pub(super) fn apply_session_force_dark(&mut self, key: ContextKey) -> Result<(), String> {
        let Some((enabled, sites)) = self
            .session_settings
            .get(&key)
            .and_then(|settings| settings.force_dark.as_ref())
        else {
            return Ok(());
        };
        let enabled = *enabled && self.dark;
        let sites: Vec<(String, bool)> = sites
            .iter()
            .map(|(host, on)| (host.clone(), *on && self.dark))
            .collect();
        self.ladybird.set_context_force_dark(key, enabled, &sites)
    }
}
