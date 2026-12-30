// SPDX-License-Identifier: GPL-3.0-only

use elaris_ui::{Color, El, Tx, col, el, icon, row, tok::space};

use crate::app::AppState;
use crate::ui::icons;
use crate::ui::theme::{self, Theme};

const BUTTON: &str = "space-icon-button";
const COLUMNS: usize = 7;
const CELL: f32 = 36.0;
const GAP: f32 = 2.0;
pub(crate) const INSET: f32 = space::S2;
const COUNT: usize = super::SYMBOLS.len() + 1;

#[cfg(elaris_ui = "macos")]
pub(crate) fn size() -> (f32, f32) {
    let span = |n: usize| (CELL + GAP) * n as f32 - GAP + 2.0 * INSET;
    (span(COLUMNS), span(COUNT.div_ceil(COLUMNS)))
}

pub(crate) fn key(token: Option<&str>) -> String {
    format!("space-icon-{}", token.unwrap_or("none"))
}

fn close(state: &mut AppState, tx: &mut Tx) {
    state.open_dropdown = None;
    tx.focus_when_shown(BUTTON, tx.focus_visible());
}

pub(in crate::ui) fn button(
    state: &AppState,
    theme: &Theme,
    selected: Option<&str>,
    tint: Option<Color>,
) -> El {
    let picker = if tint.is_some() {
        AppState::CONTAINER_ICON_PICKER
    } else {
        AppState::SPACE_ICON_PICKER
    };
    let label = if tint.is_some() {
        "Choose container icon"
    } else {
        "Choose space icon"
    };
    let showing = state.open_dropdown == Some(picker);
    let fill = tint.map_or_else(
        || {
            theme
                .overlay_panel
                .mix(theme.text, if theme.dark { 0.025 } else { 0.09 })
        },
        |color| {
            theme
                .overlay_panel
                .mix(color, if theme.dark { 0.055 } else { 0.18 })
        },
    );
    let ink = tint.map_or(theme.text_muted, |color| theme.text_muted.mix(color, 0.45));
    let size = if crate::ui::window::size(state)[1] < 440.0 {
        40.0
    } else {
        56.0
    };
    let shell = el()
        .key(BUTTON)
        .center()
        .clip_rounded(20.0)
        .fill(fill)
        .frame_motion(theme::spatial_motion(
            state.reduced_motion(),
            theme::SPACE_SETTLE,
        ));
    #[cfg(elaris_ui = "macos")]
    let native = tint.is_none() && crate::platform::macos::space_icons::installed();
    #[cfg(not(elaris_ui = "macos"))]
    let native = false;
    if showing && !native {
        let grid = panel(selected, theme, tint, |state: &mut AppState, choice, tx| {
            if let Some(editor) = &mut state.container_editor {
                editor.icon = choice.map(str::to_owned);
            } else {
                state.pick_space_icon(choice);
            }
            close(state, tx);
        });
        return shell
            .w_full()
            .padding(INSET)
            .radius(20.0)
            .modal_tx(true, close)
            .focus_return(BUTTON)
            .child(grid);
    }
    let mark = super::symbol(selected).unwrap_or(&icons::IMAGES);
    let focus = key(selected);
    let button = shell
        .role("button")
        .label(label)
        .help(label)
        .expanded(showing)
        .focusable(true)
        .press_on_return()
        .focus_ring(theme::FOCUS_WIDTH, space::S1, theme.focus)
        .size(size, size)
        .radius(size / 2.0)
        .hover(theme.hover)
        .press(theme.press)
        .on_press_tx(move |state: &mut AppState, tx| {
            if state.open_dropdown == Some(picker) {
                close(state, tx);
                return;
            }
            let _generation = state.open_keyed_dropdown(picker);
            #[cfg(elaris_ui = "macos")]
            if native && crate::platform::macos::space_icons::claim(state.window_id, _generation) {
                return;
            }
            tx.focus_when_shown(focus.clone(), tx.focus_visible());
        })
        .child(icon(mark, size * 0.46).color(ink).inert().a11y_hidden());
    let button = if tint.is_none() {
        button.border(1.0, theme.overlay_border)
    } else {
        button
    };
    #[cfg(elaris_ui = "macos")]
    if showing && native {
        return button.child(crate::platform::macos::space_icons::anchor(size));
    }
    button
}

pub(crate) fn panel<S: 'static>(
    selected: Option<&str>,
    theme: &Theme,
    tint: Option<Color>,
    choose: impl Fn(&mut S, Option<&'static str>, &mut Tx) + Copy + 'static,
) -> El {
    let choices = tint
        .is_none()
        .then_some((None, "No icon"))
        .into_iter()
        .chain(
            super::SYMBOLS
                .iter()
                .map(|&(token, name, _)| (Some(token), name)),
        );
    let count = if tint.is_some() { COUNT - 1 } else { COUNT };
    let mut grid = col()
        .key("space-icons")
        .role("radiogroup")
        .label(if tint.is_some() {
            "Container icon"
        } else {
            "Space icon"
        })
        .directional_focus()
        .gap(GAP);
    let mut cells = choices.enumerate().map(|(index, (token, label))| {
        let active = selected == token;
        let ink = if active {
            tint.map_or(theme.text, |color| theme.text_muted.mix(color, 0.45))
        } else {
            theme.icon
        };
        let mark = super::symbol(token).map_or_else(
            || super::dot(theme::ICON, ink),
            |glyph| icon(glyph, theme::ICON).color(ink),
        );
        let cell = el()
            .key(key(token))
            .role("radio")
            .label(label)
            .help(label)
            .checked(active)
            .focus_selected(active)
            .position_in_set(index + 1, count)
            .focusable(true)
            .press_on_return()
            .size(CELL, CELL)
            .radius(12.0)
            .focus_ring(theme::FOCUS_WIDTH, 1.0, theme.focus)
            .hover(theme.hover)
            .press(theme.press)
            .center()
            .child(mark.inert().a11y_hidden())
            .on_press_tx(move |state, tx| choose(state, token, tx));
        if active {
            cell.fill(tint.map_or(theme.press, |color| color.alpha(0.2)))
        } else {
            cell
        }
    });
    for _ in 0..count.div_ceil(COLUMNS) {
        grid = grid.child(row().gap(GAP).children(cells.by_ref().take(COLUMNS)));
    }
    grid
}
