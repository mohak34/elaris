// SPDX-License-Identifier: GPL-3.0-only

//! Switching, creating, editing and deleting spaces, and the sidebar swipe that pages between
//! them. The window's spaces themselves live in [`crate::browser::Browser`].

use std::borrow::Cow;

use elaris_core::address::SearchEngine;
use elaris_core::context::{ContainerId, ProfileId};
use elaris_core::settings::Settings;
use elaris_session::spaces::{MAX_NAME_CHARS, MAX_SPACES, Space, SpaceId};
use elaris_ui::{GesturePhase, TextEdit, Tx, WheelEvent};

use super::AppState;
use super::space_swipe::{Outcome, SpaceSwipe, Step};
use super::tabs::CloseAction;
use crate::browser::SpaceTarget;
use crate::platform::haptics::{self, Haptic};
use crate::tab::{Tab, TabSection};
use crate::ui::theme;

const CANNOT_OPEN: &str = "This container is unavailable. Choose another Space.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpaceData {
    Share,
    Containers,
    Everything,
}

/// What the Space editor asks before it acts.
pub(crate) enum SpaceConfirm {
    /// Whether the open tabs take the new containers too.
    Reload,
    Delete(Box<super::space_delete::DeleteSpace>),
}

/// The popover that creates a space or edits one.
pub(crate) struct SpaceEditor {
    /// The space being edited, or `None` while creating one.
    pub(crate) target: Option<SpaceId>,
    pub(crate) name: TextEdit,
    pub(crate) icon: Option<String>,
    /// The provider the space searches with, by key, or `None` to follow the browser's.
    pub(crate) engine: Option<String>,
    /// The profile to use for the space's tabs.
    pub(crate) profile: ProfileId,
    pub(crate) source: SpaceId,
    pub(crate) data: SpaceData,
    /// The question in place of the fields, if any.
    pub(crate) confirm: Option<SpaceConfirm>,
    /// `profile`'s settings when it is not the window's own, for its search providers.
    pub(crate) settings: Option<Box<Settings>>,
    pub(crate) error: Option<String>,
}

/// `engine`, a provider's key, unless `settings` have no such provider.
fn offered_engine(engine: Option<String>, settings: &Settings) -> Option<String> {
    engine
        .filter(|key| SearchEngine::from_config_key(key, &settings.custom_search_engines).is_some())
}

/// What the window keeps about spaces besides the spaces themselves.
#[derive(Default)]
pub(crate) struct SpaceUi {
    pub(super) approved_delete: Option<Box<super::space_delete::DeleteSpace>>,
    pub(super) erasing: Option<super::space_delete::PendingErase>,
    pub(super) published: Option<(elaris_session::spaces::Spaces, SpaceId)>,
    pub(crate) menu_open: bool,
    pub(crate) editor: Option<SpaceEditor>,
    swipe: SpaceSwipe,
    /// A gesture replaced a swipe but bubbled to list scrolling, so it needs a commit.
    pub(super) settle_pending: bool,
    /// Pages the tab list is drawn shifted toward the next space while a swipe is under way.
    pub(crate) position: f32,
    pub(crate) swipe_revision: u64,
    /// The swipe passed the point where releasing commits, which has given its haptic.
    armed: bool,
    /// The ring at the edge is full, which has given its haptic.
    filled: bool,
    /// The space just left, drawn beside the new one while the strip settles onto it.
    pub(crate) trail: Option<SpaceId>,
    /// The side of the page the last swipe pulled a neighbour in from, `1` for the next space
    /// and `-1` for the previous, or `0` before any. The neighbour stays drawn, out of sight,
    /// while the page settles.
    pub(crate) ghost: isize,
}

impl SpaceUi {
    pub(crate) fn swiping(&self) -> bool {
        self.swipe.active()
    }

    fn reset_tracking(&mut self) {
        self.swipe_revision = self.swipe_revision.wrapping_add(1);
        self.position = 0.0;
        self.armed = false;
        self.filled = false;
    }

    /// Focus loss can drop the lift event. Never commit a cancelled gesture.
    pub(super) fn cancel_swipe(&mut self) {
        self.swipe = SpaceSwipe::default();
        self.reset_tracking();
    }

    /// How far the tab list is pulled past the last space, in points, for a sidebar `width`
    /// wide: what the new-space feedback at the edge follows.
    pub(crate) fn pulled_past_last(&self, at_last: bool, width: f32) -> f32 {
        if at_last && self.position > 0.0 {
            self.position * width
        } else {
            0.0
        }
    }

    /// Draws the tab list as if a swipe were this far along, for screenshots.
    #[cfg(test)]
    pub(crate) fn set_position_for_capture(&mut self, position: f32) {
        self.position = position;
        self.ghost = position.signum() as isize;
    }
}

impl AppState {
    pub(crate) fn can_add_space(&self) -> bool {
        self.browser.spaces().can_create()
    }

    pub(crate) fn making_space(&self) -> bool {
        self.spaces_ui
            .editor
            .as_ref()
            .is_some_and(|editor| editor.target.is_none())
    }

    /// Whether this window offers spaces: private windows keep none.
    pub(crate) fn has_spaces(&self) -> bool {
        !self.browser.private && !self.is_mini()
    }

    /// Puts `id` on screen and gives the page focus, arriving from the side it lies on.
    pub(crate) fn switch_space(&mut self, id: SpaceId, tx: &mut Tx) {
        self.switch_space_from(id, tx);
    }

    /// Puts `id` on screen. The strip of pages was drawn shifted by `position` and is now centred
    /// on `id`, so it carries on from where the swipe let go and the old page leaves beside it.
    fn switch_space_from(&mut self, id: SpaceId, tx: &mut Tx) {
        let left = self.browser.active_space();
        let [scrolled, _] = self.tab_drag.scroll_live().get();
        if !self.browser.focus_space(id) {
            return;
        }
        if left != id {
            self.close_customize();
        }
        self.refresh_active_page();
        // The list being left keeps its place while it slides away; folders show flat there.
        tx.scroll_to_instant("space-trail", 0.0, scrolled);
        self.spaces_ui.menu_open = false;
        self.spaces_ui.trail = Some(left).filter(|left| *left != id);
        self.spaces_ui.ghost = 0;
        if self.spaces_ui.swiping() {
            self.spaces_ui.cancel_swipe();
        }
        self.close_space_editor();
        tx.animated();
        tx.motion(theme::SPACE_SETTLE);
        crate::app::focus_opened_tab(self, tx);
    }

    /// Puts the space `offset` places from the one on screen on screen, if there is one.
    pub(crate) fn switch_space_beside(&mut self, offset: isize, tx: &mut Tx) {
        if let Some(id) = self.neighbour_space(offset) {
            self.switch_space(id, tx);
        }
    }

    /// The space `offset` places from the one on screen, if there is one.
    pub(crate) fn neighbour_space(&self, offset: isize) -> Option<SpaceId> {
        (offset != 0)
            .then(|| {
                self.browser
                    .spaces()
                    .neighbour(self.browser.active_space(), offset)
            })
            .flatten()
    }

    /// Handles a wheel over the sidebar: a sideways trackpad swipe pages between spaces. Whether
    /// the sidebar took the event.
    pub(crate) fn space_swipe(&mut self, wheel: &WheelEvent, width: f32, tx: &mut Tx) -> bool {
        if !self.has_spaces() {
            return false;
        }
        let spaces = self.browser.spaces();
        let at = spaces.index_of(self.browser.active_space()).unwrap_or(0);
        let (before, after) = (at > 0, at + 1 < spaces.len());
        let was_swiping = self.spaces_ui.swiping();
        // Input can queue for a frame. Measure the fingers, not the callbacks draining it.
        let at_event = tx.input_time().unwrap_or_else(std::time::Instant::now);
        let step = self
            .spaces_ui
            .swipe
            .wheel_at(wheel, at_event, width, before, after);
        // A new gesture can replace a swipe without the previous lift reaching us.
        let replaced = was_swiping
            && (!self.spaces_ui.swiping()
                || (wheel.phase == GesturePhase::Began && matches!(step, Step::Track { .. })));
        if replaced {
            self.spaces_ui.reset_tracking();
            if step == Step::Pass {
                // A declined wheel does not rebuild the view. Let the list scroll and
                // have the same frame's poll settle the displaced strip.
                self.spaces_ui.settle_pending = true;
                tx.request_poll();
            }
        }
        // ELARIS_LOG=ui=trace shows every delta the sidebar is offered and what it made of it.
        elaris_core::log::trace!(
            "ui",
            "space swipe {:?} {:?} dx {:.1} dy {:.1} precise {} notch {} touch {} momentum {} -> {step:?}",
            wheel.phase,
            wheel.mods,
            wheel.dx,
            wheel.dy,
            wheel.precise,
            wheel.notch,
            wheel.touch,
            wheel.momentum,
        );
        match step {
            Step::Pass => false,
            Step::Swallow => {
                // Nothing drawn changes, unless this gesture just reset the swipe it replaced.
                if !replaced {
                    tx.live_only();
                }
                true
            }
            Step::Track { position } => {
                let armed = position.abs() > 0.5;
                if armed != self.spaces_ui.armed {
                    self.spaces_ui.armed = armed;
                    haptics::play(Haptic::Snap);
                }
                self.spaces_ui.position = position;
                // The ring filling is a threshold of its own, which the fingers feel.
                let at_last = at + 1 == spaces.len();
                let filled = self.spaces_ui.pulled_past_last(at_last, width)
                    >= crate::app::space_swipe::NEW_FILL;
                if filled && !self.spaces_ui.filled {
                    haptics::play(Haptic::Tap);
                }
                self.spaces_ui.filled = filled;
                let side = position.signum() as isize;
                // Ask once per gesture too: another space may be on this side since the last one.
                if position != 0.0 && (!was_swiping || replaced || side != self.spaces_ui.ghost) {
                    self.spaces_ui.ghost = side;
                    // The space's own list opens at the same place, so nothing jumps as it lands.
                    if let Some(id) = self.neighbour_space(side) {
                        crate::ui::place_preview(self, id, tx);
                    }
                }
                true
            }
            Step::End(outcome) => {
                match outcome {
                    Outcome::Stay => {
                        tx.animated();
                        tx.motion(theme::SPACE_SETTLE);
                    }
                    Outcome::NewSpace => {
                        tx.animated();
                        tx.motion(theme::SPACE_SETTLE);
                        self.open_space_editor(None, tx);
                    }
                    Outcome::Switch(offset) => {
                        if let Some(id) = self.neighbour_space(offset) {
                            self.switch_space_from(id, tx);
                        }
                    }
                }
                true
            }
        }
    }

    pub(crate) const SPACE_SEARCH_ENGINE_PICKER: &str = "space-search-engine";
    pub(crate) const SHARED_SPACE_PICKER: &str = "shared-space";
    pub(crate) const SPACE_ICON_PICKER: &str = "space-icon-picker";

    fn dismiss_space_picker(&mut self) -> bool {
        self.open_dropdown
            .take_if(|key| {
                [
                    Self::SPACE_SEARCH_ENGINE_PICKER,
                    Self::SHARED_SPACE_PICKER,
                    Self::SPACE_ICON_PICKER,
                ]
                .contains(key)
            })
            .is_some()
    }

    /// Opens the editor to create a space, or to edit `target`.
    pub(crate) fn open_space_editor(&mut self, target: Option<SpaceId>, tx: &mut Tx) {
        if !self.has_spaces() {
            return;
        }
        let existing = target.and_then(|id| self.browser.spaces().get(id).cloned());
        let creating = existing.is_none();
        if creating && !self.can_add_space() {
            self.toasts
                .show(tx, format!("A window holds up to {MAX_SPACES} spaces"));
            return;
        }
        self.dismiss_space_picker();
        self.sync_profile_directory();
        let (data, source) = existing
            .as_ref()
            .map_or((SpaceData::Share, self.browser.active_space()), |space| {
                self.space_data(space.id)
            });
        let profile = self.browser.space_profile(target.unwrap_or(source));
        self.spaces_ui.editor = Some(SpaceEditor {
            settings: self.draft_settings(profile),
            profile,
            data,
            source,
            confirm: None,
            target: existing.as_ref().map(|space| space.id),
            name: TextEdit::new(existing.as_ref().map_or("", |space| space.name.as_str())),
            icon: existing.as_ref().and_then(|space| space.icon.clone()),
            engine: existing
                .as_ref()
                .and_then(|space| space.search_engine.clone()),
            error: None,
        });
        tx.focus_when_shown("space-name", true);
    }

    /// Picks the provider the space being made or edited searches with.
    pub(crate) fn pick_space_engine(&mut self, engine: Option<String>) {
        if let Some(editor) = self.spaces_ui.editor.as_mut() {
            editor.engine = engine;
        }
    }

    /// How `id` keeps its data, and the Space it shares it with or would share it with.
    pub(crate) fn space_data(&self, id: SpaceId) -> (SpaceData, SpaceId) {
        let active = self.browser.active_space();
        let others = self.browser.spaces().all().iter().filter(|s| s.id != id);
        let same = self.browser.space_container_key(id);
        let containers = self.containers();
        let owner = containers
            .iter()
            .find(|s| Some((s.profile, s.container)) == same)
            .and_then(|s| s.space);
        if let Some(space) = others
            .clone()
            .filter(|s| self.browser.space_container_key(s.id) == same)
            .min_by_key(|s| Some(s.id) != owner)
        {
            return (SpaceData::Share, space.id);
        }
        if let Some(space) = others
            .clone()
            .find(|s| self.browser.space_profile(s.id) == self.browser.space_profile(id))
        {
            return (SpaceData::Containers, space.id);
        }
        (
            SpaceData::Everything,
            others.min_by_key(|s| s.id != active).map_or(id, |s| s.id),
        )
    }

    pub(crate) fn choose_space_data(&mut self, data: SpaceData) {
        let Some(editor) = self.spaces_ui.editor.as_ref() else {
            return;
        };
        let profile = if data == SpaceData::Everything {
            self.browser
                .space_profile(editor.target.unwrap_or(self.browser.active_space()))
        } else {
            self.browser.space_profile(editor.source)
        };
        let settings = self.draft_settings(profile);
        let editor = self.spaces_ui.editor.as_mut().unwrap();
        editor.engine = offered_engine(
            editor.engine.take(),
            settings.as_deref().unwrap_or(&self.settings),
        );
        editor.settings = settings;
        editor.profile = profile;
        editor.data = data;
        editor.error = None;
        self.dismiss_space_picker();
    }

    pub(crate) fn pick_shared_space(&mut self, source: SpaceId) {
        if let Some(editor) = self.spaces_ui.editor.as_mut()
            && editor.target != Some(source)
            && self.browser.spaces().contains(source)
        {
            editor.source = source;
            self.choose_space_data(SpaceData::Share);
        }
    }

    pub(crate) fn space_lacks_extensions(&self, editor: &SpaceEditor) -> bool {
        match editor.data {
            SpaceData::Share => false,
            SpaceData::Containers | SpaceData::Everything => !editor.target.is_some_and(|id| {
                self.space_data(id).0 == editor.data
                    && self
                        .browser
                        .space_container_key(id)
                        .is_some_and(|(profile, container)| {
                            self.browser.extension_access.any(profile, container)
                        })
                    && self.browser.space_profile(id) == editor.profile
            }),
        }
    }

    /// The settings the editor lists search providers from: the space editor's draft
    /// profile's, or the window's own.
    pub(crate) fn space_editor_settings(&self) -> Cow<'_, Settings> {
        self.spaces_ui
            .editor
            .as_ref()
            .and_then(|editor| editor.settings.as_deref())
            .map_or_else(
                || self.space_search_settings(self.window_profile()),
                Cow::Borrowed,
            )
    }

    /// The settings spaces of `profile` search by, or None when it is the window's own.
    fn draft_settings(&self, profile: ProfileId) -> Option<Box<Settings>> {
        (profile != self.window_profile())
            .then(|| Box::new(self.space_search_settings(profile).into_owned()))
    }

    pub(crate) fn close_space_editor(&mut self) {
        self.dismiss_space_picker();
        self.spaces_ui.editor = None;
        self.retire_unused_profiles();
    }

    pub(crate) fn dismiss_space_editor(&mut self) {
        // Escape on the trigger still reaches the editor, not the sibling menu panel.
        if !self.dismiss_space_picker() {
            self.close_space_editor();
        }
    }

    pub(crate) fn pick_space_icon(&mut self, icon: Option<&str>) {
        if let Some(editor) = self.spaces_ui.editor.as_mut() {
            editor.icon = icon.map(str::to_owned);
        }
    }

    pub(crate) fn save_space_editor(&mut self, tx: &mut Tx) {
        self.save_space_choice(None, tx);
    }

    pub(crate) fn answer_space_reload(&mut self, reload: bool, tx: &mut Tx) {
        if self
            .spaces_ui
            .editor
            .as_ref()
            .is_some_and(|e| matches!(e.confirm, Some(SpaceConfirm::Reload)))
        {
            self.save_space_choice(Some(reload), tx);
        }
    }

    fn save_space_choice(&mut self, reload: Option<bool>, tx: &mut Tx) {
        if let Err(error) = self.save_space(reload, tx)
            && let Some(editor) = self.spaces_ui.editor.as_mut()
        {
            editor.confirm = None;
            editor.error = Some(error);
        }
    }

    fn save_space(&mut self, reload: Option<bool>, tx: &mut Tx) -> Result<(), String> {
        let Some(editor) = self.spaces_ui.editor.as_ref() else {
            return Ok(());
        };
        let name = editor
            .name
            .text
            .trim()
            .chars()
            .take(MAX_NAME_CHARS)
            .collect::<String>();
        if name.is_empty() {
            return Err("Enter a Space name.".into());
        }
        let icon = editor.icon.clone();
        let engine = editor.engine.clone();
        let existing = editor.target.and_then(|id| self.browser.spaces().get(id));
        let target = match editor.data {
            SpaceData::Share => {
                SpaceTarget::Existing(self.browser.space_site(editor.source).ok_or(CANNOT_OPEN)?)
            }
            SpaceData::Containers => SpaceTarget::Containers(editor.profile),
            SpaceData::Everything => SpaceTarget::Everything,
        };
        let source = self
            .browser
            .spaces()
            .get(editor.source)
            .and_then(|s| s.catalog_id);
        self.check_space_source(source, &target)?;
        if let Some(id) = editor.target {
            if let Some(error) = self.space_edit_refusal(id) {
                return Err(error);
            }
            let space = existing.ok_or("This Space is unavailable.")?;
            let unchanged = match &target {
                SpaceTarget::Existing(site) => self.browser.space_container_key(id) == Some(site.key()),
                _ => {
                    editor.data == self.space_data(id).0
                        && editor.profile == self.browser.space_profile(id)
                }
            };
            let mut edit = Space {
                name,
                icon,
                search_engine: engine,
                ..space.clone()
            };
            if unchanged {
                self.apply_space_edit(edit);
            } else {
                if !self.closing_tabs.is_empty() {
                    return Err("Wait for the pending tab close to finish.".into());
                }
                edit.profile = editor.profile.raw();
                let tabs: Vec<_> = self
                    .browser
                    .space_tab_targets(id, &target)
                    .map(|(_, tab)| tab)
                    .collect();
                if !tabs.is_empty() && reload.is_none() {
                    self.dismiss_space_picker();
                    self.spaces_ui.editor.as_mut().unwrap().confirm = Some(SpaceConfirm::Reload);
                    return Ok(());
                }
                if reload == Some(true) && !tabs.is_empty() {
                    self.begin_close(
                        tabs,
                        CloseAction::SpaceProfile {
                            edit: Box::new(edit),
                            target,
                            source,
                        },
                    );
                } else {
                    self.commit_space_edit(edit, target, None)?;
                }
            }
            self.close_space_editor();
        } else {
            self.create_space(&name, icon, engine, target, tx)?;
        }
        if let Some(issue) = crate::profiles::opened().and_then(|host| host.take_sharing_issue()) {
            self.report_profile_sharing_issue(issue, tx);
        }
        Ok(())
    }

    fn create_space(
        &mut self,
        name: &str,
        icon: Option<String>,
        engine: Option<String>,
        target: SpaceTarget,
        tx: &mut Tx,
    ) -> Result<(), String> {
        if !self.has_spaces() || !self.can_add_space() {
            return Err(format!("A window holds up to {MAX_SPACES} Spaces."));
        }
        let site = self.prepare_space_site(&target, name)?;
        let (profile, container) = site.key();
        let Some(id) = self.browser.create_space(name, None, engine, profile) else {
            drop(site);
            self.rollback_space_site(target, profile, container)?;
            return Err("Could not create this Space.".into());
        };
        self.browser.set_space_icon(id, icon);
        self.browser.set_space_container(
            id,
            (container != ContainerId::DEFAULT).then(|| container.raw()),
        );
        self.switch_space(id, tx);
        self.publish_spaces();
        Ok(())
    }

    /// Gives a container that no Space uses a Space of its own, under the same name.
    pub(crate) fn make_space(&mut self, profile: ProfileId, container: ContainerId, tx: &mut Tx) {
        self.container_delete = None;
        self.profile_error = None;
        self.sync_profile_directory();
        let name = self.container_info(profile, container).map(|container| {
            container
                .label
                .chars()
                .take(MAX_NAME_CHARS)
                .collect::<String>()
        });
        let site = self
            .represent_profile(profile.raw())
            .and_then(|profile| self.browser.site(profile, container));
        let result = match (name, site) {
            (Some(name), Some(site)) => {
                self.create_space(&name, None, None, SpaceTarget::Existing(site), tx)
            }
            _ => Err("This container is unavailable.".into()),
        };
        self.profile_error = result.err();
    }

    /// Allocate storage only after the edit is valid and every page has agreed to unload.
    fn prepare_space_site(
        &mut self,
        target: &SpaceTarget,
        name: &str,
    ) -> Result<crate::tab::Site, String> {
        match target {
            SpaceTarget::Existing(site) => Ok(site.clone()),
            SpaceTarget::Containers(profile) => {
                let lease = self.browser.profile_lease(*profile).ok_or(CANNOT_OPEN)?;
                let colors = elaris_core::appearance::AccentColor::ALL;
                let color =
                    colors[lease.containers().map_err(|e| e.to_string())?.len() % colors.len()];
                let id = lease
                    .create_container(name, color.config_key())
                    .map_err(|e| e.to_string())?;
                let Some(site) = self.browser.site(*profile, id) else {
                    lease.delete_container(id).map_err(|e| e.to_string())?;
                    return Err(CANNOT_OPEN.into());
                };
                self.containers_changed();
                Ok(site)
            }
            SpaceTarget::Everything => {
                let host = crate::profiles::opened().ok_or(CANNOT_OPEN)?;
                let profile = host.create(name).map_err(|error| error.to_string())?;
                if self.represent_profile(profile.raw()).is_none() {
                    host.delete(profile).map_err(|error| {
                        format!("{CANNOT_OPEN} Could not remove the new data: {error}")
                    })?;
                    return Err(CANNOT_OPEN.into());
                }
                self.sync_profile_directory();
                Ok(profile.into())
            }
        }
    }

    fn rollback_space_site(
        &mut self,
        target: SpaceTarget,
        profile: ProfileId,
        container: ContainerId,
    ) -> Result<(), String> {
        match target {
            SpaceTarget::Existing(_) => (),
            SpaceTarget::Containers(_) => {
                self.browser
                    .profile_lease(profile)
                    .ok_or(CANNOT_OPEN)?
                    .delete_container(container)
                    .map_err(|e| e.to_string())?;
                self.containers_changed();
            }
            SpaceTarget::Everything => {
                self.retire_unused_profiles();
                crate::profiles::opened()
                    .ok_or(CANNOT_OPEN)?
                    .delete(profile)
                    .map_err(|e| e.to_string())?;
                self.sync_profile_directory();
            }
        }
        Ok(())
    }

    fn apply_space_edit(&mut self, edit: Space) {
        self.browser.rename_space(edit.id, &edit.name);
        self.browser.set_space_icon(edit.id, edit.icon);
        self.browser
            .set_space_container(edit.id, edit.default_container);
        self.browser
            .set_space_search_engine(edit.id, edit.search_engine);
        self.publish_spaces();
    }

    /// The editor keeps its local copy while other windows can change or delete the source.
    fn check_space_source(&self, source: Option<u64>, target: &SpaceTarget) -> Result<(), String> {
        let Some(key) = source else {
            return Ok(());
        };
        let shared = self.session_shared();
        let sessions = shared.sessions();
        let current = sessions
            .catalog
            .entries()
            .iter()
            .find(|entry| entry.catalog_id == Some(key));
        let valid = match target {
            SpaceTarget::Existing(site) => current.is_some_and(|entry| {
                let container = entry
                    .default_container
                    .unwrap_or(ContainerId::DEFAULT.raw());
                entry.profile == site.profile.raw() && container == site.container_id().raw()
            }),
            SpaceTarget::Containers(profile) => {
                current.is_some_and(|entry| entry.profile == profile.raw())
            }
            SpaceTarget::Everything => true,
        };
        if valid {
            Ok(())
        } else {
            Err("The chosen Space changed in another window. Reopen the editor.".into())
        }
    }

    pub(super) fn finish_space_profile(
        &mut self,
        edit: Space,
        target: SpaceTarget,
        source: Option<u64>,
        approved: &[crate::tab::TabId],
    ) {
        if let Err(error) = self
            .check_space_source(source, &target)
            .and_then(|()| self.commit_space_edit(edit, target, Some(approved)))
        {
            self.address_error = Some(error);
        }
    }

    fn commit_space_edit(
        &mut self,
        mut edit: Space,
        target: SpaceTarget,
        approved: Option<&[crate::tab::TabId]>,
    ) -> Result<(), String> {
        if let Some(error) = self.space_edit_refusal(edit.id) {
            return Err(error);
        }
        if !self.browser.spaces().contains(edit.id)
            || approved.is_some_and(|ids| {
                !self
                    .browser
                    .space_tab_targets(edit.id, &target)
                    .map(|(_, tab)| tab)
                    .eq(ids.iter().copied())
            })
        {
            return Err("The tabs in this Space changed. Try again.".into());
        }
        let site = self.prepare_space_site(&target, &edit.name)?;
        let (profile, container) = site.key();
        if let Some(approved) = approved {
            let Some(copies) = self.browser.reopen_space_tabs(edit.id, site, approved) else {
                self.rollback_space_site(target, profile, container)?;
                return Err("Could not reload the tabs in this Space.".into());
            };
            self.rebind_reloaded_tabs(&copies);
        } else {
            self.browser.set_space_profile(edit.id, profile);
        }
        if self.browser.active_space() == edit.id {
            crate::ui::dismiss_tab_preview(self);
            self.refresh_active_page();
        }
        edit.default_container = (container != ContainerId::DEFAULT).then(|| container.raw());
        self.apply_space_edit(edit);
        Ok(())
    }

    /// Why `space` cannot be edited or deleted now. A tab moving between windows may come back
    /// to its space, and no list shows it until then.
    fn space_edit_refusal(&self, space: SpaceId) -> Option<String> {
        if self.tab_transfer_blocks_session() {
            return Some(super::transfer::WAIT.into());
        }
        if let Some(local) = self.browser.spaces().get(space)
            && self.session_shared().sessions().catalog.was_deleted(local)
        {
            return Some("This Space was deleted in another window.".into());
        }
        self.closing_tabs
            .iter()
            .any(|close| close.space_edit().is_some_and(|edit| edit.id == space))
            .then(|| "Wait for the container change to finish.".into())
    }

    /// Moves a space `step` places in the dock, which does nothing at either end.
    pub(crate) fn move_space(&mut self, id: SpaceId, step: isize, tx: &mut Tx) {
        let Some(to) = self
            .browser
            .spaces()
            .index_of(id)
            .and_then(|at| at.checked_add_signed(step))
            .filter(|to| *to < self.browser.spaces().len())
        else {
            return;
        };
        self.browser.move_space(id, to);
        tx.animated();
        tx.motion(theme::SPACE_SETTLE);
    }

    /// Moves a tab to `space`, as its menu or a shortcut asks, with its split and the rest of the
    /// selection when a tab of that split is part of it. Favourites stay.
    pub(crate) fn move_tab_to_space(
        &mut self,
        tab: crate::tab::TabId,
        space: SpaceId,
        tx: &mut Tx,
    ) {
        let selected = self
            .browser
            .split_members(tab)
            .into_iter()
            .any(|tab| self.tab_selected(tab));
        let tabs: Vec<_> = if selected {
            self.browser
                .space_tabs()
                .filter(|other| other.section() != TabSection::Favourite)
                .map(Tab::id)
                .filter(|id| *id == tab || self.tab_selected(*id))
                .collect()
        } else {
            vec![tab]
        };
        match self.browser.move_tabs_to_space(&tabs, space) {
            Ok(true) => {
                if selected {
                    self.tab_selection.clear();
                }
                tx.animated();
                tx.motion(theme::TAB_REORDER_MOTION);
            }
            Ok(false) => {}
            Err(error) => {
                self.toasts.show(tx, error.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use elaris_ui::{Env, GesturePhase, Runtime};

    fn begin(dx: f32, dy: f32) -> WheelEvent {
        WheelEvent::new(dx, dy)
            .at(100.0, 300.0)
            .precise(true)
            .phase(GesturePhase::Began)
    }

    fn interrupted_swipe(interrupt: fn(&mut Runtime<AppState>)) {
        for reduced in [false, true] {
            let mut state = AppState::new(Some("elaris://history"));
            state.settings.glass_enabled = false;
            let first = state.browser.active_space();
            state
                .browser
                .create_space("Work", None, None, elaris_core::context::ProfileId::DEFAULT)
                .unwrap();
            state.browser.focus_space(first);
            let mut window = Runtime::new(state, crate::ui::view, (1080.0, 720.0), Env::default());
            window.poll = Some(crate::app::poll);
            window.set_system_reduced_motion(reduced);
            let key = format!("space-page-{}", first.raw());
            for _ in 0..10 {
                window.frame(0.016);
            }
            let ([home, ..], _) = window.presented(&key).unwrap();
            window.wheel_event(begin(-80.0, 0.0));
            window.frame(0.016);
            let ([shifted, ..], _) = window.presented(&key).unwrap();
            assert!(
                shifted < home - 30.0,
                "shifted {shifted}, home {home}, position {}",
                window.state.spaces_ui.position
            );
            interrupt(&mut window);
            window.frame(0.016);
            if !reduced {
                window.frame(1.0);
            }
            assert!(!window.state.spaces_ui.swiping());
            assert_eq!(window.state.spaces_ui.position, 0.0);
            assert!(!window.state.spaces_ui.settle_pending);
            let ([resting, ..], _) = window.presented(&key).unwrap();
            assert!(
                (resting - home).abs() < 0.5,
                "resting {resting}, home {home}"
            );
            assert_eq!(window.state.browser.active_space(), first);
        }
    }

    #[test]
    fn interrupted_swipe_on_focus_loss_settles_without_switching() {
        interrupted_swipe(|window| {
            window.update(|state, tx| crate::app::on_window_focus(state, false, tx));
        });
    }

    #[test]
    fn interrupted_swipe_on_new_vertical_gesture_returns_to_rest() {
        interrupted_swipe(|window| window.wheel_event(begin(0.0, 12.0)));
    }

    #[test]
    fn interrupted_swipe_on_new_undecided_gesture_returns_to_rest() {
        interrupted_swipe(|window| window.wheel_event(begin(-1.0, 0.0)));
    }
}
