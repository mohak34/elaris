// SPDX-License-Identifier: GPL-3.0-only

//! The line that shows where a dragged selection lands between rows that stay in place.

use crate::browser::folders::{Line, LineKind};
use crate::tab::{Tab, TabId, TabSection};
use crate::ui::theme;

use super::geometry::section_index;
use super::outline;
use super::state::TabDragState;
use super::types::TabDropTarget;

/// A shown row or tile next to the line.
#[derive(Clone, Copy)]
struct Neighbour {
    rect: [f32; 4],
    tile: bool,
}

impl TabDragState {
    /// The line for `dragged` landing at `target`, in window coordinates. None while its place is
    /// out of view, or when the section has no rows and lights up as a whole.
    pub(super) fn insertion_line(
        &self,
        tabs: &[Tab],
        dragged: &[TabId],
        target: TabDropTarget,
        pointer: [f32; 2],
    ) -> Option<[f32; 4]> {
        if target.section == TabSection::Favourite {
            let gap = if self.horizontal {
                theme::TAB_GAP
            } else {
                theme::FAVOURITE_GAP
            };
            let tiles = self.favourite_tiles(tabs, dragged);
            let at = tiles
                .iter()
                .position(|(start, _)| *start >= target.index)
                .unwrap_or(tiles.len());
            let neighbour =
                |rect: Option<[f32; 4]>| rect.map(|rect| Neighbour { rect, tile: true });
            let before = at.checked_sub(1).and_then(|at| neighbour(tiles[at].1));
            let after = tiles.get(at).and_then(|(_, rect)| neighbour(*rect));
            let last = || neighbour(self.favourite_tiles(tabs, &[]).last()?.1);
            let line = between(before, after, pointer, gap)
                .or_else(|| between(last(), None, pointer, gap))?;
            return (!self.horizontal || self.in_list(line)).then_some(line);
        }
        let full = self.outline(target.section, tabs);
        let lines = outline::prune(&full, dragged, None);
        let at = target.slot.map_or(lines.len(), |slot| {
            outline::position(&lines, target.folder, slot)
        });
        let neighbour = |line: &Line| self.neighbour(target.section, line);
        let after = lines[at..].iter().find(|line| !line.hidden);
        // Past the last row that stays, the line goes under the whole list, dragged rows included.
        let before = match after {
            Some(_) => lines[..at].iter().rfind(|line| !line.hidden),
            None => full.iter().rfind(|line| !line.hidden),
        };
        let mut line = between(
            before.and_then(neighbour),
            after.and_then(neighbour),
            self.along(pointer),
            theme::TAB_GAP,
        )?;
        // A line between rows starts where the target folder's rows do.
        if !self.horizontal
            && line[2] > line[3]
            && let Some(list) = self.section_rects[section_index(target.section)]
        {
            let left = target.folder.map_or(Some(list[0]), |folder| {
                outline::entries(&full, Some(folder))
                    .into_iter()
                    .filter(|at| !full[*at].hidden)
                    .find_map(|at| self.neighbour(target.section, &full[at]))
                    .map(|entry| entry.rect[0])
                    .or_else(|| self.folder_rects.get(&folder).map(|rect| rect[0]))
            })?;
            line[0] = left;
            line[2] = (list[0] + list[2] - left).max(0.0);
        }
        let line = self.along_rect(line);
        self.in_list(line).then_some(line)
    }

    fn neighbour(&self, section: TabSection, line: &Line) -> Option<Neighbour> {
        let (rect, tile) = match line.kind {
            LineKind::Header(folder) => (self.folder_rects.get(&folder), false),
            LineKind::Tab(tab) => (
                self.tab_rects.get(&tab),
                section == TabSection::Pinned && self.pinned_tile(tab),
            ),
        };
        rect.map(|rect| Neighbour {
            rect: self.along_rect(*rect),
            tile,
        })
    }

    /// Whether the list shows `line`. The gap before its first row and after its last one counts.
    fn in_list(&self, line: [f32; 4]) -> bool {
        let axis = usize::from(!self.horizontal);
        self.viewport.is_none_or(|list| {
            let middle = line[axis] + line[axis + 2] / 2.0;
            (list[axis] - theme::TAB_GAP..=list[axis] + list[axis + 2] + theme::TAB_GAP)
                .contains(&middle)
        })
    }
}

/// The line between two neighbours: under or over a row, and beside a tile.
fn between(
    before: Option<Neighbour>,
    after: Option<Neighbour>,
    pointer: [f32; 2],
    gap: f32,
) -> Option<[f32; 4]> {
    let thickness = theme::TAB_DROP_LINE;
    let beside = |x: f32, [_, y, _, h]: [f32; 4]| [x - thickness / 2.0, y, thickness, h];
    let across = |y: f32, [x, _, w, _]: [f32; 4]| [x, y - thickness / 2.0, w, thickness];
    let after_tile = |rect: [f32; 4]| beside(rect[0] + rect[2] + gap / 2.0, rect);
    Some(match (before, after) {
        // The end of a tile row stays with that row while the pointer is on it.
        (Some(Neighbour { rect, tile: true }), _) if pointer[1] <= rect[1] + rect[3] => {
            after_tile(rect)
        }
        (_, Some(Neighbour { rect, tile: true })) => beside(rect[0] - gap / 2.0, rect),
        (_, Some(Neighbour { rect, tile: false })) => across(rect[1] - gap / 2.0, rect),
        (Some(Neighbour { rect, tile: true }), None) => after_tile(rect),
        (Some(Neighbour { rect, tile: false }), None) => {
            across(rect[1] + rect[3] + gap / 2.0, rect)
        }
        (None, None) => return None,
    })
}
