// SPDX-License-Identifier: GPL-3.0-only

use elaris_ui::{El, el, icon};

mod editor;
pub(super) use editor::view as editor;

use super::theme::{self, Theme};

use super::components::menu::{Menu, MenuItem, Submenu};
use crate::app::{AppState, CopySource};
use elaris_ui::{
    row, text,
    tok::{space, type_},
};

pub(super) fn container_glyph(token: Option<&str>) -> &'static elaris_ui::Icon {
    super::spaces::symbol(token).unwrap_or_else(|| super::spaces::symbol(Some("person")).unwrap())
}

pub(super) fn container_icon(info: crate::app::Container, theme: &Theme) -> El {
    icon(container_glyph(info.icon), 14.0)
        .color(theme.text_muted.mix(theme::accent_color(info.color), 0.45))
        .inert()
        .a11y_hidden()
}

const CHIP_HEIGHT: f32 = 20.0;
const CHIP_PADDING: f32 = 6.0;
const CHIP_RADIUS: f32 = 5.0;
const CHIP_FILL_ALPHA: f32 = 0.08;

pub(super) fn container_dot(color: elaris_core::appearance::AccentColor) -> El {
    el().size(space::S2, space::S2)
        .radius(space::S1)
        .fill(theme::accent_color(color))
        .a11y_hidden()
}

pub(super) fn container_chip(info: crate::app::Container, theme: &Theme) -> El {
    row()
        .center_y()
        .gap(space::S1)
        .h(CHIP_HEIGHT)
        .px(CHIP_PADDING)
        .min_w(space::S2 + 2.0 * CHIP_PADDING)
        .max_w(theme::ICON_BUTTON * 3.0 + 2.0 * CHIP_PADDING)
        .shrink()
        .radius(CHIP_RADIUS)
        .fill(theme.text.alpha(CHIP_FILL_ALPHA))
        .label(format!("{} container", info.label))
        .help(format!("{} container", info.label))
        .child(container_dot(info.color))
        .child(
            text(info.label.to_owned())
                .font(type_::LABEL)
                .color(theme.text)
                .single_line()
                .truncate()
                .min_w(0.0),
        )
}

pub(super) fn container_menu(state: &AppState, menu: Menu, source: CopySource, url: &str) -> Menu {
    if !state.has_spaces() || !crate::app::opens_in_containers(url) {
        return menu;
    }
    let active = state.browser.active_space();
    let current = source
        .tab()
        .and_then(|tab| state.browser.tab(tab))
        .map(|tab| (tab.profile(), tab.container_id()))
        .or_else(|| state.browser.space_container_key(active));
    let can_create = state
        .browser
        .profile_lease(state.browser.active_profile())
        .is_some();
    let containers = state.containers();
    let has_containers = can_create || containers.iter().any(|s| Some(s.key()) != current);
    if !has_containers {
        return menu;
    }

    // Measure before filtering. The tab and the Space can have different current containers.
    const NEW: &str = "New Container…";
    let width = containers
        .iter()
        .map(|s| s.label)
        .chain(can_create.then_some(NEW))
        .map(|label| elaris_ui::text::advance(label, type_::BODY))
        .fold(0.0, f32::max)
        .ceil()
        .min(theme::HORIZONTAL_TAB_MAX);
    let item = |name: &str| MenuItem::new(name).label_width(width);
    let new_tab = matches!(source, CopySource::NewTab);
    let mut choices = Submenu::new(if new_tab { "New Tab in" } else { "Open in" });
    let mut listed = false;
    for info in containers.into_iter().filter(|s| Some(s.key()) != current) {
        let (profile, container) = info.key();
        let url = url.to_owned();
        let symbol = container_glyph(info.icon);
        let glyph = icon(symbol, 14.0)
            .color(theme::accent_color(info.color))
            .a11y_hidden();
        choices = choices.item(
            item(info.label)
                .description("Use this container in the current Space")
                .icon(symbol)
                .lead(glyph)
                .on_select_tx(move |state: &mut AppState, tx| {
                    state.copy_address(source, &url, tx, |state, tx| {
                        state.open_in_container(profile, container, &url, tx);
                    })
                }),
        );
        listed = true;
    }
    if can_create {
        if listed {
            choices = choices.separator();
        }
        let url = url.to_owned();
        choices = choices.item(item(NEW).on_select_tx(move |state: &mut AppState, tx| {
            state.copy_address(source, &url, tx, |state, _| state.new_container(&url));
        }));
    }
    if new_tab && state.new_tab_menu_open() {
        menu.inline(choices)
    } else {
        menu.nested(choices)
    }
}
