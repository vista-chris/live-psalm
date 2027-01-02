//! Shadcn-inspired form primitives backed by GPUI and [`BroadcastApp`].
//!
//! Inputs edit in place with cursor/selection/clipboard support, selects open
//! an inline option list, switches toggle booleans and sliders update values by
//! click or drag across the track.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, Bounds, ClickEvent, Context, MouseButton, MouseDownEvent, MouseMoveEvent,
    Point, anchored, canvas, deferred, div, font, linear_color_stop, linear_gradient, point,
    prelude::*, px, rgb, rgba,
};

use crate::app::{BroadcastApp, ColorPickerState, FieldChange, FieldCommit, InlineEdit};
use crate::ui::components;
use crate::ui::theme as t;

pub fn error_line(message: Option<String>) -> Option<AnyElement> {
    message.map(|message| {
        div()
            .text_size(px(t::TEXT_XS))
            .text_color(rgb(t::live()))
            .child(message)
            .into_any_element()
    })
}

/// Vertical form field: label above control.
pub fn field(label: &str, control: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .min_w_0()
        .w_full()
        .child(components::field_label(label))
        .child(control)
        .into_any_element()
}

fn char_to_byte(value: &str, char_index: usize) -> usize {
    value
        .char_indices()
        .nth(char_index)
        .map(|(byte, _)| byte)
        .unwrap_or(value.len())
}

fn clamp_char_boundary(value: &str, mut index: usize) -> usize {
    index = index.min(value.len());
    while index > 0 && !value.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn edit_selection_bytes(edit: &InlineEdit) -> Option<(usize, usize)> {
    let anchor = edit.anchor?;
    if anchor == edit.cursor {
        return None;
    }
    let lo = clamp_char_boundary(&edit.value, anchor.min(edit.cursor));
    let hi = clamp_char_boundary(&edit.value, anchor.max(edit.cursor));
    (lo < hi).then_some((lo, hi))
}

fn ui_font_id(cx: &mut Context<BroadcastApp>) -> gpui::FontId {
    cx.text_system().resolve_font(&font("Inter"))
}

fn ui_char_width(cx: &mut Context<BroadcastApp>, font_id: gpui::FontId, ch: char) -> f32 {
    f32::from(cx.text_system().layout_width(font_id, px(t::TEXT_SM), ch))
}

fn ui_text_width(cx: &mut Context<BroadcastApp>, text: &str) -> f32 {
    let font_id = ui_font_id(cx);
    text.chars()
        .map(|ch| ui_char_width(cx, font_id, ch))
        .sum()
}

fn ui_x_for_byte(cx: &mut Context<BroadcastApp>, text: &str, byte_index: usize) -> f32 {
    let font_id = ui_font_id(cx);
    let target = clamp_char_boundary(text, byte_index);
    let mut width = 0.0;
    for (byte, ch) in text.char_indices() {
        if byte >= target {
            break;
        }
        width += ui_char_width(cx, font_id, ch);
    }
    width
}

fn ui_index_for_x(cx: &mut Context<BroadcastApp>, text: &str, x: f32) -> usize {
    if text.is_empty() {
        return 0;
    }
    let font_id = ui_font_id(cx);
    let mut start_x = 0.0_f32;
    for (byte, ch) in text.char_indices() {
        let end_x = start_x + ui_char_width(cx, font_id, ch);
        if x < end_x {
            if end_x - x < x - start_x {
                return byte + ch.len_utf8();
            }
            return byte;
        }
        start_x = end_x;
    }
    text.len()
}

/// Horizontal scroll needed to keep the active caret visible in a one-line
/// input, measured with the same GPUI shaping used by the UI.
fn single_line_scroll_x(
    cx: &mut Context<BroadcastApp>,
    value: &str,
    cursor: usize,
    view_width: f32,
) -> f32 {
    if value.is_empty() {
        return 0.0;
    }
    let total = ui_text_width(cx, value);
    let max_width = view_width.max(48.0);
    if total <= max_width {
        return 0.0;
    }
    let cursor = clamp_char_boundary(value, cursor);
    let cursor_x = ui_x_for_byte(cx, value, cursor);
    let margin = 12.0;
    let mut scroll = 0.0;
    if cursor_x + margin > max_width {
        scroll = cursor_x + margin - max_width;
    }
    if cursor_x - scroll < 4.0 {
        scroll = cursor_x - 4.0;
    }
    scroll.clamp(0.0, (total - max_width).max(0.0))
}

fn single_line_index_for_x(
    cx: &mut Context<BroadcastApp>,
    value: &str,
    scroll_x: f32,
    local_x: f32,
) -> usize {
    if value.is_empty() {
        return 0;
    }
    let index = ui_index_for_x(cx, value, (local_x + scroll_x).max(0.0));
    clamp_char_boundary(value, index)
}

fn edit_id_matches(app: &BroadcastApp, id: &str) -> bool {
    app.edit.as_ref().is_some_and(|edit| edit.id == id)
}

fn render_edit_text(cx: &mut Context<BroadcastApp>, edit: &InlineEdit) -> AnyElement {
    let value = &edit.value;
    let total_chars = value.chars().count();
    let cursor = clamp_char_boundary(value, edit.cursor);
    let scroll_x = single_line_scroll_x(cx, value, cursor, edit.view_width);
    let chunk = |text: &str| {
        div()
            .flex_none()
            .whitespace_nowrap()
            .child(text.to_owned())
    };
    let mut inner = div()
        .flex()
        .flex_none()
        .items_center()
        .whitespace_nowrap()
        .text_size(px(t::TEXT_SM))
        .text_color(rgb(t::fg()));
    if let Some((lo, hi)) = edit_selection_bytes(edit) {
        if lo > 0 {
            inner = inner.child(chunk(&value[..lo]));
        }
        inner = inner.child(
            div()
                .flex_none()
                .bg(rgba(0x628abc55))
                .rounded(px(2.))
                .text_color(rgb(t::fg()))
                .whitespace_nowrap()
                .child(value[lo..hi].to_owned()),
        );
        if hi < value.len() {
            inner = inner.child(chunk(&value[hi..]));
        }
    } else {
        if cursor > 0 {
            inner = inner.child(chunk(&value[..cursor]));
        }
        inner = inner.child(
            div()
                .flex_none()
                .w(px(1.5))
                .h(px(15.))
                .bg(rgb(t::primary())),
        );
        if cursor < value.len() {
            inner = inner.child(chunk(&value[cursor..]));
        }
    }
    let _ = total_chars;
    div()
        .relative()
        .w_full()
        .h_full()
        .min_w_0()
        .overflow_hidden()
        .child(
            inner
                .absolute()
                .left(px(-scroll_x))
                .top(px(0.))
                .h_full(),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn input_shell(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    edit_initial: String,
    idle_display: String,
    placeholder: &str,
    _max_chars: usize,
    disabled: bool,
    on_change: FieldChange,
    commit: FieldCommit,
    secret_current: Option<String>,
) -> AnyElement {
    let focused_edit = app
        .edit
        .as_ref()
        .filter(|edit| edit.id == id)
        .map(|edit| render_edit_text(cx, edit));
    let idle_empty = idle_display.is_empty();
    let control = if let Some(active) = focused_edit {
        active
    } else if idle_empty {
        div()
            .flex()
            .items_center()
            .h_full()
            .w_full()
            .text_size(px(t::TEXT_SM))
            .text_color(rgb(t::faint_fg()))
            .child(placeholder.to_string())
            .into_any_element()
    } else {
        div()
            .flex()
            .items_center()
            .h_full()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(t::TEXT_SM))
            .text_color(rgb(t::fg()))
            .child(idle_display)
            .into_any_element()
    };
    let focused = app.edit.as_ref().is_some_and(|edit| edit.id == id);
    let id_owned = id.to_string();
    let label_owned = label.to_string();
    let secret_current_for_click = secret_current;
    let placeholder_owned = placeholder.to_string();
    let bounds_cell: Rc<Cell<Option<Bounds<gpui::Pixels>>>> = Rc::new(Cell::new(None));
    let bounds_probe = bounds_cell.clone();
    let probe = canvas(
        move |bounds, _, _| {
            bounds_probe.set(Some(bounds));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();
    let mut shell = div()
        .id(format!("input-{id}"))
        .relative()
        .flex()
        .items_center()
        .w_full()
        .min_w_0()
        .h(px(32.))
        .px(px(9.))
        .rounded(px(4.))
        .bg(rgb(t::bg()))
        .border_1()
        .border_color(rgb(if focused { t::border_strong() } else { t::border() }))
        .child(probe)
        .child(control);
    if disabled {
        shell = shell.opacity(0.5);
    } else {
        let initial_for_mouse = edit_initial.clone();
        let change_for_mouse = on_change.clone();
        let commit_for_mouse = commit.clone();
        let id_for_down = id_owned.clone();
        let label_for_down = label_owned.clone();
        let secret_for_down = secret_current_for_click.clone();
        let bounds_for_down = bounds_cell.clone();
        let id_for_move = id_owned.clone();
        let bounds_for_move = bounds_cell.clone();
        let id_for_up = id_owned.clone();
        let id_for_up_out = id_owned.clone();
        shell = shell
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let bounds = bounds_for_down.get();
                    let was_active = edit_id_matches(this, &id_for_down);
                    if !was_active {
                        if let Some(current) = secret_for_down.clone() {
                            this.begin_secret_edit(
                                id_for_down.clone(),
                                label_for_down.clone(),
                                current,
                                Some(change_for_mouse.clone()),
                                commit_for_mouse.clone(),
                                window,
                                cx,
                            );
                        } else {
                            this.begin_edit(
                                id_for_down.clone(),
                                label_for_down.clone(),
                                initial_for_mouse.clone(),
                                Some(change_for_mouse.clone()),
                                commit_for_mouse.clone(),
                                window,
                                cx,
                            );
                        }
                    }
                    if let Some(edit) = this.edit.as_mut().filter(|edit| edit.id == id_for_down) {
                        if let Some(bounds) = bounds {
                            edit.view_width = (f32::from(bounds.size.width) - 18.0).max(40.0);
                        }
                        let value = edit.value.clone();
                        let local_x = bounds.map_or(0.0, |bounds| {
                            f32::from(event.position.x - bounds.origin.x) - 9.0
                        });
                        let index = if secret_for_down.is_some() {
                            value.len()
                        } else if was_active {
                            let scroll = single_line_scroll_x(
                                cx,
                                &value,
                                edit.cursor,
                                edit.view_width,
                            );
                            single_line_index_for_x(cx, &value, scroll, local_x)
                        } else {
                            single_line_index_for_x(cx, &value, 0.0, local_x)
                        };
                        let extend = event.modifiers.shift;
                        if extend {
                            if edit.anchor.is_none() {
                                edit.anchor = Some(edit.cursor);
                            }
                            edit.cursor = index;
                        } else {
                            edit.anchor = Some(index);
                            edit.cursor = index;
                        }
                        this.edit_dragging = !extend;
                    }
                    window.focus(&this.edit_focus, cx);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                if !this.edit_dragging || !edit_id_matches(this, &id_for_move) {
                    return;
                }
                let Some(bounds) = bounds_for_move.get() else {
                    return;
                };
                let Some(edit) = this.edit.as_mut() else {
                    return;
                };
                let value = edit.value.clone();
                let view_width = edit.view_width;
                let scroll = single_line_scroll_x(cx, &value, edit.cursor, view_width);
                let local_x = f32::from(event.position.x - bounds.origin.x) - 9.0;
                let index = single_line_index_for_x(cx, &value, scroll, local_x);
                edit.cursor = index;
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if this.edit_dragging && edit_id_matches(this, &id_for_up) {
                        this.edit_dragging = false;
                        if let Some(edit) = this.edit.as_mut()
                            && edit.anchor == Some(edit.cursor)
                        {
                            edit.anchor = None;
                        }
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if this.edit_dragging && edit_id_matches(this, &id_for_up_out) {
                        this.edit_dragging = false;
                        if let Some(edit) = this.edit.as_mut()
                            && edit.anchor == Some(edit.cursor)
                        {
                            edit.anchor = None;
                        }
                        cx.notify();
                    }
                }),
            );
    }
    let _ = placeholder_owned;
    if label.trim().is_empty() {
        shell.into_any_element()
    } else {
        field(label, shell.into_any_element())
    }
}

/// Shadcn-style text input. Typing updates live via `on_change`; Enter commits
/// via `on_commit` and Escape restores the original value.
pub fn text_field(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: &str,
    placeholder: &str,
    on_change: impl Fn(&mut BroadcastApp, &str) + 'static,
    on_commit: impl Fn(&mut BroadcastApp, &str, u64) -> Result<(), String> + 'static,
) -> AnyElement {
    input_shell(
        app,
        cx,
        id,
        label,
        value.to_string(),
        value.to_string(),
        placeholder,
        64,
        false,
        Rc::new(on_change),
        Rc::new(on_commit),
        None,
    )
}

/// Unlabeled single-line input used for in-tab search bars and modal search
/// fields. Uses the same inline editing/cursor/paste lifecycle as all inputs.
pub fn bare_text_field(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    value: &str,
    placeholder: &str,
    on_change: impl Fn(&mut BroadcastApp, &str) + 'static,
    on_commit: impl Fn(&mut BroadcastApp, &str, u64) -> Result<(), String> + 'static,
) -> AnyElement {
    input_shell(
        app,
        cx,
        id,
        "",
        value.to_string(),
        value.to_string(),
        placeholder,
        48,
        false,
        Rc::new(on_change),
        Rc::new(on_commit),
        None,
    )
}

/// Compact input for inspector fields (narrow column).
pub fn compact_text_field(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: &str,
    placeholder: &str,
    on_change: impl Fn(&mut BroadcastApp, &str) + 'static,
    on_commit: impl Fn(&mut BroadcastApp, &str, u64) -> Result<(), String> + 'static,
) -> AnyElement {
    input_shell(
        app,
        cx,
        id,
        label,
        value.to_string(),
        value.to_string(),
        placeholder,
        26,
        false,
        Rc::new(on_change),
        Rc::new(on_commit),
        None,
    )
}

/// Secret input: shows the masked key when idle and opens an empty replacement
/// buffer so the stored key is never exposed in the editor.
pub fn secret_field(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    masked: String,
    current_key: String,
    placeholder: &str,
    on_change: impl Fn(&mut BroadcastApp, &str) + 'static,
) -> AnyElement {
    let change = Rc::new(on_change);
    input_shell(
        app,
        cx,
        id,
        label,
        String::new(),
        masked,
        placeholder,
        64,
        false,
        change,
        Rc::new(|_, _, _| Ok(())),
        Some(current_key),
    )
}

/// Shadcn-style select. Opens an inline option list; selecting closes it.
pub fn select_field<T: Clone + PartialEq + 'static>(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    display: String,
    options: Vec<(String, T)>,
    selected: T,
    on_select: impl Fn(&mut BroadcastApp, T) + 'static,
) -> AnyElement {
    select_impl(
        app,
        cx,
        id,
        Some(label),
        display,
        options,
        selected,
        on_select,
        32.0,
    )
}

/// Compact unlabeled select used by dense production toolbars (28px high).
pub fn compact_select_field<T: Clone + PartialEq + 'static>(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    display: String,
    options: Vec<(String, T)>,
    selected: T,
    on_select: impl Fn(&mut BroadcastApp, T) + 'static,
) -> AnyElement {
    select_impl(
        app,
        cx,
        id,
        None,
        display,
        options,
        selected,
        on_select,
        28.0,
    )
}

#[allow(clippy::too_many_arguments)]
fn select_impl<T: Clone + PartialEq + 'static>(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: Option<&str>,
    display: String,
    options: Vec<(String, T)>,
    selected: T,
    on_select: impl Fn(&mut BroadcastApp, T) + 'static,
    height: f32,
) -> AnyElement {
    let open = app.open_select.as_deref() == Some(id);
    let id_owned = id.to_string();
    let trigger_bounds: Rc<Cell<Option<Bounds<gpui::Pixels>>>> = Rc::new(Cell::new(None));
    let bounds_probe = trigger_bounds.clone();
    let probe = canvas(
        move |bounds, _, _| {
            bounds_probe.set(Some(bounds));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();
    let trigger = div()
        .id(format!("select-{id}"))
        .relative()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.))
        .w_full()
        .min_w_0()
        .h(px(height))
        .px(px(if height < 30.0 { 7. } else { 9. }))
        .rounded(px(4.))
        .bg(rgb(t::bg()))
        .border_1()
        .border_color(rgb(if open { t::border_strong() } else { t::border() }))
        .cursor_pointer()
        .child(probe)
        .on_click(cx.listener({
            let id_owned = id_owned.clone();
            let trigger_bounds = trigger_bounds.clone();
            move |this, event: &ClickEvent, _, cx| {
                if this.edit.is_some() {
                    this.commit_edit(cx);
                }
                let opening = this.open_select.as_deref() != Some(id_owned.as_str());
                if opening {
                    this.color_picker = None;
                    let anchor = trigger_bounds
                        .get()
                        .map(|bounds| {
                            (
                                f32::from(bounds.origin.x),
                                f32::from(bounds.origin.y),
                                f32::from(bounds.size.width),
                            )
                        })
                        .unwrap_or_else(|| {
                            let position = event.position();
                            (f32::from(position.x), f32::from(position.y), 220.0)
                        });
                    this.open_select = Some(id_owned.clone());
                    this.open_select_anchor = Some(anchor);
                } else {
                    this.open_select = None;
                    this.open_select_anchor = None;
                }
                cx.notify();
            }
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(if height < 30.0 { t::TEXT_XS } else { t::TEXT_SM }))
                .text_color(rgb(t::fg()))
                .child(display),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(10.))
                .text_color(rgb(t::muted_fg()))
                .child("▾"),
        );
    let mut col = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .min_w_0()
        .w_full();
    if let Some(label) = label {
        col = col.child(components::field_label(label));
    }
    col = col.child(trigger);
    if open {
        let (anchor_x, anchor_y, anchor_width) = app.open_select_anchor.unwrap_or((0.0, 0.0, 220.0));
        let menu_width = anchor_width.max(170.0);
        let on_select: Rc<dyn Fn(&mut BroadcastApp, T)> = Rc::new(on_select);
        let mut menu = div()
            .id(format!("select-menu-{id}"))
            .flex()
            .flex_col()
            .gap(px(1.))
            .w(px(menu_width))
            .max_h(px(300.))
            .overflow_y_scroll()
            .p(px(4.))
            .rounded(px(4.))
            .bg(rgb(t::card_raised()))
            .border_1()
            .border_color(rgb(t::border_strong()))
            .occlude();
        for (index, (option_label, option_value)) in options.into_iter().enumerate() {
            let selected_row = option_value == selected;
            let callback = on_select.clone();
            let value = option_value.clone();
            let menu_id = id.to_string();
            menu = menu.child(
                div()
                    .id(format!("select-{id}-option-{index}"))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .w_full()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(4.))
                    .when(selected_row, |el| el.bg(rgb(t::accent())))
                    .hover(|s| s.bg(rgb(t::accent_hover())))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        callback(this, value.clone());
                        if this.open_select.as_deref() == Some(menu_id.as_str()) {
                            this.open_select = None;
                            this.open_select_anchor = None;
                        }
                        this.notice = None;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(t::TEXT_SM))
                            .text_color(rgb(if selected_row { t::fg() } else { t::muted_fg() }))
                            .child(option_label),
                    )
                    .when(selected_row, |el| {
                        el.child(
                            div()
                                .flex_none()
                                .text_size(px(t::TEXT_XS))
                                .text_color(rgb(t::fg()))
                                .child("✓"),
                        )
                    }),
            );
        }
        col = col.child(
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .position(point(px(anchor_x), px(anchor_y + height + 4.0)))
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            )
            .priority(120),
        );
    }
    col.into_any_element()
}

/// Shadcn-style switch row. No duplicated on/off copy; optional short hint.
pub fn switch_field(
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    checked: bool,
    description: Option<&str>,
    on_toggle: impl Fn(&mut BroadcastApp, bool) + 'static,
) -> AnyElement {
    let toggle: Rc<dyn Fn(&mut BroadcastApp, bool)> = Rc::new(on_toggle);
    let next = !checked;
    let mut label_col = div().flex().flex_col().gap(px(2.)).min_w_0().child(
        div()
            .text_size(px(t::TEXT_SM))
            .font_weight(t::WEIGHT_MEDIUM)
            .text_color(rgb(t::fg()))
            .child(label.to_string()),
    );
    if let Some(description) = description {
        label_col = label_col.child(components::meta(description.to_string()));
    }
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_3))
        .min_h(px(30.))
        .w_full()
        .child(label_col)
        .child(components::switch(
            format!("switch-{id}"),
            checked,
            false,
            cx.listener(move |this, _, _, cx| {
                toggle(this, next);
                this.notice = None;
                cx.notify();
            }),
        ))
        .into_any_element()
}

/// Segmented toggle group field (shadcn ToggleGroup) for 2–5 compact options.
pub fn toggle_group_field<T: Clone + PartialEq + 'static>(
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    options: Vec<(String, T)>,
    selected: T,
    on_select: impl Fn(&mut BroadcastApp, T) + 'static,
) -> AnyElement {
    let on_select: Rc<dyn Fn(&mut BroadcastApp, T)> = Rc::new(on_select);
    let mut items = Vec::new();
    for (index, (option_label, option_value)) in options.into_iter().enumerate() {
        let callback = on_select.clone();
        let value = option_value.clone();
        let is_selected = option_value == selected;
        items.push(components::choice(
            format!("toggle-{id}-{index}"),
            option_label,
            is_selected,
            cx.listener(move |this, _, _, cx| {
                callback(this, value.clone());
                this.notice = None;
                cx.notify();
            }),
        ));
    }
    field(label, components::toggle_group(items))
}

fn slider_emit_at(
    this: &mut BroadcastApp,
    id: &str,
    min: f32,
    max: f32,
    step: f32,
    bounds: Bounds<gpui::Pixels>,
    position: Point<gpui::Pixels>,
    on_change: &Rc<dyn Fn(&mut BroadcastApp, f32)>,
    cx: &mut Context<BroadcastApp>,
) {
    let width = f32::from(bounds.size.width).max(1.0);
    let local_x = f32::from(position.x - bounds.origin.x);
    let fraction = (local_x / width).clamp(0.0, 1.0);
    let span = (max - min).max(0.0001);
    let raw = min + fraction * span;
    let quantized = if step > 0.0 {
        ((raw - min) / step).round() * step + min
    } else {
        raw
    }
    .clamp(min, max);
    if let Some((last_id, last_value)) = this.slider_drag.as_ref()
        && last_id == id
        && (*last_value - quantized).abs() < 0.0001
    {
        return;
    }
    this.slider_drag = Some((id.to_owned(), quantized));
    on_change(this, quantized);
    cx.notify();
}

/// Slider with a value label. Click or drag across the track updates the value.
/// Track-only slider used by composite inspector rows (zone sizes, etc.).
#[allow(clippy::too_many_arguments)]
pub fn slider_track(
    cx: &mut Context<BroadcastApp>,
    id: &str,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    width: f32,
    on_change: impl Fn(&mut BroadcastApp, f32) + 'static,
) -> AnyElement {
    let width = width.max(40.);
    let span = (max - min).max(0.0001);
    let fraction = ((value - min) / span).clamp(0.0, 1.0);
    let on_change: Rc<dyn Fn(&mut BroadcastApp, f32)> = Rc::new(on_change);
    let id_owned = id.to_string();
    let bounds_cell: Rc<Cell<Option<Bounds<gpui::Pixels>>>> = Rc::new(Cell::new(None));
    let bounds_probe = bounds_cell.clone();
    let probe = canvas(
        move |bounds, _, _| bounds_probe.set(Some(bounds)),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();
    let down_bounds = bounds_cell.clone();
    let down_id = id_owned.clone();
    let down_cb = on_change.clone();
    let move_bounds = bounds_cell.clone();
    let move_id = id_owned.clone();
    let move_cb = on_change.clone();
    let up_id = id_owned.clone();
    let up_out_id = id_owned.clone();
    div()
        .id(format!("slider-{id}"))
        .relative()
        .w(px(width))
        .h(px(20.))
        .flex_none()
        .cursor_pointer()
        .child(
            div()
                .absolute()
                .left(px(0.))
                .top(px(8.5))
                .w(px(width))
                .h(px(3.))
                .rounded(px(2.))
                .bg(rgb(t::border_strong())),
        )
        .child(
            div()
                .absolute()
                .left(px(0.))
                .top(px(8.5))
                .h(px(3.))
                .w(px(width * fraction))
                .rounded(px(2.))
                .bg(rgb(t::fg())),
        )
        .child(
            div()
                .absolute()
                .left(px((width - 12.) * fraction))
                .top(px(4.))
                .w(px(12.))
                .h(px(12.))
                .rounded_full()
                .bg(rgb(t::fg())),
        )
        .child(probe)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                if let Some(bounds) = down_bounds.get() {
                    slider_emit_at(
                        this,
                        &down_id,
                        min,
                        max,
                        step,
                        bounds,
                        event.position,
                        &down_cb,
                        cx,
                    );
                }
            }),
        )
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            if event.pressed_button == Some(MouseButton::Left)
                && let Some(bounds) = move_bounds.get()
            {
                slider_emit_at(
                    this,
                    &move_id,
                    min,
                    max,
                    step,
                    bounds,
                    event.position,
                    &move_cb,
                    cx,
                );
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                if this
                    .slider_drag
                    .as_ref()
                    .is_some_and(|(active_id, _)| active_id == &up_id)
                {
                    this.slider_drag = None;
                    cx.notify();
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                if this
                    .slider_drag
                    .as_ref()
                    .is_some_and(|(active_id, _)| active_id == &up_out_id)
                {
                    this.slider_drag = None;
                    cx.notify();
                }
            }),
        )
        .into_any_element()
}

/// Slider with a value label. Click or drag across the track updates the value.
#[allow(clippy::too_many_arguments)]
pub fn slider_field(
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    display: String,
    width: f32,
    on_change: impl Fn(&mut BroadcastApp, f32) + 'static,
) -> AnyElement {
    let track = slider_track(cx, id, value, min, max, step, width, on_change);
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .min_w_0()
        .w_full()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(components::field_label(label))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(t::TEXT_XS))
                        .text_color(rgb(t::fg()))
                        .child(display),
                ),
        )
        .child(track)
        .into_any_element()
}

/// Multi-line inline text editor used for lyrics, sermon outlines and notes.
pub fn textarea_field(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: &str,
    placeholder: &str,
    on_change: impl Fn(&mut BroadcastApp, &str) + 'static,
    on_commit: impl Fn(&mut BroadcastApp, &str, u64) -> Result<(), String> + 'static,
) -> AnyElement {
    let focused = app.edit.as_ref().is_some_and(|edit| edit.id == id);
    let bounds_cell: Rc<Cell<Option<Bounds<gpui::Pixels>>>> = Rc::new(Cell::new(None));
    let active_lines = if let Some(edit) = app.edit.as_mut().filter(|edit| edit.id == id) {
        let cursor = clamp_char_boundary(&edit.value, edit.cursor);
        let cursor_line = edit.value[..cursor].matches('\n').count();
        if edit.last_scroll_line != cursor_line {
            edit.scroll_handle.scroll_to_item(cursor_line);
            edit.last_scroll_line = cursor_line;
        }
        Some((
            render_textarea_line_elements(edit),
            edit.scroll_handle.clone(),
        ))
    } else {
        None
    };
    let content = if let Some((lines, scroll_handle)) = active_lines {
        div()
            .id(format!("textarea-scroll-{id}"))
            .flex()
            .flex_col()
            .gap(px(1.))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&scroll_handle)
            .text_size(px(t::TEXT_SM))
            .text_color(rgb(t::fg()))
            .children(lines)
            .into_any_element()
    } else if value.is_empty() {
        div()
            .text_size(px(t::TEXT_SM))
            .text_color(rgb(t::faint_fg()))
            .child(placeholder.to_string())
            .into_any_element()
    } else {
        div()
            .id(format!("textarea-idle-scroll-{id}"))
            .flex()
            .flex_col()
            .gap(px(1.))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .text_size(px(t::TEXT_SM))
            .text_color(rgb(t::fg()))
            .children(
                value
                    .split('\n')
                    .map(|line| {
                        div()
                            .flex_none()
                            .min_h(px(16.))
                            .whitespace_nowrap()
                            .child(line.to_owned())
                    })
                    .collect::<Vec<_>>(),
            )
            .into_any_element()
    };
    let id_owned = id.to_string();
    let label_owned = label.to_string();
    let initial = value.to_string();
    let change = Rc::new(on_change);
    let commit = Rc::new(on_commit);
    let bounds_probe = bounds_cell.clone();
    let probe = canvas(
        move |bounds, _, _| {
            bounds_probe.set(Some(bounds));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();
    let id_for_down = id_owned.clone();
    let label_for_down = label_owned.clone();
    let initial_for_down = initial.clone();
    let change_for_down = change.clone();
    let commit_for_down = commit.clone();
    let bounds_for_down = bounds_cell.clone();
    let id_for_move = id_owned.clone();
    let bounds_for_move = bounds_cell.clone();
    let id_for_up = id_owned.clone();
    let id_for_up_out = id_owned.clone();
    let shell = div()
        .id(format!("textarea-{id}"))
        .relative()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .h(px(152.))
        .p(px(9.))
        .rounded(px(4.))
        .bg(rgb(t::bg()))
        .border_1()
        .border_color(rgb(if focused { t::border_strong() } else { t::border() }))
        .overflow_hidden()
        .cursor_text()
        .child(probe)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                let bounds = bounds_for_down.get();
                let was_active = edit_id_matches(this, &id_for_down);
                if !was_active {
                    this.begin_multiline_edit(
                        id_for_down.clone(),
                        label_for_down.clone(),
                        initial_for_down.clone(),
                        Some(change_for_down.clone()),
                        commit_for_down.clone(),
                        window,
                        cx,
                    );
                }
                let scroll_y = this
                    .edit
                    .as_ref()
                    .filter(|edit| edit.id == id_for_down)
                    .map(|edit| f32::from(edit.scroll_handle.offset().y))
                    .unwrap_or(0.0);
                let value = this
                    .edit
                    .as_ref()
                    .filter(|edit| edit.id == id_for_down)
                    .map(|edit| edit.value.clone())
                    .unwrap_or_default();
                let index = bounds.map_or(value.len(), |bounds| {
                    textarea_index_for_point(cx, &value, bounds, event.position, scroll_y)
                });
                if let Some(edit) = this.edit.as_mut().filter(|edit| edit.id == id_for_down) {
                    if event.modifiers.shift {
                        if edit.anchor.is_none() {
                            edit.anchor = Some(edit.cursor);
                        }
                        edit.cursor = index;
                    } else {
                        edit.anchor = Some(index);
                        edit.cursor = index;
                    }
                }
                this.edit_dragging = !event.modifiers.shift;
                window.focus(&this.edit_focus, cx);
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            if event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            if !this.edit_dragging || !edit_id_matches(this, &id_for_move) {
                return;
            }
            let Some(bounds) = bounds_for_move.get() else {
                return;
            };
            let scroll_y = this
                .edit
                .as_ref()
                .filter(|edit| edit.id == id_for_move)
                .map(|edit| f32::from(edit.scroll_handle.offset().y))
                .unwrap_or(0.0);
            let value = this
                .edit
                .as_ref()
                .filter(|edit| edit.id == id_for_move)
                .map(|edit| edit.value.clone())
                .unwrap_or_default();
            let index = textarea_index_for_point(cx, &value, bounds, event.position, scroll_y);
            if let Some(edit) = this.edit.as_mut().filter(|edit| edit.id == id_for_move) {
                edit.cursor = index;
            }
            cx.notify();
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                if this.edit_dragging && edit_id_matches(this, &id_for_up) {
                    this.edit_dragging = false;
                    if let Some(edit) = this.edit.as_mut()
                        && edit.anchor == Some(edit.cursor)
                    {
                        edit.anchor = None;
                    }
                    cx.notify();
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                if this.edit_dragging && edit_id_matches(this, &id_for_up_out) {
                    this.edit_dragging = false;
                    if let Some(edit) = this.edit.as_mut()
                        && edit.anchor == Some(edit.cursor)
                    {
                        edit.anchor = None;
                    }
                    cx.notify();
                }
            }),
        )
        .child(content);
    field(label, shell.into_any_element())
}

fn textarea_index_for_point(
    cx: &mut Context<BroadcastApp>,
    value: &str,
    bounds: Bounds<gpui::Pixels>,
    position: Point<gpui::Pixels>,
    scroll_y: f32,
) -> usize {
    let local_x = f32::from(position.x - bounds.origin.x) - 9.0;
    let local_y = f32::from(position.y - bounds.origin.y) - 9.0 + scroll_y;
    let lines: Vec<&str> = value.split('\n').collect();
    let line_index = ((local_y / 17.0).floor().max(0.0) as usize).min(lines.len().saturating_sub(1));
    let mut byte_offset = 0usize;
    for line in lines.iter().take(line_index) {
        byte_offset += line.len() + 1;
    }
    let line = lines.get(line_index).copied().unwrap_or("");
    let within = if line.is_empty() {
        0
    } else {
        ui_index_for_x(cx, line, local_x.max(0.0))
    };
    clamp_char_boundary(value, byte_offset + within)
}

fn render_textarea_line_elements(edit: &InlineEdit) -> Vec<AnyElement> {
    let value = &edit.value;
    let cursor = clamp_char_boundary(value, edit.cursor);
    let selection = edit_selection_bytes(edit);
    let mut lines = Vec::new();
    let mut line_start = 0usize;
    for line in value.split('\n') {
        let line_end = line_start + line.len();
        let mut row = div()
            .flex_none()
            .flex()
            .items_center()
            .w_full()
            .min_h(px(16.))
            .whitespace_nowrap()
            .text_size(px(t::TEXT_SM))
            .text_color(rgb(t::fg()));
        if let Some((lo, hi)) = selection {
            let s_lo = lo.clamp(line_start, line_end).saturating_sub(line_start);
            let s_hi = hi.clamp(line_start, line_end).saturating_sub(line_start);
            if s_lo < s_hi {
                if s_lo > 0 {
                    row = row.child(
                        div()
                            .flex_none()
                            .child(line[..s_lo].to_owned()),
                    );
                }
                row = row.child(
                    div()
                        .flex_none()
                        .bg(rgba(0x628abc55))
                        .rounded(px(2.))
                        .child(line[s_lo..s_hi].to_owned()),
                );
                if s_hi < line.len() {
                    row = row.child(
                        div()
                            .flex_none()
                            .child(line[s_hi..].to_owned()),
                    );
                }
            } else {
                row = row.child(div().flex_none().child(line.to_owned()));
            }
        } else if cursor >= line_start && cursor <= line_end {
            let column = cursor - line_start;
            if column > 0 {
                row = row.child(
                    div()
                        .flex_none()
                        .child(line[..column].to_owned()),
                );
            }
            row = row.child(
                div()
                    .flex_none()
                    .w(px(1.5))
                    .h(px(15.))
                    .bg(rgb(t::primary())),
            );
            if column < line.len() {
                row = row.child(
                    div()
                        .flex_none()
                        .child(line[column..].to_owned()),
                );
            }
        } else {
            row = row.child(div().flex_none().child(line.to_owned()));
        }
        lines.push(row.into_any_element());
        line_start = line_end + 1;
    }
    lines
}

// ---------------------------------------------------------------------------
// Native colour picker
// ---------------------------------------------------------------------------

fn color_to_hsv(color: content::Color) -> (f32, f32, f32) {
    let r = f32::from(color.r) / 255.0;
    let g = f32::from(color.g) / 255.0;
    let b = f32::from(color.b) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta <= f32::EPSILON {
        0.0
    } else if (max - r).abs() <= f32::EPSILON {
        60.0 * (((g - b) / delta) % 6.0)
    } else if (max - g).abs() <= f32::EPSILON {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    let hue = if hue < 0.0 { hue + 360.0 } else { hue };
    let saturation = if max <= f32::EPSILON { 0.0 } else { delta / max };
    (hue, saturation, max)
}

fn hsv_to_color(hue: f32, saturation: f32, value: f32) -> content::Color {
    let h = hue.rem_euclid(360.0) / 60.0;
    let s = saturation.clamp(0.0, 1.0);
    let v = value.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to_u8 = |channel: f32| ((channel + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    content::Color::rgb(to_u8(r), to_u8(g), to_u8(b))
}

fn color_u32(color: content::Color) -> u32 {
    (u32::from(color.r) << 16) | (u32::from(color.g) << 8) | u32::from(color.b)
}

fn hex_label(color: content::Color) -> String {
    format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b)
}

/// Native colour control: a colour swatch + read-only hex caption that opens
/// an inline HSV picker over the surrounding layout. No free-text colour input
/// is exposed to the operator.
pub fn color_field(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    color: content::Color,
    on_change: impl Fn(&mut BroadcastApp, content::Color) + 'static,
) -> AnyElement {
    let id_owned = id.to_string();
    let open = app.color_picker.as_ref().is_some_and(|picker| picker.id == id);
    let (current_hue, saturation, value) = color_to_hsv(color);
    let bounds_cell: Rc<Cell<Option<Bounds<gpui::Pixels>>>> = Rc::new(Cell::new(None));
    let bounds_probe = bounds_cell.clone();
    let probe = canvas(
        move |bounds, _, _| bounds_probe.set(Some(bounds)),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();
    let trigger = div()
        .id(format!("color-{id}"))
        .relative()
        .flex()
        .items_center()
        .gap(px(8.))
        .w_full()
        .h(px(32.))
        .px(px(9.))
        .rounded(px(4.))
        .bg(rgb(t::bg()))
        .border_1()
        .border_color(rgb(if open { t::border_strong() } else { t::border() }))
        .cursor_pointer()
        .child(probe)
        .child(
            div()
                .flex_none()
                .w(px(18.))
                .h(px(18.))
                .rounded(px(3.))
                .border_1()
                .border_color(rgb(t::border_strong()))
                .bg(rgb(color_u32(color))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::muted_fg()))
                .child(hex_label(color)),
        )
        .on_click(cx.listener({
            let id_owned = id_owned.clone();
            let bounds_cell = bounds_cell.clone();
            move |this, event: &ClickEvent, _, cx| {
                if this.edit.is_some() {
                    this.commit_edit(cx);
                }
                if this.color_picker.as_ref().is_some_and(|picker| picker.id == id_owned) {
                    this.color_picker = None;
                } else {
                    this.open_select = None;
                    this.open_select_anchor = None;
                    let anchor = bounds_cell
                        .get()
                        .map(|bounds| {
                            (
                                f32::from(bounds.origin.x),
                                f32::from(bounds.origin.y),
                                f32::from(bounds.size.width),
                            )
                        })
                        .unwrap_or_else(|| {
                            let position = event.position();
                            (f32::from(position.x), f32::from(position.y), 220.0)
                        });
                    this.color_picker = Some(ColorPickerState {
                        id: id_owned.clone(),
                        hue: current_hue,
                        x: anchor.0,
                        y: anchor.1,
                        width: anchor.2,
                    });
                }
                cx.notify();
            }
        }));
    let mut wrapper = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .min_w_0()
        .w_full()
        .child(components::field_label(label))
        .child(trigger);
    if open {
        let picker_state = app.color_picker.as_ref().cloned().unwrap();
        let hue = picker_state.hue;
        let panel_width = picker_state.width.max(240.0).min(280.0);
        let sv_width = panel_width - 16.0;
        let sv_height = 140.0_f32;
        let hue_height = 14.0_f32;
        let on_change: Rc<dyn Fn(&mut BroadcastApp, content::Color)> = Rc::new(on_change);
        let sv_bounds: Rc<Cell<Option<Bounds<gpui::Pixels>>>> = Rc::new(Cell::new(None));
        let hue_bounds: Rc<Cell<Option<Bounds<gpui::Pixels>>>> = Rc::new(Cell::new(None));
        let sv_probe = sv_bounds.clone();
        let hue_probe = hue_bounds.clone();
        let hue_color = color_u32(hsv_to_color(hue, 1.0, 1.0));
        let sv_cb_down = on_change.clone();
        let sv_cb_move = on_change.clone();
        let hue_cb_down = on_change.clone();
        let hue_cb_move = on_change.clone();
        let sv_bounds_down = sv_bounds.clone();
        let sv_bounds_move = sv_bounds.clone();
        let hue_bounds_down = hue_bounds.clone();
        let hue_bounds_move = hue_bounds.clone();
        let sv_area = div()
            .id(format!("color-sv-{id}"))
            .relative()
            .w(px(sv_width))
            .h(px(sv_height))
            .rounded(px(4.))
            .overflow_hidden()
            .cursor_pointer()
            .bg(rgb(hue_color))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(linear_gradient(
                        90.0,
                        linear_color_stop(rgba(0xffffffff), 0.0),
                        linear_color_stop(rgba(0xffffff00), 1.0),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(rgba(0x00000000), 0.0),
                        linear_color_stop(rgba(0x000000ff), 1.0),
                    )),
            )
            .child(
                canvas(
                    move |bounds, _, _| sv_probe.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .absolute()
                    .left(px((saturation * sv_width - 4.0).clamp(0.0, sv_width - 8.0)))
                    .top(px(((1.0 - value) * sv_height - 4.0).clamp(0.0, sv_height - 8.0)))
                    .w(px(8.))
                    .h(px(8.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(0xffffff))
                    .bg(rgb(color_u32(color))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if this.edit.is_some() {
                        this.commit_edit(cx);
                    }
                    if let Some(bounds) = sv_bounds_down.get() {
                        let x = f32::from(event.position.x - bounds.origin.x) / sv_width;
                        let y = f32::from(event.position.y - bounds.origin.y) / sv_height;
                        let hue = this
                            .color_picker
                            .as_ref()
                            .map_or(hue, |picker| picker.hue);
                        let next = hsv_to_color(
                            hue,
                            x.clamp(0.0, 1.0),
                            (1.0 - y).clamp(0.0, 1.0),
                        );
                        sv_cb_down(this, next);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                if let Some(bounds) = sv_bounds_move.get() {
                    let x = f32::from(event.position.x - bounds.origin.x) / sv_width;
                    let y = f32::from(event.position.y - bounds.origin.y) / sv_height;
                    let hue = this
                        .color_picker
                        .as_ref()
                        .map_or(hue, |picker| picker.hue);
                    let next = hsv_to_color(hue, x.clamp(0.0, 1.0), (1.0 - y).clamp(0.0, 1.0));
                    sv_cb_move(this, next);
                    cx.notify();
                }
            }));
        let hue_stops = [0.0_f32, 60.0, 120.0, 180.0, 240.0, 300.0, 360.0];
        let mut hue_bar = div()
            .id(format!("color-hue-{id}"))
            .relative()
            .flex()
            .flex_row()
            .w(px(sv_width))
            .h(px(hue_height))
            .rounded(px(4.))
            .overflow_hidden()
            .cursor_pointer();
        for index in 0..6 {
            let from = color_u32(hsv_to_color(hue_stops[index], 1.0, 1.0));
            let to = color_u32(hsv_to_color(hue_stops[index + 1], 1.0, 1.0));
            hue_bar = hue_bar.child(
                div().flex_1().h_full().bg(linear_gradient(
                    90.0,
                    linear_color_stop(rgb(from), 0.0),
                    linear_color_stop(rgb(to), 1.0),
                )),
            );
        }
        hue_bar = hue_bar
            .child(
                canvas(
                    move |bounds, _, _| hue_probe.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .absolute()
                    .left(px(((hue / 360.0) * sv_width - 1.5).clamp(0.0, sv_width - 3.0)))
                    .top(px(0.))
                    .w(px(3.))
                    .h(px(hue_height))
                    .bg(rgb(0xffffff))
                    .border_1()
                    .border_color(rgb(0x00000066)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if this.edit.is_some() {
                        this.commit_edit(cx);
                    }
                    if let Some(bounds) = hue_bounds_down.get() {
                        let fraction =
                            (f32::from(event.position.x - bounds.origin.x) / sv_width).clamp(0.0, 1.0);
                        let next_hue = fraction * 359.999;
                        if let Some(picker) = this.color_picker.as_mut() {
                            picker.hue = next_hue;
                        }
                        let (_, s, v) = color_to_hsv(color);
                        let next = hsv_to_color(next_hue, s, v);
                        hue_cb_down(this, next);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                if let Some(bounds) = hue_bounds_move.get() {
                    let fraction =
                        (f32::from(event.position.x - bounds.origin.x) / sv_width).clamp(0.0, 1.0);
                    let next_hue = fraction * 359.999;
                    if let Some(picker) = this.color_picker.as_mut() {
                        picker.hue = next_hue;
                    }
                    let (_, s, v) = color_to_hsv(color);
                    let next = hsv_to_color(next_hue, s, v);
                    hue_cb_move(this, next);
                    cx.notify();
                }
            }));
        let preset_colors = [
            content::Color::WHITE,
            content::Color::BLACK,
            content::Color::rgb(0xd5, 0x34, 0x34),
            content::Color::rgb(0xe6, 0x78, 0x28),
            content::Color::rgb(0xf2, 0xc9, 0x4c),
            content::Color::rgb(0x4a, 0x96, 0x74),
            content::Color::rgb(0x62, 0x8a, 0xbc),
            content::Color::rgb(0x8b, 0x5c, 0xf6),
        ];
        let mut presets = div().flex().flex_row().gap(px(5.)).w_full();
        for (index, preset) in preset_colors.into_iter().enumerate() {
            let preset_cb = on_change.clone();
            presets = presets.child(
                div()
                    .id(format!("color-preset-{id}-{index}"))
                    .w(px(20.))
                    .h(px(20.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgb(t::border_strong()))
                    .bg(rgb(color_u32(preset)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.edit.is_some() {
                            this.commit_edit(cx);
                        }
                        let (h, _, _) = color_to_hsv(preset);
                        if let Some(picker) = this.color_picker.as_mut() {
                            picker.hue = h;
                        }
                        preset_cb(this, preset);
                        cx.notify();
                    })),
            );
        }
        let hex_change = on_change.clone();
        let hex_commit = on_change.clone();
        let hex_id = format!("color-hex-{id}");
        let hex_input = text_field(
            app,
            cx,
            &hex_id,
            "",
            &hex_label(color),
            "#RRGGBB",
            move |this, value| {
                if let Ok(parsed) = content::Color::from_hex(value) {
                    let (h, _, _) = color_to_hsv(parsed);
                    if let Some(picker) = this.color_picker.as_mut() {
                        picker.hue = h;
                    }
                    hex_change(this, parsed);
                }
            },
            move |this, value, _| {
                let parsed = content::Color::from_hex(value)
                    .map_err(|_| "Enter a 6-digit hex colour like #FFFFFF.".to_owned())?;
                let (h, _, _) = color_to_hsv(parsed);
                if let Some(picker) = this.color_picker.as_mut() {
                    picker.hue = h;
                }
                hex_commit(this, parsed);
                Ok(())
            },
        );
        let picker = div()
            .id(format!("color-picker-{id}"))
            .flex()
            .flex_col()
            .gap(px(8.))
            .w(px(panel_width))
            .p(px(8.))
            .rounded(px(6.))
            .bg(rgb(t::card_raised()))
            .border_1()
            .border_color(rgb(t::border_strong()))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.edit.is_some() {
                    this.commit_edit(cx);
                }
                this.color_picker = None;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .w(px(26.))
                            .h(px(26.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(t::border_strong()))
                            .bg(rgb(color_u32(color))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(components::field_label("Hex"))
                            .child(hex_input),
                    ),
            )
            .child(sv_area)
            .child(hue_bar)
            .child(presets);
        wrapper = wrapper.child(
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .position(point(px(picker_state.x), px(picker_state.y + 32.0 + 5.0)))
                    .snap_to_window_with_margin(px(8.))
                    .child(picker),
            )
            .priority(140),
        );
    }
    wrapper.into_any_element()
}
