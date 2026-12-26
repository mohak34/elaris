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
    el().size(space::S2, space::S2)
        .radius(space::S1)
        .fill(theme::accent_color(info.color))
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

pub(super) fn container_menu(state: &AppState, menu: Menu, source: CopySource, url: &str) -> Menu {
    use elaris_core::context::ContainerId;
    let page = source.tab().and_then(|tab| state.browser.tab(tab));
    let profile = page.map_or_else(|| state.browser.active_profile(), crate::tab::Tab::profile);
    if state.browser.private
        || state.is_mini()
        || state.browser.profile_lease(profile).is_none()
        || !crate::app::opens_in_containers(url)
    {
        return menu;
    }
    let mut choices = Submenu::new(if page.is_some() {
        "Open in Container"
    } else {
        "New Tab in Container"
    });
    let current = page.map(crate::tab::Tab::container_id);
    let item = |id, name: &str| {
        let url = url.to_owned();
        MenuItem::new(name)
            .checked(current == Some(id))
            .disabled(current == Some(id))
            .on_select_tx(move |state: &mut AppState, tx| {
                state.copy_address(source, &url, tx, |state, tx| {
                    state.open_in_container(profile, id, &url, tx)
                })
            })
    };
    choices = choices.item(item(ContainerId::DEFAULT, "Default"));
    if let Ok(entries) = state.containers_of(profile) {
        for info in entries {
            choices = choices.item(item(info.id, &info.name).lead(container_dot(info)));
        }
    }
    menu.nested(
        choices
            .separator()
            .item(
                MenuItem::new("New Container…").on_select(move |state: &mut AppState| {
                    state.dismiss_context_menu();
                    state.dismiss_page_menu();
                    state.edit_container(profile);
                }),
            ),
    )
}

/// "Open in Profile" for `url`, the address of the tab `source` names or of a link on it: every
/// profile that can open, with the session that tab already uses checked. Left out for anything
/// but a web address without sign-in details, and where there is no choice of profile.
pub(super) fn profile_menu(state: &AppState, menu: Menu, source: CopySource, url: &str) -> Menu {
    let Some(page) = source.tab().and_then(|tab| state.browser.tab(tab)) else {
        return menu;
    };
    if !state.offers_new_tab_profiles() || crate::browser::web_address(url).is_none() {
        return menu;
    }
    let tab = page.id();
    let profiles = state.openable_profiles().map(|profile| {
        let id = profile.id;
        let current = id == page.profile() && page.container().is_none();
        let url = url.to_owned();
        MenuItem::new(profile.name.clone())
            .checked(current)
            .disabled(current)
            .on_select_tx(move |state: &mut AppState, tx| {
                state.copy_address(source, &url, tx, |state, tx| {
                    state.open_in_profile(tab, id, &url, tx)
                })
            })
    });
    menu.nested(Submenu::new("Open in Profile").items(profiles))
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
