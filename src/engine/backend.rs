// SPDX-License-Identifier: GPL-3.0-only

//! Owner-thread contract. Commands describe browser intent, updates report observed
//! state. The renderer publishes directly into the target supplied with each view.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};

use elaris_core::context::ContextKey;

use super::{Command, Update, drain_for_runtime};

pub(super) struct Startup {
    pub profile: PathBuf,
    pub download_directory: Option<PathBuf>,
    /// For the engine's own session. Every other one goes by `cookie_sessions`.
    pub restore_session_cookies: bool,
    pub cookie_sessions: CookieSessions,
}

/// The sessions that open with the cookies their profile saved: those a window restored tabs
/// for, and those already open once this run. Shared by every backend of a run, so a session's
/// cookies survive a restart, and one the run never opened does not bring back an earlier run's.
#[derive(Clone, Default)]
pub(super) struct CookieSessions(Arc<Mutex<HashSet<ContextKey>>>);

impl CookieSessions {
    pub fn insert(&self, key: ContextKey) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key);
    }

    pub fn contains(&self, key: ContextKey) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&key)
    }
}

pub(super) trait Backend: Sized {
    /// The only backend handle used across threads. Replaced on restart.
    type Waker: Send + 'static;
    fn wake(waker: &Self::Waker);

    /// The optional warning reports a rejected download directory.
    fn launch(options: &Startup) -> Result<(Self, Option<String>), String>;
    #[cfg(test)]
    fn start(
        profile: PathBuf,
        download_directory: Option<PathBuf>,
    ) -> Result<(Self, Option<String>), String> {
        Self::launch(&Startup {
            profile,
            download_directory,
            restore_session_cookies: false,
            cookie_sessions: CookieSessions::default(),
        })
    }
    fn waker(&mut self) -> Result<Self::Waker, String>;
    fn apply(&mut self, command: Command) -> Option<Update>;
    /// Wait for work, returning immediately for already pending events.
    fn wait(&mut self) -> Result<(), String>;
    fn handle_events(&mut self) -> Vec<Update>;
    #[cfg(target_os = "macos")]
    fn public_download_progress(&self) -> elaris_core::downloads::PublicProgress;
    /// Release views before their application and session.
    fn close(self);
}

/// Shutdown and channel disconnect both stop the loop before another blocking wait.
pub(super) fn dispatch(
    runtime: &mut impl Backend,
    commands: &Receiver<Command>,
    generation: u64,
    report: &impl Fn(Update),
) -> bool {
    drain_for_runtime(commands, generation, |command| {
        if let Some(update) = runtime.apply(command) {
            report(update);
        }
    })
}
