//! Reusable primitives shared by every screen.
//!
//! Shadcn-inspired native equivalents: neutral buttons with one light-ink
//! primary, segmented toggle items, state badges, borderless cards, hairline
//! separators, switches and form controls. Components never introduce their own
//! colours; every token comes from [`super::theme`].

use gpui::{
    AnyElement, App, ClickEvent, Div, SharedString, Window, div, prelude::*, px, rgb, rgba,
};

use super::theme as t;

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtnKind {
    Primary,
    Secondary,
    Ghost,
    Live,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Live,
    Preview,
    Success,
    Warning,
    Neutral,
}

/// Button: rounded-md, compact height, no decorative borders.
pub fn btn(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    kind: BtnKind,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    let base = div()
        .id(id.into())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(30.))
        .px(px(11.))
        .rounded(px(4.))
        .text_size(px(t::TEXT_XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .cursor_pointer()
        .child(label);
    let styled = match kind {
        BtnKind::Primary => base
            .bg(rgb(t::primary()))
            .text_color(rgb(t::primary_fg()))
            .hover(|s| s.bg(rgb(t::primary_hover()))),
        BtnKind::Secondary => base
            .bg(rgb(t::card_raised()))
            .text_color(rgb(t::fg()))
            .border_1()
            .border_color(rgb(t::border_strong()))
            .hover(|s| s.bg(rgb(t::accent()))),
        BtnKind::Ghost => base
            .bg(rgba(0x00000000))
            .text_color(rgb(t::muted_fg()))
            .hover(|s| s.bg(rgb(t::accent())).text_color(rgb(t::fg()))),
        BtnKind::Live => base
            .bg(rgb(t::live()))
            .text_color(rgb(0xffffff))
            .hover(|s| s.bg(rgb(t::live_hover()))),
    };
    styled.on_click(on_click).into_any_element()
}

/// Segmented toggle item (shadcn ToggleGroupItem feel): selected uses the
/// neutral accent fill, never a state colour.
pub fn choice(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    let base = div()
        .id(id.into())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(28.))
        .px(px(10.))
        .rounded(px(4.))
        .text_size(px(t::TEXT_2XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .cursor_pointer()
        .child(label);
    let styled = if selected {
        base.bg(rgb(t::accent())).text_color(rgb(t::fg()))
    } else {
        base.bg(rgba(0x00000000))
            .text_color(rgb(t::muted_fg()))
            .hover(|s| s.bg(rgb(t::accent())).text_color(rgb(t::fg())))
    };
    styled.on_click(on_click).into_any_element()
}

/// Segmented toggle item that stretches to an equal share of its row.
pub fn choice_stretch(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    let base = div()
        .id(id.into())
        .flex()
        .flex_1()
        .min_w(px(0.))
        .items_center()
        .justify_center()
        .h(px(28.))
        .px(px(6.))
        .rounded(px(4.))
        .text_size(px(t::TEXT_2XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .cursor_pointer()
        .child(label);
    let styled = if selected {
        base.bg(rgb(t::accent())).text_color(rgb(t::fg()))
    } else {
        base.bg(rgba(0x00000000))
            .text_color(rgb(t::muted_fg()))
            .hover(|s| s.bg(rgb(t::accent())).text_color(rgb(t::fg())))
    };
    styled.on_click(on_click).into_any_element()
}

/// Group wrapper for segmented toggle items.
pub fn toggle_group(children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .children(children)
        .into_any_element()
}

/// Compact state badge, borderless (shadcn Badge feel).
pub fn badge(label: impl Into<SharedString>, tone: Tone) -> AnyElement {
    let label = label.into().to_uppercase();
    let (fg, bg, border) = match tone {
        Tone::Live => (t::live(), t::live_bg(), t::live_line()),
        Tone::Preview => (t::preview(), t::preview_bg(), t::preview_line()),
        Tone::Success => (t::success(), t::success_bg(), t::success_line()),
        Tone::Warning => (t::warning(), t::warning_bg(), t::warning_line()),
        Tone::Neutral => (t::muted_fg(), t::neutral_bg(), t::border_strong()),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(18.))
        .px(px(6.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgba(border))
        .bg(rgba(bg))
        .text_color(rgb(fg))
        .text_size(px(t::TEXT_2XS))
        .font_weight(t::WEIGHT_SEMIBOLD)
        .child(label)
        .into_any_element()
}

/// Single hairline divider.
pub fn divider() -> AnyElement {
    div()
        .w_full()
        .h(px(1.))
        .flex_none()
        .bg(rgb(t::border()))
        .into_any_element()
}

/// Panel title text (`text-[12px] font-medium`).
pub fn title(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(t::TEXT_SM))
        .font_weight(t::WEIGHT_SEMIBOLD)
        .text_color(rgb(t::fg()))
        .child(text.into())
}

/// Field label (`text-xs font-medium text-muted-foreground`).
pub fn field_label(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .text_size(px(t::TEXT_XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .text_color(rgb(t::muted_fg()))
        .child(text.into())
}

/// Secondary row meta (`text-2xs text-muted-foreground`).
pub fn meta(text: impl Into<SharedString>) -> AnyElement {
    div()
        .text_size(px(t::TEXT_2XS))
        .text_color(rgb(t::muted_fg()))
        .child(text.into())
        .into_any_element()
}

/// Body / row-title text (`text-xs font-medium`).
#[allow(dead_code)]
pub fn body(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(t::TEXT_SM))
        .font_weight(t::WEIGHT_MEDIUM)
        .text_color(rgb(t::fg()))
        .child(text.into())
}

/// Muted explanatory sentence.
pub fn hint(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(t::TEXT_XS))
        .text_color(rgb(t::muted_fg()))
        .child(text.into())
}

/// Borderless card panel (surface contrast only; no card border).
pub fn panel(
    heading: impl Into<SharedString>,
    right: Option<AnyElement>,
    body: AnyElement,
) -> AnyElement {
    let mut header = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_2))
        .h(px(34.))
        .px(px(t::GAP_3))
        .border_b_1()
        .border_color(rgb(t::border()))
        .child(title(heading));
    if let Some(right) = right {
        header = header.child(right);
    }
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .bg(rgb(t::card()))
        .border_1()
        .border_color(rgb(t::border()))
        .rounded(px(4.))
        .child(header)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(t::GAP_2))
                .px(px(t::GAP_3))
                .pb(px(t::GAP_3))
                .min_w_0()
                .child(body),
        )
        .into_any_element()
}

/// Read-only label/value row used across status panels.
pub fn kv(label: impl Into<SharedString>, value: impl Into<SharedString>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_2))
        .min_w_0()
        .child(field_label(label))
        .child(
            div().flex_1().min_w_0().flex().justify_end().child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(t::TEXT_SM))
                    .text_color(rgb(t::fg()))
                    .child(value.into()),
            ),
        )
        .into_any_element()
}

/// Shadcn-style switch (34×20 pill with thumb).
pub fn switch(
    id: impl Into<String>,
    checked: bool,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let mut el = div()
        .id(id.into())
        .flex()
        .items_center()
        .flex_none()
        .w(px(34.))
        .h(px(20.))
        .p(px(2.))
        .rounded_full()
        .bg(rgb(if checked { t::primary() } else { t::accent() }))
        .when(checked, |el| el.justify_end())
        .when(!checked, |el| el.justify_start())
        .child(
            div()
                .w(px(16.))
                .h(px(16.))
                .flex_none()
                .rounded_full()
                .bg(rgb(if checked { t::primary_fg() } else { t::muted_fg() })),
        );
    if disabled {
        el = el.opacity(0.45);
    } else {
        el = el.cursor_pointer().on_click(on_click);
    }
    el.into_any_element()
}

/// A full-width selectable list row with a hairline separator.
#[allow(dead_code)]
pub fn list_row(selected: bool, body: AnyElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .w_full()
        .px(px(t::GAP_3))
        .py(px(t::GAP_2))
        .border_t_1()
        .border_color(rgb(t::border()))
        .when(selected, |el| el.bg(rgb(t::accent())))
        .child(body)
}

/// Horizontal scrollable/wrapping toolbar row.
#[allow(dead_code)]
pub fn toolbar() -> Div {
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(t::GAP_2))
}
