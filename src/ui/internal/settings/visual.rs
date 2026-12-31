// SPDX-License-Identifier: GPL-3.0-only

//! Layout miniatures in setup.

use elaris_core::settings::{AddressBarPosition, LayoutPreset, PageStyle, SidebarSide, TabLayout};
use elaris_ui::tok::{radius, space};
use elaris_ui::{El, col, el, icon, row};

use crate::ui::icons;
use crate::ui::theme::{self, Theme};

const HEIGHT: f32 = 3.0 * theme::HORIZONTAL_STRIP_HEIGHT + theme::NAV_GAP;
const INSET: f32 = theme::ROW_PADDING;

fn frame(theme: &Theme, window: El) -> El {
    el().key("sketch")
        .w_full()
        .h(HEIGHT)
        .fill(theme.hover)
        .border(1.0, theme.separator)
        .radius(radius::MD)
        .clip_rounded(radius::MD)
        .a11y_hidden()
        .child(
            window
                .fill(theme.window.alpha(1.0))
                .border(1.0, theme.separator),
        )
}

fn controls(theme: &Theme, size: f32) -> El {
    row().center().gap(size / 2.0).children((0..3).map(|_| {
        el().size(size, size)
            .radius(size / 2.0)
            .fill(theme.window_control)
    }))
}

fn below_toolbar(theme: &Theme, style: PageStyle) -> El {
    let card = style == PageStyle::Card;
    col()
        .w_full()
        .h(0.0)
        .grow(1.0)
        .padding(if card { space::S1 } else { 0.0 })
        .child(
            el().w_full()
                .h_full()
                .fill(theme.page)
                .radius(if card { radius::MD } else { 0.0 }),
        )
}

fn mini_address(theme: &Theme) -> El {
    row()
        .h(space::S3)
        .center_y()
        .px(space::S1)
        .radius(radius::SM)
        .fill(theme.opaque_tab())
        .child(icon(&icons::SEARCH, space::S2).color(theme.icon))
}

fn mini_tab(theme: &Theme, active: bool) -> El {
    row()
        .h(space::S3)
        .center_y()
        .px(space::S1)
        .gap(space::S1)
        .radius(space::S1)
        .fill(if active {
            theme.accent.alpha(theme::PAGE_HIGHLIGHT_ALPHA)
        } else {
            theme.hover
        })
        .child(
            el().size(space::S1, space::S1)
                .radius(space::S1)
                .fill(if active {
                    theme.accent
                } else {
                    theme.control_border
                }),
        )
        .child(el().h(space::S1 / 2.0).grow(1.0).fill(theme.control_border))
}

fn mini_window(theme: &Theme, body: El) -> El {
    frame(
        theme,
        body.pin(Some(INSET), Some(INSET), Some(INSET), Some(INSET))
            .padding(space::S1)
            .radius(radius::SM),
    )
}

fn mini_sidebar(
    theme: &Theme,
    side: SidebarSide,
    address: AddressBarPosition,
    style: PageStyle,
    tabs: El,
) -> El {
    let rail = col()
        .w(2.0 * space::S6)
        .gap(space::S1)
        .child(controls(theme, space::S1).h(space::S3))
        .children((address == AddressBarPosition::Sidebar).then(|| mini_address(theme)))
        .child(tabs);
    let content = col()
        .w(0.0)
        .grow(1.0)
        .children((address == AddressBarPosition::CompactToolbar).then(|| mini_address(theme)))
        .child(below_toolbar(theme, style));
    let columns = match side {
        SidebarSide::Left => [rail, content],
        SidebarSide::Right => [content, rail],
    };
    mini_window(
        theme,
        col()
            .children((address == AddressBarPosition::Toolbar).then(|| mini_address(theme)))
            .child(row().grow(1.0).h(0.0).gap(space::S1).children(columns)),
    )
}

fn tabs(theme: &Theme) -> El {
    col()
        .gap(space::S1)
        .children([true, false, false].map(|active| mini_tab(theme, active)))
}

pub(in crate::ui) fn layout_sketch(
    theme: &Theme,
    preset: &LayoutPreset,
    side: SidebarSide,
    style: PageStyle,
) -> El {
    match preset.tab_layout {
        TabLayout::Vertical => mini_sidebar(theme, side, preset.address_bar, style, tabs(theme)),
        TabLayout::Horizontal => {
            let strip = row()
                .center_y()
                .gap(space::S1)
                .child(controls(theme, space::S1).h(space::S3));
            let mut window = col().gap(space::S1);
            if preset.show_tab_strip_when_empty {
                window = window
                    .child(
                        strip
                            .child(mini_tab(theme, true).grow(1.0))
                            .child(mini_tab(theme, false).grow(1.0)),
                    )
                    .child(mini_address(theme));
            } else {
                window = window.child(
                    strip
                        .children(
                            preset
                                .compact_tabs
                                .then(|| mini_tab(theme, true).w(space::S6)),
                        )
                        .child(mini_address(theme).grow(1.0)),
                );
            }
            mini_window(theme, window.child(below_toolbar(theme, style)))
        }
    }
}
