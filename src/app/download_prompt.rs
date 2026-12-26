// SPDX-License-Identifier: GPL-3.0-only

use super::AppState;
use crate::browser::Polled;
use crate::engine::{Command, ViewCommand};
use crate::tab::TabId;
use elaris_core::context::ProfileId;
use elaris_ui::{FileDialogOptions, LiveRegion, Tx};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Prompts {
    waiting: Vec<(TabId, u64, String)>,
    showing: bool,
}

impl AppState {
    /// Rune presents one file dialog per window. Keep background profiles' filenames
    /// out of the foreground profile's dialogs until their page or space is active.
    pub(super) fn poll_download_prompts(&mut self, polled: &mut Polled, tx: &mut Tx) {
        if polled.download_path_rejected {
            let message = "Could not save to that location";
            self.toasts.show(tx, message);
            tx.announce(message, LiveRegion::Polite);
        }
        let prompts = &mut self.download_prompts;
        if polled.engine_restarted {
            prompts.waiting.clear();
        }
        prompts.waiting.append(&mut polled.download_prompts);
        if prompts.showing || prompts.waiting.is_empty() {
            return;
        }
        let browser = &self.browser;
        prompts
            .waiting
            .retain(|(tab, ..)| browser.page(*tab).is_some());
        let active = browser.active_tab().map(crate::tab::Tab::profile);
        let Some(index) = prompts.waiting.iter().position(|(tab, ..)| {
            browser.page(*tab).is_some_and(|page| {
                page.profile() == browser.downloads_owner() || Some(page.profile()) == active
            })
        }) else {
            return;
        };
        let (tab, request_id, filename) = prompts.waiting.remove(index);
        let Some(engine) = browser.tab_engine(tab) else {
            return;
        };
        let owner = engine.context().profile();
        let generation = engine.generation();
        polled.changed = true;
        self.choose_download_path(owner, filename, tx, move |_, destination, _| {
            // A restarted bridge can reuse request numbers while this dialog is open.
            if engine.generation() == generation {
                engine.send(Command::View(
                    tab,
                    ViewCommand::ReplyToDownload {
                        request_id,
                        destination,
                    },
                ));
            }
        });
    }

    pub(crate) fn choose_download_path(
        &mut self,
        owner: ProfileId,
        filename: String,
        tx: &mut Tx,
        answer: impl FnOnce(&mut Self, Option<PathBuf>, &mut Tx) + 'static,
    ) {
        if self.download_prompts.showing {
            return;
        }
        self.download_prompts.showing = true;
        let directory = self
            .download_directory_with(&self.settings_of(owner))
            .unwrap_or_else(|| self.default_download_directory.clone());
        let options = FileDialogOptions {
            title: "Save As".into(),
            directory: Some(directory),
            file_name: Some(
                Path::new(&filename)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("download")
                    .to_owned(),
            ),
            add_to_recent: !self.browser.private,
            ..Default::default()
        };
        tx.save_file(options, move |state: &mut Self, result, tx| {
            state.download_prompts.showing = false;
            let destination = result.unwrap_or_else(|_| {
                let message = "Could not open the Save dialog";
                state.toasts.show(tx, message);
                tx.announce(message, LiveRegion::Polite);
                None
            });
            answer(state, destination, tx);
            if !state.download_prompts.waiting.is_empty() {
                tx.wake_after(std::time::Duration::ZERO);
            }
        });
    }
}
