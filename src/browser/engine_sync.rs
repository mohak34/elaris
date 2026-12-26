// SPDX-License-Identifier: GPL-3.0-only

use std::time::Instant;

use super::{Browser, Polled};
use crate::engine::{Command, Engine, ExtensionTarget, Update, ViewCommand};
use crate::tab::{Tab, TabId};
use elaris_core::perf::{self, Stage};
use elaris_session::internal::InternalRoute;

mod views;

impl Browser {
    /// Forwards what changed to the engine and takes in what it reported. Rune calls it at the
    /// start of every frame; it never blocks.
    pub(crate) fn poll(&mut self) -> Polled {
        if perf::enabled() {
            let now = Instant::now();
            if let Some(last) = self.last_poll.replace(now) {
                perf::record(Stage::Poll, now - last);
            }
        }
        let mut polled = Polled::default();
        polled.committed.extend(self.promoted_visit.take());
        // Before the sync, so the tabs on screen open their views again in this same poll.
        if let Some(restarts) = self.engine.as_ref().map(Engine::restarts)
            && restarts != self.engine_restarts
        {
            self.engine_restarts = restarts;
            self.reopen_after_restart();
            polled.engine_restarted = true;
            polled.changed = true;
        }
        self.sync_engine();
        let updates = self.engine.as_ref().map_or_else(Vec::new, |engine| {
            engine.updates_matching(|| |id| self.owns_view(id), self.private)
        });
        let mut resize_popup = false;
        let mut popup_layout = None;
        for update in updates {
            if let Update::ViewReset(id, epoch) = &update {
                if let Some(tab) = self.tab_mut(*id)
                    && tab.pending_view_reset == Some(*epoch)
                {
                    tab.pending_view_reset = None;
                    polled.changed = true;
                }
                continue;
            }
            let tab_index = crate::engine::update_tab(&update).and_then(|id| self.tab_slot(id));
            if tab_index.is_some_and(|index| self.tabs[index].pending_view_reset.is_some()) {
                continue;
            }
            if let Update::Tab(id, tab_update) = &update
                && self.fetch_update(*id, tab_update)
            {
                continue;
            }
            match update {
                // A tab closed since the engine reported this has nothing to show it.
                Update::Tab(
                    id,
                    crate::engine::TabUpdate::WheelResult {
                        cancelled,
                        scrolled_horizontally,
                    },
                ) => {
                    polled.changed |= self.wheel_result(id, cancelled || scrolled_horizontally);
                }
                Update::Tab(id, crate::engine::TabUpdate::Slept { kept, blockers }) => {
                    if self.finish_sleep(id, kept, blockers) {
                        polled.slept.push(id);
                    }
                    polled.changed = true;
                }
                Update::Tab(id, update) => {
                    if matches!(
                        update,
                        crate::engine::TabUpdate::FullscreenAsked(true)
                            | crate::engine::TabUpdate::WebFullscreen(true)
                    ) && self.selection.active() != Some(id)
                    {
                        self.send(id, ViewCommand::ExitWebFullscreen);
                        continue;
                    }
                    // A rapid re-entry supersedes the wait for the windowed layout.
                    if matches!(update, crate::engine::TabUpdate::FullscreenAsked(true)) {
                        self.window.fullscreen_resize_deadline = None;
                    }
                    if let Some(page) = views::auxiliary(
                        &mut self.peek,
                        &mut self.extension_sidebar,
                        &mut self.hidden_sidebars,
                    )
                    .find(|page| page.id() == id)
                    {
                        if !matches!(&update,
                            crate::engine::TabUpdate::Navigation(url)
                            | crate::engine::TabUpdate::NavigationCommitted(url)
                            if InternalRoute::is_internal_address(url))
                        {
                            if let crate::engine::TabUpdate::LoadError(error) = update {
                                page.error = Some(error);
                                page.loading = false;
                                polled.changed = true;
                            } else {
                                polled.changed |= page.update(update);
                            }
                        }
                        continue;
                    }
                    let Some(index) = tab_index else { continue };
                    if self.tabs[index].is_internal() {
                        continue;
                    }
                    let committed =
                        matches!(update, crate::engine::TabUpdate::NavigationCommitted(_));
                    if let crate::engine::TabUpdate::Navigation(url)
                    | crate::engine::TabUpdate::NavigationCommitted(url) = &update
                    {
                        if InternalRoute::is_internal_address(url) {
                            self.tabs[index].error = Some(
                                "Internal pages can only be opened from Elaris navigation".into(),
                            );
                            polled.changed = true;
                            continue;
                        }
                        self.invalidate_find(id);
                    }
                    let tab = if matches!(&update, crate::engine::TabUpdate::PageDialog(Some(dialog))
                        if dialog.kind == elaris::engine_api::PageDialogKind::BeforeUnload)
                        && self.tabs[index].awaiting_close
                    {
                        self.dismiss_peek();
                        self.activate_tab(id);
                        // Activation can reorder tabs.
                        let Some(tab) = self.tab_mut(id) else {
                            continue;
                        };
                        tab
                    } else {
                        &mut self.tabs[index]
                    };
                    // The suggestions read each tab's address and title, so the cache
                    // must not reuse its result across these updates.
                    let suggestions_changed = match &update {
                        crate::engine::TabUpdate::Title(title) => tab.title != *title,
                        crate::engine::TabUpdate::Navigation(_)
                        | crate::engine::TabUpdate::NavigationCommitted(_) => true,
                        _ => false,
                    };
                    let session_changed = suggestions_changed
                        || matches!(&update, crate::engine::TabUpdate::Favicon(icon) if !tab.favicon_matches(icon.as_ref()));
                    if matches!(
                        update,
                        crate::engine::TabUpdate::LoadError(_)
                            | crate::engine::TabUpdate::Crashed(_)
                    ) {
                        tab.awaiting_close = false;
                    }
                    let title_reported = matches!(&update, crate::engine::TabUpdate::Title(_));
                    if let crate::engine::TabUpdate::Crashed(Some(crash)) = &update {
                        // The reason only: the page's address stays out of logs.
                        let reason = if crash.out_of_memory {
                            "was ended for using too much memory"
                        } else {
                            "crashed"
                        };
                        elaris_core::log::warn!(
                            "engine",
                            "the page process of tab {id:?} {reason}"
                        );
                        polled.crashed.push((id, crash.clone()));
                    }
                    let progress = tab.load_progress;
                    polled.changed |= tab.update(update);
                    polled.progress_changed |= tab.load_progress != progress;
                    if committed {
                        polled
                            .committed
                            .push((id, tab.committed_url.clone(), tab.title.clone()));
                    }
                    if title_reported
                        && !tab.committed_url.is_empty()
                        && tab.url == tab.committed_url
                    {
                        polled
                            .titles
                            .push((tab.committed_url.clone(), tab.title.clone()));
                    }
                    if session_changed {
                        self.mark_session_changed();
                    }
                    if committed {
                        self.apply_committed_zoom(id);
                    }
                    if suggestions_changed {
                        self.bump_tabs_revision();
                    }
                }
                Update::PermissionSaved(origin, kind, state, _) => {
                    polled.permission_choices.push((origin, kind, state));
                    polled.changed = true;
                }
                Update::FormPicker(id, picker) => {
                    polled.form_pickers.push((id, picker));
                    polled.changed = true;
                }
                Update::CloseDecision(id, approved) => {
                    if let Some(tab) = self.tab_mut(id)
                        && std::mem::take(&mut tab.awaiting_close)
                    {
                        polled.close_decisions.push((id, approved));
                        polled.changed = true;
                    }
                }
                Update::Thumbnail(id, thumbnail) => {
                    if let Some(tab) = self.page_mut(id)
                        && !tab.is_internal()
                        && let Some(surface) = tab.surface.current()
                        && thumbnail.get(surface).is_some()
                    {
                        tab.thumbnail = Some(thumbnail);
                        polled.thumbnails_ready.push(id);
                    }
                }
                Update::Peek(source, url, request) => {
                    polled.changed |= self.open_peek(source, url, request);
                }
                Update::MiniLink(source, url, request) => {
                    if self.page(source).is_some_and(|tab| !tab.is_internal())
                        && !InternalRoute::is_internal_address(&url)
                    {
                        polled.mini_links.push((source, url, request));
                    } else {
                        self.send(source, ViewCommand::DiscardPrepared(request));
                    }
                }
                Update::Popup(source, request, activate, mini) => {
                    if self.page(source).is_some_and(|tab| !tab.is_internal()) {
                        if mini || self.input.cmd_press {
                            polled.popups.push((source, request, activate));
                        } else {
                            self.insert_popup(source, request, activate);
                            polled.changed = true;
                        }
                    }
                }
                Update::ExtensionPopup(source, request, name) => {
                    polled.changed |= self.open_extension_popup(source, request, name);
                }
                Update::ExtensionSidebarOpen(source, request, name) => {
                    self.open_extension_sidebar(source, request, name);
                    polled.changed = true;
                }
                Update::ExtensionSidebarVisibility(id, visible) => {
                    self.set_sidebar_visible(id, visible);
                    polled.changed = true;
                }
                Update::ExtensionSidebarClosed(id) => {
                    self.sidebar_closed(id);
                    polled.changed = true;
                }
                Update::ExtensionMeasure(id, size) | Update::ExtensionSize(id, size) => {
                    if let Some(popup) = self
                        .peek
                        .as_mut()
                        .filter(|p| p.page.id() == id)
                        .and_then(|p| p.extension.as_mut())
                    {
                        let preferred = size.map(|n| n as f32);
                        resize_popup |= popup.preferred != preferred;
                        popup.preferred = preferred;
                        let was_ready = popup.ready;
                        popup.ready |= matches!(update, Update::ExtensionSize(..));
                        if !popup.ready {
                            popup_layout = Some((id, size));
                        }
                        polled.changed |= popup.ready && (resize_popup || !was_ready);
                    }
                }
                Update::SourceTab(source, request, activate) => {
                    if self.page(source).is_some() {
                        self.insert_popup(source, request, activate);
                        polled.changed = true;
                    }
                }
                Update::Screenshot(id, result) => {
                    polled.screenshots.push((id, result));
                    polled.changed = true;
                }
                Update::Activate(id) => polled.activate = Some(id),
                Update::PopupClosed(id) => {
                    if self.peek.as_ref().is_some_and(|p| p.page.id() == id) {
                        self.dismiss_peek();
                    } else {
                        self.close_tab(id);
                    }
                    polled.changed = true;
                }
                Update::NewTab(source, url, request, activate) => {
                    if self.tab(source).is_some_and(|tab| !tab.is_internal())
                        && !InternalRoute::is_internal_address(&url)
                    {
                        // Ladybird already parsed and authorized this navigation. Keep its referrer
                        // and origin by transferring the descriptor instead of re-loading the URL.
                        let tab = self.insert_tab(url);
                        if let Some(tab) = self.tab_mut(tab) {
                            tab.engine.pending_load = None;
                            tab.link_source = Some(source);
                        }
                        self.send(tab, ViewCommand::LoadPrepared { source, request });
                        self.join_source_folder(tab, source);
                        if activate {
                            self.activate_tab(tab);
                        } else if self.selection.active() != Some(tab) {
                            polled.background_tabs.push(tab);
                        }
                        polled.changed = true;
                    } else {
                        self.send(source, ViewCommand::DiscardPrepared(request));
                    }
                }
                Update::FindSelection(id, request_id, text)
                    if self.tab(id).is_some_and(|tab| !tab.is_internal()) =>
                {
                    polled.find_selections.push((id, request_id, text));
                    polled.changed = true;
                }
                Update::FindSelection(..) => {}
                Update::PickedElement(id, request, path) => {
                    if self.input_page() == Some(id) {
                        polled.picked_elements.push((id, request, path));
                    }
                }
                Update::PointerLock(id, locked) => self.page_pointer_lock(id, locked),
                Update::ContextMenu(id, menu) if self.selection.active() == Some(id) => {
                    polled.menu = Some((id, menu));
                    polled.changed = true;
                }
                Update::ValidationMessage(id, message) => {
                    if self.input_page() == Some(id) && !message.is_empty() {
                        polled.validation_message = Some(message);
                        polled.changed = true;
                    }
                }
                Update::Clipboard(id, text) if self.input_page() == Some(id) => {
                    polled.clipboard = Some(text);
                    // A text copy is newer than an image from the same batch, so the older
                    // image must not replace it. An image arriving later still wins.
                    polled.clipboard_image = None;
                }
                Update::ContextImage(id, image) if self.page(id).is_some() => {
                    polled.clipboard_image = Some(image);
                    polled.changed = true;
                }
                Update::ContextImage(..) | Update::ContextMenu(..) | Update::Clipboard(..) => {}
                Update::Failed(_) => unreachable!("terminal failures are shared by the engine"),
                Update::Download(id, update, _) => {
                    polled.started_downloads.extend(self.download_list().apply(
                        id,
                        update,
                        self.private,
                    ));
                    polled.changed = true;
                }
                Update::DownloadStartFailed(id, error, _) => {
                    self.download_list().record_error(id, error, true);
                    polled.changed = true;
                }
                Update::DownloadActionFailed(id, error, _) => {
                    self.download_list().record_error(id, error, false);
                    polled.changed = true;
                }
                Update::DownloadDirectoryFailed(error, _) => {
                    polled.download_directory_error = Some(error);
                    polled.changed = true;
                }
                Update::ContentBlockerRulesRejected(error, _) => {
                    polled.content_blocker_rules_errors.push(error);
                    polled.changed = true;
                }
                Update::Processes(id, processes) => {
                    polled.processes = Some((id, processes));
                }
                Update::EndProcessFailed(id, error) => {
                    polled.processes_error = Some((id, error));
                }
                Update::WindowRequest(..)
                | Update::ExtensionIcon(_)
                | Update::ExtensionBindings(_) => {
                    unreachable!("shared by the engine")
                }
                Update::Extensions(id, generation, target, list) => {
                    if generation == self.engine_restarts {
                        polled.extensions.push((id, target, list));
                    }
                }
                Update::ViewReset(..) => unreachable!("view reset barriers are handled above"),
            }
        }
        if resize_popup {
            self.sync_engine();
        }
        if let Some((id, size)) = popup_layout
            && self.peek.as_ref().is_some_and(|peek| peek.page.id() == id)
        {
            self.send(id, ViewCommand::PopupLayout(size));
        }
        if let Some((revision, error)) = self
            .engine
            .as_ref()
            .and_then(|engine| engine.failure_after(self.engine_failure_revision))
        {
            self.engine_failure_revision = revision;
            polled.engine_failed = Some(error.clone());
            self.fail(error);
            polled.changed = true;
        }
        polled.fetched = self.finish_fetches();
        polled.changed |= !polled.fetched.is_empty();
        let split = self.displayed_split();
        let single = [self.selection.active()];
        let panes = split.as_ref().map_or(single.as_slice(), |s| s.panes());
        for &id in panes.iter().flatten() {
            if let Some(tab) = self.tab_mut(id)
                && polled.poll_surface(tab)
            {
                crate::startup_perf::mark_once("first_usable_webview_frame");
            }
        }
        for page in self.peek.iter_mut().map(|p| p.page.as_mut()).chain(
            self.extension_sidebar
                .iter_mut()
                .filter(|p| p.visible)
                .map(|p| p.page.as_mut()),
        ) {
            polled.poll_surface(page);
        }
        if self.take_download_change() {
            polled.changed = true;
            polled.downloads_changed = true;
        }
        polled
    }

    fn owns_view(&self, id: TabId) -> bool {
        self.page(id).is_some()
            || self.hidden_sidebars.iter().any(|p| p.page.id() == id)
            || self.fetch_ids().any(|fetch| fetch == id)
    }

    pub(crate) fn set_hosted_pages_allowed(&mut self, allowed: bool) {
        if std::mem::replace(&mut self.hosted_pages_allowed, allowed) != allowed {
            self.sync_engine();
        }
    }

    /// Asks the engine to describe its processes for the Task Manager in `tab`. Returns false
    /// without an engine, which has no processes to describe.
    pub(crate) fn request_processes(&self, tab: TabId) -> bool {
        self.engine
            .as_ref()
            .map(|engine| engine.application().send(Command::Processes(tab)))
            .is_some()
    }

    /// Asks the engine to do `action` and list the installed extensions after.
    /// Returns false without a running engine.
    pub(crate) fn manage_extensions(
        &self,
        tab: TabId,
        target: ExtensionTarget,
        action: elaris::ladybird::ExtensionManagement,
    ) -> bool {
        self.engine
            .as_ref()
            .filter(|_| self.engine_error.is_none())
            .map(|engine| {
                engine.application().send(Command::Extensions(
                    tab,
                    self.engine_restarts,
                    target,
                    action,
                ))
            })
            .is_some()
    }

    pub(crate) fn take_window_request(
        &self,
        accepts: impl Fn(&elaris::ladybird::WindowRequest) -> bool,
    ) -> Option<(u64, Box<elaris::ladybird::WindowRequest>)> {
        self.engine.as_ref()?.take_window_request(accepts)
    }

    pub(crate) fn extension_icons(&self) -> Option<crate::engine::ExtensionIcons> {
        self.engine
            .as_ref()
            .filter(|_| !self.private && self.manages_extensions())
            .map(crate::engine::Engine::extension_icons)
    }

    /// Whether this window's engine handle may manage extensions: the default profile's ordinary
    /// windows only.
    pub(crate) fn manages_extensions(&self) -> bool {
        self.engine
            .as_ref()
            .filter(|_| self.engine_error.is_none())
            .is_some_and(crate::engine::Engine::manages_extensions)
    }

    /// Ends the engine process with Ladybird's child ID `id`, for the Task Manager in `tab`.
    pub(crate) fn end_process(&self, tab: TabId, id: u64, pid: i64) {
        if let Some(engine) = &self.engine {
            engine.application().send(Command::EndProcess(tab, id, pid));
        }
    }
}

impl Polled {
    fn poll_surface(&mut self, tab: &mut Tab) -> bool {
        let Some(surface) = tab.surface.current() else {
            return false;
        };
        let frames = surface.frames();
        let previous = std::mem::replace(&mut tab.engine.frames, frames);
        let first = previous == 0 && frames != 0;
        self.animating |= previous != frames;
        #[cfg(any(test, target_os = "macos", target_os = "linux"))]
        if surface.gpu.is_some() {
            self.changed |= first;
        }
        #[cfg(target_os = "linux")]
        if let Some(gpu) = &surface.gpu {
            let bitmap = gpu.shows_bitmap();
            self.changed |= std::mem::replace(&mut tab.engine.bitmap, bitmap) != bitmap;
        }
        first
    }
}

fn should_host_layer(
    hosted_pages_allowed: bool,
    is_peek: bool,
    surface_can_host: bool,
    window_suspended: bool,
) -> bool {
    hosted_pages_allowed
        && !is_peek
        && surface_can_host
        // A macOS CALayerHost holds the page's only visible frame. Keep it attached while a
        // native popup temporarily makes the window resign key; visibility still pauses painting.
        && (cfg!(target_os = "macos") || !window_suspended)
}

#[cfg(test)]
mod tests {
    use super::should_host_layer;

    #[test]
    fn process_samples_do_not_request_a_browser_rebuild() {
        let mut browser = crate::browser::Browser::default();
        let (engine, fake) = crate::engine::Engine::fake();
        browser.connect(engine);
        let tab = browser.open_tab("example.com").unwrap();
        browser.poll();
        fake.updates
            .send(crate::engine::Update::Processes(tab, Ok(Vec::new())))
            .unwrap();
        let polled = browser.poll();
        assert!(polled.processes.is_some());
        assert!(!polled.changed);
    }

    #[test]
    fn suspension_keeps_a_mac_page_layer_attached() {
        assert_eq!(
            should_host_layer(true, false, true, true),
            cfg!(target_os = "macos")
        );
    }

    #[test]
    fn page_layer_requirements_still_apply_while_suspended() {
        assert!(!should_host_layer(false, false, true, true));
        assert!(!should_host_layer(true, true, true, true));
        assert!(!should_host_layer(true, false, false, true));
    }
}
