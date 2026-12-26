// SPDX-License-Identifier: GPL-3.0-only

//! Context menus drawn by the platform. A menu built for a point shows as the system's own
//! menu where the platform has one (macOS), and as the in-window panel everywhere else.
//!
//! A view cannot open a menu, so [`Menu::build`](super::Menu::build) queues the request and
//! [`present`], which runs where a `Tx` is at hand, shows it. Choosing a row, or dismissing the
//! menu, runs the same handlers the in-window panel would, as long as the state still has that
//! menu open. The answer can arrive after the window has closed it, or opened another.

use elaris_ui::{PopupItem, PopupMenu, Tx};
use std::cell::{Cell, RefCell};

use super::item::Select;
use super::{Close, Current, Entry};
use crate::app::AppState;

/// Whether context menus are the platform's. The previewed Linux layout keeps the in-window
/// panel, and so do tests, which can inspect it, except inside [`queued`].
#[cfg(not(test))]
pub(crate) fn enabled() -> bool {
    cfg!(all(target_os = "macos", not(elaris_ui = "linux"))) && elaris_ui::popup_menu_supported()
}

#[cfg(test)]
pub(crate) fn enabled() -> bool {
    FORCED.get()
}

struct Request {
    at: (f32, f32),
    menu: PopupMenu,
    answer: Answer,
}

/// What a platform menu does once it closes.
struct Answer {
    /// What each row does, by the position its id names.
    picks: Vec<Option<Select>>,
    close: Option<Close>,
    current: Current,
}

impl Answer {
    /// Runs the row `picked` names, or the dismissal without one, then closes the menu unless the
    /// row already did. A menu the state no longer has open does neither.
    fn deliver(self, state: &mut AppState, picked: Option<&str>, tx: &mut Tx) {
        SHOWING.set(false);
        if !(self.current)(state) {
            if picked.is_some() {
                state.toasts.show(tx, "That menu has already closed");
            }
            // Nothing is queued while a menu shows, so one opened meanwhile still waits for a poll.
            tx.wake_after(std::time::Duration::ZERO);
            return;
        }
        // As a shortcut does: a tab that takes over after a close must not wait for an entrance.
        tx.instant();
        let select = picked
            .and_then(|id| id.parse::<usize>().ok())
            .and_then(|index| self.picks.get(index).cloned().flatten());
        if let Some(select) = select {
            select(state, tx);
        }
        // A pick ends the menu as it does in the window, and so does dismissing it. The row may
        // have opened another menu in its place.
        if (self.current)(state)
            && let Some(close) = self.close
        {
            close(state);
        }
    }
}

thread_local! {
    static PENDING: RefCell<Option<Request>> = const { RefCell::new(None) };
    /// The platform menu tracks the pointer until it closes, and the view draws meanwhile.
    static SHOWING: Cell<bool> = const { Cell::new(false) };
    /// Polls spent waiting for the view to queue the menu of an open context menu.
    static WAITS: Cell<u8> = const { Cell::new(0) };
}

/// How many polls wait for the view to queue a menu, in case it never does, such as for a tab
/// that is no longer shown.
const MAX_WAITS: u8 = 3;

/// Queues the menu for [`present`], unless one is already showing.
pub(super) fn request(entries: &[Entry], at: (f32, f32), close: Option<Close>, current: Current) {
    if SHOWING.get() {
        return;
    }
    let (menu, picks) = popup(entries);
    PENDING.set(Some(Request {
        at,
        menu,
        answer: Answer {
            picks,
            close,
            current,
        },
    }));
}

/// Shows the queued menu, unless `state` closed it since. Rows lead to their handlers; dismissing
/// the menu closes it.
///
/// A menu opens from state, and the view only queues it after this poll. `open` says one is
/// waiting, so the poll asks to run again once the view has drawn, rather than on the next input.
pub(crate) fn present(state: &AppState, tx: &mut Tx, open: bool) {
    let queued = PENDING.take();
    let Some(request) = queued.filter(|request| (request.answer.current)(state)) else {
        if !open {
            WAITS.set(0);
        } else if !SHOWING.get() && WAITS.get() < MAX_WAITS {
            WAITS.set(WAITS.get() + 1);
            tx.wake_after(std::time::Duration::ZERO);
        }
        return;
    };
    WAITS.set(0);
    SHOWING.set(true);
    let Request { at, menu, answer } = request;
    tx.popup_menu(
        menu,
        at,
        move |state: &mut AppState, picked, tx: &mut Tx| answer.deliver(state, picked, tx),
    );
}

#[cfg(test)]
thread_local! {
    static FORCED: Cell<bool> = const { Cell::new(false) };
}

/// A platform menu the view queued, which a test answers in the platform's place.
#[cfg(test)]
pub(crate) struct QueuedMenu {
    menu: PopupMenu,
    answer: Answer,
}

/// The menu `draw` queues for the platform. `draw` renders the window with a menu open, and must
/// not poll, which would show it.
#[cfg(test)]
pub(crate) fn queued(draw: impl FnOnce()) -> QueuedMenu {
    FORCED.set(true);
    draw();
    FORCED.set(false);
    let Request { menu, answer, .. } = PENDING.take().expect("the view queues a menu");
    QueuedMenu { menu, answer }
}

#[cfg(test)]
impl QueuedMenu {
    /// Chooses the row titled `title`, in a submenu too, or dismisses the menu without one.
    pub(crate) fn answer(self, state: &mut AppState, title: Option<&str>, tx: &mut Tx) {
        use elaris_ui::PopupEntry;
        fn id_of<'a>(menu: &'a PopupMenu, title: &str) -> Option<&'a str> {
            menu.entries().iter().find_map(|entry| match entry {
                PopupEntry::Item(row) if row.title() == title && row.is_enabled() => Some(row.id()),
                PopupEntry::Submenu { menu, .. } => id_of(menu, title),
                _ => None,
            })
        }
        let picked = title.map(|title| {
            id_of(&self.menu, title).unwrap_or_else(|| panic!("no {title} in {:?}", self.menu))
        });
        self.answer.deliver(state, picked, tx);
    }
}

/// The rows as a platform menu: each row's id is its position, which `picks` answers. Group
/// labels have no native form, so they show as disabled rows, and stray separators are dropped.
fn popup(entries: &[Entry]) -> (PopupMenu, Vec<Option<Select>>) {
    let mut menu = PopupMenu::new();
    let mut picks = Vec::with_capacity(entries.len());
    append_entries(entries, &mut menu, &mut picks);
    (menu, picks)
}

fn append_entries(entries: &[Entry], menu: &mut PopupMenu, picks: &mut Vec<Option<Select>>) {
    // A separator waits for the row after it, so none leads, trails or doubles.
    let mut separator_due = false;
    let mut after_row = false;
    for entry in entries {
        let row = match entry {
            Entry::Item(item) => {
                let row = item.popup_item(picks.len().to_string());
                picks.push(item.selection());
                Some(row)
            }
            Entry::Label(label, _) => {
                let row = PopupItem::new(picks.len().to_string(), label.clone()).enabled(false);
                picks.push(None);
                Some(row)
            }
            Entry::Submenu(nested) => {
                let mut submenu = PopupMenu::new();
                append_entries(nested.entries(), &mut submenu, picks);
                if std::mem::take(&mut separator_due) {
                    *menu = std::mem::take(menu).separator();
                }
                *menu = std::mem::take(menu).submenu(nested.title().to_owned(), submenu);
                after_row = true;
                continue;
            }
            Entry::Separator => {
                separator_due = after_row;
                continue;
            }
        };
        let Some(row) = row else { continue };
        if std::mem::take(&mut separator_due) {
            *menu = std::mem::take(menu).separator();
        }
        *menu = std::mem::take(menu).item(row);
        after_row = true;
    }
}

#[cfg(test)]
mod tests {
    use elaris_ui::PopupEntry;

    use super::*;
    use crate::ui::components::menu::MenuItem;

    fn item(label: &str) -> Entry {
        Entry::Item(Box::new(MenuItem::new(label).on_select(|_| {})))
    }

    #[test]
    fn rows_become_native_items_with_positional_ids() {
        let entries = [
            Entry::Separator,
            item("Open"),
            Entry::Separator,
            Entry::Separator,
            Entry::Label("Translate".into(), 0),
            Entry::Item(Box::new(MenuItem::new("Off").checked(true).disabled(true))),
            Entry::Separator,
        ];
        let (menu, picks) = popup(&entries);
        let rows: Vec<_> = menu
            .entries()
            .iter()
            .map(|entry| match entry {
                PopupEntry::Item(row) => Some((
                    row.id().to_owned(),
                    row.title().to_owned(),
                    row.is_enabled(),
                    row.is_checked(),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            rows,
            [
                Some(("0".into(), "Open".into(), true, false)),
                None,
                Some(("1".into(), "Translate".into(), false, false)),
                Some(("2".into(), "Off".into(), false, true)),
            ]
        );
        // Only an enabled row with a handler answers a pick.
        assert_eq!(
            picks.iter().map(Option::is_some).collect::<Vec<_>>(),
            [true, false, false]
        );
    }

    #[test]
    fn shortcut_binding_becomes_a_native_key_equivalent() {
        let entries = [Entry::Item(Box::new(
            MenuItem::new("Normal Reload").shortcut_of(crate::shortcuts::Shortcut::Reload),
        ))];
        let (menu, _) = popup(&entries);
        let Some(PopupEntry::Item(item)) = menu.entries().first() else {
            panic!("expected a reload item");
        };
        let expected: elaris_ui::Shortcut = "mod+r".parse().unwrap();
        assert_eq!(item.key_equivalent_shortcut(), Some(&expected));
    }

    #[test]
    fn semantic_icons_become_native_sf_symbols() {
        let entries = [Entry::Item(Box::new(
            MenuItem::new("Open in New Tab").icon(&crate::ui::icons::OPEN_TAB),
        ))];
        let (menu, _) = popup(&entries);
        let Some(PopupEntry::Item(item)) = menu.entries().first() else {
            panic!("expected an open item");
        };
        assert_eq!(
            item.symbol_name(),
            Some("rectangle.portrait.and.arrow.forward")
        );
    }

    #[test]
    fn hint_follows_the_native_title() {
        let entries = [Entry::Item(Box::new(
            MenuItem::new("Delete Folder").hint("2 tabs"),
        ))];
        let (menu, _) = popup(&entries);
        let Some(PopupEntry::Item(item)) = menu.entries().first() else {
            panic!("expected a delete item");
        };
        assert_eq!(item.title(), "Delete Folder (2 tabs)");
    }
}
