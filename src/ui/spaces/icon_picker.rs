// SPDX-License-Identifier: GPL-3.0-only

use elaris_ui::{AnimExt, Color, El, Spring, Transition, Tx, col, el, icon, row, tok::space};

use crate::app::{AppState, space_actions::SpaceEditor};
use crate::ui::icons;
use crate::ui::theme::{self, Theme};

const BUTTON: &str = "space-icon-button";
const COLUMNS: usize = 7;
const CELL: f32 = 37.0;
const HEIGHT: f32 = 34.0;
const DROP: Spring = Spring::new(0.32, 0.0);
const SPREAD: Spring = Spring::new(0.32, 0.14);
const GAP: f32 = 2.0;
pub(crate) const INSET: f32 = space::S2;
const COUNT: usize = super::SYMBOLS.len() + 1;

const GRID_HEIGHT: f32 = (HEIGHT + GAP) * COUNT.div_ceil(COLUMNS) as f32 - GAP + 2.0 * INSET;
#[cfg(elaris_ui = "macos")]
pub(crate) fn size() -> (f32, f32) {
    (
        (CELL + GAP) * COLUMNS as f32 - GAP + 2.0 * INSET,
        GRID_HEIGHT,
    )
}

pub(super) fn showing(state: &AppState) -> bool {
    #[cfg(elaris_ui = "macos")]
    if crate::platform::macos::space_icons::installed() {
        return false;
    }
    state.open_dropdown == Some(AppState::SPACE_ICON_PICKER)
}

pub(crate) fn key(token: Option<&str>) -> String {
    format!("space-icon-{}", token.unwrap_or("none"))
}

fn close(state: &mut AppState, tx: &mut Tx) {
    if state.open_dropdown != Some(AppState::SPACE_ICON_PICKER) {
        return;
    }
    state.open_dropdown = None;
    if let Some(editor) = &mut state.spaces_ui.editor {
        editor.icon_in_flight = false;
    }
    motion(state, tx);
    tx.focus_when_shown(BUTTON, tx.focus_visible());
}

pub(in crate::ui) fn container_grid(state: &AppState, theme: &Theme) -> El {
    let editor = state.container_editor.as_ref().unwrap();
    let color = theme::accent_color(editor.color);
    panel(
        editor.icon.as_deref(),
        theme,
        Grid::Container(color),
        |state: &mut AppState, choice, _| {
            if let Some(editor) = &mut state.container_editor {
                editor.icon = choice.map(str::to_owned);
            }
        },
    )
    .w_full()
    .items_center()
    .padding(INSET)
    .radius(20.0)
    .fill(
        theme
            .dialog_well()
            .mix(color, if theme.dark { 0.05 } else { 0.16 }),
    )
}

fn motion(state: &AppState, tx: &mut Tx) {
    if state.reduced_motion() {
        tx.instant();
    } else {
        tx.animated();
        tx.motion(DROP);
    }
}

pub(super) fn header(state: &AppState, editor: &SpaceEditor, theme: &Theme, compact: bool) -> El {
    let size = if compact { 40.0 } else { 56.0 };
    let open = showing(state);
    let grid = open.then(|| {
        let kind = if state.reduced_motion() {
            Grid::Still
        } else {
            Grid::Drawer {
                size,
                flying: editor.icon_in_flight,
            }
        };
        panel(
            editor.icon.as_deref(),
            theme,
            kind,
            |state: &mut AppState, choice, tx| {
                let fly = !state.reduced_motion() && choice.is_some();
                state.pick_space_icon(choice);
                if fly && let Some(editor) = &mut state.spaces_ui.editor {
                    editor.icon_in_flight = true;
                    motion(state, tx);
                } else {
                    close(state, tx);
                }
            },
        )
        .w_full()
        .items_center()
        .padding(INSET)
        .radius(20.0)
        .fill(theme.dialog_well())
        .modal_tx(true, close)
        .focus_return(BUTTON)
    });
    let header = row()
        .w_full()
        .center()
        .child(button(state, editor, theme, size));
    let drawer = el()
        .key("space-icon-drawer")
        .w_full()
        .mt(if open { space::S3 } else { 0.0 })
        .h(if open { GRID_HEIGHT } else { 0.0 })
        .clip_rounded(20.0)
        .children(grid);
    col()
        .key("space-icon-picker")
        .w_full()
        .child(header)
        .child(drawer)
}

fn button(state: &AppState, editor: &SpaceEditor, theme: &Theme, size: f32) -> El {
    let picker = AppState::SPACE_ICON_PICKER;
    let open = state.open_dropdown == Some(picker);
    let selected = editor.icon.as_deref();
    let focus = key(selected);
    let panel_key = super::editor::panel_key(editor.target.is_none());
    let flying = open && editor.icon_in_flight;
    let mark = super::symbol(selected).unwrap_or(&icons::IMAGES);
    let ink = theme.text_muted;
    let mut glyph = icon(mark, size * 0.46).color(ink).inert().a11y_hidden();
    if flying {
        glyph = glyph
            .key("space-icon-flight")
            .matched(key(selected))
            .matched_motion(Spring::new(0.245, 0.0))
            .on_motion_settled_tx(0, |state: &mut AppState, _, tx| close(state, tx));
    } else {
        glyph = glyph
            .key("space-current-icon")
            .transition(Transition::asymmetric(
                Transition::identity(),
                Transition::opacity(),
            ));
    }
    let diameter = size * 0.5;
    let badge = el()
        .key("space-icon-badge")
        .pin(None, None, Some(-3.0), Some(-3.0))
        .size(diameter, diameter)
        .center()
        .radius(diameter / 2.0)
        .border(3.0, theme.overlay_panel)
        .fill(theme.overlay_panel.mix(theme.text, 0.09))
        .inert()
        .a11y_hidden()
        .child(
            icon(
                if open { &icons::CLOSE } else { &icons::EDIT },
                diameter * 0.46,
            )
            .color(theme.text)
            .rotate(if open {
                std::f32::consts::FRAC_PI_2
            } else {
                0.0
            }),
        );
    let button = el()
        .key(BUTTON)
        .center()
        .fill(
            theme
                .overlay_panel
                .mix(theme.text, if theme.dark { 0.025 } else { 0.09 }),
        )
        .border(1.0, theme.overlay_border)
        .role("button")
        .label("Choose icon")
        .help(if open { "Close icons" } else { "Choose icon" })
        .expanded(open)
        .focusable(true)
        .press_on_return()
        .focus_ring(theme::FOCUS_WIDTH, space::S1, theme.focus)
        .size(size, size)
        .radius(size / 2.0)
        .hover(theme.hover)
        .press(theme.press)
        .scale(if flying { 1.08 } else { 1.0 })
        .scale_motion(Spring::new(0.12, 0.0).delay(if flying { 0.16 } else { 0.0 }))
        .on_press_tx(move |state: &mut AppState, tx| {
            if state.open_dropdown == Some(picker) {
                close(state, tx);
                return;
            }
            let _generation = state.open_keyed_dropdown(picker);
            #[cfg(elaris_ui = "macos")]
            if crate::platform::macos::space_icons::installed()
                && crate::platform::macos::space_icons::claim(state.window_id, _generation)
            {
                return;
            }
            tx.read_layout(panel_key, |state: &mut AppState, rect, _| {
                if let Some(editor) = &mut state.spaces_ui.editor {
                    editor.closed_height = rect.map(|r| r[3]);
                    editor.icon_in_flight = false;
                }
            });
            motion(state, tx);
            tx.focus_when_shown(focus.clone(), tx.focus_visible());
        })
        .child(glyph)
        .child(badge);
    #[cfg(elaris_ui = "macos")]
    if open && crate::platform::macos::space_icons::installed() {
        return button.child(crate::platform::macos::space_icons::anchor(size));
    }
    button
}

#[derive(Clone, Copy)]
pub(crate) enum Grid {
    Still,
    Drawer { size: f32, flying: bool },
    Container(Color),
}

pub(crate) fn panel<S: 'static>(
    selected: Option<&str>,
    theme: &Theme,
    kind: Grid,
    choose: impl Fn(&mut S, Option<&'static str>, &mut Tx) + Copy + 'static,
) -> El {
    let tint = match kind {
        Grid::Container(color) => Some(color),
        _ => None,
    };
    let choices = super::SYMBOLS
        .iter()
        .map(|&(token, name, _)| (Some(token), name))
        .chain(tint.is_none().then_some((None, "No icon")));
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
        let ink = if active { theme.text } else { theme.icon };
        let mark = super::symbol(token).map_or_else(
            || super::dot(theme::ICON, ink),
            |glyph| icon(glyph, theme::ICON).color(ink),
        );
        let mark = match kind {
            Grid::Drawer { flying: true, .. } if active => mark,
            Grid::Drawer { .. } => mark
                .key(format!("space-option-{index}"))
                .matched(key(token)),
            _ => mark,
        };
        let mut cell = el()
            .key(key(token))
            .role("radio")
            .label(label)
            .help(label)
            .checked(active)
            .focus_selected(active)
            .position_in_set(index + 1, count)
            .focusable(true)
            .press_on_return()
            .size(CELL, HEIGHT)
            .radius(12.0)
            .focus_ring(theme::FOCUS_WIDTH, 1.0, theme.focus)
            .hover(theme.hover)
            .press(theme.press)
            .center()
            .child(mark.inert().a11y_hidden())
            .on_press_tx(move |state, tx| choose(state, token, tx));
        if let Grid::Drawer { size, .. } = kind {
            let col = index % COLUMNS;
            let row = index / COLUMNS;
            let dx = (3.0 - col as f32) * (CELL + GAP);
            let dy = -(size / 2.0 + space::S3 + INSET + HEIGHT / 2.0 + row as f32 * (HEIGHT + GAP));
            cell = cell
                .transition(
                    Transition::offset(dx, dy)
                        .combined(Transition::scale(0.3))
                        .combined(Transition::opacity())
                        .allow_small_scale(),
                )
                .transition_motion(SPREAD, theme::SPACE_SETTLE)
                .enter_delay(row as f32 * 0.04 + col.abs_diff(3) as f32 * 0.02);
        }
        if active {
            cell.fill(tint.map_or_else(
                || theme.dialog_well().mix(theme.text, 0.07),
                |color| color.alpha(0.16),
            ))
        } else {
            cell
        }
    });
    for _ in 0..count.div_ceil(COLUMNS) {
        grid = grid.child(row().gap(GAP).children(cells.by_ref().take(COLUMNS)));
    }
    grid
}
