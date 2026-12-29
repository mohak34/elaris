// SPDX-License-Identifier: GPL-3.0-only

use elaris_core::profiles::ProfileInfo;
use elaris_ui::{Color, El, Icon, el, icon};

mod editor;
pub(super) use editor::view as editor;

use super::components::identity::{DISC_ALPHA, resolve};
use super::theme::{self, Theme};

use super::components::menu::{Menu, MenuItem, Submenu};
use crate::app::{AppState, CopySource};
use elaris_core::profiles::ContainerInfo;
use elaris_ui::{
    row, text,
    tok::{space, type_},
};

const CHIP_HEIGHT: f32 = 20.0;
const CHIP_PADDING: f32 = 6.0;
const CHIP_RADIUS: f32 = 5.0;
const CHIP_FILL_ALPHA: f32 = 0.08;

pub(super) fn container_dot(info: &ContainerInfo) -> El {
    sign_in_dot(info.color)
}

fn sign_in_dot(color: elaris_core::appearance::AccentColor) -> El {
    el().size(space::S2, space::S2)
        .radius(space::S1)
        .fill(theme::accent_color(color))
        .a11y_hidden()
}

/// The container's dot and name on a faint fill, for the end of the address field.
pub(super) fn container_chip(info: &ContainerInfo, theme: &Theme) -> El {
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
        .label(format!("{} container", info.name))
        .help(format!("{} container", info.name))
        .child(container_dot(info))
        .child(
            text(info.name.clone())
                .font(type_::LABEL)
                .color(theme.text)
                .single_line()
                .truncate()
                .min_w(0.0),
        )
}

pub(super) fn sign_in_menu(
    state: &AppState,
    mut menu: Menu,
    source: CopySource,
    url: &str,
) -> Menu {
    if !state.has_spaces() || !crate::app::opens_in_containers(url) {
        return menu;
    }
    let active = state.browser.active_space();
    let new_tab = matches!(source, CopySource::NewTab);
    let current = source
        .tab()
        .and_then(|tab| state.browser.tab(tab))
        .map(|tab| (tab.profile(), tab.container_id()))
        .or_else(|| state.browser.space_sign_in(active));
    let mut choices = Submenu::new(if new_tab {
        "New Tab as"
    } else {
        "Open Here as"
    });
    let mut has_choice = false;
    for sign_in in state.sign_ins() {
        let (profile, container) = (sign_in.profile, sign_in.container);
        if current == Some((profile, container)) {
            continue;
        }
        let url = url.to_owned();
        choices = choices.item(
            MenuItem::new(sign_in.label)
                .lead(sign_in_dot(sign_in.color))
                .on_select_tx(move |state: &mut AppState, tx| {
                    state.copy_address(source, &url, tx, |state, tx| {
                        state.open_in_container(profile, container, &url, tx);
                    })
                }),
        );
        has_choice = true;
    }
    if state
        .browser
        .profile_lease(state.browser.active_profile())
        .is_some()
    {
        if has_choice {
            choices = choices.separator();
        }
        let url = url.to_owned();
        choices = choices.item(MenuItem::new("New sign-in...").on_select_tx(
            move |state: &mut AppState, tx| {
                state.copy_address(source, &url, tx, |state, _| state.new_sign_in(&url));
            },
        ));
        has_choice = true;
    }
    if has_choice {
        menu = menu.nested(choices);
    }
    let spaces = state.browser.spaces();
    if spaces.len() > 1 {
        let mut destinations = Submenu::new(if new_tab {
            "New Tab in Space"
        } else {
            "Open in Space"
        });
        for space in spaces.all().iter().filter(|s| s.id != active) {
            let id = space.id;
            let url = url.to_owned();
            destinations = destinations.item(MenuItem::new(space.name.clone()).on_select_tx(
                move |state: &mut AppState, tx| {
                    state.copy_address(source, &url, tx, |state, tx| {
                        state.open_in_space(id, &url, tx)
                    });
                },
            ));
        }
        menu = menu.nested(destinations);
    }
    menu
}

/// A badge's diameter in the sidebar and the profile menu, its glyph, and the dot that marks a
/// profile with an open window.
const BADGE: f32 = 20.0;
const BADGE_GLYPH: f32 = 12.0;
const OPEN_DOT: f32 = 6.0;
/// What a profile is shown as.
#[derive(Clone, Copy)]
struct Look {
    icon: &'static Icon,
}

fn look_of(profile: &ProfileInfo) -> Look {
    let look = resolve(profile.icon.as_deref());
    Look {
        icon: look.icon.unwrap_or(&super::icons::PERSON),
    }
}

/// A round badge of the profile's glyph on a tint of its colour. `open` adds a small dot for a
/// profile that has a window open. Hidden from assistive technology: the name beside it, or the
/// row's own label, carries the meaning.
pub(super) fn badge(profile: &ProfileInfo, open: bool, theme: &Theme, reduced: bool) -> El {
    disc(profile, open, theme, reduced, BADGE)
}

pub(super) fn disc(
    profile: &ProfileInfo,
    open: bool,
    theme: &Theme,
    reduced: bool,
    size: f32,
) -> El {
    let look = look_of(profile);
    let color = theme.icon;
    let mut badge = el()
        .key(format!("profile-badge-{}", profile.id.raw()))
        .size(size, size)
        .radius(size / 2.0)
        .fill(Color {
            a: DISC_ALPHA,
            ..color
        })
        .center()
        .a11y_hidden()
        .child(
            icon(look.icon, size * BADGE_GLYPH / BADGE)
                .key(format!(
                    "glyph-{}",
                    profile.icon.as_deref().unwrap_or("person")
                ))
                .transition(theme::glyph_morph(reduced))
                .animated_changes()
                .color(color),
        );
    if open {
        badge = badge.child(
            el().key("profile-open-dot")
                .absolute(size - OPEN_DOT, size - OPEN_DOT)
                .size(OPEN_DOT, OPEN_DOT)
                .radius(OPEN_DOT / 2.0)
                .fill(color)
                .border(1.0, theme.window),
        );
    }
    badge
}
