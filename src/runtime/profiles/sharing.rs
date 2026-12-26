// SPDX-License-Identifier: GPL-3.0-only

//! The settings every profile shares, held once for the whole process.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use elaris_core::config;
use elaris_core::settings::Settings;
use elaris_core::shared_settings::{SettingsGroup, SharedSettings};

/// [`SharedSettings`] with the file they are saved to. The default shares nothing and has no file.
#[derive(Default)]
pub(crate) struct Sharing {
    file: Option<PathBuf>,
    shared: RwLock<SharedSettings>,
    revision: AtomicU64,
    /// Whether anything decided what is shared, sharing nothing included.
    chosen: AtomicBool,
    /// Held while the file is written, so the newest values are what it ends up with whichever
    /// profile's storage worker writes them.
    writing: Mutex<()>,
    /// What was wrong with the file, until a window reports it.
    issue: Mutex<Option<String>>,
}

impl Sharing {
    pub(super) fn load(file: PathBuf) -> Self {
        // A file that can't be read holds a choice too.
        let chosen = !matches!(file.try_exists(), Ok(false));
        let (shared, issues) = config::load_shared(&file)
            .unwrap_or_else(|error| (SharedSettings::default(), vec![error]));
        Self {
            file: Some(file),
            shared: RwLock::new(shared),
            chosen: AtomicBool::new(chosen),
            issue: Mutex::new((!issues.is_empty()).then(|| issues.join("\n"))),
            ..Self::default()
        }
    }

    pub(super) fn chosen(&self) -> bool {
        self.chosen.load(Ordering::Acquire)
    }

    /// Shares [`SettingsGroup::BY_DEFAULT`] as `settings` have them, and saves that as the choice.
    pub(super) fn share_by_default(&self, settings: &Settings) {
        self.choose(SettingsGroup::BY_DEFAULT.into(), settings);
        if let Err(error) = self.save() {
            *self.issue.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
        }
    }

    pub(crate) fn take_issue(&self) -> Option<String> {
        self.issue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Changes with the shared settings.
    pub(super) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub(super) fn read(&self) -> RwLockReadGuard<'_, SharedSettings> {
        self.shared.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, SharedSettings> {
        self.shared.write().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn groups(&self) -> BTreeSet<SettingsGroup> {
        self.read().groups().clone()
    }

    pub(crate) fn shares(&self, group: SettingsGroup) -> bool {
        self.read().shares(group)
    }

    /// See [`SharedSettings::choose`].
    pub(crate) fn choose(&self, groups: BTreeSet<SettingsGroup>, settings: &Settings) {
        self.chosen.store(true, Ordering::Release);
        self.edit(|shared| shared.choose(groups, settings));
    }

    /// Takes the values of `group` from `settings`. False when the group is not shared.
    pub(super) fn update(&self, group: SettingsGroup, settings: &Settings) -> bool {
        self.edit(|shared| {
            let shares = shared.shares(group);
            if shares {
                shared.update(group, settings);
            }
            shares
        })
    }

    pub(crate) fn reset(&self) {
        self.edit(SharedSettings::reset);
    }

    fn edit<R>(&self, edit: impl FnOnce(&mut SharedSettings) -> R) -> R {
        let mut shared = self.write();
        let before = shared.clone();
        let result = edit(&mut shared);
        if *shared != before {
            self.revision.fetch_add(1, Ordering::Release);
            drop(shared);
            crate::engine::wake_all_windows();
        }
        result
    }

    /// Writes the shared settings as they are now.
    pub(crate) fn save(&self) -> Result<(), String> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let shared = self.read().clone();
        config::save_shared(file, &shared).map_err(config::WriteError::into_message)
    }
}
