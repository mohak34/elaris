// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use elaris_session::SpaceCatalog;
use elaris_ui::{AppHandle, Tx};

use super::{AppState, CloseAction, Space, SpaceTarget};
use crate::tab::TabId;

const CHANGED: &str = "Couldn’t move Spaces. The Spaces or their tabs changed. Try again.";
const BUSY: &str = "Couldn’t move Spaces. A window was busy or a tab stayed open.";

pub(super) struct PendingMove {
    catalog: Arc<SpaceCatalog>,
    replies: mpsc::Receiver<(u64, Vec<TabId>)>,
    approved: HashMap<u64, Vec<TabId>>,
    windows: usize,
}

struct SpaceMove {
    space: Space,
    target: SpaceTarget,
    tabs: Vec<TabId>,
}

impl AppState {
    pub(crate) fn container_space_count(&self) -> usize {
        if self.settings.containers_enabled || !self.has_spaces() {
            return 0;
        }
        self.browser.catalog.container_spaces().count()
    }

    pub(crate) fn moving_spaces(&self) -> bool {
        self.spaces_ui.moving.is_some()
    }

    pub(crate) fn ask_move_spaces(&mut self) {
        if self.container_space_count() > 0 && !self.moving_spaces() {
            self.spaces_ui.move_confirm = Some(self.browser.catalog.clone());
        }
    }

    fn other_windows(&self) -> HashMap<u64, AppHandle<Self>> {
        let mut handles = crate::app::registry::app_handles();
        handles.retain(|&id, _| {
            id != self.window_id
                && !crate::app::is_private_window(id)
                && !crate::app::is_mini_window(id)
        });
        handles
    }

    pub(crate) fn move_spaces_back(&mut self, tx: &mut Tx) {
        let Some(catalog) = self.spaces_ui.move_confirm.take() else {
            return;
        };
        if self.container_space_count() == 0 || self.moving_spaces() {
            return;
        }
        for space in catalog.container_spaces() {
            if self.represent_profile(space.profile).is_none() {
                self.toasts.show(
                    tx,
                    format!(
                        "Couldn’t move “{}”. Its profile is unavailable.",
                        space.name
                    ),
                );
                return;
            }
        }
        let handles = self.other_windows();
        let (send, replies) = mpsc::channel();
        self.spaces_ui.moving = Some(PendingMove {
            catalog: catalog.clone(),
            replies,
            approved: HashMap::new(),
            windows: handles.len() + 1,
        });
        for handle in handles.into_values() {
            let send = send.clone();
            let catalog = catalog.clone();
            handle.update(move |state, _| state.check_container_move(&catalog, send));
        }
        self.check_container_move(&catalog, send);
        self.poll_container_move(tx);
    }

    // Window-local Space ids repeat. Use the catalog key to find each window's own tabs.
    fn container_moves(&self, catalog: &SpaceCatalog) -> Option<Vec<SpaceMove>> {
        if self.session_persistence_blocked()
            || self.spaces_ui.editor.is_some()
            || !self.closing_tabs.is_empty()
        {
            return None;
        }
        let mut moves = Vec::new();
        for entry in catalog.container_spaces() {
            let Some(space) = self
                .browser
                .spaces()
                .all()
                .iter()
                .find(|s| s.catalog_id == entry.catalog_id)
            else {
                continue;
            };
            if space.profile != entry.profile
                || (space.default_container.is_some()
                    && space.default_container != entry.default_container)
                || self.space_edit_refusal(space.id).is_some()
            {
                return None;
            }
            let profile = self.browser.profile_by_raw(entry.profile)?;
            let target = SpaceTarget::Existing(profile.into());
            let tabs = self
                .browser
                .space_tab_targets(space.id, &target)
                .map(|(_, tab)| tab)
                .collect();
            moves.push(SpaceMove {
                space: space.clone(),
                target,
                tabs,
            });
        }
        Some(moves)
    }

    // A cancelled unload or a closing window drops its sender without granting approval.
    fn check_container_move(
        &mut self,
        catalog: &SpaceCatalog,
        send: mpsc::Sender<(u64, Vec<TabId>)>,
    ) {
        self.publish_spaces();
        self.sync_space_catalog();
        if self.browser.catalog.entries() == catalog.entries()
            && let Some(moves) = self.container_moves(catalog)
        {
            let tabs = moves.into_iter().flat_map(|space| space.tabs).collect();
            self.begin_close(tabs, CloseAction::MoveSpaces(send));
        }
    }

    pub(in crate::app) fn poll_container_move(&mut self, tx: &mut Tx) -> bool {
        let Some(pending) = &mut self.spaces_ui.moving else {
            return false;
        };
        loop {
            match pending.replies.try_recv() {
                Ok((window, tabs)) => {
                    pending.approved.insert(window, tabs);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    tx.wake_after(Duration::from_millis(50));
                    return false;
                }
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        let mut pending = self.spaces_ui.moving.take().unwrap();
        let handles = self.other_windows();
        if pending.approved.len() != pending.windows {
            self.toasts.show(tx, BUSY);
        } else if self.settings.containers_enabled
            || self.session_shared().sessions().catalog.entries() != pending.catalog.entries()
            || handles.len() + 1 != pending.windows
            || handles.keys().any(|id| !pending.approved.contains_key(id))
        {
            self.toasts.show(tx, CHANGED);
        } else if self.apply_container_move(
            &pending.catalog,
            &pending.approved[&self.window_id],
            tx,
        ) {
            // Include saved Spaces outside this window's limit.
            let shared = self.session_shared();
            Arc::make_mut(&mut shared.sessions().catalog).reset_containers();
            self.sync_space_catalog();
            self.persist_session();
            for (id, handle) in handles {
                let catalog = pending.catalog.clone();
                let tabs = pending.approved.remove(&id).unwrap();
                handle.update(move |state, tx| {
                    state.sync_space_catalog();
                    state.apply_container_move(&catalog, &tabs, tx);
                });
            }
        }
        true
    }

    fn apply_container_move(
        &mut self,
        catalog: &SpaceCatalog,
        approved: &[TabId],
        tx: &mut Tx,
    ) -> bool {
        let Some(moves) = self
            .container_moves(catalog)
            .filter(|moves| moves.iter().flat_map(|space| &space.tabs).eq(approved))
        else {
            self.toasts.show(tx, CHANGED);
            return false;
        };
        for SpaceMove {
            space,
            target,
            tabs,
        } in moves
        {
            let approved = (!tabs.is_empty()).then_some(tabs.as_slice());
            if let Err(error) = self.commit_space_edit(space, target, approved) {
                self.toasts.show(tx, error);
                return false;
            }
        }
        true
    }
}
