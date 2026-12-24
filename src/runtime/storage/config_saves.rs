// SPDX-License-Identifier: GPL-3.0-only

//! Configuration writes, keeping every change that failed until it or a newer one is saved.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use elaris_core::config::{self, ConfigLoad, WriteError};
use elaris_core::permissions::{AutoplayPolicy, PermissionKind, PermissionState, PermissionStore};
use elaris_core::settings::{Settings, SettingsChange};

pub(super) enum ConfigChange {
    Setting(SettingsChange),
    Permission(String, PermissionKind, PermissionState),
    Autoplay(String, Option<AutoplayPolicy>),
}

impl ConfigChange {
    fn replaces(&self, older: &Self) -> bool {
        match (self, older) {
            (Self::Setting(new), Self::Setting(old)) => new.replaces(old),
            (Self::Permission(site, kind, _), Self::Permission(old_site, old_kind, _)) => {
                site == old_site && kind == old_kind
            }
            (Self::Autoplay(site, _), Self::Autoplay(old_site, _)) => site == old_site,
            _ => false,
        }
    }
}

/// What a profile's configuration file could not take yet. The profile keeps it from one storage
/// worker to the next, so closing the profile never brings back what the file still says.
#[derive(Default)]
pub(crate) struct UnsavedConfig(Mutex<Unsaved>);

#[derive(Default)]
struct Unsaved {
    /// Oldest first.
    changes: Vec<ConfigChange>,
    last_seen: Preferences,
}

/// A profile's settings and site decisions as its windows see them. None for what none has read.
#[derive(Default)]
pub(crate) struct Preferences {
    pub(crate) settings: Option<Settings>,
    pub(crate) permissions: Option<PermissionStore>,
}

impl UnsavedConfig {
    /// Keeps what the windows of a closing profile saw, for reopening it before its file is fixed.
    pub(crate) fn remember(&self, last_seen: Preferences) {
        self.lock().last_seen = last_seen;
    }

    /// What a reopened profile starts with instead of its file. Empty once the file holds every
    /// change.
    pub(crate) fn take_last_seen(&self) -> Preferences {
        let mut unsaved = self.lock();
        let last_seen = std::mem::take(&mut unsaved.last_seen);
        if unsaved.changes.is_empty() {
            Preferences::default()
        } else {
            last_seen
        }
    }

    fn lock(&self) -> MutexGuard<'_, Unsaved> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(super) struct ConfigSaves {
    path: PathBuf,
    unsaved: Arc<UnsavedConfig>,
    /// Why the last change that can never be saved was dropped, until a reload reports it.
    refused: Option<String>,
}

impl ConfigSaves {
    pub(super) fn new(path: PathBuf, unsaved: Arc<UnsavedConfig>) -> Self {
        Self {
            path,
            unsaved,
            refused: None,
        }
    }

    /// Loads the file for a profile that opens. When it still cannot take an earlier change, it
    /// loads as it is, and the profile starts with [`UnsavedConfig::take_last_seen`].
    pub(super) fn open(&mut self) -> Result<ConfigLoad, String> {
        self.load().or_else(|unsaved| {
            let mut load = config::load_or_create(&self.path)?;
            load.issues.push(unsaved);
            Ok(load)
        })
    }

    /// Saves a change after every unsaved one. A failed change is kept, so the file is never
    /// loaded over it.
    pub(super) fn save(&mut self, change: ConfigChange) -> Result<(), String> {
        {
            let mut unsaved = self.unsaved.lock();
            unsaved.changes.retain(|older| !change.replaces(older));
            unsaved.changes.push(change);
        }
        let earlier = self.refused.take();
        let saved = self.save_unsaved();
        match &self.refused {
            Some(refusal) => saved.and(Err(refusal.clone())),
            None => {
                self.refused = earlier;
                saved
            }
        }
    }

    /// Writes the unsaved changes, stopping while the file cannot be written at all. One the file
    /// has no place for stays unsaved without holding back the others. Fails while any remains.
    fn save_unsaved(&mut self) -> Result<(), String> {
        let mut unsaved = self.unsaved.lock();
        let changes = &mut unsaved.changes;
        let mut blocked = None;
        let mut next = 0;
        while let Some(change) = changes.get(next) {
            let written = match change {
                ConfigChange::Setting(change) => config::write_change(&self.path, change),
                ConfigChange::Permission(origin, kind, state) => {
                    config::write_permission(&self.path, origin, *kind, *state)
                }
                ConfigChange::Autoplay(origin, policy) => {
                    config::write_autoplay(&self.path, origin, *policy)
                }
            };
            match written {
                Ok(()) => {}
                Err(WriteError::File(error)) => return Err(error),
                Err(WriteError::Structure(error)) => {
                    blocked.get_or_insert(error);
                    next += 1;
                    continue;
                }
                Err(WriteError::Refused(error)) => self.refused = Some(error),
            }
            changes.remove(next);
        }
        blocked.map_or(Ok(()), Err)
    }

    /// Tries the unsaved changes once more as the worker ends. What remains waits for the profile
    /// to open again.
    pub(super) fn finish(mut self) -> Result<(), String> {
        let saved = self.save_unsaved();
        if saved.is_ok() {
            self.unsaved.remember(Preferences::default());
        }
        saved
    }

    /// Loads the file once it holds every change, or fails without loading it.
    pub(super) fn load(&mut self) -> Result<ConfigLoad, String> {
        self.save_unsaved()?;
        let mut load = config::load_or_create(&self.path)?;
        load.issues.extend(self.refused.take());
        Ok(load)
    }

    /// Restores the default settings and loads the result.
    pub(super) fn reset(&mut self) -> Result<ConfigLoad, String> {
        self.save_unsaved()?;
        config::reset_settings(&self.path).map_err(
            |(WriteError::File(error)
             | WriteError::Structure(error)
             | WriteError::Refused(error))| error,
        )?;
        self.load()
    }
}
