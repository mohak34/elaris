// SPDX-License-Identifier: GPL-3.0-only

use crate::app::AppState;
use crate::ui::components::{controls, widgets};
use crate::ui::theme::{self, Theme};
use elaris_ui::{
    El, col, el, row, text,
    tok::{space, type_},
};

/// The New Container dialog.
pub(in crate::ui) fn view(state: &AppState, theme: &Theme, overlays: &mut Vec<El>) {
    let Some(editor) = &state.container_editor else {
        return;
    };
    let kit = theme.dialog_kit();
    let title = "New Container";
    let field_label = "Container name";
    let field = widgets::search_editor(theme, &editor.name, "container-name", field_label, |state| {
        &mut state.container_editor.as_mut().unwrap().name
    })
    .on_input_change(|state: &mut AppState, _| state.profile_error = None)
    .on_submit(AppState::save_container)
    .autofocus();
    let field = widgets::field_frame(theme, field);
    let body = col()
        .w_full()
        .gap(theme::DIALOG_INSET)
        .px(theme::DIALOG_INSET)
        .pt(theme::DIALOG_INSET)
        .pb(space::S1)
        .shrink()
        .min_h(0.0)
        .scroll(elaris_ui::ScrollSpec::default());
    let intro = col()
        .w_full()
        .gap(space::S3)
        .child(
            text(title)
                .role("heading")
                .font(theme::DIALOG_TITLE)
                .color(theme.text),
        )
        .child(
            text("Start signed out and keep sharing this Space’s bookmarks, history and settings.")
                .font(type_::BODY)
                .color(theme.text_muted)
                .wrap()
                .w_full(),
        );
    let mut colors = row()
        .role("radiogroup")
        .label("Container colour")
        .focus_group()
        .gap(space::S1)
        .flex_wrap();
    for color in elaris_core::appearance::AccentColor::ALL {
        let selected = editor.color == color;
        let mut swatch = el()
            .key(format!("container-{}", color.config_key()))
            .role("radio")
            .label(color.label())
            .help(color.label())
            .focusable(true)
            .checked(selected)
            .focus_selected(selected)
            .size(theme::ICON_BUTTON, theme::ICON_BUTTON)
            .center()
            .radius(theme::ICON_BUTTON / 2.0)
            .focus_ring(theme::FOCUS_WIDTH, space::S1, theme.focus)
            .hover(theme.hover)
            .press(theme.press)
            .on_press(move |state: &mut AppState| {
                if let Some(editor) = state.container_editor.as_mut() {
                    editor.color = color;
                }
            })
            .child(
                el().size(theme::ICON, theme::ICON)
                    .radius(theme::ICON / 2.0)
                    .fill(theme::accent_color(color))
                    .a11y_hidden(),
            );
        if selected {
            swatch = swatch.border(2.0, theme.text);
        }
        colors = colors.child(swatch);
    }
    let mut form = col()
        .w_full()
        .gap(space::S2)
        .child(text(field_label).font(type_::TITLE).color(theme.text))
        .child(field)
        .child(text("Colour").font(type_::TITLE).color(theme.text))
        .child(colors);
    if let Some(error) = &state.profile_error {
        form = form.child(
            text(error.clone())
                .role("alert")
                .font(type_::LABEL)
                .color(theme.danger)
                .wrap(),
        );
    }
    let actions = widgets::dialog_actions(
        &kit,
        [
            controls::editor_cancel()
                .on_press(AppState::close_container_editor)
                .build(&kit)
                .key("container-cancel"),
            controls::editor_submit("Save")
                .on_press_tx(AppState::save_container)
                .build(&kit)
                .key("container-save"),
        ],
    );
    let panel = col()
        .key("container-editor")
        .role("dialog")
        .label(title)
        .w_full()
        .max_w(theme::PAGE_DIALOG_WIDTH)
        .shrink()
        .min_h(0.0)
        .radius(theme::DIALOG_RADIUS)
        .continuous_corners()
        .border(1.0, theme.overlay_border)
        .fill(theme.overlay_panel)
        .token_motion(kit.motion.overlay)
        .child(body.child(intro).child(form))
        .child(actions);
    overlays.push(
        el().key("container-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(kit.c.scrim)
            .token_motion(kit.motion.overlay)
            .a11y_hidden(),
    );
    overlays.push(
        col()
            .key("container-layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .padding(space::S3)
            .center()
            .child(
                kit.elevate(panel, &kit.elevation.overlay)
                    .modal(false, AppState::close_container_editor),
            ),
    );
}
