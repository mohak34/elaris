// SPDX-License-Identifier: GPL-3.0-only

//! Configuration writes, keeping every change that failed until it or a newer one is saved.

use std::path::PathBuf;

use elaris_core::config::{self, ConfigLoad, WriteError};
use elaris_core::permissions::{AutoplayPolicy, PermissionKind, PermissionState};
use elaris_core::settings::SettingsChange;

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

pub(super) struct ConfigSaves {
    path: PathBuf,
    /// Changes the file could not take yet, oldest first.
    unsaved: Vec<ConfigChange>,
    /// Why the last change that can never be saved was dropped, until a reload reports it.
    refused: Option<String>,
}

impl ConfigSaves {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            path,
            unsaved: Vec::new(),
            refused: None,
        }
    }

    /// Saves a change after every unsaved one. A failed change is kept, so the file is never
    /// loaded over it.
    pub(super) fn save(&mut self, change: ConfigChange) -> Result<(), String> {
        self.unsaved.retain(|older| !change.replaces(older));
        self.unsaved.push(change);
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

    /// Writes the unsaved changes, stopping while the file cannot be written at all.
    pub(super) fn save_unsaved(&mut self) -> Result<(), String> {
        while let Some(change) = self.unsaved.first() {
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
                Err(WriteError::Refused(error)) => self.refused = Some(error),
            }
            self.unsaved.remove(0);
        }
        Ok(())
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
        config::reset_settings(&self.path)
            .map_err(|(WriteError::File(error) | WriteError::Refused(error))| error)?;
        self.load()
    }
}
