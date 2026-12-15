//! waru. design system: a dark, monochrome editor theme.
//!
//! Surfaces are dark greys (not pure black), text is a soft light grey (not
//! pure white), and the active choice is a lighter grey fill. Contrast stays
//! readable without glare over a long session. Colour is kept for status only:
//! green for a pass, red for a failure, a recording or a destructive action.

use gpui::{prelude::*, *};

// Surfaces, darkest first.
/// The window, inputs and inset boxes.
pub(super) const BG: u32 = 0x181818;
/// Side panels, bars and menus.
pub(super) const PANEL: u32 = 0x1f1f1f;
pub(super) const HOVER: u32 = 0x2a2a2a;
/// A selected row in a list or tree.
pub(super) const SELECTED: u32 = 0x343434;
pub(super) const BORDER: u32 = 0x2e2e2e;
/// The border of the active choice.
pub(super) const BORDER_ON: u32 = 0x5a5a5a;

// Text.
pub(super) const TEXT: u32 = 0xcccccc;
pub(super) const MUTED: u32 = 0x8b8b8b;
/// Emphasis: active items and names that need to stand out.
pub(super) const ACCENT: u32 = 0xeeeeee;

// Status, the only colours.
pub(super) const PASS: u32 = 0x73c991;
pub(super) const FAIL: u32 = 0xe06c6c;
/// A recording in progress, and destructive actions.
pub(super) const RECORD: u32 = FAIL;
/// Needs attention but did not fail (a result outdated by later edits): grey,
/// told apart by its ↻ mark.
pub(super) const WARN: u32 = 0xa8a8a8;

/// A colour with an alpha byte, for `rgba` overlays on the device screen.
pub(super) const fn alpha(color: u32, alpha: u8) -> u32 {
    (color << 8) | alpha as u32
}

/// The active choice: a pressed toggle, the open tab, a primary action.
/// A lighter fill and border, never a bright block.
pub(super) fn on<E: Styled>(e: E) -> E {
    e.bg(rgb(SELECTED))
        .text_color(rgb(ACCENT))
        .border_color(rgb(BORDER_ON))
}

pub(super) fn text(s: impl Into<SharedString>) -> Div {
    div().child(s.into())
}

/// A small uppercase label above a group of fields.
pub(super) fn heading(s: impl Into<SharedString>) -> Div {
    text(s)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(MUTED))
}

pub(super) fn section(title: &str, subtitle: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_4()
        .border_b_1()
        .border_color(rgb(BORDER))
        .child(
            text(title.to_string())
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(text(subtitle).text_xs().text_color(rgb(MUTED)))
}

pub(super) fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_2()
        .rounded_sm()
        .border_1()
        .border_color(rgb(BORDER))
        .text_sm()
        .child(label.into())
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.border_color(rgb(MUTED)))
        })
        .when(!enabled, |d| d.opacity(0.4))
}

/// A square icon button for a toolbar, with its name as a tooltip on hover.
/// `icon` names a file in `assets/icons`.
pub(super) fn icon_button(
    id: impl Into<ElementId>,
    icon: &'static str,
    tip: &'static str,
    enabled: bool,
    color: u32,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(34.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .child(
            svg()
                .path(SharedString::from(format!("icons/{icon}.svg")))
                .size(px(18.))
                .text_color(rgb(color)),
        )
        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx))
        .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(rgb(HOVER))))
        .when(!enabled, |d| d.opacity(0.35))
}

/// A boxed group inside a panel.
pub(super) fn panel_box() -> Div {
    div()
        .mx_1()
        .mb_1()
        .p_2()
        .flex()
        .flex_col()
        .gap_1()
        .rounded_sm()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(BG))
}

pub(super) fn menu_item(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_sm()
        .text_sm()
        .cursor_pointer()
        .hover(|s| s.bg(rgb(HOVER)))
        .child(label.into())
}

/// The `⋯` that opens a row's menu.
pub(super) fn dots(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .px_1()
        .rounded_sm()
        .text_sm()
        .text_color(rgb(MUTED))
        .cursor_pointer()
        .hover(|s| s.text_color(rgb(TEXT)).bg(rgb(SELECTED)))
        .child("⋯")
}

/// Points gpui-component's widgets (text inputs, scrollbars, popovers) at the
/// same palette.
pub fn apply(cx: &mut App) {
    let c = |hex: u32| -> Hsla { rgb(hex).into() };
    let theme = gpui_component::Theme::global_mut(cx);
    theme.radius = px(4.);
    theme.radius_lg = px(6.);
    let t = &mut theme.colors;
    t.background = c(BG);
    t.foreground = c(TEXT);
    t.border = c(BORDER);
    t.input = c(BORDER);
    t.ring = c(MUTED);
    t.caret = c(ACCENT);
    t.selection = c(0x3d3d3d);
    t.muted = c(PANEL);
    t.muted_foreground = c(MUTED);
    t.accent = c(HOVER);
    t.accent_foreground = c(TEXT);
    t.primary = c(ACCENT);
    t.primary_hover = c(TEXT);
    t.primary_active = c(MUTED);
    t.primary_foreground = c(BG);
    t.secondary = c(PANEL);
    t.secondary_hover = c(HOVER);
    t.secondary_active = c(SELECTED);
    t.secondary_foreground = c(TEXT);
    t.popover = c(PANEL);
    t.popover_foreground = c(TEXT);
    t.list = c(PANEL);
    t.list_hover = c(HOVER);
    t.list_active = c(SELECTED);
    t.list_active_border = c(MUTED);
    t.scrollbar = c(BG);
    t.scrollbar_thumb = c(0x3a3a3a);
    t.scrollbar_thumb_hover = c(0x555555);
    t.window_border = c(BORDER);
    t.title_bar = c(PANEL);
    t.title_bar_border = c(BORDER);
    t.danger = c(FAIL);
    t.success = c(PASS);
}
