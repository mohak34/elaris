// SPDX-License-Identifier: GPL-3.0-only

//! The Spaces section of General: every Space, where Elaris starts, and the sign-ins no Space uses.

use elaris_core::context::{ContainerId, ProfileId};
use elaris_session::spaces::Space;
use elaris_ui::tok::{space, type_};
use elaris_ui::{El, col, row, text};
use elaris_ui_kit::{Button, ButtonVariant};

use crate::app::space_actions::SpaceData;
use crate::app::{AppState, SignIn};
use crate::ui::components::widgets::actions;
use crate::ui::components::{
    controls,
    menu::{Dropdown, Menu, MenuItem},
};
use crate::ui::internal::PageContext;
use crate::ui::{icons, profiles, spaces, theme};

use super::captioned_section;
use super::entry::Entry;

pub(super) static SPACES: Entry = Entry::new(
    "spaces",
    "Spaces",
    "Keep tabs for different parts of your life apart. Each Space can share sign-ins with another Space or have its own.",
)
.keywords(&[
    "accounts",
    "people",
    "users",
    "switch",
    "work",
    "personal",
    "profiles",
    "containers",
    "logins",
    "site data",
    "new space",
    "edit",
    "delete",
])
.when(AppState::has_spaces);

pub(super) static START_IN: Entry = Entry::new(
    "start-in",
    "Start in",
    "Opens at startup and in new windows.",
)
.keywords(&["launch", "default space", "last used", "new window"])
.when(AppState::has_spaces);

pub(super) static SHARE_SETTINGS: Entry = Entry::new(
    "share-settings",
    "Share settings",
    "Choose which settings to share with Spaces that use Separate everything.",
)
.keywords(&[
    "sync",
    "same",
    "all profiles",
    "appearance",
    "tabs",
    "search",
    "shortcuts",
])
.when(|state| {
    state.can_share_settings()
        && state
            .browser
            .spaces()
            .all()
            .iter()
            .any(|space| space.profile != ProfileId::DEFAULT.raw())
});

pub(super) static OTHER_SIGN_INS: Entry = Entry::new(
    "other-sign-ins",
    "Other sign-ins",
    "Sign-ins that no Space uses for new tabs.",
)
.keywords(&[
    "accounts",
    "site data",
    "logins",
    "profiles",
    "containers",
    "make a space",
    "delete",
])
.when(|state| state.has_spaces() && state.sign_ins().iter().any(|s| s.space.is_none()));

pub(super) fn section(cx: &mut PageContext) -> El {
    let create = Button::new("New Space")
        .icon(&icons::PLUS)
        .disabled(!cx.state.can_add_space())
        .on_press_tx(|state: &mut AppState, tx| state.open_space_editor(None, tx))
        .build(&cx.kit)
        .key("space-create");
    let mut rows = Vec::new();
    if cx.state.sign_in_editor.is_none()
        && let Some(error) = &cx.state.profile_error
    {
        rows.push(alert(cx, error.clone()));
    }
    for profile in cx.state.openable_profiles() {
        if let Err(error) = cx.state.containers_of(profile.id) {
            rows.push(alert(cx, format!("Could not read sign-ins: {error}")));
        }
    }
    for space in cx.state.browser.spaces().all() {
        rows.push(space_row(cx, space));
    }
    if (START_IN.visible)(cx.state) {
        let mut choices = vec![(None, "Last used".to_owned())];
        choices.extend(
            cx.state
                .start_space_choices()
                .map(|space| (Some(space.id), space.name.clone())),
        );
        let select = Dropdown::setting("settings-start-in", START_IN.title)
            .width(super::shell::control_width(cx))
            .current(cx.state.start_space())
            .options(choices)
            .on_choose(AppState::set_start_space)
            .build(cx.state, cx.theme, cx.overlays);
        rows.push(super::row::setting(cx, &START_IN, select));
    }
    if (SHARE_SETTINGS.visible)(cx.state) {
        rows.push(super::sharing::row(cx));
    }
    let extras: Vec<_> = cx
        .state
        .sign_ins()
        .into_iter()
        .filter(|sign_in| sign_in.space.is_none())
        .collect();
    if !extras.is_empty() {
        let heading = col()
            .w_full()
            .child(
                text(OTHER_SIGN_INS.title)
                    .role("heading")
                    .font(type_::TITLE)
                    .color(cx.theme.text),
            )
            .child(
                text(OTHER_SIGN_INS.description)
                    .font(type_::BODY)
                    .color(cx.theme.text_muted)
                    .wrap(),
            );
        rows.push(super::row::marked(cx, OTHER_SIGN_INS.key(), heading));
        rows.extend(extras.into_iter().map(|sign_in| sign_in_row(cx, sign_in)));
    }
    captioned_section(cx, SPACES.title, &SPACES, None, Some(create), rows)
}

fn alert(cx: &PageContext, error: String) -> El {
    text(error)
        .role("alert")
        .font(type_::BODY)
        .color(cx.theme.danger)
        .wrap()
}

fn name(cx: &PageContext, name: &str) -> El {
    text(name.to_owned())
        .font(type_::BODY)
        .color(cx.theme.text)
        .single_line()
        .truncate()
        .min_w(0.0)
}

fn space_row(cx: &mut PageContext, space: &Space) -> El {
    let id = space.id;
    let spaces = cx.state.browser.spaces();
    let only = spaces.len() == 1;
    let sharing = (!only).then(|| match cx.state.space_data(id) {
        (SpaceData::Share, with) => format!(
            "Shares sign-ins with {}",
            spaces.get(with).map_or("another Space", |s| &s.name)
        ),
        (SpaceData::SignIns, _) => "Separate sign-ins".into(),
        (SpaceData::Everything, _) => "Separate everything".into(),
    });
    let key = format!("space-row-{}-actions", id.raw());
    let trigger = controls::icon_button(
        &key,
        &format!("Actions for {}", space.name),
        &icons::MORE,
        theme::ICON_BUTTON,
        cx.theme,
    )
    .on_press_tx({
        let first = format!("{key}-menu-item0");
        move |state: &mut AppState, tx| {
            state.space_actions_menu = Some(id);
            tx.focus_when_shown(first.clone(), true);
        }
    });
    let menu = Menu::new(format!("{key}-menu"))
        .trigger(trigger)
        .focus_return(key)
        .placement(elaris_ui::Side::Bottom, elaris_ui::Align::End)
        .open(cx.state.space_actions_menu == Some(id))
        .on_close(|state: &mut AppState| state.space_actions_menu = None)
        .item(
            MenuItem::new("Edit Space…").on_select_tx(move |state: &mut AppState, tx| {
                state.space_actions_menu = None;
                state.open_space_editor(Some(id), tx);
            }),
        )
        .item(
            MenuItem::new("Open in New Window").on_select_tx(move |state: &mut AppState, tx| {
                state.space_actions_menu = None;
                state.open_space_window(id, tx);
            }),
        )
        .separator()
        .item(MenuItem::new("Delete Space…").disabled(only).on_select_tx(
            move |state: &mut AppState, tx| {
                state.space_actions_menu = None;
                state.open_space_editor(Some(id), tx);
                state.ask_delete_space(tx);
            },
        ))
        .build(cx.state, cx.theme, cx.overlays);
    let muted = |label: String| {
        text(label)
            .font(type_::LABEL)
            .color(cx.theme.text_muted)
            .single_line()
            .truncate()
            .min_w(0.0)
    };
    let current = id == cx.state.browser.active_space();
    row()
        .key(format!("space-row-{}", id.raw()))
        .w_full()
        .center_y()
        .gap(space::S2)
        .child(
            row()
                .size(theme::MENU_ICON, theme::MENU_ICON)
                .center()
                .a11y_hidden()
                .child(spaces::mark(space.icon.as_deref(), cx.theme.icon)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(name(cx, &space.name))
                .children(sharing.map(muted)),
        )
        .children(current.then(|| muted("This Space".into())))
        .child(menu)
}

fn sign_in_row(cx: &PageContext, sign_in: SignIn) -> El {
    let SignIn {
        profile, container, ..
    } = sign_in;
    let id = format!("sign-in-{}-{}", profile.raw(), container.raw());
    let line = row()
        .w_full()
        .center_y()
        .gap(space::S2)
        .flex_wrap()
        .child(profiles::sign_in_dot(sign_in.color))
        .child(name(cx, sign_in.label).grow(1.0));
    if cx.state.sign_in_delete == Some((profile, container)) {
        return col()
            .key(id)
            .w_full()
            .gap(space::S2)
            .child(line)
            .child(delete_confirmation(cx, sign_in));
    }
    let original = (profile, container) == (ProfileId::DEFAULT, ContainerId::DEFAULT);
    let delete = (!original).then(|| {
        Button::new("Delete…")
            .variant(ButtonVariant::Neutral)
            .on_press_tx(move |state: &mut AppState, tx| {
                state.profile_error = None;
                state.sign_in_delete = Some((profile, container));
                tx.focus_when_shown("sign-in-delete-cancel", true);
            })
            .build(&cx.kit)
            .key(format!("{id}-delete"))
            .label(format!("Delete {} sign-in", sign_in.label))
    });
    line.key(id.clone())
        .child(
            Button::new("Make a Space")
                .variant(ButtonVariant::Neutral)
                .disabled(!cx.state.can_add_space())
                .on_press_tx(move |state: &mut AppState, tx| {
                    state.make_space(profile, container, tx)
                })
                .build(&cx.kit)
                .key(format!("{id}-make-space"))
                .label(format!("Make a Space from {}", sign_in.label)),
        )
        .children(delete)
}

/// Says what deleting removes, and what it does not, before it can happen.
fn delete_confirmation(cx: &PageContext, sign_in: SignIn) -> El {
    let data = if sign_in.container == ContainerId::DEFAULT {
        "sign-ins, history, bookmarks and settings"
    } else {
        "sign-ins"
    };
    col()
        .w_full()
        .gap(space::S2)
        .child(
            text(format!(
                "Delete “{}”? Its {data} are erased. Downloaded files and passkeys stay.",
                sign_in.label
            ))
            .font(type_::BODY)
            .color(cx.theme.text)
            .wrap(),
        )
        .child(
            actions([
                Button::new("Erase sign-ins")
                    .variant(ButtonVariant::Danger)
                    .on_press_tx(AppState::delete_sign_in)
                    .build(&cx.kit)
                    .key("sign-in-delete-confirm"),
                Button::new("Cancel")
                    .variant(ButtonVariant::Neutral)
                    .on_press(|state: &mut AppState| state.sign_in_delete = None)
                    .build(&cx.kit)
                    .key("sign-in-delete-cancel"),
            ])
            .flex_wrap(),
        )
}
