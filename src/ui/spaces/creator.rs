// SPDX-License-Identifier: GPL-3.0-only

//! The page that makes a space: it covers the sidebar, tinted the colour being chosen, with the
//! space's name and icon, the profile it lives in, and the search engine it uses.
//! Pulling past the last space opens it, and so does "New Space" in the dock's menu. With
//! horizontal tabs, or while a page is fullscreen, there is no sidebar to cover, so the same page
//! opens in a dialog.

use elaris_ui::tok::{space, type_};
use elaris_ui::{Align, Color, El, Transition, col, el, icon, row, text};
use elaris_ui_kit::ButtonVariant;

use super::fields;
use crate::app::AppState;
use crate::ui::components::{controls, identity, widgets};
use crate::ui::icons;
use crate::ui::theme::{self, Theme};

const KEY: &str = "space-creator";
const TITLE: &str = "Create a Space";

/// The page over the sidebar, while a space is being made.
pub(in crate::ui) fn view(state: &AppState, theme: &Theme, overlays: &mut Vec<El>) -> Option<El> {
    let width = state.sidebar.width;
    let (sections, actions) = form(state, theme, theme.window, width, overlays)?;
    let page = col()
        .key(KEY)
        .role("dialog")
        .label(TITLE)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .px(theme::SPACE_CREATOR_PADDING - space::S1)
        .pt(theme::HEADER_HEIGHT + theme::SPACE_CREATOR_PADDING)
        // The sidebar's bottom row stays below it, with the dock still in reach.
        .pb(theme::ICON_BUTTON + 2.0 * theme::SIDEBAR_FOOT_PADDING + theme::SPACE_CREATOR_GAP)
        .gap(theme::SPACE_CREATOR_GAP)
        .on_escape(|state: &mut AppState, _| state.dismiss_space_editor())
        .transition(if state.reduced_motion() {
            Transition::opacity()
        } else {
            Transition::asymmetric(
                Transition::offset(theme::SPACE_CREATOR_ARRIVAL, 0.0)
                    .combined(Transition::opacity()),
                Transition::opacity(),
            )
        });
    Some(page.child(sections.grow(1.0)).child(actions))
}

/// The same page in the space editor's dialog, for a window without a sidebar.
pub(super) fn dialog(state: &AppState, theme: &Theme) -> Option<El> {
    // Keep the dropdown and its dismissal layer inside the modal's focus scope.
    let mut menus = Vec::new();
    let width = theme::PAGE_DIALOG_WIDTH;
    let (sections, actions) = form(state, theme, theme.overlay_panel, width, &mut menus)?;
    let panel = super::editor::panel(state, theme, KEY)
        .px(theme::SPACE_CREATOR_PADDING - space::S1)
        .py(theme::SPACE_CREATOR_PADDING)
        .gap(theme::SPACE_CREATOR_GAP)
        .child(sections.shrink())
        .child(actions);
    Some(super::editor::layer(theme, TITLE, panel, menus))
}

/// The page's scrolling sections and the buttons below them, for a page `width` wide on
/// `surface`.
fn form(
    state: &AppState,
    theme: &Theme,
    surface: Color,
    width: f32,
    overlays: &mut Vec<El>,
) -> Option<(El, El)> {
    let editor = state
        .spaces_ui
        .editor
        .as_ref()
        .filter(|_| state.making_space())?;
    let reduced = state.reduced_motion();
    let spaces = state.browser.spaces();
    let preview = fields::preview(editor, spaces.next_id()?);
    let look = super::look_of(&preview);
    let ready = !editor.name.text.trim().is_empty();
    // What a row inside a card has: the page less its own and the card's padding.
    let room = width - 2.0 * (theme::SPACE_CREATOR_PADDING + theme::SPACE_CREATOR_ROW_PADDING);

    let field = widgets::field_frame(theme, fields::name(theme, editor));
    let name_row = row()
        .w_full()
        .center_y()
        .child(col().grow(1.0).min_w(0.0).child(field));

    let profile_row = card(theme)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(space::S2)
                .child(icon(&icons::PERSON, theme::ICON).color(theme.text_muted))
                .child(title("Profile", theme))
                .child(el().grow(1.0))
                .child(info(
                    "Tabs in this space use the profile's cookies, sign-ins and history.",
                    theme,
                )),
        )
        .child(fields::profile_picker(state, theme, room, false, overlays));

    let identity_row = {
        let open = editor.look_open;
        let header = row()
            .key("space-creator-look")
            .role("button")
            .label("Icon")
            .focusable(true)
            .w_full()
            .h(theme::SPACE_CREATOR_ROW_HEIGHT)
            .center_y()
            .gap(space::S2)
            .focus_ring(theme::FOCUS_WIDTH, 1.0, theme.focus)
            .on_press(AppState::toggle_space_look)
            .child(icon(look.icon.unwrap_or(&icons::PERSON), theme::ICON).color(theme.icon))
            .child(title("Icon", theme))
            .child(el().grow(1.0))
            .child(
                icon(
                    if open {
                        &icons::CHEVRON_UP
                    } else {
                        &icons::CHEVRON_DOWN
                    },
                    theme::ICON,
                )
                .color(theme.text_muted),
            );
        let mut card = card(theme).child(header);
        if open {
            card = card.child(fields::appearance(
                &preview.name,
                &look,
                theme,
                reduced,
                Some(room),
            ));
        }
        card
    };

    let engine_row = card(theme)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(space::S2)
                .child(icon(&icons::SEARCH, theme::ICON).color(theme.text_muted))
                .child(title("Search engine", theme))
                .child(el().grow(1.0))
                .child(info(
                    "Searches typed in the address bar while this space is open use this engine.",
                    theme,
                )),
        )
        .child(fields::engine_picker(state, theme, room, false, overlays));

    let kit = theme.kit(surface);
    let create = controls::editor_submit("Create Space")
        .on_press_tx(AppState::save_space_editor)
        .build(&kit)
        .key("space-save")
        .w_full()
        .opacity(if ready { 1.0 } else { theme.disabled_opacity });
    let cancel = controls::editor_cancel()
        .variant(ButtonVariant::Ghost)
        .on_press(AppState::close_space_editor)
        .build(&kit)
        .key("space-cancel")
        .w_full();

    // On a short window the sections scroll, with the buttons kept in reach below them.
    let sections = col()
        .key("space-creator-sections")
        .px(space::S1)
        .w_full()
        .min_h(0.0)
        .gap(theme::SPACE_CREATOR_GAP)
        .scroll(elaris_ui::ScrollSpec {
            stick_bottom: false,
        })
        .child(cards(theme, preview.id, &look))
        .child(
            text(TITLE)
                .role("heading")
                .font(theme::SPACE_CREATOR_TITLE)
                .color(theme.text)
                .align(Align::Center)
                .w_full(),
        )
        .child(name_row)
        .child(identity_row)
        .child(engine_row)
        .child(profile_row);
    let actions = col()
        .w_full()
        .px(space::S1)
        .gap(space::S1)
        .child(create)
        .child(cancel);
    Some((sections, actions))
}

/// Three cards fanned out, as the page's emblem.
fn cards(theme: &Theme, id: elaris_session::spaces::SpaceId, look: &identity::Resolved) -> El {
    let accent = theme.icon;
    let card = |at: usize, glyph: &'static elaris_ui::Icon| {
        let lift = if at == 1 {
            -theme::SPACE_CREATOR_LIFT
        } else {
            0.0
        };
        let turn = (at as f32 - 1.0) * theme::SPACE_CREATOR_FAN;
        el().key(format!("space-creator-card-{at}"))
            .absolute(
                at as f32 * theme::SPACE_CREATOR_CARD_STEP,
                theme::SPACE_CREATOR_LIFT + lift,
            )
            .size(theme::SPACE_CREATOR_CARD_W, theme::SPACE_CREATOR_CARD_H)
            .radius(theme::SPACE_CREATOR_CARD_RADIUS)
            .fill(if at == 1 {
                theme.text.mix(accent, theme::SPACE_CARD_TINT)
            } else {
                theme.text
            })
            .shadow(
                theme::SPACE_EDGE_SHADOW_Y,
                theme::SPACE_EDGE_SHADOW_BLUR,
                theme.overlay_shadow,
            )
            .rotate(turn)
            .center()
            .child(icon(glyph, theme::SPACE_CREATOR_CARD_GLYPH).color(theme.window))
    };
    let width = 2.0 * theme::SPACE_CREATOR_CARD_STEP + theme::SPACE_CREATOR_CARD_W;
    let height = theme::SPACE_CREATOR_CARD_H + theme::SPACE_CREATOR_LIFT * 2.0;
    row().w_full().justify_center().child(
        el().w(width)
            .h(height)
            .inert()
            .a11y_hidden()
            .child(card(0, &icons::FOLDER))
            .child(card(2, &icons::STAR))
            .child(
                card(1, look.icon.unwrap_or(&icons::PERSON))
                    .matched(crate::ui::sidebar::spaces::creation_match(id)),
            ),
    )
}

/// A rounded well that groups one setting's controls.
fn card(theme: &Theme) -> El {
    col()
        .w_full()
        .px(theme::SPACE_CREATOR_ROW_PADDING)
        .py(theme::SPACE_CREATOR_ROW_PADDING / 2.0)
        .gap(space::S2)
        .radius(theme::SPACE_CREATOR_ROW_RADIUS)
        .fill(theme.hover)
}

fn title(label: &'static str, theme: &Theme) -> El {
    text(label).font(type_::TITLE).color(theme.text)
}

/// A small "i" whose help explains the setting beside it.
fn info(help: &'static str, theme: &Theme) -> El {
    el().role("img")
        .label(help)
        .help(help)
        .child(icon(&icons::INFO, theme::ICON).color(theme.text_muted))
}
