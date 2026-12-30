// SPDX-License-Identifier: GPL-3.0-only

use elaris_session::spaces::Space;
use elaris_ui::tok::{space, type_};
use elaris_ui::{Align, El, ScrollSpec, TextStyle, col, el, row, text};
use elaris_ui_kit::{Button, ButtonVariant, IconButton, Kit};

use super::{fields, icon_picker};
use crate::app::{AppState, space_actions::SpaceConfirm};
use crate::ui::theme::{self, Theme};
use crate::ui::{components::widgets, icons};

pub(in crate::ui) const EDITOR_WIDTH: f32 = 320.0;
const PICKER_WIDTH: f32 = EDITOR_WIDTH - 2.0 * theme::DIALOG_ACTION_INSET - 124.0;

pub(super) fn panel_key(creating: bool) -> &'static str {
    if creating {
        "space-creator"
    } else {
        "space-editor"
    }
}

pub(super) fn field_height(state: &AppState) -> f32 {
    if crate::ui::window::size(state)[1] < 440.0 {
        theme::ACTION_HEIGHT
    } else {
        theme::FIELD_HEIGHT + space::S1
    }
}

pub(in crate::ui) fn view(state: &AppState, theme: &Theme) -> Option<El> {
    let editor = state.spaces_ui.editor.as_ref()?;
    let spaces = state.browser.spaces();
    let creating = state.making_space();
    let mut menus = Vec::new();
    let title = match &editor.confirm {
        Some(SpaceConfirm::Delete(_)) => "Delete Space?",
        Some(SpaceConfirm::Reload) => "Reload open tabs?",
        None if creating => "New Space",
        None => "Edit Space",
    };
    let kit = theme.dialog_kit();
    let well = theme.dialog_well();
    let height = field_height(state);
    let compact = height == theme::ACTION_HEIGHT && editor.confirm.is_none();
    let action_height = height.min(theme::FIELD_HEIGHT);
    let name = fields::name(theme, editor)
        .placeholder("Space Name…", theme.text_muted.alpha(0.65))
        .font(TextStyle::new(15.0, 400.0))
        .align(Align::Center)
        .align_y(Align::Center)
        .caret(theme.accent, theme.selection)
        .h(height)
        .px(space::S3)
        .radius(height / 2.0)
        .fill(well)
        .on_input_change(|state: &mut AppState, _| {
            if let Some(editor) = state.spaces_ui.editor.as_mut() {
                editor.error = None;
            }
        });
    let mut name_row = row().key("space-name-row").w_full().child(name);
    if creating && let Some(id) = spaces.next_id() {
        name_row = name_row.matched(crate::ui::sidebar::spaces::creation_match(id));
    }
    let mut body = col()
        .key("space-sections")
        .w_full()
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .gap(if compact { space::S1 } else { space::S3 })
        .pt(if compact { 0.0 } else { space::S2 });
    if editor.confirm.is_none() {
        body = body
            .child(icon_picker::header(state, editor, theme, compact))
            .child(name_row);
    }
    if let Some(id) = editor.target {
        if editor.confirm.is_some() {
            body = body.child(
                text(title)
                    .role("heading")
                    .font(theme::DIALOG_TITLE)
                    .align(Align::Center)
                    .color(theme.text)
                    .w_full(),
            );
        }
        if matches!(editor.confirm, Some(SpaceConfirm::Reload)) {
            body = body.child(text("Reload the tabs in this Space with its new container, or leave them signed in as they are.")
                .key("space-reload-question").font(type_::BODY).color(theme.text).wrap().w_full().px(space::S3));
        } else {
            body = body.child(edit_options(
                state,
                theme,
                spaces.get(id)?,
                &kit,
                &mut menus,
            ));
        }
    } else {
        body = body.child(profile_options(state, theme, &kit, &mut menus));
    }
    body = body.children(editor.error.as_ref().map(|error| {
        text(error.clone())
            .role("alert")
            .wrap()
            .w_full()
            .px(14.0)
            .mt(space::S2)
            .color(theme.danger)
    }));
    let action = |button: Button, key| {
        button
            .build(&kit)
            .key(key)
            .h(action_height)
            .radius(action_height / 2.0)
    };
    let (cancel, submit, key) = match &editor.confirm {
        Some(SpaceConfirm::Delete(delete)) => (
            Button::new("Keep").on_press(AppState::cancel_delete_space),
            Button::new(delete.button())
                .variant(ButtonVariant::Danger)
                .on_press_tx(AppState::delete_space_confirmed),
            "space-delete-confirm",
        ),
        Some(SpaceConfirm::Reload) => (
            Button::new("Leave them")
                .on_press_tx(|state: &mut AppState, tx| state.answer_space_reload(false, tx)),
            Button::new("Reload open tabs")
                .variant(ButtonVariant::Submit)
                .on_press_tx(|state: &mut AppState, tx| state.answer_space_reload(true, tx)),
            "space-reload",
        ),
        None => (
            Button::new("Discard").on_press(AppState::close_space_editor),
            Button::new(if creating { "Create" } else { "Save" })
                .variant(ButtonVariant::Submit)
                .on_press_tx(AppState::save_space_editor),
            "space-save",
        ),
    };
    let actions =
        widgets::dialog_actions(&kit, [action(cancel, "space-cancel"), action(submit, key)]);
    let panel = widgets::block_pointer(col())
        .key(panel_key(creating))
        .w_full()
        .max_w(EDITOR_WIDTH)
        .shrink()
        .min_h(0.0)
        .pt(theme::DIALOG_ACTION_INSET)
        .radius(theme::DIALOG_ACTION_INSET + action_height / 2.0)
        .continuous_corners()
        .fill(theme.overlay_panel)
        .border(1.0, theme.overlay_border)
        .transition(theme::overlay_reveal(state.reduced_motion()))
        .child(body.px(theme::DIALOG_ACTION_INSET))
        .child(actions);
    let layer = col()
        .key("space-editor-layer")
        .role("dialog")
        .label(title)
        .modal(false, AppState::dismiss_space_editor)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .padding(space::S3)
        .center();
    // Grow down from the closed panel's top and let the body scroll when it reaches the footer.
    let layer = if icon_picker::showing(state)
        && let Some(height) = editor.closed_height
    {
        let top = (crate::ui::window::size(state)[1] - height) / 2.0;
        layer.justify_start().pt(top.max(space::S3))
    } else {
        layer
    };
    Some(
        layer
            .child(
                el().key("space-editor-dismiss")
                    .absolute(0.0, 0.0)
                    .w_full()
                    .h_full()
                    .fill(kit.c.scrim)
                    .a11y_hidden()
                    .on_press(AppState::close_space_editor),
            )
            .child(kit.elevate(panel, &kit.elevation.overlay))
            .children(menus),
    )
}

fn profile_options(state: &AppState, theme: &Theme, kit: &Kit, menus: &mut Vec<El>) -> El {
    let editor = state.spaces_ui.editor.as_ref().unwrap();
    let height = field_height(state);
    let setting = |label| {
        row()
            .h(height)
            .w_full()
            .pl(14.0)
            .pr(space::S1)
            .center_y()
            .justify_between()
            .child(
                text(label)
                    .font(TextStyle::new(13.0, 500.0))
                    .color(theme.text)
                    .a11y_hidden(),
            )
    };
    let switch = elaris_ui_kit::Switch::new(editor.separate)
        .label("Separate Profile")
        .hide_label()
        .control_size(elaris_ui_kit::ControlSize::Regular)
        .disabled(editor.target.is_some())
        .on_toggle(AppState::toggle_separate_profile)
        .build(kit)
        .key("space-separate-profile")
        .mr(6.0);
    let mut well = col()
        .key("space-profile-options")
        .w_full()
        .radius(height / 2.0)
        .continuous_corners()
        .fill(theme.dialog_well())
        .child(setting("Separate Profile").child(switch));
    let divider = || el().w_full().h(0.5).fill(theme.separator);
    if !editor.separate {
        well = well.child(divider()).child(
            setting("Share Profile with…")
                .child(fields::shared_space_picker(state, theme, editor, menus)),
        );
    }
    if !editor.separate || editor.target.is_some() {
        well = well.child(divider()).child(
            setting("Container").child(fields::container_picker(state, theme, editor, menus)),
        );
    }
    well
}

fn field_row(label: &'static str, field: El, theme: &Theme) -> El {
    row()
        .w_full()
        .center_y()
        .justify_between()
        .pl(space::S2)
        .child(
            text(label)
                .font(type_::BODY)
                .color(theme.text)
                .a11y_hidden(),
        )
        .child(field)
}

fn pickers(state: &AppState, theme: &Theme, kit: &Kit, menus: &mut Vec<El>) -> El {
    let native = crate::ui::components::menu::native_menus();
    let options = col()
        .w_full()
        .gap(if field_height(state) == theme::ACTION_HEIGHT {
            space::S1
        } else {
            space::S2
        })
        .child(profile_options(state, theme, kit, menus));
    options.child(field_row(
        "Search",
        fields::engine_picker(state, theme, PICKER_WIDTH, native, menus),
        theme,
    ))
}

fn edit_options(
    state: &AppState,
    theme: &Theme,
    space: &Space,
    kit: &Kit,
    menus: &mut Vec<El>,
) -> El {
    let spaces = state.browser.spaces();
    if let Some(SpaceConfirm::Delete(delete)) = state
        .spaces_ui
        .editor
        .as_ref()
        .and_then(|editor| editor.confirm.as_ref())
    {
        return col().w_full().px(14.0).child(
            text(delete.message())
                .key("space-delete-message")
                .font(type_::BODY)
                .color(theme.text)
                .wrap()
                .w_full(),
        );
    }
    let mut options = pickers(state, theme, kit, menus);
    let mut manage = row().w_full().center_y().gap(space::S2);
    if state.can_add_space() {
        manage = manage.child(
            Button::new("New Space…")
                .on_press_tx(|state: &mut AppState, tx| state.open_space_editor(None, tx))
                .build(kit)
                .key("space-new")
                .w(0.0)
                .grow(1.0),
        );
    }
    if spaces.len() > 1 {
        let id = space.id;
        let compact = field_height(state) == theme::ACTION_HEIGHT;
        let mover = |label: &'static str, step, glyph| {
            let disabled = spaces.neighbour(id, step).is_none();
            let move_space =
                move |state: &mut AppState, tx: &mut elaris_ui::Tx| state.move_space(id, step, tx);
            let button = if compact {
                IconButton::new(glyph)
                    .help(label)
                    .disabled(disabled)
                    .on_press_tx(move_space)
                    .build(kit)
            } else {
                Button::new(label)
                    .disabled(disabled)
                    .on_press_tx(move_space)
                    .build(kit)
                    .w(0.0)
                    .grow(1.0)
            };
            button.key(format!("space-move-{step}"))
        };
        let moves = row()
            .gap(space::S2)
            .child(mover("Move earlier", -1, &icons::BACK))
            .child(mover("Move later", 1, &icons::FORWARD));
        if compact {
            manage = manage.child(moves);
        } else {
            options = options.child(moves.w_full());
        }
        manage = manage.child(
            Button::new("Delete")
                .variant(ButtonVariant::Danger)
                .on_press_tx(AppState::ask_delete_space)
                .build(kit)
                .key("space-delete")
                .w(0.0)
                .grow(1.0),
        );
    }
    options.child(manage)
}
