// SPDX-License-Identifier: GPL-3.0-only

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use elaris_ui::{Align, Cx, El, LiveText, ScrollPos, Side, icon, row, text};

use super::columns::{Columns, REGULAR};
use super::{CONTENT, SCROLL, key};
use crate::app::AppState;
use crate::tab::{FolderId, Tab, TabId, TabSection};
use crate::ui::components::controls::icon_button_frame;
use crate::ui::components::menu::{Menu, MenuItem};
use crate::ui::sidebar::hover;
use crate::ui::sidebar::tabs::{folder_key, tab_icon};
use crate::ui::theme::{self, Theme};
use crate::ui::{icons, viewport};

struct Span {
    id: TabId,
    left: f32,
    right: f32,
}

fn hidden(spans: &[Span], offset: f32, width: f32) -> impl Iterator<Item = TabId> {
    spans
        .iter()
        .filter(move |tab| tab.left < offset - 0.5 || tab.right > offset + width + 0.5)
        .map(|tab| tab.id)
}

pub(super) fn view(
    state: &AppState,
    cx: &Cx<AppState>,
    theme: &Theme,
    overlays: &mut Vec<El>,
    covering: &HashMap<TabId, FolderId>,
    columns: Option<&Columns>,
) -> (El, impl Fn(ScrollPos) + use<>) {
    let tabs = state.browser.shown_tabs();
    let start = cx.layout_with(CONTENT, |[x, ..]| x).unwrap_or_default();
    let columns = columns.zip(cx.layout_with(REGULAR, |[x, ..]| x));
    let mut spans = Vec::with_capacity(tabs.len());
    for tab in tabs {
        let id = tab.id();
        let bounds = columns.and_then(|(cols, x)| cols.span(id, x)).or_else(|| {
            let target = covering
                .get(&id)
                .copied()
                .map(folder_key)
                .unwrap_or_else(|| key(id));
            cx.layout_with(&target, |[x, _, w, _]| [x, w])
        });
        if let Some([x, w]) = bounds {
            spans.push(Span {
                id,
                left: x - start,
                right: x + w - start,
            });
        }
    }
    let spans = Rc::new(spans);
    let open = state.sidebar.overflow_menu_open;
    let badge = LiveText::new("");
    let trigger = icon_button_frame("tab-overflow", "Hidden tabs", theme::ICON_BUTTON, theme)
        .w(theme::ICON_BUTTON + theme::ROW_HEIGHT)
        .child(
            row()
                .center_y()
                .gap(theme::TAB_GAP)
                .child(
                    text(format!("+{}", tabs.len()))
                        .key("tab-overflow-count")
                        .live_text(&badge)
                        .single_line()
                        .align(Align::End)
                        .font(elaris_ui::tok::type_::LABEL)
                        .color(theme.text),
                )
                .child(icon(&icons::CHEVRON_DOWN, theme::ICON).color(theme.text_muted)),
        )
        .on_press(|state: &mut AppState| {
            state.sidebar.overflow_menu_open = !state.sidebar.overflow_menu_open;
            hover::dismiss(state);
        });
    let mut menu = Menu::new("tab-overflow")
        .trigger(trigger)
        .placement(Side::Bottom, Align::End)
        .min_width(theme::HORIZONTAL_TAB_MAX)
        .open(open)
        .on_close(|state: &mut AppState| state.sidebar.overflow_menu_open = false);
    if open {
        let [left, width] = cx
            .window_layout_with(SCROLL, |[x, _, w, _]| [x, w])
            .unwrap_or_default();
        let entries = spans.clone();
        let entries = cx
            .window_layout_with(CONTENT, move |[x, ..]| {
                hidden(&entries, left - x, width).collect::<Vec<_>>()
            })
            .unwrap_or_default();
        menu = populate(menu, state, theme, entries);
    }
    let count = Cell::new(0);
    let update = move |position: ScrollPos| {
        let next = hidden(&spans, position.offset[0], position.viewport[0]).count();
        if count.replace(next) != next {
            badge.set(if next == 0 {
                String::new()
            } else {
                format!("+{next}")
            });
        }
    };
    (menu.build(state, theme, overlays), update)
}

fn populate(mut menu: Menu, state: &AppState, theme: &Theme, entries: Vec<TabId>) -> Menu {
    let active = state.browser.active_tab().map(Tab::id);
    // The folders the last listed tab sat in, outermost first.
    let mut path: Vec<FolderId> = Vec::new();
    for tab in entries.into_iter().filter_map(|id| state.browser.tab(id)) {
        let id = tab.id();
        let folders = match tab.folder() {
            Some(folder) if tab.section() != TabSection::Favourite => {
                let mut folders = state.browser.folder_ancestors(folder);
                folders.reverse();
                folders.push(folder);
                folders
            }
            _ => Vec::new(),
        };
        let shared = path
            .iter()
            .zip(&folders)
            .take_while(|(was, now)| was == now)
            .count();
        if folders.len() == shared && path.len() > shared && shared == 0 {
            menu = menu.separator();
        }
        for (level, folder) in folders.iter().enumerate().skip(shared) {
            if let Some(found) = state.browser.folder(*folder) {
                menu = menu.nested_label(found.name.clone(), level);
            }
        }
        let depth = folders.len();
        path = folders;
        menu = menu.item(
            MenuItem::new(tab.label())
                .lead(tab_icon(state, tab, active == Some(id), theme::ICON, theme))
                .checked(active == Some(id))
                .indent(depth)
                .on_select_tx(move |state: &mut AppState, tx| {
                    state.sidebar.overflow_menu_open = false;
                    state.activate(id);
                    tx.focus(viewport::focus_key(&state.browser), false);
                }),
        );
    }
    menu
}
