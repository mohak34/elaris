// SPDX-License-Identifier: GPL-3.0-only

//! Settings, permissions and downloads that every window of one profile reads and writes.
//! Each profile owns its own instance, so a window reaches only its profile's state.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use crate::app::bookmarks::{self, SharedBookmarks};
use crate::app::passport::{self, SharedPassport};
use crate::storage::{Preferences, Storage};
use elaris_core::permissions::{PermissionKind, PermissionStore};
use elaris_core::settings::Settings;

#[cfg(test)]
thread_local! {
    static THREAD_PROFILE: std::cell::RefCell<Arc<ProfileShared>> =
        std::cell::RefCell::new(ProfileShared::detached());
}

#[derive(Default)]
pub(crate) struct ProfileShared {
    pub(crate) shields: crate::shields::Service,
    settings: OnceLock<RwLock<Settings>>,
    permissions: OnceLock<RwLock<SharedPermissions>>,
    settings_revision: AtomicU64,
    permissions_revision: AtomicU64,
    saved_download_history: Mutex<Option<String>>,
    download_history_write_pending: AtomicBool,
    downloads: Arc<Mutex<elaris_core::downloads::DownloadList>>,
    sessions: Mutex<elaris_session::WindowSessions>,
    pub(crate) history_cleared: RwLock<std::collections::HashMap<u64, std::time::Instant>>,
    /// Whether this launch restores pages that need the default profile's saved session cookies.
    /// Any of its windows may be the one that starts the engine.
    #[cfg(any(test, feature = "ladybird-bridge"))]
    pub(crate) launch_restores_cookies: AtomicBool,
    bookmarks: OnceLock<SharedBookmarks>,
    passport: OnceLock<SharedPassport>,
}

impl ProfileShared {
    /// State whose `preferences` count over what the configuration file says.
    pub(super) fn starting_with(preferences: Preferences) -> Self {
        let Preferences {
            settings,
            permissions,
        } = preferences;
        Self {
            settings: settings.map_or_else(OnceLock::new, |settings| {
                OnceLock::from(RwLock::new(settings))
            }),
            permissions: permissions.map_or_else(OnceLock::new, |store| {
                OnceLock::from(RwLock::new(SharedPermissions::from(store)))
            }),
            ..Self::default()
        }
    }

    /// The settings and site decisions as the windows see them now.
    pub(super) fn preferences(&self) -> Preferences {
        let settings = self.settings.get().and_then(|shared| shared.read().ok());
        let permissions = self.permissions.get().and_then(|shared| shared.read().ok());
        Preferences {
            settings: settings.map(|settings| settings.clone()),
            permissions: permissions.map(|shared| shared.store.clone()),
        }
    }

    /// This profile's settings as the first window sees them, with their revision.
    pub(crate) fn settings(&self, initial: Settings) -> (Settings, u64) {
        let shared = self.settings.get_or_init(|| RwLock::new(initial));
        let settings = shared.read().expect("shared settings poisoned");
        (
            settings.clone(),
            self.settings_revision.load(Ordering::Relaxed),
        )
    }

    pub(crate) fn settings_since(&self, revision: u64) -> Option<(Settings, u64)> {
        if self.settings_revision.load(Ordering::Acquire) == revision {
            return None;
        }
        self.settings
            .get()
            .expect("shared settings initialized before windows")
            .read()
            .map(|settings| {
                let current = self.settings_revision.load(Ordering::Relaxed);
                (current != revision).then(|| (settings.clone(), current))
            })
            .expect("shared settings poisoned")
    }

    /// Reads this profile's settings without copying them. `read` runs with them locked, so it must
    /// not reach for them again. None before anything loaded them.
    pub(crate) fn read_settings<T>(&self, read: impl FnOnce(&Settings) -> T) -> Option<T> {
        let settings = self.settings.get()?;
        Some(read(&settings.read().expect("shared settings poisoned")))
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn confirm_quit(&self) -> bool {
        self.settings
            .get()
            .and_then(|settings| settings.read().ok())
            .is_none_or(|settings| settings.confirm_quit)
    }

    /// Whether favourites are separate by space. None before anything read this profile's
    /// settings.
    pub(crate) fn separate_favourites(&self) -> Option<bool> {
        let settings = self.settings.get()?.read().ok()?;
        Some(settings.separate_favourites)
    }

    /// After how many hours idle tabs are archived, 0 for never. None before anything read this
    /// profile's settings.
    pub(crate) fn archive_hours(&self) -> Option<u16> {
        let settings = self.settings.get()?.read().ok()?;
        Some(settings.archive_hours)
    }

    pub(crate) fn publish_settings(&self, settings: &Settings) {
        let mut shared = self
            .settings
            .get_or_init(|| RwLock::new(settings.clone()))
            .write()
            .expect("shared settings poisoned");
        if *shared != *settings {
            *shared = settings.clone();
            self.settings_revision.fetch_add(1, Ordering::Release);
            drop(shared);
            crate::engine::wake_all_windows();
        }
    }

    /// Shared state for a window in a unit test: no storage, an editable Passport of its own.
    #[cfg(test)]
    pub(crate) fn detached() -> Arc<Self> {
        let shared = Self::default();
        let _ = shared.passport.set(passport::editable_unsaved_shared());
        Arc::new(shared)
    }

    /// The profile a window built without one belongs to in a unit test: one shared by the windows
    /// of this test's thread, so tests running in parallel never share a profile.
    #[cfg(test)]
    pub(crate) fn for_test_window() -> Arc<Self> {
        THREAD_PROFILE.with(|profile| Arc::clone(&profile.borrow()))
    }

    /// Starts this thread's windows on a profile with no sessions or settings of earlier tests.
    #[cfg(test)]
    pub(crate) fn reset_test_windows() {
        THREAD_PROFILE.with(|profile| *profile.borrow_mut() = Self::detached());
    }

    /// The sessions of this profile's open windows, which are what its session file records.
    pub(crate) fn sessions(&self) -> std::sync::MutexGuard<'_, elaris_session::WindowSessions> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// This profile's bookmarks, loading until its storage has read them.
    pub(crate) fn bookmarks(&self, has_storage: bool) -> SharedBookmarks {
        Arc::clone(
            self.bookmarks
                .get_or_init(|| bookmarks::new_list(has_storage)),
        )
    }

    /// This profile's Passport, loading until its storage has read or created it.
    pub(crate) fn passport(&self, has_storage: bool) -> SharedPassport {
        Arc::clone(
            self.passport
                .get_or_init(|| passport::new_shared(has_storage)),
        )
    }

    /// The profile's download list, seeded once with the history kept from earlier runs.
    pub(crate) fn downloads(&self) -> Arc<Mutex<elaris_core::downloads::DownloadList>> {
        Arc::clone(&self.downloads)
    }

    /// Adds persisted entries without replacing downloads started while the storage worker was
    /// loading the history. Returns whether a pre-load change needs to be persisted now.
    pub(crate) fn apply_startup_download_history(
        &self,
        history: Vec<elaris_core::downloads::Download>,
    ) -> bool {
        let mut downloads = self
            .downloads
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        downloads.prepend_history(history);
        self.download_history_write_pending
            .swap(false, Ordering::AcqRel)
    }

    /// Whether a download history write waits for the launch data to load.
    pub(crate) fn download_history_write_pending(&self) -> bool {
        self.download_history_write_pending.load(Ordering::Acquire)
    }

    /// Saves the download history when the finished, non-private downloads changed.
    pub(crate) fn persist_download_history(
        &self,
        storage: &Storage,
        downloads: impl FnOnce() -> Vec<elaris_core::downloads::Download>,
    ) {
        if !storage.startup_data_applied() {
            self.download_history_write_pending
                .store(true, Ordering::Release);
            return;
        }
        let downloads = downloads();
        let encoded = match elaris_core::download_history::encode(&downloads) {
            Ok(encoded) => encoded,
            Err(error) => {
                elaris_core::log::error!("storage", "cannot encode download history: {error}");
                return;
            }
        };
        let mut saved = self
            .saved_download_history
            .lock()
            .expect("download history guard poisoned");
        if saved.as_deref() == Some(encoded.as_str()) {
            return;
        }
        if let Err(error) = storage.save_download_history(downloads) {
            elaris_core::log::error!("storage", "cannot save download history: {error}");
            return;
        }
        *saved = Some(encoded);
    }

    pub(crate) fn permissions(&self, initial: PermissionStore) -> (PermissionStore, u64) {
        let shared = self.permissions.get_or_init(|| RwLock::new(initial.into()));
        let permissions = shared.read().expect("shared permissions poisoned");
        (
            permissions.store.clone(),
            self.permissions_revision.load(Ordering::Relaxed),
        )
    }

    pub(crate) fn permissions_since(&self, revision: u64) -> Option<(PermissionStore, u64)> {
        if self.permissions_revision.load(Ordering::Acquire) == revision {
            return None;
        }
        self.permissions
            .get()
            .expect("shared permissions initialized before windows")
            .read()
            .map(|permissions| {
                let current = self.permissions_revision.load(Ordering::Relaxed);
                (current != revision).then(|| (permissions.store.clone(), current))
            })
            .expect("shared permissions poisoned")
    }

    /// Replaces every decision, as a reloaded configuration does, and returns those it replaced.
    /// None, and nothing replaced, unless `current` holds. It is asked with the decisions locked,
    /// so an answer the engine keeps meanwhile is either seen by it or made after this.
    pub(crate) fn publish_permissions(
        &self,
        permissions: &PermissionStore,
        current: impl FnOnce() -> bool,
    ) -> Option<PermissionStore> {
        self.edit_permissions(|shared| {
            current().then(|| std::mem::replace(&mut shared.store, permissions.clone()))
        })
    }

    /// Applies the user's own change of `kinds` for `origin` to the decisions as they are now, and
    /// returns them all. A prompt's answer still on its way to the engine yields to it, even when
    /// the change leaves the site as undecided as it was.
    pub(crate) fn decide_permissions(
        &self,
        origin: &str,
        kinds: &[PermissionKind],
        change: impl FnOnce(&mut PermissionStore),
    ) -> PermissionStore {
        self.edit_permissions(|shared| {
            for &kind in kinds {
                *shared.changes.entry((origin.to_owned(), kind)).or_default() += 1;
            }
            change(&mut shared.store);
            shared.store.clone()
        })
    }

    /// How often the user changed `kind` for `origin` themselves.
    pub(super) fn permission_changes(&self, origin: &str, kind: PermissionKind) -> u64 {
        self.permissions.get().map_or(0, |shared| {
            let shared = shared.read().expect("shared permissions poisoned");
            shared.changes_of(origin, kind)
        })
    }

    /// Runs `edit` on the permissions with their lock held, then tells the windows if any changed.
    pub(super) fn edit_permissions<R>(&self, edit: impl FnOnce(&mut SharedPermissions) -> R) -> R {
        let mut shared = self
            .permissions
            .get_or_init(RwLock::default)
            .write()
            .expect("shared permissions poisoned");
        let before = shared.store.clone();
        let result = edit(&mut shared);
        if shared.store != before {
            self.permissions_revision.fetch_add(1, Ordering::Release);
            drop(shared);
            crate::engine::wake_all_windows();
        }
        result
    }
}

/// A profile's site decisions.
#[derive(Default)]
pub(super) struct SharedPermissions {
    pub(super) store: PermissionStore,
    /// How often the user changed each decision themselves, for answers given before a change.
    changes: BTreeMap<(String, PermissionKind), u64>,
}

impl SharedPermissions {
    pub(super) fn changes_of(&self, origin: &str, kind: PermissionKind) -> u64 {
        let changes = self.changes.get(&(origin.to_owned(), kind));
        changes.copied().unwrap_or_default()
    }
}

impl From<PermissionStore> for SharedPermissions {
    fn from(store: PermissionStore) -> Self {
        Self {
            store,
            ..Self::default()
        }
    }
}
