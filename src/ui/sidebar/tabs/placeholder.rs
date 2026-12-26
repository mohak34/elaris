// SPDX-License-Identifier: GPL-3.0-only

//! Placeholder slots shown while a tab is dragged: the drop target and the source's vacated slot.

use std::ops::Range;

use elaris_ui::tok::type_;
use elaris_ui::{El, Spring, el, row, text};

use super::drag_handler::tab_drag_handler;
use crate::app::AppState;
use crate::tab::{TabId, TabSection};
use crate::ui::split_tabs::group_key;
use crate::ui::theme::{self, Theme};

/// The slot a drop lands in: `width` wide for a tile, or the full row of a list when it is 0.
#[allow(clippy::too_many_arguments)]
pub(super) fn drop_placeholder(
    state: &AppState,
    tab: TabId,
    members: Vec<TabId>,
    same_section: bool,
    section: TabSection,
    index: usize,
    count: usize,
    width: f32,
    motion: Spring,
    theme: &Theme,
) -> El {
    if section == TabSection::Favourite {
        let mut slot = el()
            .key(if same_section {
                format!("favourite-{}", tab.raw())
            } else {
                "favourites-drop-placeholder".to_owned()
            })
            .w(width)
            .h(theme::FAVOURITE_TILE_HEIGHT)
            .radius(theme::FAVOURITE_TILE_RADIUS)
            .continuous_corners()
            .fill(theme.tab_drop_indicator)
            .opacity(if state.tab_drag.box_shows() { 1.0 } else { 0.0 })
            .motion(motion)
            .position_in_set(index + 1, count)
            .on_layout_tx(move |state: &mut AppState, rect, tx| {
                state.tab_drag.record_placeholder(section, rect);
                tx.live_only();
            });
        if same_section {
            slot = held_slot(slot, tab, members, Some(width));
        }
        slot
    } else {
        let mut slot = el()
            .key(match (same_section, section) {
                (true, _) => format!("tab-{}", tab.raw()),
                (false, TabSection::Pinned) => "pinned-drop-placeholder".to_owned(),
                (false, _) => "regular-drop-placeholder".to_owned(),
            })
            .h(theme::ROW_HEIGHT)
            .radius(theme::ROW_RADIUS)
            .continuous_corners()
            .fill(theme.tab_drop_indicator)
            .opacity(
                if !state.tab_drag.box_shows() || shares_box(state, section) {
                    0.0
                } else {
                    0.28
                },
            )
            .motion(motion)
            .position_in_set(index + 1, count)
            .on_layout_tx(move |state: &mut AppState, rect, tx| {
                state.tab_drag.record_placeholder(section, rect);
                tx.live_only();
            });
        let width = (width > 0.0).then_some(width);
        slot = match width {
            Some(width) => slot.w(width),
            None => slot.w_full(),
        };
        if same_section {
            slot = held_slot(slot, tab, members, width);
        }
        slot
    }
}

/// Whether the dragged selection's rows in `section` lie on one [`drop_box`], rather than each
/// showing a box of its own as grid tiles do.
fn shares_box(state: &AppState, section: TabSection) -> bool {
    !state.tab_drag.selection().is_empty()
        && !(section == TabSection::Pinned && state.pinned_grid())
}

/// The box behind the `rows` a dragged selection lands in, `indent` in from the list's edge.
pub(super) fn drop_box(
    state: &AppState,
    section: TabSection,
    rows: Range<usize>,
    indent: f32,
    motion: Spring,
    theme: &Theme,
) -> Option<El> {
    if rows.is_empty() || !state.tab_drag.box_shows() || !shares_box(state, section) {
        return None;
    }
    let step = theme::ROW_HEIGHT + theme::TAB_GAP;
    Some(
        el().key(format!("{section:?}-drop-box"))
            .pin(
                Some(indent),
                Some(rows.start as f32 * step),
                Some(0.0),
                None,
            )
            .h(rows.len() as f32 * step - theme::TAB_GAP)
            .radius(theme::ROW_RADIUS)
            .continuous_corners()
            .fill(theme.tab_drop_indicator)
            .opacity(0.28)
            .motion(motion)
            .animate_layout()
            .inert()
            .a11y_hidden(),
    )
}

/// The room another row of a dragged selection takes where it lands: `width` wide for a tile,
/// which shows its own box, or the full row of a list when it is 0.
pub(super) fn peer_slot(
    state: &AppState,
    tab: TabId,
    section: TabSection,
    width: f32,
    motion: Spring,
    theme: &Theme,
) -> El {
    let favourite = section == TabSection::Favourite;
    let slot = el()
        .key(super::tab_key(state, tab, section))
        .h(if favourite {
            theme::FAVOURITE_TILE_HEIGHT
        } else {
            theme::ROW_HEIGHT
        })
        .motion(motion)
        .a11y_hidden();
    let slot = if width > 0.0 {
        slot.w(width)
    } else {
        slot.w_full()
    };
    if !state.tab_drag.box_shows() || !favourite && shares_box(state, section) {
        return slot;
    }
    slot.radius(if favourite {
        theme::FAVOURITE_TILE_RADIUS
    } else {
        theme::ROW_RADIUS
    })
    .continuous_corners()
    .fill(theme.tab_drop_indicator)
    .opacity(if favourite { 1.0 } else { 0.28 })
}

/// The spot a tab dragged over a window with no pinned tabs drops into to be pinned. It lights up
/// while the tab is over it, and keeps the drop placeholder's key so the dropped tab settles there.
pub(super) fn pin_spot(targeted: bool, motion: Spring, theme: &Theme) -> El {
    let label = "Drop here to pin";
    el().key("pinned-drop-placeholder")
        .w_full()
        .h(theme::ROW_HEIGHT)
        .center()
        .radius(theme::ROW_RADIUS)
        .continuous_corners()
        .fill(
            theme
                .tab_drop_indicator
                .alpha(if targeted { 0.28 } else { 0.10 }),
        )
        .border(1.0, theme.tab_drop_indicator.alpha(0.6))
        .border_dash(4.0, 3.0)
        .motion(motion)
        .on_layout_tx(|state: &mut AppState, rect, tx| {
            state.tab_drag.record_placeholder(TabSection::Pinned, rect);
            tx.live_only();
        })
        .child(
            text(label)
                .font(type_::LABEL)
                .color(theme.tab_drop_indicator)
                .single_line(),
        )
}

pub(super) fn source_placeholder(
    tab: TabId,
    members: Vec<TabId>,
    section: TabSection,
    index: usize,
    count: usize,
    width: f32,
) -> El {
    let (key, height) = if section == TabSection::Favourite {
        (
            format!("favourite-{}", tab.raw()),
            theme::FAVOURITE_TILE_HEIGHT,
        )
    } else {
        (format!("tab-{}", tab.raw()), theme::ROW_HEIGHT)
    };
    let slot = el().key(key).h(height).position_in_set(index + 1, count);
    let width = (width > 0.0).then_some(width);
    let slot = match width {
        Some(width) => slot.w(width),
        None => slot.w_full(),
    };
    held_slot(slot, tab, members, width)
}

pub(in crate::ui) fn outgoing_slot(state: &AppState, tab: TabId, section: TabSection) -> El {
    let slot = el().key(super::tab_key(state, tab, section)).size(0.0, 0.0);
    held_slot(slot, tab, state.tab_drag.members(tab), Some(0.0))
        .absolute(0.0, 0.0)
        .a11y_hidden()
}

/// The slot that takes over the pressed row's drag. A split pair's slot stays inside the group's
/// key, so the held press keeps its place in the tree and the drag goes on. That key is as wide
/// as the slot: `width` for a tile, else the full row.
fn held_slot(slot: El, tab: TabId, members: Vec<TabId>, width: Option<f32>) -> El {
    let group = (members.len() > 1).then(|| group_key(members[0]));
    let slot = tab_drag_handler(slot, tab, move |_| members.clone());
    let Some(key) = group else { return slot };
    let group = row().key(key);
    match width {
        Some(width) => group.w(width),
        None => group.w_full(),
    }
    .child(slot)
}
