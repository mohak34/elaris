// SPDX-License-Identifier: GPL-3.0-only

use elaris_ui::{Env, Mods, PhysicalInput, Runtime};

use super::*;
use crate::ui::{horizontal_tabs, theme};
use elaris_core::settings::TabLayout;

/// A window with a tab for each letter of `pinned`, then of `regular`, showing the first regular
/// one.
struct Tabs {
    runtime: Runtime<AppState>,
    ids: Vec<(char, TabId)>,
}

impl Tabs {
    fn new(
        pinned: &str,
        regular: &str,
        arrange: impl FnOnce(&mut AppState, &dyn Fn(char) -> TabId),
    ) -> Self {
        let mut names = regular.chars().chain(pinned.chars());
        let first = names.next().unwrap();
        let mut state = AppState::new(Some(&format!("{first}.example")));
        let mut ids = vec![(first, state.browser.active_tab().unwrap().id())];
        for name in names {
            let id = state.browser.open_tab(&format!("{name}.example")).unwrap();
            ids.push((name, id));
        }
        let lookup = |name: char| ids.iter().find(|(other, _)| *other == name).unwrap().1;
        for (index, name) in pinned.chars().enumerate() {
            state
                .browser
                .move_tab_to(lookup(name), TabSection::Pinned, index)
                .unwrap();
        }
        state.activate(lookup(first));
        arrange(&mut state, &lookup);
        let mut runtime =
            Runtime::new(state, crate::ui::view, (960.0, 760.0), Env::new(false, 1.0));
        runtime.on_key = Some(crate::shortcuts::on_key);
        settle(&mut runtime);
        Self { runtime, ids }
    }

    fn id(&self, name: char) -> TabId {
        self.ids.iter().find(|(other, _)| *other == name).unwrap().1
    }

    fn section(&self, section: TabSection) -> String {
        self.runtime
            .state
            .browser
            .section_tabs(section)
            .map(|tab| self.ids.iter().find(|(_, id)| *id == tab.id()).unwrap().0)
            .collect()
    }

    /// The pinned tabs, then the regular ones.
    fn order(&self) -> [String; 2] {
        [TabSection::Pinned, TabSection::Regular].map(|section| self.section(section))
    }

    fn select(&mut self, names: &str) {
        self.runtime.state.tab_selection = names.chars().map(|name| self.id(name)).collect();
    }

    fn selects(&self, names: &str) -> bool {
        let selection = &self.runtime.state.tab_selection;
        selection.len() == names.len()
            && names.chars().all(|name| selection.contains(&self.id(name)))
    }

    /// Where the line marking the drop shows, if it does.
    fn line(&self) -> Option<[f32; 4]> {
        self.find("tab-drop-line")
    }

    fn horizontal(&self) -> bool {
        self.runtime.state.settings.tab_layout == TabLayout::Horizontal
    }

    fn key(&self, name: char) -> String {
        let id = self.id(name);
        if self.horizontal() {
            horizontal_tabs::key(id)
        } else {
            format!("tab-{}", id.raw())
        }
    }

    fn find(&self, key: &str) -> Option<[f32; 4]> {
        self.runtime
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key) && !element.exiting)
            .map(|element| element.rect)
    }

    fn rect(&self, key: &str) -> [f32; 4] {
        self.find(key).unwrap_or_else(|| panic!("missing {key}"))
    }

    fn center(&self, key: &str) -> [f32; 2] {
        let [x, y, w, h] = self.rect(key);
        [x + w / 2.0, y + h / 2.0]
    }

    /// How far down each row's middle is. A pressed row shrinks around it, so it stays put.
    fn middles(&self, names: &str) -> Vec<f32> {
        names
            .chars()
            .map(|name| self.center(&self.key(name))[1])
            .collect()
    }

    fn assert_middles(&self, names: &str, expected: &[f32], case: &str) {
        let middles = self.middles(names);
        assert!(
            middles.len() == expected.len()
                && middles
                    .iter()
                    .zip(expected)
                    .all(|(now, was)| (now - was).abs() < 0.1),
            "{case}: rows {names} are at {middles:?}, not {expected:?}"
        );
    }

    fn click(&mut self, name: char, mods: Mods) {
        let [x, y] = self.center(&self.key(name));
        self.runtime.physical_input(PhysicalInput::Modifiers(mods));
        self.runtime.frame(0.0);
        self.runtime.pointer_move(x, y);
        self.runtime.pointer_down(x, y);
        self.runtime.pointer_up(x, y);
        self.runtime.frame(0.0);
        self.runtime
            .physical_input(PhysicalInput::Modifiers(Mods::default()));
        settle(&mut self.runtime);
    }

    fn press(&mut self, name: char) {
        let [x, y] = self.center(&self.key(name));
        self.runtime.pointer_move(x, y);
        self.runtime.pointer_down(x, y);
        self.runtime.frame(0.0);
    }

    fn drag_to(&mut self, [x, y]: [f32; 2]) {
        self.runtime.pointer_move(x, y);
        self.runtime.frame(1.0 / 60.0);
        assert!(self.runtime.state.tab_drag.is_dragging());
    }

    /// Rests the pointer at one place for a second.
    fn hold(&mut self, at: [f32; 2]) {
        for _ in 0..60 {
            self.drag_to(at);
        }
    }

    /// Rests on the far end of `name`'s row, past any room the drag opens above the lists, and
    /// returns where the pointer ends up.
    fn hold_past(&mut self, name: char) -> [f32; 2] {
        let mut at = [0.0; 2];
        for _ in 0..60 {
            let [x, y, w, h] = self.rect(&self.key(name));
            at = if self.horizontal() {
                [x + w * 0.75, y + h / 2.0]
            } else {
                [x + w / 2.0, y + h * 0.75]
            };
            self.drag_to(at);
        }
        at
    }

    fn drop_past(&mut self, name: char) {
        let at = self.hold_past(name);
        self.release(at);
    }

    fn release(&mut self, [x, y]: [f32; 2]) {
        self.runtime.pointer_up(x, y);
        settle(&mut self.runtime);
        settle(&mut self.runtime);
        assert!(!self.runtime.state.tab_drag.is_dragging());
    }
}

fn command() -> Mods {
    Mods {
        cmd: true,
        ctrl: !cfg!(target_os = "macos"),
        logo: cfg!(target_os = "macos"),
        ..Mods::default()
    }
}

/// A point over the page, where no tab list takes a drop.
const PAGE: [f32; 2] = [480.0, 400.0];

#[test]
fn separately_selected_tabs_gather_in_order_where_the_line_shows() {
    for pressed in ['A', 'C', 'E'] {
        let mut tabs = Tabs::new("P", "ABCDEFG", |_, _| {});
        tabs.click('C', command());
        tabs.click('E', command());
        assert!(tabs.selects("ACE"));
        let rows = tabs.middles("ABCDEFG");

        tabs.press(pressed);
        let [x, y] = tabs.center(&tabs.key('F'));
        for step in [-8.0, 8.0] {
            tabs.drag_to([x, y + step]);
            tabs.assert_middles("ABCDEFG", &rows, &format!("pressed {pressed}"));
            assert_eq!(tabs.order(), ["P", "ABCDEFG"], "pressed {pressed}");
            let next = if step < 0.0 { 'F' } else { 'G' };
            let [_, line, _, h] = tabs.line().expect("a line marks the drop");
            let gap = tabs.rect(&tabs.key(next))[1] - theme::TAB_GAP / 2.0;
            assert!(
                (line + h / 2.0 - gap).abs() < 0.6,
                "pressed {pressed}: the line is at {line}, not {gap}"
            );
        }

        tabs.runtime.pointer_up(x, y + 8.0);
        tabs.runtime.frame(1.0 / 60.0);
        assert_eq!(tabs.order(), ["P", "BDFACEG"], "pressed {pressed}");
        tabs.assert_middles("BDFACEG", &rows, "dropped at once");
        assert_eq!(tabs.line(), None);
        assert_eq!(tabs.find("tab-drag-visual"), None);
    }
}

#[test]
fn a_selection_across_sections_moves_to_the_one_it_drops_in() {
    let mut tabs = Tabs::new("PQR", "XYZ", |_, _| {});
    tabs.select("QRY");
    tabs.press('R');
    tabs.drop_past('X');
    assert_eq!(tabs.order(), ["P", "XQRYZ"]);

    tabs.select("QY");
    tabs.press('Y');
    tabs.drop_past('P');
    assert_eq!(tabs.order(), ["PQY", "XRZ"]);
}

#[test]
fn every_pinned_tab_can_leave_together() {
    let mut tabs = Tabs::new("PQR", "XY", |_, _| {});
    tabs.select("PQR");
    tabs.press('Q');
    tabs.drop_past('X');
    assert_eq!(tabs.order(), ["", "XPQRY"]);
}

#[test]
fn a_selected_split_moves_whole_whichever_row_is_held() {
    for pressed in ['A', 'D'] {
        let mut tabs = Tabs::new("P", "ABCDE", |state, id| {
            state.place_split_tab(id('B'), 1);
            state.activate(id('A'));
        });
        tabs.select("AD");
        tabs.press(pressed);
        tabs.drop_past('P');
        assert_eq!(tabs.order(), ["PABD", "CE"], "pressed {pressed}");
        let pair = [tabs.id('A'), tabs.id('B')];
        assert_eq!(
            crate::ui::split_tabs::members(&tabs.runtime.state, TabSection::Pinned, pair[1]),
            Some(pair.to_vec())
        );
    }
}

#[test]
fn a_selection_dropped_on_a_favourite_or_a_pinned_tile_keeps_its_order() {
    let mut tabs = Tabs::new("", "FABCD", |state, id| {
        state
            .browser
            .move_tab_to(id('F'), TabSection::Favourite, 0)
            .unwrap();
        state.activate(id('D'));
    });
    tabs.select("ABC");
    let at = tabs.center(&format!("favourite-{}", tabs.id('F').raw()));
    tabs.press('B');
    tabs.drag_to(at);
    let [_, _, w, h] = tabs.line().expect("a line marks the drop");
    assert!(w < h, "the line stands beside the tile");
    tabs.release(at);
    let favourites = tabs.section(TabSection::Favourite);
    assert!(
        favourites.contains("ABC") && favourites.len() == 4,
        "{favourites}"
    );
    assert_eq!(tabs.order(), ["", "D"]);

    let mut tabs = Tabs::new("PQR", "ABCDEF", |state, _| state.set_pinned_tabs_grid(true));
    tabs.select("BDF");
    let at = tabs.center(&tabs.key('Q'));
    tabs.press('D');
    tabs.drag_to(at);
    tabs.release(at);
    let [pinned, regular] = tabs.order();
    assert!(pinned.contains("BDF") && pinned.len() == 6, "{pinned}");
    assert_eq!(regular, "ACE");
}

#[test]
fn a_selection_drops_into_a_folder_whole() {
    let mut folder = None;
    let mut tabs = Tabs::new("", "ABCDEF", |state, id| {
        folder = state.browser.create_folder(&[id('D'), id('E')], "Work");
    });
    tabs.select("AB");
    tabs.press('A');
    tabs.drop_past('D');
    assert_eq!(tabs.order(), ["", "CDABEF"]);
    for name in ['A', 'B', 'D'] {
        let tab = tabs.runtime.state.browser.tab(tabs.id(name)).unwrap();
        assert!(folder.is_some() && tab.folder() == folder, "{name}");
    }
}

/// However the pointer gets there, a folder's row lights up and takes the drop where it shows, with
/// no line next to it.
#[test]
fn a_selection_drops_on_a_folder_row_where_it_shows() {
    let cases = [
        // Whether the folder starts closed, how far down its row the pointer rests, or on B's row,
        // the order after the drop, the folder's tabs and whether it is closed then.
        (true, None, "ABCDEF", "DE", true),
        (false, None, "ABCDEF", "DE", false),
        (true, Some(0.5), "ABCDEF", "ABCDE", false),
        (false, Some(0.5), "ABCDEF", "ABCDE", false),
        (true, Some(0.9), "DEABCF", "DE", true),
    ];
    for (closed, on_row, order, inside, closed_after) in cases {
        for steps in [1, 30] {
            let case = format!("closed {closed}, row {on_row:?}, {steps} steps");
            let mut folder = None;
            let mut tabs = Tabs::new("P", "ABCDEF", |state, id| {
                folder = state.browser.create_folder(&[id('D'), id('E')], "Work");
                state.browser.set_folder_collapsed(folder.unwrap(), closed);
            });
            tabs.runtime.poll = Some(crate::app::poll);
            let row = format!("folder-{}", folder.unwrap().raw());
            tabs.select("ABC");
            tabs.press('A');
            let [x, from] = tabs.center(&tabs.key('A'));
            let x = x + 30.0;
            let to = on_row.map_or(tabs.center(&tabs.key('B'))[1], |down| {
                let [_, y, _, h] = tabs.rect(&row);
                y + h * down
            });
            tabs.drag_to([x, from]);
            for step in 1..=steps {
                tabs.drag_to([x, from + (to - from) * step as f32 / steps as f32]);
            }
            if closed {
                let lit = folder.filter(|_| on_row == Some(0.5));
                assert_eq!(tabs.runtime.state.tab_drag.drop_header(), lit, "{case}");
            }

            tabs.hold([x, to]);
            let places = |tabs: &Tabs| [tabs.rect(&row)[1], tabs.middles("F")[0]];
            let shown = places(&tabs);
            for _ in 0..30 {
                tabs.drag_to([x, to]);
                let now = places(&tabs);
                assert!(
                    now.iter()
                        .zip(&shown)
                        .all(|(now, was)| (now - was).abs() < 0.1),
                    "{case}: the rows moved from {shown:?} to {now:?} under a still pointer"
                );
            }
            assert_eq!(tabs.line().is_none(), on_row == Some(0.5), "{case}");

            tabs.release([x, to]);
            assert_eq!(tabs.order(), ["P", order], "{case}");
            let browser = &tabs.runtime.state.browser;
            let held: String = "ABCDEF"
                .chars()
                .filter(|name| browser.tab(tabs.id(*name)).unwrap().folder() == folder)
                .collect();
            assert_eq!(held, inside, "{case}");
            let folder = browser.folder(folder.unwrap()).unwrap();
            assert_eq!(folder.collapsed, closed_after, "{case}");
        }
    }
}

#[test]
fn the_strip_drags_a_selection_together() {
    let mut tabs = Tabs::new("P", "ABCD", |state, _| {
        state.set_tab_layout(TabLayout::Horizontal);
    });
    tabs.select("ABC");
    tabs.press('B');
    let at = tabs.hold_past('D');
    let [x, _, w, h] = tabs.line().expect("a line marks the drop");
    let [left, _, width, _] = tabs.rect(&tabs.key('D'));
    assert!(w < h && x >= left + width, "the line stands after D");
    tabs.release(at);
    assert_eq!(tabs.order(), ["P", "DABC"]);
}

#[test]
fn a_selection_released_over_the_page_or_escaped_stays_put_and_drags_again() {
    let mut tabs = Tabs::new("P", "ABCD", |_, _| {});
    tabs.select("ABC");
    tabs.press('A');
    tabs.drag_to(PAGE);
    assert_eq!(tabs.line(), None);
    tabs.hold_past('P');
    assert!(tabs.line().is_some());
    tabs.drag_to(PAGE);
    assert_eq!(tabs.line(), None);
    tabs.release(PAGE);
    assert_eq!(tabs.order(), ["P", "ABCD"]);
    assert!(tabs.selects("ABC"));
    assert!(tabs.runtime.state.browser.displayed_split().is_none());

    tabs.press('B');
    let at = tabs.hold_past('P');
    tabs.runtime.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    tabs.release(at);
    assert_eq!(tabs.order(), ["P", "ABCD"]);
    assert!(tabs.selects("ABC"));

    tabs.press('C');
    tabs.drop_past('P');
    assert_eq!(tabs.order(), ["PABC", "D"]);
}

#[test]
fn a_selection_released_on_new_tab_after_a_valid_target_stays_put() {
    let mut tabs = Tabs::new("PQ", "ABCD", |_, _| {});
    tabs.select("AC");
    tabs.press('C');
    tabs.hold_past('D');
    assert!(tabs.line().is_some());
    let shown = tabs.middles("BD");

    let at = tabs.center("new-tab");
    for _ in 0..30 {
        tabs.drag_to(at);
    }
    assert_eq!(tabs.line(), None);
    tabs.assert_middles("BD", &shown, "over New Tab");

    tabs.release(at);
    assert_eq!(tabs.order(), ["PQ", "ABCD"]);
    assert!(tabs.selects("AC"));
}

#[test]
fn a_selected_tab_hidden_in_a_closed_folder_stays_there() {
    let mut folder = None;
    let mut tabs = Tabs::new("P", "ABCDEF", |state, id| {
        folder = state.browser.create_folder(&[id('D'), id('E')], "Work");
        state.browser.set_folder_collapsed(folder.unwrap(), true);
    });
    tabs.select("ABD");
    tabs.press('B');
    tabs.drop_past('P');
    assert_eq!(tabs.order(), ["PAB", "CDEF"]);
    let hidden = tabs.runtime.state.browser.tab(tabs.id('D')).unwrap();
    assert_eq!(hidden.folder(), folder);
}

#[test]
fn a_click_or_a_drag_outside_the_selection_concerns_one_tab() {
    let mut tabs = Tabs::new("P", "ABCD", |_, _| {});
    tabs.select("ABC");
    tabs.press('D');
    let at = tabs.hold_past('P');
    assert!(tabs.runtime.state.tab_drag.selection().is_empty());
    assert_eq!(tabs.line(), None);
    tabs.release(at);
    assert_eq!(tabs.order(), ["PD", "ABC"]);

    tabs.select("ABC");
    tabs.click('B', Mods::default());
    assert!(tabs.selects(""));
    let active = tabs.runtime.state.browser.active_tab().map(Tab::id);
    assert_eq!(active, Some(tabs.id('B')));
    assert_eq!(tabs.order(), ["PD", "ABC"]);
}
