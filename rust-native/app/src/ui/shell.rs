//! Restored Live Psalms studio shell for the GPUI application.
//!
//! Layout (matching the original interface specification): 48px header, 300px
//! six-tab library, flexible Preview/Programme/Broadcast centre, 292px Service
//! panel and 56px production footer. Content comes from the authoritative
//! `app-core` snapshot and every mutation is a typed content command.

use std::sync::Arc;

use app_commands::ContentAction;
use app_state::AppSnapshot;
use broadcast_core::scene::model::SceneElement;
use broadcast_core::studio::ProgrammeSource;
use content::{
    BackgroundOrigin, ContentReadModel, MediaAsset, MediaAssetKind, ServiceItem, ServiceItemKind,
    ServiceItemSource, SongUsageAction, Transition, TransitionKind, resolve_effective_background,
};
use gpui::{
    Anchor, AnyElement, Context, ObjectFit, PathPromptOptions, SharedString, anchored, deferred,
    div, img, point, prelude::*, px, rgb, rgba,
};

use crate::app::{
    BackgroundTargetScope, BroadcastApp, MediaCategoryFilter, MediaEndBehavior, MediaLibraryMode,
    NoticeTone, Screen,
};
use crate::ui::components::{self, BtnKind};
use crate::ui::forms;
use crate::ui::phase3;
use crate::ui::theme as t;
use crate::ui::widgets;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryTab {
    Songs,
    Bible,
    Slides,
    Ticker,
    Media,
    Themes,
}

impl LibraryTab {
    pub const ALL: [Self; 6] = [
        Self::Songs,
        Self::Bible,
        Self::Slides,
        Self::Ticker,
        Self::Media,
        Self::Themes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Songs => "Songs",
            Self::Bible => "Bible",
            Self::Slides => "Slides",
            Self::Ticker => "Ticker",
            Self::Media => "Media",
            Self::Themes => "Themes",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlideViewMode {
    Grid,
    List,
    Reflow,
}

impl SlideViewMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Grid => "Slides",
            Self::List => "List",
            Self::Reflow => "Reflow",
        }
    }
}

fn mini_btn(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    kind: BtnKind,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    let base = div()
        .id(id.into())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(24.))
        .px(px(7.))
        .rounded(px(4.))
        .text_size(px(t::TEXT_2XS))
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

fn monitor_action(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    secondary: bool,
    _compact: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    let base = div()
        .id(id.into())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(20.))
        .px(px(6.))
        .rounded(px(4.))
        .text_size(px(t::TEXT_2XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .cursor_pointer()
        .child(label);
    let styled = if secondary {
        base.bg(rgb(t::card_raised()))
            .text_color(rgb(t::fg()))
            .border_1()
            .border_color(rgb(t::border_strong()))
            .hover(|style| style.bg(rgb(t::accent())))
    } else {
        base.bg(rgba(0x00000000))
            .text_color(rgb(t::muted_fg()))
            .hover(|style| style.bg(rgb(t::accent())).text_color(rgb(t::fg())))
    };
    styled.on_click(on_click).into_any_element()
}

fn monitor_tab(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    selected: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    div()
        .id(id.into())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(18.))
        .px(px(6.))
        .rounded(px(2.))
        .text_size(px(t::TEXT_2XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .cursor_pointer()
        .when(selected, |el| el.bg(rgb(t::accent())).text_color(rgb(t::fg())))
        .when(!selected, |el| {
            el.text_color(rgb(t::muted_fg()))
                .hover(|style| style.text_color(rgb(t::fg())))
        })
        .child(label)
        .on_click(on_click)
        .into_any_element()
}

fn monitor_segment(children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(1.))
        .p(px(1.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(t::border()))
        .bg(rgba(t::alpha(t::bg(), 0x99)))
        .children(children)
        .into_any_element()
}

fn monitor_toggle_chip(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    active: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    div()
        .id(id.into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .h(px(22.))
        .px(px(7.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(if active {
            t::live_line()
        } else {
            t::border()
        }))
        .bg(if active {
            rgba(t::live_bg())
        } else {
            rgba(t::alpha(t::bg(), 0x99))
        })
        .text_size(px(t::TEXT_2XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .text_color(rgb(if active { t::live() } else { t::muted_fg() }))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(t::accent())))
        .on_click(on_click)
        .child(
            div()
                .size(px(5.))
                .rounded_full()
                .bg(rgb(if active {
                    t::live()
                } else {
                    t::alpha(t::muted_fg(), 0x88)
                })),
        )
        .child(label)
        .into_any_element()
}

fn meter_fraction(level: f32) -> f32 {
    let db = if !level.is_finite() || level <= 0.0 {
        -60.0
    } else {
        20.0 * level.min(1.0).log10()
    };
    ((db.clamp(-60.0, 0.0) + 60.0) / 60.0).clamp(0.0, 1.0)
}

fn meter_bar(level: f32, height: f32) -> AnyElement {
    let fraction = meter_fraction(level);
    let green = fraction.min(0.70) * height;
    let yellow = (fraction - 0.70).clamp(0.0, 0.15) * height;
    let red = (fraction - 0.85).clamp(0.0, 0.15) * height;
    let peak = (fraction * height).clamp(0.0, height);
    let mut bar = div()
        .relative()
        .flex_none()
        .w(px(4.))
        .h(px(height))
        .rounded(px(1.))
        .overflow_hidden()
        .bg(rgba(0xffffff1a));
    if green > 0.0 {
        bar = bar.child(
            div()
                .absolute()
                .left(px(0.))
                .bottom(px(0.))
                .w_full()
                .h(px(green))
                .bg(rgb(0x22c55e)),
        );
    }
    if yellow > 0.0 {
        bar = bar.child(
            div()
                .absolute()
                .left(px(0.))
                .bottom(px(green))
                .w_full()
                .h(px(yellow))
                .bg(rgb(0xeab308)),
        );
    }
    if red > 0.0 {
        bar = bar.child(
            div()
                .absolute()
                .left(px(0.))
                .bottom(px(green + yellow))
                .w_full()
                .h(px(red))
                .bg(rgb(0xef4444)),
        );
    }
    bar = bar.child(
        div()
            .absolute()
            .left(px(0.))
            .bottom(px(peak))
            .w_full()
            .h(px(1.))
            .bg(rgba(0xffffffcc)),
    );
    bar.into_any_element()
}

fn broadcast_audio_meter(left: f32, right: f32) -> AnyElement {
    let bar_height = t::SHELL_MONITOR_H - 18.0;
    div()
        .absolute()
        .right(px(6.))
        .top(px(6.))
        .bottom(px(6.))
        .flex()
        .flex_row()
        .items_end()
        .gap(px(3.))
        .rounded(px(2.))
        .bg(rgba(0x00000073))
        .p(px(2.))
        .child(meter_bar(left, bar_height))
        .child(meter_bar(right, bar_height))
        .into_any_element()
}

fn meta_text(text: impl Into<SharedString>) -> AnyElement {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(t::TEXT_XS))
        .text_color(rgb(t::muted_fg()))
        .child(text.into())
        .into_any_element()
}

fn meta_text_compact(text: impl Into<SharedString>) -> AnyElement {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(t::TEXT_2XS))
        .text_color(rgb(t::muted_fg()))
        .child(text.into())
        .into_any_element()
}

fn body_text(text: impl Into<SharedString>) -> AnyElement {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(t::TEXT_SM))
        .font_weight(t::WEIGHT_MEDIUM)
        .text_color(rgb(t::fg()))
        .child(text.into())
        .into_any_element()
}

fn service_title_text(text: impl Into<SharedString>) -> AnyElement {
    compact_title_text(text)
}

fn compact_title_text(text: impl Into<SharedString>) -> AnyElement {
    div()
        .min_w(px(0.))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(t::TEXT_XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .text_color(rgb(t::fg()))
        .child(text.into())
        .into_any_element()
}

fn empty_state(title: &str, description: &str) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .w_full()
        .flex_1()
        .min_h(px(120.))
        .p(px(t::GAP_4))
        .text_center()
        .child(
            div()
                .text_size(px(t::TEXT_SM))
                .font_weight(t::WEIGHT_MEDIUM)
                .text_color(rgb(t::fg()))
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::muted_fg()))
                .child(description.to_string()),
        )
        .into_any_element()
}

pub fn render(
    app: &mut BroadcastApp,
    viewport_width: f32,
    cx: &mut Context<BroadcastApp>,
) -> AnyElement {
    let Some(services) = app.services.as_ref() else {
        return render_boot_error(app, cx);
    };
    let snapshot = services.snapshot().clone();

    let header = render_header(app, cx, &snapshot);
    let library = render_library(app, cx, &snapshot.content, &snapshot.metadata);
    let centre = render_centre(app, cx, &snapshot, viewport_width);
    let service_panel = render_service_panel(app, cx, &snapshot.content);
    let footer = render_footer(app, cx, &snapshot.content);

    let mut root = div()
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .font_family("Inter")
        .bg(rgb(t::bg()))
        .text_color(rgb(t::fg()))
        .text_size(px(t::TEXT_SM))
        .overflow_hidden()
        .child(header);
    if let Some(notice) = render_shell_notice(app, cx) {
        root = root.child(notice);
    }
    root = root.child(
        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(library)
            .child(centre)
            .child(service_panel),
    );
    if let Some(music_bar) = render_media_player_bar(app, cx, &snapshot.content) {
        root = root.child(music_bar);
    }
    root = root.child(footer);
    if app.more_menu_open {
        root = root.child(render_more_menu(app, cx, &snapshot));
    }
    if app.outputs_menu_open {
        root = root.child(render_outputs_menu(app, cx));
    }
    if app.shell_timer_options_open {
        root = root.child(render_timer_options(app, cx));
    }
    if app.settings_open {
        root = root.child(crate::ui::settings::render(app, cx, &snapshot));
    }
    if app.streaming.open {
        root = root.child(crate::ui::streaming::render(app, cx));
    }
    if app.scene_editor_open {
        root = root.child(crate::ui::editor::render_modal(app, cx));
    }
    if app.scene_rename_id.is_some() {
        root = root.child(render_scene_rename_modal(app, cx));
    }
    if app.scene_menu_scene_id.is_some() {
        root = root.child(render_scene_options_popup(app, cx));
    }
    if app.scenes_add_menu_open {
        root = root.child(render_scenes_add_popup(app, cx));
    }
    if app.scenes_video_menu_open {
        root = root.child(render_scenes_video_popup(app, cx, &snapshot.content));
    }
    if app.service_item_menu.is_some() {
        root = root.child(render_service_item_popup(app, cx, &snapshot.content));
    }
    if app.service_add_open {
        root = root.child(render_service_add_popup(app, cx, &snapshot.content));
    }
    if app.service_options_open {
        root = root.child(render_service_options_popup(app, cx, &snapshot.content));
    }
    if app.service_rename_id.is_some() {
        root = root.child(render_service_rename_modal(app, cx));
    }
    if app.confirm_end_stream {
        root = root.child(render_end_stream_confirm(app, cx));
    }
    if let Some(overlay) = phase3::render_overlay(app, cx, &snapshot) {
        root = root.child(overlay);
    }
    root.into_any_element()
}

fn render_boot_error(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let message = app
        .services_error
        .clone()
        .unwrap_or_else(|| "Application core is not available.".to_owned());
    let mut body = div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(t::GAP_3))
        .flex_1()
        .w_full()
        .p(px(t::GAP_5))
        .text_center()
        .child(
            div()
                .text_size(px(t::TEXT_BASE))
                .font_weight(t::WEIGHT_SEMIBOLD)
                .text_color(rgb(t::fg()))
                .child("Live Psalms could not start the application core"),
        )
        .child(
            div()
                .max_w(px(620.))
                .text_size(px(t::TEXT_SM))
                .text_color(rgb(t::muted_fg()))
                .child(message),
        );
    body = body.child(components::btn(
        "boot-retry",
        "Retry startup",
        BtnKind::Primary,
        cx.listener(|this, _, _, cx| {
            this.retry_core_bootstrap();
            cx.notify();
        }),
    ));
    div()
        .flex()
        .flex_col()
        .size_full()
        .font_family("Inter")
        .bg(rgb(t::bg()))
        .text_color(rgb(t::fg()))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(t::SHELL_HEADER_H))
                .px(px(t::GAP_3))
                .bg(rgb(t::card()))
                .border_b_1()
                .border_color(rgb(t::border()))
                .child(
                    div()
                        .text_size(px(t::TEXT_BASE))
                        .font_weight(t::WEIGHT_SEMIBOLD)
                        .child("Live Psalms"),
                ),
        )
        .child(body)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Header
// ---------------------------------------------------------------------------

fn render_header(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let content = &snapshot.content;
    let service_title = selected_service(content)
        .map(|service| service.title.clone())
        .unwrap_or_else(|| "No service".to_owned());
    let display_count = content.outputs.displays.len();
    let display_label = if display_count == 0 {
        "No displays".to_owned()
    } else {
        format!(
            "{display_count} display{}",
            if display_count == 1 { "" } else { "s" }
        )
    };
    let lifecycle_label = match snapshot.lifecycle {
        app_state::LifecycleState::Ready => "Saved",
        app_state::LifecycleState::Initializing => "Starting",
        app_state::LifecycleState::ShuttingDown => "Closing",
        app_state::LifecycleState::Stopped => "Stopped",
    };

    let is_light = snapshot.settings.theme == app_config::ThemePreference::Light;
    let theme_button = components::btn(
        "shell-theme",
        if is_light { "Light" } else { "Dark" },
        BtnKind::Ghost,
        cx.listener(move |this, _, _, cx| {
            this.dispatch_command(app_commands::AppCommand::SetTheme {
                theme: if is_light {
                    app_config::ThemePreference::Dark
                } else {
                    app_config::ThemePreference::Light
                },
            });
            cx.notify();
        }),
    );

    div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(t::GAP_3))
        .h(px(t::SHELL_HEADER_H))
        .px(px(t::GAP_3))
        .bg(rgb(t::card()))
        .border_b_1()
        .border_color(rgb(t::border()))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(24.))
                        .rounded(px(5.))
                        .bg(rgb(t::accent()))
                        .border_1()
                        .border_color(rgb(t::border_strong()))
                        .text_size(px(10.))
                        .font_weight(t::WEIGHT_SEMIBOLD)
                        .text_color(rgb(t::primary()))
                        .child("LP"),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(t::TEXT_BASE))
                                        .font_weight(t::WEIGHT_SEMIBOLD)
                                        .text_color(rgb(t::fg()))
                                        .child("Live Psalms"),
                                )
                                .child(
                                    div()
                                        .size(px(4.))
                                        .rounded_full()
                                        .bg(rgb(t::muted_fg())),
                                )
                                .child(
                                    div()
                                        .text_size(px(t::TEXT_XS))
                                        .text_color(rgb(t::muted_fg()))
                                        .child(lifecycle_label),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(meta_text(service_title))
                                .child(
                                    div()
                                        .text_size(px(t::TEXT_XS))
                                        .text_color(rgb(t::muted_fg()))
                                        .child("·"),
                                )
                                .child(meta_text(display_label)),
                        ),
                ),
        )
        .child(div().flex_1().min_w_0())
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .child(components::btn(
                    "shell-search-open",
                    "Search",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.phase3.close_all();
                        this.phase3.search_open = true;
                        this.phase3.search_query.clear();
                        this.more_menu_open = false;
                        this.outputs_menu_open = false;
                        this.settings_open = false;
                        this.open_select = None;
                        cx.notify();
                    }),
                ))
                .child(theme_button)
                .child({
                    let active_outputs = app
                        .output_windows
                        .keys()
                        .filter(|mode| !matches!(mode, crate::ui::output_window::OutputWindowMode::Multiview))
                        .count();
                    let label = format!("Outputs · {active_outputs}");
                    components::btn(
                        "shell-outputs",
                        label,
                        BtnKind::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.outputs_menu_open = !this.outputs_menu_open;
                            this.more_menu_open = false;
                            this.settings_open = false;
                            this.open_select = None;
                            cx.notify();
                        }),
                    )
                })
                .child(components::btn(
                    "shell-more",
                    "More",
                    BtnKind::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.more_menu_open = !this.more_menu_open;
                        this.outputs_menu_open = false;
                        this.settings_open = false;
                        this.open_select = None;
                        this.service_item_menu = None;
                        this.service_item_menu_position = None;
                        this.service_add_open = false;
                        this.service_options_open = false;
                        this.scene_menu_scene_id = None;
                        this.scene_menu_position = None;
                        this.scenes_add_menu_open = false;
                        this.scenes_video_menu_open = false;
                        cx.notify();
                    }),
                )),
        )
        .into_any_element()
}

fn render_outputs_menu(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    use crate::ui::output_window::OutputWindowMode as Mode;
    let mut menu = div()
        .id("outputs-menu")
        .absolute()
        .right(px(t::GAP_3))
        .top(px(t::SHELL_HEADER_H + 6.0))
        .w(px(274.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .p(px(t::GAP_2))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .occlude()
        .child(
            div()
                .px(px(6.))
                .py(px(4.))
                .text_size(px(t::TEXT_2XS))
                .font_weight(t::WEIGHT_SEMIBOLD)
                .text_color(rgb(t::muted_fg()))
                .child("Program outputs"),
        );
    for (mode, label, meta) in [
        (Mode::Audience, mode_label_audience(), Mode::Audience.menu_meta()),
        (Mode::Stage, mode_label_stage(), Mode::Stage.menu_meta()),
        (Mode::LedWall, mode_label_led(), Mode::LedWall.menu_meta()),
    ] {
        let open = app.output_window_open(mode);
        menu = menu.child(
            div()
                .id(format!("outputs-menu-{}", mode.app_id()))
                .flex()
                .items_center()
                .gap(px(8.))
                .w_full()
                .px(px(6.))
                .py(px(6.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(t::accent())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_output_window(mode, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(14.))
                        .rounded(px(2.))
                        .border_1()
                        .border_color(rgb(t::border_strong()))
                        .text_size(px(t::TEXT_2XS))
                        .text_color(rgb(t::fg()))
                        .child(if open { "✓" } else { "" }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(t::TEXT_XS))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .text_color(rgb(t::fg()))
                        .child(label.to_owned()),
                )
                .child(components::meta(meta.to_owned())),
        );
    }
    menu = menu
        .child(div().w_full().h(px(1.)).my(px(4.)).bg(rgb(t::border())))
        .child(
            div()
                .id("outputs-menu-streaming-setup")
                .flex()
                .items_center()
                .w_full()
                .px(px(6.))
                .py(px(6.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(t::accent())))
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::fg()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_streaming_setup();
                    cx.notify();
                }))
                .child("Streaming setup…"),
        );
    menu.into_any_element()
}

fn mode_label_audience() -> &'static str {
    "Audience screen"
}

fn mode_label_stage() -> &'static str {
    "Stage display"
}

fn mode_label_led() -> &'static str {
    "LED wall"
}

fn more_menu_row(
    id: &str,
    label: &str,
    cx: &mut Context<BroadcastApp>,
    on_click: impl Fn(&mut BroadcastApp, &mut Context<BroadcastApp>) + 'static,
) -> AnyElement {
    div()
        .id(id.to_owned())
        .flex()
        .items_center()
        .w_full()
        .h(px(26.))
        .px(px(8.))
        .rounded(px(2.))
        .cursor_pointer()
        .text_size(px(t::TEXT_XS))
        .text_color(rgb(t::fg()))
        .hover(|style| style.bg(rgb(t::accent())))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.more_menu_open = false;
            on_click(this, cx);
            cx.notify();
        }))
        .child(label.to_owned())
        .into_any_element()
}

fn render_more_menu(
    _app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let service = selected_service(&snapshot.content)
        .map(|service| service.title.clone())
        .unwrap_or_else(|| "No service".to_owned());
    let menu = div()
        .id("more-menu-popup")
        .absolute()
        .right(px(t::GAP_3))
        .top(px(t::SHELL_HEADER_H + 6.0))
        .w(px(250.))
        .flex()
        .flex_col()
        .gap(px(1.))
        .p(px(4.))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .occlude()
        .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .child(
            div()
                .px(px(6.))
                .py(px(4.))
                .text_size(px(t::TEXT_2XS))
                .font_weight(t::WEIGHT_SEMIBOLD)
                .text_color(rgb(t::muted_fg()))
                .child("PRESENTING"),
        )
        .child(more_menu_row(
            "more-sermon-outline",
            "Sermon outline",
            cx,
            |this, _| {
                this.phase3.close_all();
                this.phase3.sermon_open = true;
            },
        ))
        .child(more_menu_row(
            "more-slide-settings",
            "Slide settings",
            cx,
            |this, _| {
                this.phase3.close_all();
                this.phase3.slide_settings_open = true;
            },
        ))
        .child(div().h(px(1.)).my(px(3.)).bg(rgb(t::border())))
        .child(
            div()
                .px(px(6.))
                .py(px(4.))
                .text_size(px(t::TEXT_2XS))
                .font_weight(t::WEIGHT_SEMIBOLD)
                .text_color(rgb(t::muted_fg()))
                .child("WORKSPACE"),
        )
        .child(more_menu_row(
            "more-nav-scene-editor",
            "Scene editor",
            cx,
            |this, cx| this.open_scene_editor_modal(cx),
        ))
        .child(more_menu_row(
            "more-nav-network",
            "Network",
            cx,
            |this, cx| this.open_workspace(Screen::Network, cx),
        ))
        .child(more_menu_row(
            "more-nav-diagnostics",
            "Diagnostics",
            cx,
            |this, cx| this.open_workspace(Screen::Diagnostics, cx),
        ))
        .child(more_menu_row(
            "more-service-manager",
            "Services",
            cx,
            |this, _| {
                this.phase3.close_all();
                this.phase3.service_manager_open = true;
            },
        ))
        .child(div().h(px(1.)).my(px(3.)).bg(rgb(t::border())))
        .child(more_menu_row(
            "more-check-updates",
            "Check for updates",
            cx,
            |this, _| this.check_for_updates(),
        ))
        .child(more_menu_row(
            "more-settings",
            "Settings",
            cx,
            |this, _| {
                this.settings_open = true;
            },
        ))
        .child(
            div()
                .px(px(6.))
                .pt(px(4.))
                .text_size(px(t::TEXT_2XS))
                .text_color(rgb(t::muted_fg()))
                .child(format!("{service} · App {}", snapshot.app_version)),
        );
    menu.into_any_element()
}

fn render_shell_notice(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
) -> Option<AnyElement> {
    let notice = app.notice.as_ref()?;
    let (fg, bg, line) = match notice.tone {
        NoticeTone::Success => (
            t::success(),
            t::success_bg(),
            t::success_line(),
        ),
        NoticeTone::Warning => (
            t::warning(),
            t::warning_bg(),
            t::warning_line(),
        ),
        NoticeTone::Error => (t::live(), t::live_bg(), t::live_line()),
    };
    let text = notice.text.clone();
    Some(
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(t::GAP_2))
            .min_h(px(34.))
            .px(px(t::GAP_3))
            .py(px(5.))
            .bg(rgba(bg))
            .border_b_1()
            .border_color(rgba(line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(t::TEXT_SM))
                    .text_color(rgb(fg))
                    .text_ellipsis()
                    .child(text),
            )
            .child(components::btn(
                "shell-notice-dismiss",
                "Dismiss",
                BtnKind::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.clear_notice();
                    cx.notify();
                }),
            ))
            .into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// Left library (six tabs)
// ---------------------------------------------------------------------------

fn render_library(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
    snapshot_metadata: &std::collections::BTreeMap<String, String>,
) -> AnyElement {
    let mut tabs = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .h(px(40.))
        .px(px(4.))
        .gap(px(2.))
        .border_b_1()
        .border_color(rgb(t::border()));
    for tab in LibraryTab::ALL {
        let selected = app.library_tab == tab;
        let tab_id = format!("library-tab-{}", tab.label());
        tabs = tabs.child(
            div()
                .id(tab_id)
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_center()
                .h(px(30.))
                .rounded(px(4.))
                .text_size(px(t::TEXT_2XS))
                .font_weight(t::WEIGHT_MEDIUM)
                .cursor_pointer()
                .when(selected, |el| {
                    el.bg(rgb(t::accent())).text_color(rgb(t::fg()))
                })
                .when(!selected, |el| {
                    el.text_color(rgb(t::muted_fg())).hover(|s| {
                        s.bg(rgb(t::accent())).text_color(rgb(t::fg()))
                    })
                })
                .child(tab.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.library_tab != tab {
                        this.library_tab = tab;
                        this.edit = None;
                        this.open_select = None;
                        this.shell_filter.clear();
                        this.shell_show_ticker_targets = false;
                    }
                    cx.notify();
                })),
        );
    }

    let body = match app.library_tab {
        LibraryTab::Songs => render_songs_library(app, cx, content),
        LibraryTab::Bible => crate::ui::bible::render_bible_library(app, cx, content),
        LibraryTab::Slides => render_slides_library(app, cx, content),
        LibraryTab::Ticker => render_ticker_library(app, cx, snapshot_metadata),
        LibraryTab::Media => render_media_library(app, cx, content, snapshot_metadata),
        LibraryTab::Themes => render_themes_library(app, cx, content, snapshot_metadata),
    };

    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(t::SHELL_LIBRARY_W))
        .h_full()
        .min_h_0()
        .bg(rgb(t::card()))
        .border_r_1()
        .border_color(rgb(t::border()))
        .child(tabs)
        .child(body)
        .into_any_element()
}

fn library_heading(title: &str, meta: String, action: Option<AnyElement>) -> AnyElement {
    let mut row = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_2))
        .h(px(t::SHELL_PANEL_HEADER_H))
        .px(px(t::GAP_3))
        .border_b_1()
        .border_color(rgb(t::border()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(t::GAP_2))
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .text_color(rgb(t::fg()))
                        .child(title.to_string()),
                )
                .child(meta_text(meta)),
        );
    if let Some(action) = action {
        row = row.child(action);
    }
    row.into_any_element()
}

fn list_scroll(id: &str, children: Vec<AnyElement>) -> AnyElement {
    div()
        .id(id.to_string())
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .children(children)
        .into_any_element()
}

fn render_songs_library(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
) -> AnyElement {
    let heading = library_heading(
        "Songs",
        format!("{} of {}", content.filtered_song_ids.len(), content.songs.len()),
        Some(components::btn(
            "song-new",
            "New song",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.phase3.close_all();
                this.phase3.song_editor = Some(phase3::SongDraft::new());
                cx.notify();
            }),
        )),
    );
    let song_query = content.song_query.clone();
    let search_row = div()
        .flex()
        .flex_none()
        .px(px(t::GAP_3))
        .py(px(t::GAP_2))
        .child(forms::bare_text_field(
            app,
            cx,
            "songs-search",
            &song_query,
            "Search songs",
            |this, value| {
                this.dispatch_content(ContentAction::SetSongQuery {
                    query: value.to_owned(),
                });
            },
            |_, _, _| Ok(()),
        ));
    let mut rows = Vec::new();
    for song_id in &content.filtered_song_ids {
        let Some(song) = content.songs.iter().find(|song| &song.id == song_id) else {
            continue;
        };
        let selected = content.selected_song_id.as_deref() == Some(song.id.as_str());
        let id_click = song.id.clone();
        let id_add = song.id.clone();
        let menu_key = format!("song:{}", song.id);
        let menu_open = app.phase3.row_menu.as_deref() == Some(menu_key.as_str());
        let artist = if song.artist.trim().is_empty() {
            song.authors.join(", ")
        } else {
            song.artist.clone()
        };
        let meta = format!(
            "{} · {} section{}",
            if artist.trim().is_empty() { "Unknown" } else { &artist },
            song.sections.len(),
            if song.sections.len() == 1 { "" } else { "s" }
        );
        let mut outer = div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(rgb(t::border()))
            .when(selected, |el| el.bg(rgb(t::accent())))
            .child(
                div()
                    .id(format!("song-row-{}", song.id))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(t::GAP_2))
                    .w_full()
                    .px(px(t::GAP_3))
                    .py(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(t::accent_hover())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.phase3.row_menu = None;
                        this.dispatch_content(ContentAction::SelectSong {
                            id: id_click.clone(),
                        });
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .flex_1()
                            .min_w_0()
                            .child(body_text(song.title.clone()))
                            .child(meta_text(meta)),
                    )
                    .child(mini_btn(
                        format!("song-row-add-{}", song.id),
                        "Add",
                        BtnKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.dispatch_content(ContentAction::UseSong {
                                song_id: id_add.clone(),
                                usage: SongUsageAction::Service,
                            });
                            cx.notify();
                        }),
                    ))
                    .child(mini_btn(
                        format!("song-row-menu-{}", song.id),
                        "⋯",
                        BtnKind::Ghost,
                        cx.listener({
                            let menu_key = menu_key.clone();
                            move |this, event: &gpui::ClickEvent, _, cx| {
                                cx.stop_propagation();
                                                                if this.phase3.row_menu.as_deref() == Some(menu_key.as_str()) {
                                    this.phase3.row_menu = None;
                                    this.phase3.row_menu_position = None;
                                } else {
                                    let position = event.position();
                                    this.phase3.row_menu = Some(menu_key.clone());
                                    this.phase3.row_menu_position =
                                        Some((f32::from(position.x), f32::from(position.y)));
                                }
                                cx.notify();
                                }
                        }),
                    )),
            );
        if menu_open {
            let song_clone = song.clone();
            let delete_id = song.id.clone();
            let live_id = song.id.clone();
            let menu_pos = app.phase3.row_menu_position;
            outer = outer.child(floating_action_menu(
                menu_pos,
                150.0,
                vec![
                    compact_menu_item(
                        "song-menu-edit",
                        "Edit",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.phase3.row_menu = None;
                            this.phase3.row_menu_position = None;
                            this.phase3.song_editor = Some(phase3::SongDraft::from_song(&song_clone));
                            cx.notify();
                        }),
                    ),
                    compact_menu_item(
                        "song-menu-live",
                        "Go live",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.phase3.row_menu = None;
                            this.phase3.row_menu_position = None;
                            this.dispatch_content(ContentAction::UseSong {
                                song_id: live_id.clone(),
                                usage: SongUsageAction::GoLive,
                            });
                            cx.notify();
                        }),
                    ),
                    compact_menu_item(
                        "song-menu-delete",
                        "Delete",
                        true,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.phase3.row_menu = None;
                            this.phase3.row_menu_position = None;
                            this.dispatch_content(ContentAction::DeleteSong {
                                id: delete_id.clone(),
                            });
                            cx.notify();
                        }),
                    ),
                ],
            ));
        }
        rows.push(outer.into_any_element());
    }
    let list = if rows.is_empty() {
        empty_state(
            "No songs match",
            "Clear the search or create a new song.",
        )
    } else {
        list_scroll("songs-library-list", rows)
    };
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(heading)
        .child(search_row)
        .child(list)
        .into_any_element()
}

fn render_slides_library(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
) -> AnyElement {
    let count = content.filtered_presentation_ids.len();
    let next_title = format!("Presentation {}", content.presentations.len() + 1);
    let heading = library_heading(
        "Slides",
        format!("{count} of {}", content.presentations.len()),
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(components::btn(
                    "slides-transfer",
                    "Transfer",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.phase3.close_all();
                        this.phase3.presentation_transfer_open = true;
                        cx.notify();
                    }),
                ))
                .child(components::btn(
                    "slides-new",
                    "New",
                    BtnKind::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        this.dispatch_content(ContentAction::CreatePresentation {
                            title: next_title.clone(),
                        });
                        cx.notify();
                    }),
                ))
                .into_any_element(),
        ),
    );
    let presentation_query = content.presentation_query.clone();
    let search_row = div()
        .flex()
        .flex_none()
        .px(px(t::GAP_3))
        .py(px(t::GAP_2))
        .child(forms::bare_text_field(
            app,
            cx,
            "slides-search",
            &presentation_query,
            "Search slides",
            |this, value| {
                this.dispatch_content(ContentAction::SetPresentationQuery {
                    query: value.to_owned(),
                });
            },
            |_, _, _| Ok(()),
        ));
    let preview_id = content.runtime.preview_state().presentation_id.clone();
    let mut rows = Vec::new();
    for id in &content.filtered_presentation_ids {
        let Some(presentation) = content
            .presentations
            .iter()
            .find(|presentation| &presentation.id == id)
        else {
            continue;
        };
        let selected = preview_id.as_deref() == Some(presentation.id.as_str());
        let id_click = presentation.id.clone();
        let menu_key = format!("presentation:{}", presentation.id);
        let menu_open = app.phase3.row_menu.as_deref() == Some(menu_key.as_str());
        let meta = format!(
            "{} slide{} · {}",
            presentation.slides.len(),
            if presentation.slides.len() == 1 { "" } else { "s" },
            presentation.metadata.subtitle
        );
        let mut outer = div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(rgb(t::border()))
            .when(selected, |el| el.bg(rgb(t::accent())))
            .child(
                div()
                    .id(format!("presentation-row-{}", presentation.id))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(t::GAP_2))
                    .w_full()
                    .px(px(t::GAP_3))
                    .py(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(t::accent_hover())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.phase3.row_menu = None;
                        this.dispatch_content(ContentAction::OpenPresentation {
                            id: id_click.clone(),
                        });
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .flex_1()
                            .min_w_0()
                            .child(body_text(presentation.metadata.title.clone()))
                            .child(meta_text(meta)),
                    )
                    .child(mini_btn(
                        format!("presentation-menu-{}", presentation.id),
                        "⋯",
                        BtnKind::Ghost,
                        cx.listener({
                            let menu_key = menu_key.clone();
                            move |this, event: &gpui::ClickEvent, _, cx| {
                                cx.stop_propagation();
                                                                if this.phase3.row_menu.as_deref() == Some(menu_key.as_str()) {
                                    this.phase3.row_menu = None;
                                    this.phase3.row_menu_position = None;
                                } else {
                                    let position = event.position();
                                    this.phase3.row_menu = Some(menu_key.clone());
                                    this.phase3.row_menu_position =
                                        Some((f32::from(position.x), f32::from(position.y)));
                                }
                                cx.notify();
                                }
                        }),
                    )),
            );
        if menu_open {
            let edit_id = presentation.id.clone();
            let dup_id = presentation.id.clone();
            let delete_id = presentation.id.clone();
            let service_id = presentation.id.clone();
            let export_id = presentation.id.clone();
            let menu_pos = app.phase3.row_menu_position;
            outer = outer.child(floating_action_menu(
                menu_pos,
                170.0,
                vec![
                    compact_menu_item(
                        "presentation-menu-edit",
                        "Edit slides",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.phase3.row_menu = None;
                            this.phase3.row_menu_position = None;
                            this.dispatch_content(ContentAction::OpenPresentation {
                                id: edit_id.clone(),
                            });
                            this.phase3.close_all();
                            this.phase3.presentation_editor_open = true;
                            cx.notify();
                        }),
                    ),
                    compact_menu_item(
                        "presentation-menu-service",
                        "Add to service",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.phase3.row_menu = None;
                            this.phase3.row_menu_position = None;
                            this.dispatch_content(ContentAction::AddPresentationToService {
                                presentation_id: service_id.clone(),
                                after_item_id: None,
                            });
                            cx.notify();
                        }),
                    ),
                    compact_menu_item(
                        "presentation-menu-export",
                        "Export",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.phase3.row_menu = None;
                            this.phase3.row_menu_position = None;
                            this.phase3.presentation_export_id = export_id.clone();
                            this.phase3.close_all();
                            this.phase3.presentation_transfer_open = true;
                            cx.notify();
                        }),
                    ),
                    compact_menu_item(
                        "presentation-menu-duplicate",
                        "Duplicate",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.phase3.row_menu = None;
                            this.phase3.row_menu_position = None;
                            this.dispatch_content(ContentAction::DuplicatePresentation {
                                id: dup_id.clone(),
                            });
                            cx.notify();
                        }),
                    ),
                    compact_menu_item(
                        "presentation-menu-delete",
                        "Delete",
                        true,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.phase3.row_menu = None;
                            this.phase3.row_menu_position = None;
                            this.dispatch_content(ContentAction::DeletePresentation {
                                id: delete_id.clone(),
                            });
                            cx.notify();
                        }),
                    ),
                ],
            ));
        }
        let _ = app.phase3.slide_settings_scope;
        rows.push(outer.into_any_element());
    }
    let list = if rows.is_empty() {
        empty_state(
            "No presentations match",
            "Clear the search or create a new presentation.",
        )
    } else {
        list_scroll("slides-library-list", rows)
    };
    let mut panel = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(heading)
        .child(search_row)
        .child(list);
    if let Some(presentation_id) = preview_id {
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(6.))
                .p(px(t::GAP_2))
                .border_t_1()
                .border_color(rgb(t::border()))
                .bg(rgb(t::bg()))
                .child(meta_text(format!(
                    "Previewing {} of {} slide{}",
                    content.runtime.preview_state().slide_index.map_or(0, |index| index + 1),
                    content.runtime.preview_state().slide_count,
                    if content.runtime.preview_state().slide_count == 1 {
                        ""
                    } else {
                        "s"
                    }
                )))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(components::btn(
                            "slides-add-service",
                            "Add to service",
                            BtnKind::Secondary,
                            cx.listener(move |this, _, _, cx| {
                                this.dispatch_content(ContentAction::AddPresentationToService {
                                    presentation_id: presentation_id.clone(),
                                    after_item_id: None,
                                });
                                cx.notify();
                            }),
                        ))
                        .child(components::btn(
                            "slides-open-editor",
                            "Edit slides",
                            BtnKind::Primary,
                            cx.listener(|this, _, _, cx| {
                                this.phase3.close_all();
                                this.phase3.presentation_editor_open = true;
                                cx.notify();
                            }),
                        )),
                ),
        );
    }
    panel.into_any_element()
}

fn render_ticker_library(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    metadata: &std::collections::BTreeMap<String, String>,
) -> AnyElement {
    let records = phase3::read_announcements(metadata);
    let active_id = metadata
        .get(phase3::ACTIVE_TICKER_KEY)
        .and_then(|value| serde_json::from_str::<serde_json::Value>(value).ok())
        .and_then(|value| value.get("id").and_then(|id| id.as_str()).map(ToOwned::to_owned));
    let heading = library_heading(
        "Ticker",
        format!("{} announcement{}", records.len(), if records.len() == 1 { "" } else { "s" }),
        Some(components::btn(
            "ticker-new",
            "New",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.phase3.close_all();
                this.phase3.ticker_editor = Some(phase3::TickerDraft::new());
                cx.notify();
            }),
        )),
    );
    let ticker_query = app.shell_filter.clone();
    let search_row = div()
        .flex()
        .flex_none()
        .px(px(t::GAP_3))
        .py(px(t::GAP_2))
        .child(forms::bare_text_field(
            app,
            cx,
            "ticker-search",
            &ticker_query,
            "Search tickers",
            |this, value| this.shell_filter = value.to_owned(),
            |_, _, _| Ok(()),
        ));
    let mut rows = Vec::new();
    for record in &records {
        let needle = ticker_query.trim().to_lowercase();
        if !needle.is_empty()
            && !record.title.to_lowercase().contains(&needle)
            && !record.content.to_lowercase().contains(&needle)
            && !record.subtitle.to_lowercase().contains(&needle)
        {
            continue;
        }
        let menu_key = format!("ticker:{}", record.id);
        let menu_open = app.phase3.row_menu.as_deref() == Some(menu_key.as_str());
        let active = active_id.as_deref() == Some(record.id.as_str());
        let mut outer = div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(rgb(t::border()))
            .child(
                div()
                    .id(format!("ticker-row-{}", record.id))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(t::GAP_2))
                    .w_full()
                    .px(px(t::GAP_3))
                    .py(px(8.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .flex_1()
                            .min_w_0()
                            .child(body_text(record.title.clone()))
                            .child(meta_text(format!(
                                "{} · {}",
                                record.category,
                                if record.subtitle.is_empty() { &record.content } else { &record.subtitle }
                            ))),
                    )

                    .child(mini_btn(
                        format!("ticker-row-menu-{}", record.id),
                        "⋯",
                        BtnKind::Ghost,
                        cx.listener({
                            let menu_key = menu_key.clone();
                            move |this, event: &gpui::ClickEvent, _, cx| {
                                                                if this.phase3.row_menu.as_deref() == Some(menu_key.as_str()) {
                                    this.phase3.row_menu = None;
                                    this.phase3.row_menu_position = None;
                                } else {
                                    let position = event.position();
                                    this.phase3.row_menu = Some(menu_key.clone());
                                    this.phase3.row_menu_position =
                                        Some((f32::from(position.x), f32::from(position.y)));
                                }
                                cx.notify();
                                }
                        }),
                    )),
            );
        if menu_open {
            let edit_record = record.clone();
            let delete_id = record.id.clone();
            let service_record = record.clone();
            let send_record = record.clone();
            let menu_pos = app.phase3.row_menu_position;
            outer = outer.child(floating_action_menu(
                menu_pos,
                170.0,
                vec![
                    compact_menu_item(
                        "ticker-menu-edit",
                        "Edit",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            this.phase3.row_menu = None;
                            this.phase3.row_menu_position = None;
                            this.phase3.ticker_editor = Some(phase3::TickerDraft::from_record(&edit_record));
                            cx.notify();
                        }),
                    ),
                    compact_menu_item(
                        "ticker-menu-service",
                        "Add to service",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            this.phase3.row_menu = None;
                            this.phase3.row_menu_position = None;
                            let mut item = ServiceItem::new(ServiceItemKind::Announcement, service_record.title.clone());
                            item.detail = if service_record.subtitle.is_empty() {
                                service_record.category.clone()
                            } else {
                                service_record.subtitle.clone()
                            };
                            item.notes = service_record.content.clone();
                            this.dispatch_content(ContentAction::AddServiceItem {
                                item,
                                after_item_id: None,
                            });
                            cx.notify();
                        }),
                    ),
                    compact_menu_item(
                        "ticker-menu-send",
                        "Make active",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            this.phase3.row_menu = None;
                            this.phase3.row_menu_position = None;
                            match serde_json::to_string(&send_record) {
                                Ok(value) => this.dispatch_command(app_commands::AppCommand::SetMetadata {
                                    key: phase3::ACTIVE_TICKER_KEY.to_owned(),
                                    value,
                                }),
                                Err(error) => this.set_error(error.to_string()),
                            }
                            this.set_ok("Announcement marked active for ticker output.");
                            cx.notify();
                        }),
                    ),
                    compact_menu_item(
                        "ticker-menu-delete",
                        "Delete",
                        true,
                        cx.listener(move |this, _, _, cx| {
                            this.phase3.row_menu = None;
                            this.phase3.row_menu_position = None;
                            let remaining = phase3::read_announcements(&this.metadata_snapshot())
                                .into_iter()
                                .filter(|record| record.id != delete_id)
                                .collect();
                            phase3::save_announcements(this, remaining);
                            cx.notify();
                        }),
                    ),
                ],
            ));
        }
        rows.push(outer.into_any_element());
    }
    let list = if rows.is_empty() {
        empty_state(
            "No ticker announcements",
            "Create an announcement to use in the service and output overlays.",
        )
    } else {
        list_scroll("ticker-library-list", rows)
    };
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(heading)
        .child(search_row)
        .child(list)
        .into_any_element()
}

fn render_media_library(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
    metadata: &std::collections::BTreeMap<String, String>,
) -> AnyElement {
    let query = app.shell_filter.trim().to_lowercase();
    let mode = app.media_library_mode;
    let category_filter = app.media_category_filter;
    let is_background_shelf = |category: content::MediaCategory| match mode {
        MediaLibraryMode::Backgrounds => category == content::MediaCategory::Backgrounds,
        MediaLibraryMode::Foreground => category != content::MediaCategory::Backgrounds,
    };
    let shelf: Vec<MediaAsset> = content
        .media_assets
        .iter()
        .filter(|asset| is_background_shelf(asset.category))
        .cloned()
        .collect();
    let video_count = shelf
        .iter()
        .filter(|asset| asset.kind == MediaAssetKind::Video)
        .count();
    let image_count = shelf.len().saturating_sub(video_count);
    let visible: Vec<MediaAsset> = shelf
        .iter()
        .filter(|asset| match category_filter {
            MediaCategoryFilter::All => true,
            MediaCategoryFilter::Videos => asset.kind == MediaAssetKind::Video,
            MediaCategoryFilter::Images => asset.kind == MediaAssetKind::Image,
        })
        .filter(|asset| {
            query.is_empty()
                || asset.name.to_lowercase().contains(&query)
                || asset.source.to_lowercase().contains(&query)
        })
        .cloned()
        .collect();

    let effective_preview = resolve_effective_background(
        content.runtime.preview_slide(),
        content.runtime.preview_theme(),
        content.runtime.preview_item_background(),
        content.runtime.global_background(),
    );
    let active_bg_source = effective_preview
        .as_ref()
        .filter(|background| background.origin != BackgroundOrigin::Theme)
        .map(|background| background.source.clone());

    let heading = library_heading(
        "Media",
        format!(
            "{} asset{}",
            content.media_assets.len(),
            if content.media_assets.len() == 1 { "" } else { "s" }
        ),
        Some(components::btn(
            "media-upload",
            "Upload",
            BtnKind::Secondary,
            cx.listener(move |this, _, window, cx| {
                let background_mode = mode == MediaLibraryMode::Backgrounds;
                let receiver = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: Some("Choose images or videos".into()),
                });
                this.media_prompt_task = Some(cx.spawn_in(window, async move |this, cx| {
                    match receiver.await {
                        Ok(Ok(Some(paths))) => {
                            let _ = this.update(cx, |app, cx| {
                                app.import_media_files(&paths, background_mode);
                                cx.notify();
                            });
                        }
                        Ok(Ok(None)) => {}
                        Ok(Err(error)) => {
                            let _ = this.update(cx, |app, cx| {
                                app.set_error(format!("Could not open the file picker: {error}"));
                                cx.notify();
                            });
                        }
                        Err(error) => {
                            let _ = this.update(cx, |app, cx| {
                                app.set_error(format!("Could not open the file picker: {error}"));
                                cx.notify();
                            });
                        }
                    }
                }));
                cx.notify();
            }),
        )),
    );
    let media_query = app.shell_filter.clone();
    let search_row = div()
        .flex()
        .flex_none()
        .px(px(t::GAP_3))
        .pb(px(t::GAP_2))
        .child(forms::bare_text_field(
            app,
            cx,
            "media-search",
            &media_query,
            "Search media",
            |this, value| this.shell_filter = value.to_owned(),
            |_, _, _| Ok(()),
        ));
    let mode_toggle = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .mx(px(t::GAP_3))
        .p(px(2.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(t::border()))
        .child(components::choice_stretch(
            "media-mode-backgrounds",
            "Backgrounds",
            mode == MediaLibraryMode::Backgrounds,
            cx.listener(|this, _, _, cx| {
                this.media_library_mode = MediaLibraryMode::Backgrounds;
                this.media_category_filter = MediaCategoryFilter::All;
                this.phase3.row_menu = None;
                cx.notify();
            }),
        ))
        .child(components::choice_stretch(
            "media-mode-foreground",
            "Media",
            mode == MediaLibraryMode::Foreground,
            cx.listener(|this, _, _, cx| {
                this.media_library_mode = MediaLibraryMode::Foreground;
                this.media_category_filter = MediaCategoryFilter::All;
                this.phase3.row_menu = None;
                cx.notify();
            }),
        ));
    let category_row = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .mx(px(t::GAP_3))
        .mt(px(t::GAP_2))
        .p(px(2.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(t::border()))
        .child(components::choice_stretch(
            "media-category-all",
            format!("All {}", shelf.len()),
            category_filter == MediaCategoryFilter::All,
            cx.listener(|this, _, _, cx| {
                this.media_category_filter = MediaCategoryFilter::All;
                cx.notify();
            }),
        ))
        .child(components::choice_stretch(
            "media-category-videos",
            format!("Videos {video_count}"),
            category_filter == MediaCategoryFilter::Videos,
            cx.listener(|this, _, _, cx| {
                this.media_category_filter = MediaCategoryFilter::Videos;
                cx.notify();
            }),
        ))
        .child(components::choice_stretch(
            "media-category-images",
            format!("Images {image_count}"),
            category_filter == MediaCategoryFilter::Images,
            cx.listener(|this, _, _, cx| {
                this.media_category_filter = MediaCategoryFilter::Images;
                cx.notify();
            }),
        ));

    let scope = app.media_bg_scope;
    let mut controls: Vec<AnyElement> = vec![mode_toggle.into_any_element(), category_row.into_any_element()];
    if mode == MediaLibraryMode::Backgrounds {
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(t::GAP_2))
            .mx(px(t::GAP_3))
            .mt(px(t::GAP_2))
            .child(components::field_label("Apply to"));
        if active_bg_source.is_some() {
            row = row.child(mini_btn(
                "media-clear-background",
                "Clear background",
                BtnKind::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.dispatch_content(ContentAction::ClearAllBackgrounds);
                    cx.notify();
                }),
            ));
        }
        controls.push(row.into_any_element());
        controls.push(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(2.))
                .mx(px(t::GAP_3))
                .mt(px(t::GAP_1))
                .p(px(2.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(t::border()))
                .children(BackgroundTargetScope::ALL.iter().map(|target| {
                    components::choice_stretch(
                        format!("media-scope-{}", target.label()),
                        target.label(),
                        scope == *target,
                        cx.listener(move |this, _, _, cx| {
                            this.media_bg_scope = *target;
                            cx.notify();
                        }),
                    )
                }))
                .into_any_element(),
        );
        controls.push(
            div()
                .flex()
                .flex_none()
                .mx(px(t::GAP_3))
                .mt(px(t::GAP_1))
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .text_size(px(t::TEXT_2XS))
                        .line_height(px(14.))
                        .text_color(rgb(t::muted_fg()))
                        .child("Click a tile to apply it behind the live slide. Use ⋯ → Present now to show it on its own."),
                )
                .into_any_element(),
        );
    } else {
        controls.push(
            div()
                .flex()
                .flex_none()
                .mx(px(t::GAP_3))
                .mt(px(t::GAP_2))
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .text_size(px(t::TEXT_2XS))
                        .line_height(px(14.))
                        .text_color(rgb(t::muted_fg()))
                        .child("Click a media item to load it into Preview, then double-click it (or use Present) to put it on air."),
                )
                .into_any_element(),
        );
    }

    let mut cards = Vec::new();
    for asset in &visible {
        let menu_key = format!("media:{}", asset.id);
        let menu_open = app.phase3.row_menu.as_deref() == Some(menu_key.as_str());
        let is_active_bg = mode == MediaLibraryMode::Backgrounds
            && active_bg_source.as_deref() == Some(asset.source.as_str());
        let is_video = asset.kind == MediaAssetKind::Video;
        let thumbnail = if is_video {
            asset
                .thumbnail
                .as_deref()
                .and_then(|path| app.media_cache_image(path))
        } else {
            app.media_cache_image(&asset.source)
        };
        let tile_media = if let Some(image) = thumbnail {
            img(image)
                .w_full()
                .h_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .justify_center()
                .size_full()
                .bg(rgb(0x181a20))
                .text_size(px(t::TEXT_2XS))
                .text_color(rgb(0xb0b0b8))
                .child(if is_video { "▶ VIDEO" } else { "IMAGE" })
                .into_any_element()
        };
        let id_click = asset.id.clone();
        let asset_click = asset.clone();
        let mode_for_click = mode;
        let tile = div()
            .id(format!("media-tile-{}", asset.id))
            .relative()
            .w_full()
            .h(px(72.))
            .rounded(px(3.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(t::border()))
            .bg(rgb(0x08090b))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.phase3.row_menu = None;
                match mode_for_click {
                    MediaLibraryMode::Backgrounds => {
                        this.apply_media_background(&asset_click, this.media_bg_scope);
                    }
                    MediaLibraryMode::Foreground => {
                        let now = this.now();
                        let double = this.last_media_click.as_ref().is_some_and(|(id, at)| {
                            id == &id_click && now.saturating_sub(*at) < 420
                        });
                        this.dispatch_content(ContentAction::PreviewMediaAsset {
                            asset_id: Some(id_click.clone()),
                        });
                        if double {
                            this.dispatch_content(ContentAction::AddMediaAssetToService {
                                asset_id: id_click.clone(),
                                after_item_id: None,
                                go_live: true,
                            });
                            this.last_media_click = None;
                        } else {
                            this.last_media_click = Some((id_click.clone(), now));
                        }
                    }
                }
                cx.notify();
            }))
            .child(div().absolute().inset_0().child(tile_media))
            .when(mode == MediaLibraryMode::Foreground, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(24.))
                                .rounded_full()
                                .bg(rgba(0x000000b3))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.))
                                .text_color(rgb(0xffffff))
                                .child("▶"),
                        ),
                )
            })
            .when(is_active_bg, |el| {
                el.child(
                    div()
                        .absolute()
                        .left(px(4.))
                        .top(px(4.))
                        .rounded(px(2.))
                        .bg(rgba(0x000000cc))
                        .px(px(4.))
                        .py(px(1.))
                        .text_size(px(8.))
                        .font_weight(t::WEIGHT_SEMIBOLD)
                        .text_color(rgb(t::success()))
                        .child("✓ Applied"),
                )
            })
            .when(is_video, |el| {
                el.child(
                    div()
                        .absolute()
                        .right(px(4.))
                        .bottom(px(4.))
                        .rounded(px(2.))
                        .bg(rgba(0x000000b3))
                        .px(px(4.))
                        .py(px(1.))
                        .text_size(px(8.))
                        .text_color(rgb(0xf0f0f4))
                        .child("Video"),
                )
            });
        let menu_toggle_id = format!("media-menu-{}", asset.id);
        let meta_line = if mode == MediaLibraryMode::Backgrounds && is_active_bg {
            "Applied".to_owned()
        } else if is_video {
            "Video".to_owned()
        } else {
            "Image".to_owned()
        };
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .w(px(130.))
            .flex_none()
            .child(tile)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.))
                            .child(compact_title_text(asset.name.clone()))
                            .child(meta_text(meta_line)),
                    )
                    .child(mini_btn(
                        menu_toggle_id,
                        "⋯",
                        BtnKind::Ghost,
                        cx.listener({
                            let menu_key = menu_key.clone();
                            move |this, event: &gpui::ClickEvent, _, cx| {
                                cx.stop_propagation();
                                                                if this.phase3.row_menu.as_deref() == Some(menu_key.as_str()) {
                                    this.phase3.row_menu = None;
                                    this.phase3.row_menu_position = None;
                                } else {
                                    let position = event.position();
                                    this.phase3.row_menu = Some(menu_key.clone());
                                    this.phase3.row_menu_position =
                                        Some((f32::from(position.x), f32::from(position.y)));
                                }
                                cx.notify();
                                }
                        }),
                    )),
            );
        if menu_open {
            let asset_menu = asset.clone();
            let id_preview = asset.id.clone();
            let id_present = asset.id.clone();
            let id_add = asset.id.clone();
            let id_delete = asset.id.clone();
            let is_vault = asset.id.starts_with("vault-");
            let id_apply = asset.id.clone();
            let id_live_bg = asset.id.clone();
            let mut menu = div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .w_full()
                .p(px(3.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(t::border_strong()))
                .bg(rgb(t::card_raised()));
            if mode == MediaLibraryMode::Backgrounds {
                let asset_for_apply = asset_menu.clone();
                menu = menu.child(media_menu_item(
                    format!("media-menu-apply-{}", asset.id),
                    "Apply as background",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.phase3.row_menu = None;
                        this.apply_media_background(&asset_for_apply, this.media_bg_scope);
                        cx.notify();
                    }),
                ));
            }
            if is_video {
                let asset_for_bg = asset_menu.clone();
                menu = menu.child(media_menu_item(
                    format!("media-menu-live-bg-{}", asset.id),
                    "Set as Live Video BG",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.phase3.row_menu = None;
                        this.apply_media_background(&asset_for_bg, BackgroundTargetScope::Global);
                        cx.notify();
                    }),
                ));
            }
            menu = menu
                .child(media_menu_item(
                    format!("media-menu-preview-{}", asset.id),
                    "Preview",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.phase3.row_menu = None;
                        this.dispatch_content(ContentAction::PreviewMediaAsset {
                            asset_id: Some(id_preview.clone()),
                        });
                        cx.notify();
                    }),
                ))
                .child(media_menu_item(
                    format!("media-menu-present-{}", asset.id),
                    "Present now",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.phase3.row_menu = None;
                        this.present_media_asset(&id_present);
                        cx.notify();
                    }),
                ))
                .child(media_menu_item(
                    format!("media-menu-add-{}", asset.id),
                    "Add to service",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.phase3.row_menu = None;
                        this.dispatch_content(ContentAction::AddMediaAssetToService {
                            asset_id: id_add.clone(),
                            after_item_id: None,
                            go_live: false,
                        });
                        cx.notify();
                    }),
                ));
            if is_vault {
                menu = menu.child(media_menu_item(
                    format!("media-menu-delete-{}", asset.id),
                    "Delete",
                    true,
                    cx.listener(move |this, _, _, cx| {
                        this.phase3.row_menu = None;
                        this.dispatch_content(ContentAction::DeleteMediaAsset {
                            id: id_delete.clone(),
                        });
                        cx.notify();
                    }),
                ));
            }
            let _ = id_apply;
            let _ = id_live_bg;
            let menu_pos = app.phase3.row_menu_position;
            let menu = floating_action_menu(menu_pos, 160.0, vec![menu.into_any_element()]);
            card = card.child(menu);
        }
        cards.push(card.into_any_element());
    }
    let grid = if visible.is_empty() {
        empty_state(
            "No media matches",
            "Upload an image or video, or change the filter.",
        )
    } else {
        div()
            .id("media-library-scroll")
            .flex()
            .flex_row()
            .flex_wrap()
            .items_start()
            .content_start()
            .gap(px(8.))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px(px(t::GAP_3))
            .py(px(t::GAP_2))
            .children(cards)
            .into_any_element()
    };
    let mut body = div()
        .id("media-library")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(heading)
        .child(div().h(px(6.)))
        .child(search_row)
        .children(controls)
        .child(div().h(px(6.)))
        .child(grid);
    body.into_any_element()
}

fn media_menu_item(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    destructive: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    div()
        .id(id.into())
        .flex()
        .items_center()
        .w_full()
        .px(px(7.))
        .py(px(4.))
        .rounded(px(3.))
        .cursor_pointer()
        .text_size(px(t::TEXT_2XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .text_color(rgb(if destructive { t::live() } else { t::fg() }))
        .hover(|style| style.bg(rgb(t::accent())))
        .on_click(on_click)
        .child(label)
        .into_any_element()
}

fn theme_preview_color(theme: &content::Theme) -> u32 {
    match &theme.background {
        content::Background::Solid { color } => {
            (u32::from(color.r) << 16) | (u32::from(color.g) << 8) | u32::from(color.b)
        }
        content::Background::Gradient { start, .. } => {
            (u32::from(start.r) << 16) | (u32::from(start.g) << 8) | u32::from(start.b)
        }
        content::Background::Image { .. } | content::Background::Theme => t::bg(),
    }
}

fn theme_background_colors(theme: &content::Theme) -> (u32, u32) {
    let mix_scrim = |color: content::Color| -> u32 {
        let scrim = theme.scrim_opacity.clamp(0.0, 1.0);
        let r = (f32::from(color.r) * (1.0 - scrim)).round().clamp(0.0, 255.0) as u8;
        let g = (f32::from(color.g) * (1.0 - scrim)).round().clamp(0.0, 255.0) as u8;
        let b = (f32::from(color.b) * (1.0 - scrim)).round().clamp(0.0, 255.0) as u8;
        (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
    };
    match &theme.background {
        content::Background::Solid { color } => {
            let value = mix_scrim(*color);
            (value, value)
        }
        content::Background::Gradient { start, end, .. } => {
            (mix_scrim(*start), mix_scrim(*end))
        }
        content::Background::Image { .. } | content::Background::Theme => {
            (mix_scrim(content::Color::rgb(18, 22, 28)), mix_scrim(content::Color::rgb(2, 6, 23)))
        }
    }
}

fn render_themes_library(
    _app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
    metadata: &std::collections::BTreeMap<String, String>,
) -> AnyElement {
    let _ = metadata;
    let heading = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_2))
        .h(px(t::SHELL_PANEL_HEADER_H))
        .px(px(t::GAP_3))
        .border_b_1()
        .border_color(rgb(t::border()))
        .child(components::field_label("Themes"))
        .child(meta_text(format!("{} presets", content.themes.len())));
    let mut cards = Vec::new();
    for theme in &content.themes {
        let selected = content.active_theme_id == theme.id;
        let id_click = theme.id.clone();
        let (bg_a, bg_b) = theme_background_colors(theme);
        let text_color = (u32::from(theme.foreground.r) << 16)
            | (u32::from(theme.foreground.g) << 8)
            | u32::from(theme.foreground.b);
        let accent_color = (u32::from(theme.accent.r) << 16)
            | (u32::from(theme.accent.g) << 8)
            | u32::from(theme.accent.b);
        let weight = if theme.font_weight >= 800 {
            gpui::FontWeight::EXTRA_BOLD
        } else if theme.font_weight >= 700 {
            gpui::FontWeight::BOLD
        } else if theme.font_weight >= 600 {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::NORMAL
        };
        let aa = div()
            .font_family(theme.font_family.clone())
            .text_size(px(18.))
            .font_weight(weight)
            .text_color(rgb(text_color))
            .when(theme.italic, |el| el.italic())
            .child("Aa");
        cards.push(
            div()
                .id(format!("theme-card-{}", theme.id))
                .flex()
                .flex_col()
                .w(px(132.))
                .flex_none()
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(if selected {
                    t::preview()
                } else {
                    t::border()
                }))
                .bg(rgb(t::card()))
                .overflow_hidden()
                .child(
                    div()
                        .id(format!("theme-row-{}", theme.id))
                        .relative()
                        .flex()
                        .flex_col()
                        .w_full()
                        .h(px(74.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.phase3.row_menu = None;
                            this.dispatch_content(ContentAction::SetActiveTheme {
                                theme_id: id_click.clone(),
                            });
                            cx.notify();
                        }))
                        .child(div().flex_1().w_full().bg(rgb(bg_a)))
                        .child(div().flex_1().w_full().bg(rgb(bg_b)))
                        .child(
                            match theme.align {
                                content::HorizontalAlign::Left
                                | content::HorizontalAlign::Justify => div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_start()
                                    .px(px(8.))
                                    .child(aa),
                                content::HorizontalAlign::Center => div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .px(px(8.))
                                    .child(aa),
                                content::HorizontalAlign::Right => div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .px(px(8.))
                                    .child(aa),
                            },
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.))
                        .w_full()
                        .h(px(25.))
                        .px(px(6.))
                        .border_t_1()
                        .border_color(rgb(t::border()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(t::TEXT_2XS))
                                .font_weight(t::WEIGHT_MEDIUM)
                                .text_color(rgb(t::fg()))
                                .child(theme.name.clone()),
                        )
                        .when(selected, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .text_size(px(t::TEXT_2XS))
                                    .text_color(rgb(t::muted_fg()))
                                    .child("✓"),
                            )
                        })
                        .child(
                            div()
                                .flex_none()
                                .size(px(10.))
                                .rounded_full()
                                .border_1()
                                .border_color(rgb(t::border()))
                                .bg(rgb(accent_color)),
                        ),
                )
                .into_any_element(),
        );
    }
    let grid = if cards.is_empty() {
        empty_state("No themes", "Themes you add in settings appear here.")
    } else {
        div()
            .id("themes-library-list")
            .flex()
            .flex_row()
            .flex_wrap()
            .items_start()
            .content_start()
            .gap(px(8.))
            .p(px(8.))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .children(cards)
            .into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(heading)
        .child(grid)
        .into_any_element()
}

fn compact_menu_item(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    destructive: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    div()
        .id(id.into())
        .flex()
        .items_center()
        .w_full()
        .h(px(24.))
        .px(px(6.))
        .rounded(px(2.))
        .text_size(px(t::TEXT_2XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .text_color(rgb(if destructive { t::live() } else { t::fg() }))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(t::accent())))
        .on_click(on_click)
        .child(label)
        .into_any_element()
}

fn floating_action_menu(
    position: Option<(f32, f32)>,
    width: f32,
    children: Vec<AnyElement>,
) -> AnyElement {
    let (x, y) = position.unwrap_or((360.0, 180.0));
    let left = (x - width + 8.0).max(8.0);
    deferred(
        anchored()
            .anchor(Anchor::TopLeft)
            .position(point(px(left), px(y + 6.0)))
            .snap_to_window_with_margin(px(8.))
            .child(
                div()
                    .id("floating-action-menu")
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .w(px(width))
                    .p(px(4.))
                    .rounded(px(4.))
                    .bg(rgb(t::card_raised()))
                    .border_1()
                    .border_color(rgb(t::border_strong()))
                    .occlude()
                    .children(children),
            ),
    )
    .priority(130)
    .into_any_element()
}

// ---------------------------------------------------------------------------
// Centre workspace: Preview / Programme / Broadcast monitors + slide navigator
// ---------------------------------------------------------------------------

fn render_centre(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
    viewport_width: f32,
) -> AnyElement {
    let content = &snapshot.content;
    let centre_width = (viewport_width - t::SHELL_LIBRARY_W - t::SHELL_SERVICE_W).max(0.0);
    let monitors = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_stretch()
        .gap(px(t::GAP_3))
        .w_full()
        .h(px(t::SHELL_MONITOR_ROW_H))
        .px(px(t::GAP_4))
        .py(px(10.))
        .border_b_1()
        .border_color(rgb(t::border()))
        .child(render_preview_monitor(app, cx, content))
        .child(render_programme_monitor(app, cx, content))
        .child(render_broadcast_monitor(app, cx));

    let toolbar = render_toolbar(app, cx, content);
    let scenes_drawer = app
        .shell_scenes_open
        .then(|| render_scenes_drawer(app, cx, centre_width));
    let backgrounds_drawer = app
        .shell_backgrounds_open
        .then(|| render_backgrounds_drawer(app, cx, content));
    let navigator = render_slide_navigator(app, cx, content, centre_width);

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .h_full()
        .min_h_0()
        .bg(rgb(t::bg()))
        .child(monitors)
        .child(toolbar)
        .when_some(scenes_drawer, |el, drawer| el.child(drawer))
        .when_some(backgrounds_drawer, |el, drawer| el.child(drawer))
        .child(navigator)
        .into_any_element()
}

fn render_scenes_drawer(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    centre_width: f32,
) -> AnyElement {
    let scenes = app.core.library().scenes.clone();
    let active_id = app.core.library().active_scene_id.clone();
    let preview_id = app.core.library().preview_scene_id.clone();
    let active_name = scenes
        .iter()
        .find(|scene| scene.id == active_id)
        .map(|scene| scene.name.clone())
        .unwrap_or_else(|| "none".to_owned());
    let preview_scene = scenes.iter().find(|scene| scene.id == preview_id).cloned();
    let take_label = preview_scene
        .as_ref()
        .map(|scene| format!("Take “{}”", scene.name))
        .unwrap_or_else(|| "Take".to_owned());
    let video_input_count = collect_scene_video_inputs(&scenes).len();

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_2))
        .w_full()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(t::TEXT_2XS))
                .text_color(rgb(t::muted_fg()))
                .child(format!("{} scenes · programme: ", scenes.len()))
                .child(
                    div()
                        .text_color(rgb(t::success()))
                        .child(active_name),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(mini_btn(
                    "scenes-drawer-take",
                    take_label,
                    BtnKind::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.take_live();
                        cx.notify();
                    }),
                ))
                .child(
                    div()
                        .id("scenes-video-inputs")
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .h(px(24.))
                        .px(px(7.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(t::border_strong()))
                        .text_size(px(t::TEXT_2XS))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .text_color(rgb(t::fg()))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(t::accent())))
                        .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                            let position = event.position();
                            this.scenes_video_menu_open = !this.scenes_video_menu_open;
                            this.scenes_add_menu_open = false;
                            this.more_menu_open = false;
                            this.service_item_menu = None;
                            this.service_add_open = false;
                            this.service_options_open = false;
                            if this.scenes_video_menu_open {
                                this.scenes_video_menu_position =
                                    Some((f32::from(position.x), f32::from(position.y)));
                            } else {
                                this.scenes_video_menu_position = None;
                            }
                            cx.notify();
                        }))
                        .child(if video_input_count > 0 {
                            format!("Video inputs ({video_input_count})")
                        } else {
                            "Video inputs".to_owned()
                        }),
                )
                .child(
                    div()
                        .id("scenes-add-scene")
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .h(px(24.))
                        .px(px(7.))
                        .rounded(px(4.))
                        .text_size(px(t::TEXT_2XS))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .text_color(rgb(t::muted_fg()))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(t::accent())).text_color(rgb(t::fg())))
                        .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                            let position = event.position();
                            this.scenes_add_menu_open = !this.scenes_add_menu_open;
                            this.scenes_video_menu_open = false;
                            this.more_menu_open = false;
                            this.service_item_menu = None;
                            this.service_add_open = false;
                            this.service_options_open = false;
                            if this.scenes_add_menu_open {
                                this.scenes_add_menu_position =
                                    Some((f32::from(position.x), f32::from(position.y)));
                            } else {
                                this.scenes_add_menu_position = None;
                            }
                            cx.notify();
                        }))
                        .child("Add scene"),
                ),
        );

    let inner_width = (centre_width - t::GAP_4 * 2.0).max(120.0);
    let gap = 6.0_f32;
    let cols = (((inner_width + gap) / (120.0 + gap)).floor() as usize).max(1);
    let card_w = ((inner_width - gap * cols.saturating_sub(1) as f32) / cols as f32)
        .floor()
        .max(84.0);
    let thumb_h = (card_w * 9.0 / 16.0).round().max(48.0);

    let mut cards = div()
        .id("scenes-drawer-cards")
        .flex()
        .flex_row()
        .flex_wrap()
        .items_start()
        .content_start()
        .gap(px(gap))
        .w_full()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll();
    for scene in scenes {
        let is_active = scene.id == active_id;
        let is_preview = scene.id == preview_id;
        let id_open = scene.id.clone();
        let id_menu = scene.id.clone();
        let thumb = match app.shell_scene_image(
            &scene.id,
            scene.updated_at,
            scene.elements.len(),
            256,
            144,
        ) {
            Ok(image) => img(image)
                .w_full()
                .h_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            Err(_error) => {
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size_full()
                    .text_size(px(t::TEXT_2XS))
                    .text_color(rgb(0x9aa0aa))
                    .child("Preview unavailable")
                    .into_any_element()
            }
        };
        let _ = id_menu;
        cards = cards.child(
            div()
                .id(format!("scene-card-{}", scene.id))
                .flex()
                .flex_none()
                .flex_col()
                .w(px(card_w))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(if is_preview {
                    t::preview()
                } else {
                    t::border()
                }))
                .bg(rgb(t::card()))
                .overflow_hidden()
                .cursor_pointer()
                .hover(|style| style.border_color(rgb(t::border_strong())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let now = this.now();
                    let double = this
                        .last_scene_click
                        .as_ref()
                        .is_some_and(|(id, at)| id == &id_open && now.saturating_sub(*at) < 420);
                    this.preview_scene(&id_open);
                    this.set_programme_source(ProgrammeSource::Scene);
                    if double {
                        this.take_live();
                        this.last_scene_click = None;
                    } else {
                        this.last_scene_click = Some((id_open.clone(), now));
                    }
                    this.scene_menu_scene_id = None;
                    this.scene_menu_position = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(thumb_h))
                        .bg(rgb(0x0b0b0c))
                        .overflow_hidden()
                        .child(thumb),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .w_full()
                        .px(px(5.))
                        .py(px(3.))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(t::TEXT_2XS))
                                .text_color(rgb(t::fg()))
                                .child(scene.name.clone()),
                        )
                        .child(
                            div()
                                .id(format!("scene-card-menu-{}", scene.id))
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(18.))
                                .h(px(18.))
                                .rounded(px(2.))
                                .cursor_pointer()
                                .text_size(px(t::TEXT_2XS))
                                .text_color(rgb(t::muted_fg()))
                                .hover(|style| style.bg(rgb(t::accent())).text_color(rgb(t::fg())))
                                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    let position = event.position();
                                    if this.scene_menu_scene_id.as_deref() == Some(id_menu.as_str()) {
                                        this.scene_menu_scene_id = None;
                                        this.scene_menu_position = None;
                                    } else {
                                        this.scene_menu_scene_id = Some(id_menu.clone());
                                        this.scene_menu_position =
                                            Some((f32::from(position.x), f32::from(position.y)));
                                    }
                                    this.scenes_add_menu_open = false;
                                    this.scenes_video_menu_open = false;
                                    cx.notify();
                                }))
                                .child("⋯"),
                        ),
                ),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .flex_none()
        .w_full()
        .h(px(250.))
        .px(px(t::GAP_4))
        .py(px(8.))
        .border_b_1()
        .border_color(rgb(t::border()))
        .bg(rgba(t::alpha(t::card(), 0x99)))
        .child(header)
        .child(cards)
        .child(
            div()
                .flex_none()
                .text_size(px(t::TEXT_2XS))
                .line_height(px(15.))
                .text_color(rgb(t::muted_fg()))
                .child("Click a scene to preview it on the preview monitor, then Take (or double-click) to send it to programme. Use the ⋯ menu to reorder."),
        )
        .into_any_element()
}

fn collect_scene_video_inputs(
    scenes: &[broadcast_core::scene::SceneDocument],
) -> Vec<(String, String, SceneElement)> {
    let mut seen = std::collections::HashSet::new();
    let mut inputs = Vec::new();
    for scene in scenes {
        for element in &scene.elements {
            let (kind_label, kind) = match element {
                SceneElement::Camera(_) => ("Cam", "camera"),
                SceneElement::VideoDevice(_) => ("Capture", "video_device"),
                SceneElement::Display(_) => ("Screen", "display"),
                SceneElement::Window(_) => ("Window", "window"),
                SceneElement::Browser(browser) => {
                    if browser.url.to_ascii_lowercase().starts_with("ndi://") {
                        ("NDI", "ndi")
                    } else {
                        ("IP Cam", "browser")
                    }
                }
                _ => continue,
            };
            let name = element.name().to_string();
            let key = format!("{kind}:{name}");
            if seen.insert(key) {
                inputs.push((name, kind_label.to_owned(), element.clone()));
            }
        }
    }
    inputs
}

fn render_scenes_add_popup(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
) -> AnyElement {
    let (x, y) = app.scenes_add_menu_position.unwrap_or((900.0, 160.0));
    let mut menu = div()
        .id("scenes-add-popup")
        .absolute()
        .left(px((x - 210.0).max(8.0)))
        .top(px(y + 6.0))
        .w(px(228.))
        .flex()
        .flex_col()
        .gap(px(1.))
        .p(px(4.))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .occlude()
        .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .child(
            div()
                .px(px(6.))
                .py(px(4.))
                .text_size(px(t::TEXT_2XS))
                .font_weight(t::WEIGHT_SEMIBOLD)
                .text_color(rgb(t::muted_fg()))
                .child("START FROM"),
        );
    let presets: Vec<String> = broadcast_core::scene::default_scenes()
        .into_iter()
        .map(|scene| scene.name)
        .collect();
    for (index, name) in presets.iter().enumerate() {
        let preset = name.clone();
        menu = menu.child(
            div()
                .id(format!("scenes-add-preset-{index}"))
                .flex()
                .items_center()
                .h(px(24.))
                .px(px(6.))
                .rounded(px(2.))
                .cursor_pointer()
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::fg()))
                .hover(|style| style.bg(rgb(t::accent())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.add_scene_from_preset(Some(&preset));
                    cx.notify();
                }))
                .child(name.clone()),
        );
    }
    menu = menu
        .child(div().h(px(1.)).my(px(3.)).bg(rgb(t::border())))
        .child(
            div()
                .id("scenes-add-blank")
                .flex()
                .items_center()
                .h(px(24.))
                .px(px(6.))
                .rounded(px(2.))
                .cursor_pointer()
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::fg()))
                .hover(|style| style.bg(rgb(t::accent())))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.add_scene_from_preset(None);
                    cx.notify();
                }))
                .child("Blank scene"),
        );
    menu.into_any_element()
}

fn render_scenes_video_popup(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    _content: &ContentReadModel,
) -> AnyElement {
    let (x, y) = app.scenes_video_menu_position.unwrap_or((900.0, 160.0));
    let scenes = app.core.library().scenes.clone();
    let inputs = collect_scene_video_inputs(&scenes);
    let mut menu = div()
        .id("scenes-video-popup")
        .absolute()
        .left(px((x - 250.0).max(8.0)))
        .top(px(y + 6.0))
        .w(px(272.))
        .flex()
        .flex_col()
        .gap(px(1.))
        .p(px(4.))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .occlude()
        .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .child(
            div()
                .px(px(6.))
                .py(px(4.))
                .text_size(px(t::TEXT_2XS))
                .font_weight(t::WEIGHT_SEMIBOLD)
                .text_color(rgb(t::muted_fg()))
                .child("SELECT VIDEO INPUT AS SCENE"),
        );
    if inputs.is_empty() {
        menu = menu.child(
            div()
                .px(px(6.))
                .py(px(8.))
                .text_size(px(t::TEXT_2XS))
                .text_color(rgb(t::muted_fg()))
                .child("No video inputs configured yet. Add cameras, IP Webcam, capture or NDI sources in the scene editor."),
        );
    }
    for (index, (name, kind, element)) in inputs.into_iter().enumerate() {
        let element = element.clone();
        menu = menu.child(
            div()
                .id(format!("scenes-video-input-{index}"))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .h(px(24.))
                .px(px(6.))
                .rounded(px(2.))
                .cursor_pointer()
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::fg()))
                .hover(|style| style.bg(rgb(t::accent())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.add_scene_from_video_input(element.clone());
                    cx.notify();
                }))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(name),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(t::TEXT_2XS))
                        .text_color(rgb(t::muted_fg()))
                        .child(kind),
                ),
        );
    }
    menu.into_any_element()
}

fn render_backgrounds_drawer(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
) -> AnyElement {
    let scope = app.media_bg_scope;
    let effective_preview = resolve_effective_background(
        content.runtime.preview_slide(),
        content.runtime.preview_theme(),
        content.runtime.preview_item_background(),
        content.runtime.global_background(),
    );
    let active_source = effective_preview
        .filter(|background| background.origin != BackgroundOrigin::Theme)
        .map(|background| background.source);
    let assets: Vec<MediaAsset> = content
        .media_assets
        .iter()
        .filter(|asset| asset.category == content::MediaCategory::Backgrounds)
        .cloned()
        .collect();
    let mut tiles = Vec::new();
    for asset in assets {
        let is_video = asset.kind == MediaAssetKind::Video;
        let thumbnail = if is_video {
            asset
                .thumbnail
                .as_deref()
                .and_then(|path| app.media_cache_image(path))
        } else {
            app.media_cache_image(&asset.source)
        };
        let current = active_source.as_deref() == Some(asset.source.as_str());
        let asset_click = asset.clone();
        let preview = if let Some(image) = thumbnail {
            img(image)
                .w_full()
                .h_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .justify_center()
                .size_full()
                .bg(rgb(0x181a20))
                .text_size(px(9.))
                .text_color(rgb(0xb0b0b8))
                .child(if is_video { "▶ VIDEO" } else { "IMAGE" })
                .into_any_element()
        };
        tiles.push(
            div()
                .id(format!("quick-bg-{}", asset.id))
                .relative()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(112.))
                .h(px(64.))
                .rounded(px(3.))
                .overflow_hidden()
                .border_1()
                .border_color(rgb(if current { t::fg() } else { t::border() }))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.apply_media_background(&asset_click, this.media_bg_scope);
                    cx.notify();
                }))
                .child(div().flex_1().w_full().child(preview))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_between()
                        .gap(px(4.))
                        .w_full()
                        .px(px(4.))
                        .py(px(1.))
                        .bg(rgba(0x000000b3))
                        .child(
                            div()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(8.5))
                                .text_color(rgb(0xf0f0f4))
                                .child(asset.name.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(8.))
                                .text_color(rgb(0xb0b0b8))
                                .child(if is_video { "Motion" } else { "Still" }),
                        ),
                )
                .into_any_element(),
        );
    }
    let top_row = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_2))
        .w_full()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(t::GAP_2))
                .child(components::field_label("Apply to"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .p(px(2.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(t::border()))
                        .children(BackgroundTargetScope::ALL.iter().map(|target| {
                            components::choice(
                                format!("quick-bg-scope-{}", target.label()),
                                target.label(),
                                scope == *target,
                                cx.listener(move |this, _, _, cx| {
                                    this.media_bg_scope = *target;
                                    cx.notify();
                                }),
                            )
                        })),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(mini_btn(
                    "backgrounds-drawer-close",
                    "Close",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.shell_backgrounds_open = false;
                        cx.notify();
                    }),
                ))
                .child(mini_btn(
                    "backgrounds-clear",
                    "Clear background",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.dispatch_content(ContentAction::ClearAllBackgrounds);
                        cx.notify();
                    }),
                )),
        );
    let strip: AnyElement = if tiles.is_empty() {
        components::meta(
            "No media in the vault yet. Upload backgrounds in the Media library to apply them here.",
        )
        .into_any_element()
    } else {
        div()
            .id("quick-bg-strip")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(t::GAP_2))
            .w_full()
            .overflow_x_scroll()
            .children(tiles)
            .into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_2))
        .flex_none()
        .w_full()
        .px(px(t::GAP_4))
        .py(px(t::GAP_3))
        .border_b_1()
        .border_color(rgb(t::border()))
        .bg(rgba(t::alpha(t::card(), 0x99)))
        .child(top_row)
        .child(strip)
        .into_any_element()
}

fn monitor_frame_box(
    child: AnyElement,
    overlay_text: Option<&str>,
) -> AnyElement {
    let mut frame = div()
        .flex()
        .items_center()
        .justify_center()
        .w_full()
        .h(px(t::SHELL_MONITOR_H))
        .flex_none()
        .bg(rgb(t::surface_monitor()))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(t::border()))
        .overflow_hidden()
        .child(child);
    if let Some(text) = overlay_text {
        frame = frame.child(
            div()
                .absolute()
                .left(px(0.))
                .right(px(0.))
                .top(px(0.))
                .bottom(px(0.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px(t::TEXT_2XS))
                        .font_weight(t::WEIGHT_SEMIBOLD)
                        .text_color(rgb(0xb0b0b8))
                        .child(text.to_string()),
                ),
        );
    }
    frame.into_any_element()
}

fn monitor_image(image: Arc<gpui::RenderImage>) -> AnyElement {
    img(image)
        .w_full()
        .h_full()
        .object_fit(ObjectFit::Contain)
        .into_any_element()
}

fn monitor_placeholder(text: &str) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .w_full()
        .h_full()
        .text_size(px(t::TEXT_XS))
        .text_color(rgb(0xb0b0b8))
        .child(text.to_string())
        .into_any_element()
}

fn render_preview_monitor(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
) -> AnyElement {
    let source = app.core.programme_source();
    let runtime = &content.runtime;
    let state = runtime.preview_state();
    let presentation = runtime.preview_presentation();
    let slide = runtime.preview_slide();
    let preview_media = runtime.preview_media().cloned();
    let (title, label) = match source {
        ProgrammeSource::Studio => {
            if let Some(media) = preview_media.as_ref() {
                (
                    media.name.clone(),
                    format!(
                        "{} · double-click to present",
                        if media.kind == MediaAssetKind::Video {
                            "Video"
                        } else {
                            "Image"
                        }
                    ),
                )
            } else {
                let section = slide
                    .map(|slide| {
                        presentation
                            .map(|presentation| slide_section_label(presentation, slide))
                            .unwrap_or_else(|| slide.name.clone())
                    })
                    .unwrap_or_else(|| "Nothing selected".to_owned());
                let label = slide.map(slide_content_summary).unwrap_or_default();
                (section, label)
            }
        }
        ProgrammeSource::Scene => {
            let scene = app.core.preview_scene().map(|scene| scene.name.clone());
            let detail = app
                .core
                .preview_scene()
                .map(|scene| format!("{} elements", scene.elements.len()))
                .unwrap_or_default();
            (
                scene.unwrap_or_else(|| "No preview scene".to_owned()),
                detail,
            )
        }
    };
    let _ = state;

    let (box_child, preview_media_present) = if let Some(media) = preview_media.as_ref() {
        let image_path = if media.kind == MediaAssetKind::Video {
            media.thumbnail.as_deref().unwrap_or(&media.source)
        } else {
            media.source.as_str()
        };
        let image = app.media_cache_image(image_path);
        let content = if let Some(image) = image {
            monitor_image(image)
        } else {
            monitor_placeholder(if media.kind == MediaAssetKind::Video {
                "Video preview"
            } else {
                "Image preview"
            })
        };
        let media_id = media.id.clone();
        let child = div()
            .id("preview-media-surface")
            .relative()
            .size_full()
            .child(content)
            .child(
                div()
                    .absolute()
                    .left(px(4.))
                    .bottom(px(4.))
                    .rounded(px(2.))
                    .bg(rgba(0x000000b3))
                    .px(px(4.))
                    .py(px(1.))
                    .text_size(px(9.))
                    .text_color(rgb(0xf0f0f4))
                    .child(if media.kind == MediaAssetKind::Video {
                        "Video · double-click to present"
                    } else {
                        "Image · double-click to present"
                    }),
            )
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                if event.click_count() >= 2 {
                    this.present_media_asset(&media_id);
                    cx.notify();
                }
            }))
            .into_any_element();
        (child, Some(media.id.clone()))
    } else {
        let child = match app.preview_frame() {
            Ok(frame) => match widgets::frame_image(&frame) {
                Ok(image) => monitor_image(image),
                Err(error) => monitor_placeholder(&format!("Preview unavailable: {error}")),
            },
            Err(error) => monitor_placeholder(&format!("Preview unavailable: {error}")),
        };
        (child, None)
    };
    let frame_box = div()
        .relative()
        .w_full()
        .h(px(t::SHELL_MONITOR_H))
        .flex_none()
        .child(monitor_frame_box(box_child, None));

    let preview = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .h(px(20.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_none()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .text_size(px(t::TEXT_2XS))
                                .font_weight(t::WEIGHT_SEMIBOLD)
                                .text_color(rgb(t::fg()))
                                .child("PREVIEW"),
                        ),
                )
                .child(meta_text(title)),
        )
        .child(frame_box)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .h(px(26.))
                .child(div().flex_1().min_w_0().child(meta_text(
                    if preview_media_present.is_some() {
                        "Selected media — present it to put it on air".to_owned()
                    } else {
                        label
                    },
                )))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .child(monitor_action(
                            "preview-multiview",
                            "Multiview",
                            false,
                            false,
                            cx.listener(move |this, _, _, cx| {
                                this.toggle_output_window(
                                    crate::ui::output_window::OutputWindowMode::Multiview,
                                    cx,
                                );
                                cx.notify();
                            }),
                        ))
                        .child(monitor_segment(vec![
                            monitor_tab(
                                "preview-mode-slides",
                                "Slides",
                                source == ProgrammeSource::Studio,
                                cx.listener(move |this, _, _, cx| {
                                    this.set_programme_source(ProgrammeSource::Studio);
                                    cx.notify();
                                }),
                            ),
                            monitor_tab(
                                "preview-mode-scenes",
                                "Scenes",
                                source == ProgrammeSource::Scene,
                                cx.listener(move |this, _, _, cx| {
                                    this.set_programme_source(ProgrammeSource::Scene);
                                    cx.notify();
                                }),
                            ),
                        ]))
                        .child(if let Some(media_id) = preview_media_present.clone() {
                            monitor_action(
                                "preview-take",
                                "Present",
                                true,
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    this.present_media_asset(&media_id);
                                    cx.notify();
                                }),
                            )
                        } else {
                            monitor_action(
                                "preview-take",
                                if source == ProgrammeSource::Scene {
                                    "Send to broadcast"
                                } else {
                                    "Take live"
                                },
                                true,
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    match this.core.programme_source() {
                                        ProgrammeSource::Studio => {
                                            this.dispatch_content(ContentAction::SendPreviewToProgram);
                                        }
                                        ProgrammeSource::Scene => this.take_live(),
                                    }
                                    cx.notify();
                                }),
                            )
                        }),
                ),
        );
    preview.into_any_element()
}

fn render_programme_monitor(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
) -> AnyElement {
    let source = app.core.programme_source();
    let runtime = &content.runtime;
    let state = runtime.program_state();
    let presentation = runtime.program_presentation();
    let slide = runtime.program_slide();
    let (title, is_live, _transition_label) = match source {
        ProgrammeSource::Studio => {
            let title = if state.black {
                "Black".to_owned()
            } else if state.logo {
                "Logo".to_owned()
            } else if state.cleared {
                "Clear".to_owned()
            } else if let Some(presentation) = presentation {
                format!(
                    "{} · {} of {}",
                    presentation.metadata.title,
                    state.slide_index.map_or(0, |index| index + 1),
                    state.slide_count
                )
            } else {
                "Nothing on air".to_owned()
            };
            (
                title,
                slide.is_some() && !state.black && !state.cleared && !state.logo,
                state
                    .last_transition
                    .as_ref()
                    .map(|transition| transition.kind.label().to_owned())
                    .unwrap_or_else(|| "No transition".to_owned()),
            )
        }
        ProgrammeSource::Scene => {
            let transition = app
                .core
                .active_transition()
                .map(|active| {
                    format!(
                        "{} · {} ms",
                        active.kind.label(),
                        active.duration_ms
                    )
                })
                .unwrap_or_else(|| "No transition".to_owned());
            let scene = app
                .core
                .active_scene()
                .map(|scene| scene.name.clone())
                .unwrap_or_else(|| "No active scene".to_owned());
            (
                scene,
                app.core.session().is_live() || app.core.active_transition().is_some(),
                transition,
            )
        }
    };

    let mut overlay = None;
    let box_child = if source == ProgrammeSource::Studio && state.black {
        overlay = Some("BLACK");
        monitor_placeholder("")
    } else if source == ProgrammeSource::Studio
        && !state.logo
        && (state.cleared || slide.is_none())
    {
        overlay = Some(if state.cleared { "CLEAR" } else { "NOTHING ON AIR" });
        monitor_placeholder("")
    } else {
        match app.programme_frame() {
            Ok(frame) => match widgets::frame_image(&frame) {
                Ok(image) => monitor_image(image),
                Err(error) => monitor_placeholder(&format!("Programme unavailable: {error}")),
            },
            Err(error) => monitor_placeholder(&format!("Programme unavailable: {error}")),
        }
    };
    let frame_box = div()
        .relative()
        .w_full()
        .h(px(t::SHELL_MONITOR_H))
        .flex_none()
        .child(monitor_frame_box(box_child, overlay));

    let programme = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .h(px(20.))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(t::TEXT_2XS))
                                .font_weight(t::WEIGHT_SEMIBOLD)
                                .text_color(rgb(t::fg()))
                                .child("PROGRAM"),
                        )
                )
                .child({
                    let header_meta = match source {
                        ProgrammeSource::Studio => {
                            if state.black {
                                "Black".to_owned()
                            } else if state.logo {
                                "Logo".to_owned()
                            } else if state.cleared {
                                "Clear".to_owned()
                            } else if slide.is_some() {
                                String::new()
                            } else {
                                "Clear".to_owned()
                            }
                        }
                        ProgrammeSource::Scene => title.clone(),
                    };
                    if app.audience_show_broadcast {
                        meta_text("Livestream → Audience")
                    } else if header_meta.is_empty() {
                        div().into_any_element()
                    } else {
                        meta_text(header_meta)
                    }
                }),
        )
        .child(frame_box)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .h(px(26.))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .child(monitor_toggle_chip(
                            "programme-audience-broadcast",
                            "Livestream on Audience",
                            app.audience_show_broadcast,
                            cx.listener(|this, _, _, cx| {
                                this.toggle_audience_show_broadcast();
                                cx.notify();
                            }),
                        ))
                        .when(source == ProgrammeSource::Studio, |el| {
                            let cleared_now = state.cleared;
                            el.child(monitor_action(
                                "programme-clear-slide",
                                if cleared_now { "Restore slide" } else { "Clear slide" },
                                false,
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    this.dispatch_content(ContentAction::ProgramClear {
                                        cleared: !cleared_now,
                                    });
                                    cx.notify();
                                }),
                            ))
                        }),
                ),
        );
    programme.into_any_element()
}

fn render_broadcast_monitor(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
) -> AnyElement {
    let snapshot = app.core.broadcast_snapshot();
    let status_label = if snapshot.streaming_active() {
        "Live"
    } else if matches!(
        snapshot.phase,
        broadcast_core::broadcast_engine::BroadcastSessionPhase::Starting
    ) {
        "Starting"
    } else if snapshot.recording_active() {
        "Recording"
    } else {
        "Idle"
    };
    let audio = app.core.audio_config().clone();
    let diagnostics = app.core.media_diagnostics();
    let meter = &diagnostics.audio;
    let peak_db = if meter.peak_db.is_finite() {
        meter.peak_db.clamp(-60.0, 0.0)
    } else {
        -60.0
    };
    let meter_left = meter.programme_left.max(0.0);
    let meter_right = meter.programme_right.max(0.0);
    let source_summary = match audio.source {
        broadcast_core::audio::AudioSourceSetting::Mix => "Microphone + Programme",
        broadcast_core::audio::AudioSourceSetting::Device => "Microphone",
        broadcast_core::audio::AudioSourceSetting::Program => "Programme audio",
        broadcast_core::audio::AudioSourceSetting::Silent => "Silent",
    };
    let audio_line = if audio.source == broadcast_core::audio::AudioSourceSetting::Silent {
        format!("no input · {source_summary}")
    } else if audio.muted {
        format!("{peak_db:.1} dB · {source_summary} (muted)")
    } else {
        format!("{peak_db:.1} dB · {source_summary}")
    };
    let frame = app.programme_frame();
    let box_child = match frame {
        Ok(frame) => match widgets::frame_image(&frame) {
            Ok(image) => monitor_image(image),
            Err(error) => monitor_placeholder(&format!("Broadcast unavailable: {error}")),
        },
        Err(error) => monitor_placeholder(&format!("Broadcast unavailable: {error}")),
    };
    let mut frame_box = div()
        .relative()
        .w_full()
        .h(px(t::SHELL_MONITOR_H))
        .flex_none()
        .child(monitor_frame_box(box_child, None))
        .child(broadcast_audio_meter(meter_left, meter_right));
    if let Some(controls) = render_live_scene_media_controls(app, cx) {
        frame_box = frame_box.child(controls);
    }

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .h(px(20.))
                .child(
                    div()
                        .text_size(px(t::TEXT_2XS))
                        .font_weight(t::WEIGHT_SEMIBOLD)
                        .text_color(rgb(t::muted_fg()))
                        .child("BROADCAST"),
                )
                .child(meta_text(status_label)),
        )
        .child(frame_box)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .h(px(26.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(meta_text_compact(audio_line)),
                )
                .child(monitor_action(
                    "broadcast-open-studio",
                    "Setup",
                    false,
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.open_streaming_setup();
                        cx.notify();
                    }),
                )),
        )
        .into_any_element()
}

fn render_toolbar(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
) -> AnyElement {
    let mode = app.slide_view_mode;
    let _ = content;
    div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .h(px(40.))
        .px(px(t::GAP_4))
        .border_b_1()
        .border_color(rgb(t::border()))
        .child(components::choice(
            "tool-scenes",
            "Scenes",
            app.shell_scenes_open,
            cx.listener(|this, _, _, cx| {
                this.shell_scenes_open = !this.shell_scenes_open;
                this.shell_backgrounds_open = false;
                cx.notify();
            }),
        ))
        .child(components::choice(
            "tool-backgrounds",
            "Backgrounds",
            app.shell_backgrounds_open,
            cx.listener(|this, _, _, cx| {
                this.shell_backgrounds_open = !this.shell_backgrounds_open;
                this.shell_scenes_open = false;
                cx.notify();
            }),
        ))
        .child(components::choice(
            "tool-stage-message",
            "Stage message",
            false,
            cx.listener(|this, _, _, cx| {
                this.phase3.close_all();
                this.phase3.stage_message = this
                    .metadata_snapshot()
                    .get(phase3::STAGE_MESSAGE_KEY)
                    .cloned()
                    .unwrap_or_default();
                this.phase3.stage_message_open = true;
                cx.notify();
            }),
        ))
        .child(components::choice(
            "tool-pager",
            "Pager",
            false,
            cx.listener(|this, _, _, cx| {
                this.phase3.close_all();
                this.phase3.pager_open = true;
                cx.notify();
            }),
        ))
        .child(components::choice(
            "tool-pads",
            "Pads",
            false,
            cx.listener(|this, _, _, cx| {
                this.phase3.close_all();
                this.phase3.pads_open = true;
                cx.notify();
            }),
        ))
        .child(div().flex_1())
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .child(
                    components::field_label("Auto-advance")
                        .text_size(px(t::TEXT_2XS)),
                )
                .child(
                    div()
                        .w(px(82.))
                        .child(forms::compact_select_field(
                            app,
                            cx,
                            "tool-auto-advance",
                            match app.auto_advance_seconds {
                                0 => "Off".to_owned(),
                                seconds => format!("{seconds} s"),
                            },
                            vec![
                                ("Off".to_owned(), 0u64),
                                ("5 s".to_owned(), 5),
                                ("8 s".to_owned(), 8),
                                ("10 s".to_owned(), 10),
                                ("15 s".to_owned(), 15),
                                ("30 s".to_owned(), 30),
                            ],
                            app.auto_advance_seconds,
                            |this, seconds| this.set_auto_advance_seconds(seconds),
                        )),
                ),
        )
        .child(components::toggle_group(
            SlideViewMode::all()
                .into_iter()
                .map(|item| {
                    components::choice(
                        format!("slide-view-{}", item.label()),
                        item.label(),
                        mode == item,
                        cx.listener(move |this, _, _, cx| {
                            this.slide_view_mode = item;
                            cx.notify();
                        }),
                    )
                })
                .collect(),
        ))
        .child(components::choice(
            "tool-slide-settings",
            "Slide settings",
            false,
            cx.listener(|this, _, _, cx| {
                this.phase3.close_all();
                this.phase3.slide_settings_open = true;
                cx.notify();
            }),
        ))
        .into_any_element()
}

impl SlideViewMode {
    const fn all() -> [Self; 3] {
        [Self::Grid, Self::List, Self::Reflow]
    }
}

fn presentation_is_scripture(presentation: &content::Presentation) -> bool {
    presentation
        .metadata
        .author
        .eq_ignore_ascii_case("Scripture")
        || presentation
            .metadata
            .tags
            .iter()
            .any(|tag| tag == "bible" || tag == "generated:bible")
}

fn slide_section_label(
    presentation: &content::Presentation,
    slide: &content::PresentationSlide,
) -> String {
    if presentation_is_scripture(presentation) {
        "Scripture".to_owned()
    } else if !slide.name.trim().is_empty() {
        slide.name.clone()
    } else {
        "Slide".to_owned()
    }
}

fn slide_content_summary(slide: &content::PresentationSlide) -> String {
    slide
        .first_text()
        .map(|text| text.content.replace("\r\n", " / ").replace(['\r', '\n'], " / "))
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| slide.name.clone())
}

const SLIDE_GRID_GAP: f32 = 10.0;
const SLIDE_GRID_MIN_CARD_W: f32 = 188.0;
const SLIDE_GRID_MAX_COLS: usize = 4;

/// Compute responsive slide-card metrics from the centre workspace width.
/// Cards keep a 16:9 ratio and fill each row edge-to-edge, matching the
/// original 1/2/3/4-column responsive breakpoints without fixed pixel gaps.
fn slide_grid_metrics(centre_width: f32) -> (usize, f32, f32) {
    let inner = (centre_width - t::GAP_4 * 2.0).max(120.0);
    let cols = (((inner + SLIDE_GRID_GAP) / (SLIDE_GRID_MIN_CARD_W + SLIDE_GRID_GAP)).floor()
        as usize)
        .clamp(1, SLIDE_GRID_MAX_COLS);
    let card_w = ((inner - SLIDE_GRID_GAP * (cols.saturating_sub(1)) as f32) / cols as f32)
        .floor()
        .max(80.0);
    let card_h = (card_w * 9.0 / 16.0).round().max(45.0);
    (cols, card_w, card_h)
}

fn render_slide_navigator(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
    centre_width: f32,
) -> AnyElement {
    let (_, card_w, card_h) = slide_grid_metrics(centre_width);
    let Some(presentation) = content.runtime.preview_presentation() else {
        return empty_state(
            "No slide deck open",
            "Choose a presentation in the Slides library to browse and send its slides.",
        );
    };
    let theme = content.runtime.preview_theme().clone();
    let active_slide = content.runtime.preview_state().slide_id.clone();
    let live_slide = content.runtime.program_state().slide_id.clone();
    let updated = presentation.updated_at.clone();
    let mode = app.slide_view_mode;
    let is_scripture = presentation_is_scripture(presentation);
    let slide_count = presentation.slides.len();
    let deck_title = presentation.metadata.title.clone();
    let presentation_id = presentation.id.clone();
    let first_section_slide = presentation.slides.first().map(|slide| slide.id.clone());

    let section_bar = is_scripture.then(|| {
        let target = first_section_slide.clone();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(t::GAP_2))
            .h(px(32.))
            .px(px(t::GAP_4))
            .border_b_1()
            .border_color(rgb(t::border()))
            .child(components::field_label("Sections"))
            .child(
                div()
                    .id("section-jump-scripture")
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .text_size(px(t::TEXT_2XS))
                    .font_weight(t::WEIGHT_MEDIUM)
                    .text_color(rgb(t::muted_fg()))
                    .hover(|style| style.bg(rgb(t::accent())).text_color(rgb(t::fg())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(slide_id) = target.clone() {
                            this.dispatch_content(ContentAction::SelectPreviewSlide {
                                slide_id,
                            });
                            this.dispatch_content(ContentAction::SendPreviewToProgram);
                        }
                        cx.notify();
                    }))
                    .child("Scripture"),
            )
            .into_any_element()
    });

    let mut header_left = div()
        .flex()
        .items_baseline()
        .gap(px(8.))
        .min_w_0()
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(t::TEXT_XS))
                .font_weight(t::WEIGHT_MEDIUM)
                .text_color(rgb(t::fg()))
                .child(deck_title),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(t::TEXT_2XS))
                .text_color(rgb(t::muted_fg()))
                .child(format!(
                    "{} slide{} · {}",
                    slide_count,
                    if slide_count == 1 { "" } else { "s" },
                    if is_scripture { "bible" } else { "presentation" }
                )),
        );
    if !is_scripture {
        header_left = header_left.child(mini_btn(
            "navigator-edit-presentation",
            "Edit",
            BtnKind::Ghost,
            cx.listener(move |this, _, _, cx| {
                this.phase3.close_all();
                this.phase3.presentation_editor_open = true;
                let _ = &presentation_id;
                cx.notify();
            }),
        ));
    }
    let header_hint = if mode == SlideViewMode::Reflow {
        "Slide overview"
    } else {
        "Click to preview, double-click to take live"
    };
    let mut header = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_3))
        .px(px(t::GAP_4))
        .py(px(8.))
        .child(header_left);
    // Keep the instruction visible on normal layouts but let the header
    // collapse cleanly when the centre workspace is narrowed.
    if centre_width >= 520.0 {
        header = header.child(div().flex_none().child(meta_text(header_hint)));
    }

    let preview_item_background = content.runtime.preview_item_background();
    let preview_global_background = content.runtime.global_background();
    let preview_video_frame =
        app.core
            .studio_background_frame(broadcast_core::broadcast::Surface::Preview);
    let mut cards = Vec::new();
    for (index, slide) in presentation.slides.iter().enumerate() {
        let selected = active_slide.as_deref() == Some(slide.id.as_str());
        let live = live_slide.as_deref() == Some(slide.id.as_str());
        let slide_background = resolve_effective_background(
            Some(slide),
            &theme,
            preview_item_background,
            preview_global_background,
        );
        let background_key = slide_background
            .as_ref()
            .map(|background| format!("{}:{}", background.source, background.is_pure_media))
            .unwrap_or_default();
        let frame_sequence = if slide_background
            .as_ref()
            .is_some_and(|background| background.is_video())
        {
            preview_video_frame
                .as_ref()
                .map(|frame| frame.sequence)
                .unwrap_or(0)
        } else {
            0
        };
        let key = format!(
            "slide:{}:{}:{}:{}:{}:{}x{}",
            slide.id, updated, theme.id, background_key, frame_sequence, 480, 270
        );
        let context = render::RenderContext {
            item_background: preview_item_background,
            global_background: preview_global_background,
            video_frame: preview_video_frame.as_ref().map(|frame| render::VideoFrameView {
                width: frame.width,
                height: frame.height,
                rgba: &frame.rgba,
            }),
        };
        let thumb = match app.shell_slide_image(key, &theme, slide, 480, 270, context) {
            Ok(image) => img(image)
                .w_full()
                .h_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            Err(error) => monitor_placeholder(&format!("Slide unavailable: {error}")),
        };
        let slide_id = slide.id.clone();
        let slide_id_list = slide.id.clone();
        let hidden = slide.hidden;
        let section_label = slide_section_label(presentation, slide);
        let summary = slide_content_summary(slide);
        match mode {
            SlideViewMode::Grid => {
                let click_id = slide_id.clone();
                cards.push(
                    div()
                        .id(format!("slide-card-{}", slide.id))
                        .relative()
                        .flex()
                        .flex_none()
                        .w(px(card_w))
                        .h(px(card_h))
                        .rounded(px(4.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(rgb(if live {
                            t::live()
                        } else if selected {
                            t::preview()
                        } else {
                            t::border()
                        }))
                        .bg(rgb(t::surface_monitor()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let now = this.now();
                            let double = this
                                .last_slide_click
                                .as_ref()
                                .is_some_and(|(id, at)| id == &click_id && now.saturating_sub(*at) < 420);
                            this.dispatch_content(ContentAction::SelectPreviewSlide {
                                slide_id: click_id.clone(),
                            });
                            if double {
                                this.dispatch_content(ContentAction::SendPreviewToProgram);
                                this.last_slide_click = None;
                            } else {
                                this.last_slide_click = Some((click_id.clone(), now));
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .absolute()
                                .left(px(0.))
                                .top(px(0.))
                                .w_full()
                                .h_full()
                                .child(thumb),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(0.))
                                .right(px(0.))
                                .top(px(0.))
                                .flex()
                                .flex_row()
                                .items_start()
                                .justify_between()
                                .gap(px(4.))
                                .p(px(6.))
                                .child(
                                    div()
                                        .font_family("DejaVu Sans Mono")
                                        .text_size(px(t::TEXT_2XS))
                                        .text_color(rgb(0xc8c8d0))
                                        .child(format!("{}", index + 1)),
                                )
                                .child(
                                    div()
                                        .max_w(px((card_w - 48.0).max(48.0)))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .rounded(px(2.))
                                        .bg(rgba(0x000000a6))
                                        .px(px(5.))
                                        .py(px(1.))
                                        .text_size(px(t::TEXT_2XS))
                                        .text_color(rgb(0xe4e4e8))
                                        .child(section_label.clone()),
                                ),
                        )
                        .when(hidden, |card| {
                            card.child(
                                div()
                                    .absolute()
                                    .right(px(6.))
                                    .bottom(px(6.))
                                    .rounded(px(2.))
                                    .bg(rgba(0x000000a6))
                                    .px(px(5.))
                                    .py(px(1.))
                                    .text_size(px(t::TEXT_2XS))
                                    .text_color(rgb(0xe4e4e8))
                                    .child("Hidden"),
                            )
                        })
                        .into_any_element(),
                );
            }
            SlideViewMode::List => {
                let click_id = slide_id_list.clone();
                let is_on_air = live;
                cards.push(
                    div()
                        .id(format!("slide-row-{}", slide.id))
                        .flex()
                        .flex_none()
                        .flex_row()
                        .items_center()
                        .gap(px(t::GAP_3))
                        .w_full()
                        .px(px(t::GAP_3))
                        .py(px(7.))
                        .border_b_1()
                        .border_color(rgb(t::border()))
                        .cursor_pointer()
                        .when(live, |row| row.bg(rgba(t::live_bg())))
                        .when(selected && !live, |row| row.bg(rgb(t::accent())))
                        .hover(|style| style.bg(rgb(t::accent_hover())))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let now = this.now();
                            let double = this
                                .last_slide_click
                                .as_ref()
                                .is_some_and(|(id, at)| id == &click_id && now.saturating_sub(*at) < 420);
                            this.dispatch_content(ContentAction::SelectPreviewSlide {
                                slide_id: click_id.clone(),
                            });
                            if double {
                                this.dispatch_content(ContentAction::SendPreviewToProgram);
                                this.last_slide_click = None;
                            } else {
                                this.last_slide_click = Some((click_id.clone(), now));
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .font_family("DejaVu Sans Mono")
                                .flex_none()
                                .w(px(24.))
                                .text_size(px(t::TEXT_2XS))
                                .text_color(rgb(t::muted_fg()))
                                .child(format!("{}", index + 1)),
                        )
                        .when(is_scripture, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .w(px(78.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(t::TEXT_2XS))
                                    .text_color(rgb(t::muted_fg()))
                                    .child(section_label.clone()),
                            )
                        })
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(t::TEXT_XS))
                                .text_color(rgb(t::fg()))
                                .child(summary),
                        )
                        .child(mini_btn(
                            "slide-row-take",
                            if is_on_air { "On air" } else { "Take live" },
                            if is_on_air { BtnKind::Secondary } else { BtnKind::Ghost },
                            cx.listener(move |this, _, _, cx| {
                                let id = slide_id.clone();
                                this.dispatch_content(ContentAction::SelectPreviewSlide {
                                    slide_id: id,
                                });
                                this.dispatch_content(ContentAction::SendPreviewToProgram);
                                cx.notify();
                            }),
                        ))
                        .into_any_element(),
                );
            }
            SlideViewMode::Reflow => {
                cards.push(
                    div()
                        .id(format!("slide-reflow-{}", slide.id))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(210.))
                        .gap(px(4.))
                        .p(px(5.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(if live {
                            t::live()
                        } else if selected {
                            t::preview()
                        } else {
                            t::border()
                        }))
                        .when(selected, |el| el.bg(rgb(t::accent())))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch_content(ContentAction::SelectPreviewSlide {
                                slide_id: slide_id.clone(),
                            });
                            cx.notify();
                        }))
                        .child(
                            div()
                                .w_full()
                                .h(px(100.))
                                .rounded(px(4.))
                                .overflow_hidden()
                                .bg(rgb(t::surface_monitor()))
                                .child(thumb),
                        )
                        .child(body_text(summary))
                        .into_any_element(),
                );
            }
        }
    }
    let body = if mode == SlideViewMode::List {
        div()
            .id("slide-navigator")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .children(cards)
            .into_any_element()
    } else {
        div()
            .id("slide-navigator")
            .flex()
            .flex_row()
            .flex_wrap()
            .items_start()
            .content_start()
            .gap(px(SLIDE_GRID_GAP))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px(px(t::GAP_4))
            .py(px(t::GAP_3))
            .children(cards)
            .into_any_element()
    };

    let mut navigator = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .bg(rgb(t::bg()));
    if let Some(section_bar) = section_bar {
        navigator = navigator.child(section_bar);
    }
    navigator
        .child(header)
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slide_grid_metrics_reflow_from_one_to_four_columns_and_fill_width() {
        // Narrow layout: one full-width 16:9 card.
        let (cols, width, height) = slide_grid_metrics(360.0);
        assert_eq!(cols, 1);
        assert!(width <= 360.0 - t::GAP_4 * 2.0);
        assert!((height - width * 9.0 / 16.0).abs() <= 1.0);

        // Default 1400px window centre (~808px) uses three evenly-filled cards.
        let (cols, width, height) = slide_grid_metrics(808.0);
        assert_eq!(cols, 3);
        let row: f32 = width * cols as f32 + SLIDE_GRID_GAP * (cols - 1) as f32;
        assert!(row <= 808.0 - t::GAP_4 * 2.0);
        assert!(row >= 808.0 - t::GAP_4 * 2.0 - 3.0);
        assert!(width > 192.0, "responsive cards use the whole row");
        assert!((height - width * 9.0 / 16.0).abs() <= 1.0);

        // Wider layouts add a fourth column and keep filling the row.
        let (cols, width, _) = slide_grid_metrics(1120.0);
        assert_eq!(cols, 4);
        let row: f32 = width * cols as f32 + SLIDE_GRID_GAP * (cols - 1) as f32;
        assert!(row <= 1120.0 - t::GAP_4 * 2.0);
        assert!(row >= 1120.0 - t::GAP_4 * 2.0 - 4.0);
    }
}

// ---------------------------------------------------------------------------
// Right Service panel
// ---------------------------------------------------------------------------

fn selected_service(content: &ContentReadModel) -> Option<&content::Service> {
    let id = content.selected_service_id.as_deref()?;
    content.services.iter().find(|service| service.id == id)
}

fn service_item_slides<'a>(
    content: &'a ContentReadModel,
    item: &ServiceItem,
) -> Option<&'a content::Presentation> {
    match &item.source {
        Some(ServiceItemSource::Presentation { presentation_id }) => content
            .presentations
            .iter()
            .find(|presentation| presentation.id == *presentation_id),
        _ => None,
    }
}

fn render_service_panel(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
) -> AnyElement {
    let service = selected_service(content);
    let item_count = service.map(|service| service.items.len()).unwrap_or(0);

    let header = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_2))
        .h(px(t::SHELL_PANEL_HEADER_H))
        .px(px(t::GAP_3))
        .border_b_1()
        .border_color(rgb(t::border()))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(t::GAP_2))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .text_color(rgb(t::fg()))
                        .child("Service"),
                )
                .child(meta_text(item_count.to_string())),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .child(components::btn(
                    "service-add",
                    "Add",
                    BtnKind::Secondary,
                    cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                        let position = event.position();
                        this.service_add_open = !this.service_add_open;
                        this.service_options_open = false;
                        this.more_menu_open = false;
                        this.outputs_menu_open = false;
                        this.service_item_menu = None;
                        this.service_item_menu_position = None;
                        if this.service_add_open {
                            this.service_add_position =
                                Some((f32::from(position.x), f32::from(position.y)));
                        } else {
                            this.service_add_position = None;
                        }
                        this.open_select = None;
                        cx.notify();
                    }),
                ))
                .child(components::btn(
                    "service-options",
                    "⋯",
                    BtnKind::Ghost,
                    cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                        let position = event.position();
                        this.service_options_open = !this.service_options_open;
                        this.service_add_open = false;
                        this.more_menu_open = false;
                        this.outputs_menu_open = false;
                        this.service_item_menu = None;
                        this.service_item_menu_position = None;
                        if this.service_options_open {
                            this.service_options_position =
                                Some((f32::from(position.x), f32::from(position.y)));
                        } else {
                            this.service_options_position = None;
                        }
                        cx.notify();
                    }),
                )),
        );

    let mut panel = div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(t::SHELL_SERVICE_W))
        .h_full()
        .min_h_0()
        .bg(rgb(t::card()))
        .border_l_1()
        .border_color(rgb(t::border()))
        .child(header);

    if item_count == 0 {
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(t::GAP_2))
                .p(px(t::GAP_4))
                .text_center()
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .text_color(rgb(t::fg()))
                        .child("No service yet"),
                )
                .child(
                    div()
                        .text_size(px(t::TEXT_XS))
                        .text_color(rgb(t::muted_fg()))
                        .child("Add songs, scripture and media to build the order of service."),
                )
                .child(components::btn(
                    "service-first-add",
                    "Add a first item",
                    BtnKind::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.service_add_open = true;
                        this.service_item_menu = None;
                        this.service_options_open = false;
                        cx.notify();
                    }),
                )),
        );
    } else if let Some(service) = service {
        let mut rows = Vec::new();
        for (index, item) in service.items.iter().enumerate() {
            let selected = content.selected_item_id.as_deref() == Some(item.id.as_str());
            let item_id = item.id.clone();
            let item_id_preview = item.id.clone();
            let item_id_menu = item.id.clone();
            let item_id_expand = item.id.clone();
            let presentation = service_item_slides(content, item);
            let detail = if item.kind == ServiceItemKind::Header {
                item.detail.clone()
            } else if let Some(presentation) = presentation {
                let slides = presentation.slides.len();
                let mut meta = format!(
                    "{} slide{}",
                    slides,
                    if slides == 1 { "" } else { "s" }
                );
                if !item.detail.trim().is_empty() {
                    meta.push_str(" · ");
                    meta.push_str(item.detail.trim());
                }
                meta
            } else if item.detail.trim().is_empty() {
                item.kind.label().to_owned()
            } else {
                item.detail.clone()
            };
            let expanded = app.service_expanded.contains(item.id.as_str());
            let live = presentation.is_some_and(|presentation| {
                content.runtime.program_state().presentation_id.as_deref()
                    == Some(presentation.id.as_str())
            });
            let is_header = item.kind == ServiceItemKind::Header;
            let row = div()
                .id(format!("service-item-row-{}", item.id))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(t::GAP_2))
                .w_full()
                .min_h(px(48.))
                .px(px(t::GAP_3))
                .py(px(6.))
                .border_b_1()
                .border_color(rgb(t::border()))
                .cursor_pointer()
                .when(selected, |el| el.bg(rgb(t::accent())))
                .when(live, |el| el.border_l_1().border_color(rgb(t::live())))
                .hover(|style| style.bg(rgb(t::accent_hover())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let now = this.now();
                    let double = this
                        .last_service_click
                        .as_ref()
                        .is_some_and(|(id, at)| id == &item_id && now.saturating_sub(*at) < 420);
                    this.service_item_menu = None;
                    this.service_item_menu_position = None;
                    this.service_add_open = false;
                    this.service_options_open = false;
                    this.dispatch_content(ContentAction::SelectServiceItem {
                        id: item_id.clone(),
                    });
                    this.dispatch_content(ContentAction::LaunchServiceItem {
                        item_id: Some(item_id_preview.clone()),
                    });
                    if double {
                        this.dispatch_content(ContentAction::SendPreviewToProgram);
                        this.last_service_click = None;
                    } else {
                        this.last_service_click = Some((item_id.clone(), now));
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_none()
                        .w(px(20.))
                        .text_size(px(t::TEXT_2XS))
                        .text_color(rgb(t::muted_fg()))
                        .child(format!("{}", index + 1)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .flex_1()
                        .min_w_0()
                        .when(is_header, |el| {
                            el.child(
                                div()
                                    .text_size(px(t::TEXT_2XS))
                                    .font_weight(t::WEIGHT_SEMIBOLD)
                                    .text_color(rgb(t::muted_fg()))
                                    .child(item.title.to_uppercase()),
                            )
                        })
                        .when(!is_header, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .child(service_title_text(item.title.clone())),
                            )
                            .when(!detail.is_empty(), |col| col.child(meta_text(detail)))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .flex_none()
                        .when(presentation.is_some(), |el| {
                            el.child(
                                div()
                                    .id(format!("service-item-expand-{}", item.id))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(22.))
                                    .h(px(24.))
                                    .rounded(px(2.))
                                    .cursor_pointer()
                                    .text_size(px(t::TEXT_XS))
                                    .text_color(rgb(t::muted_fg()))
                                    .hover(|style| {
                                        style.bg(rgb(t::bg())).text_color(rgb(t::fg()))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if !this.service_expanded.remove(&item_id_expand) {
                                            this.service_expanded.insert(item_id_expand.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .child(if expanded { "⌄" } else { "›" }),
                            )
                        })
                        .child(
                            div()
                                .id(format!("service-item-menu-{}", item.id))
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(22.))
                                .h(px(24.))
                                .rounded(px(2.))
                                .cursor_pointer()
                                .text_size(px(t::TEXT_XS))
                                .text_color(rgb(t::muted_fg()))
                                .hover(|style| style.bg(rgb(t::bg())).text_color(rgb(t::fg())))
                                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    let position = event.position();
                                    this.service_add_open = false;
                                    this.service_options_open = false;
                                    this.more_menu_open = false;
                                    this.outputs_menu_open = false;
                                    if this.service_item_menu.as_deref() == Some(item_id_menu.as_str()) {
                                        this.service_item_menu = None;
                                        this.service_item_menu_position = None;
                                    } else {
                                        this.service_item_menu = Some(item_id_menu.clone());
                                        this.service_item_menu_position =
                                            Some((f32::from(position.x), f32::from(position.y)));
                                    }
                                    cx.notify();
                                }))
                                .child("⋯"),
                        ),
                );
            let mut slide_panel: Option<AnyElement> = None;
            if expanded && let Some(presentation) = presentation {
                let mut slide_rows = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .border_b_1()
                    .border_color(rgb(t::border()))
                    .bg(rgba(t::alpha(t::bg(), 0x88)))
                    .pl(px(28.))
                    .pr(px(t::GAP_2))
                    .py(px(4.));
                for (slide_index, slide) in presentation.slides.iter().enumerate() {
                    let section = slide_section_label(presentation, slide);
                    let snippet = slide_content_summary(slide);
                    slide_rows = slide_rows.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(t::GAP_2))
                            .w_full()
                            .px(px(4.))
                            .py(px(3.))
                            .text_size(px(t::TEXT_2XS))
                            .text_color(rgb(t::muted_fg()))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(32.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(if section.is_empty() {
                                        format!("{:02}", slide_index + 1)
                                    } else {
                                        section
                                    }),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(snippet),
                            ),
                    );
                }
                slide_panel = Some(slide_rows.into_any_element());
            }
            rows.push(
                div()
                    .id(format!("service-item-{}", item.id))
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w_full()
                    .child(row)
                    .when_some(slide_panel, |el, panel| el.child(panel))
                    .into_any_element(),
            );
        }
        let list = div()
            .id("service-item-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .py(px(4.))
            .children(rows);
        panel = panel.child(list);
    }

    // Original compact Service footer hint.
    panel = panel.child(
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(t::GAP_2))
            .px(px(t::GAP_3))
            .py(px(6.))
            .border_t_1()
            .border_color(rgb(t::border()))
            .text_size(px(t::TEXT_2XS))
            .text_color(rgb(t::muted_fg()))
            .child("Click to preview · Enter to take live")
            .child("↑↓ navigate"),
    );
    panel.into_any_element()
}

fn popup_menu_row(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    destructive: bool,
    enabled: bool,
    cx: &mut Context<BroadcastApp>,
    on_click: impl Fn(&mut BroadcastApp, &mut Context<BroadcastApp>) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    let mut row = div()
        .id(id.into())
        .flex()
        .items_center()
        .w_full()
        .h(px(26.))
        .px(px(8.))
        .rounded(px(2.))
        .text_size(px(t::TEXT_XS))
        .text_color(rgb(if destructive { t::live() } else { t::fg() }))
        .child(label);
    if enabled {
        row = row
            .cursor_pointer()
            .hover(|style| style.bg(rgb(t::accent())))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                on_click(this, cx);
                cx.notify();
            }));
    } else {
        row = row.opacity(0.4);
    }
    row.into_any_element()
}

fn render_service_item_popup(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
) -> AnyElement {
    let Some(item_id) = app.service_item_menu.clone() else {
        return div().into_any_element();
    };
    let Some(service) = selected_service(content) else {
        return div().into_any_element();
    };
    let Some(index) = service.items.iter().position(|item| item.id == item_id) else {
        app.service_item_menu = None;
        return div().into_any_element();
    };
    let item = service.items[index].clone();
    let total = service.items.len();
    let (x, y) = app.service_item_menu_position.unwrap_or((1120.0, 180.0));
    let id_rename = item.id.clone();
    let id_dup = item.id.clone();
    let id_up = item.id.clone();
    let id_down = item.id.clone();
    let id_remove = item.id.clone();
    let title = item.title.clone();
    let mut menu = div()
        .id("service-item-popup")
        .absolute()
        .left(px((x - 170.0).max(8.0)))
        .top(px(y + 4.0))
        .w(px(176.))
        .flex()
        .flex_col()
        .gap(px(1.))
        .p(px(4.))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .occlude()
        .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .child(popup_menu_row(
            "service-menu-rename",
            "Rename",
            false,
            true,
            cx,
            move |this, _| {
                this.begin_service_rename(&id_rename, title.clone());
            },
        ))
        .child(popup_menu_row(
            "service-menu-duplicate",
            "Duplicate",
            false,
            true,
            cx,
            move |this, _| {
                this.service_item_menu = None;
                this.service_item_menu_position = None;
                this.dispatch_content(ContentAction::DuplicateServiceItem {
                    item_id: id_dup.clone(),
                });
            },
        ))
        .child(popup_menu_row(
            "service-menu-up",
            "Move up",
            false,
            index > 0,
            cx,
            move |this, _| {
                this.service_item_menu = None;
                this.service_item_menu_position = None;
                if index > 0 {
                    this.dispatch_content(ContentAction::MoveServiceItem {
                        item_id: id_up.clone(),
                        new_index: index - 1,
                    });
                }
            },
        ))
        .child(popup_menu_row(
            "service-menu-down",
            "Move down",
            false,
            index + 1 < total,
            cx,
            move |this, _| {
                this.service_item_menu = None;
                this.service_item_menu_position = None;
                if index + 1 < total {
                    this.dispatch_content(ContentAction::MoveServiceItem {
                        item_id: id_down.clone(),
                        new_index: index + 1,
                    });
                }
            },
        ))
        .child(div().h(px(1.)).my(px(3.)).bg(rgb(t::border())))
        .child(popup_menu_row(
            "service-menu-remove",
            "Remove",
            true,
            true,
            cx,
            move |this, _| {
                this.service_item_menu = None;
                this.service_item_menu_position = None;
                this.dispatch_content(ContentAction::RemoveServiceItem {
                    item_id: id_remove.clone(),
                });
            },
        ));
    menu = menu.on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()));
    menu.into_any_element()
}

fn render_service_add_popup(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
) -> AnyElement {
    let (x, y) = app.service_add_position.unwrap_or((1180.0, 100.0));
    let selected_song = content.selected_song_id.clone();
    let selected_presentation = content.runtime.preview_state().presentation_id.clone();
    let mut menu = div()
        .id("service-add-popup")
        .absolute()
        .left(px((x - 220.0).max(8.0)))
        .top(px(y + 4.0))
        .w(px(248.))
        .flex()
        .flex_col()
        .gap(px(1.))
        .p(px(4.))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .occlude()
        .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .child(
            div()
                .px(px(6.))
                .py(px(4.))
                .text_size(px(t::TEXT_2XS))
                .font_weight(t::WEIGHT_SEMIBOLD)
                .text_color(rgb(t::muted_fg()))
                .child("ADD TO SERVICE"),
        );
    if let Some(song_id) = selected_song {
        let title = content
            .songs
            .iter()
            .find(|song| song.id == song_id)
            .map(|song| format!("Add song: {}", song.title))
            .unwrap_or_else(|| "Add selected song".to_owned());
        menu = menu.child(popup_menu_row(
            "service-add-song",
            title,
            false,
            true,
            cx,
            move |this, _| {
                this.service_add_open = false;
                this.dispatch_content(ContentAction::AddSongToService {
                    song_id: song_id.clone(),
                    arrangement_id: None,
                    after_item_id: None,
                });
            },
        ));
    }
    menu = menu.child(popup_menu_row(
        "service-add-bible",
        format!("Add passage: {}", content.bible.reference),
        false,
        true,
        cx,
        |this, _| {
            this.service_add_open = false;
            this.dispatch_content(ContentAction::AddSelectedBibleToService {
                after_item_id: None,
            });
        },
    ));
    if let Some(presentation_id) = selected_presentation {
        let title = content
            .presentations
            .iter()
            .find(|presentation| presentation.id == presentation_id)
            .map(|presentation| format!("Add slides: {}", presentation.metadata.title))
            .unwrap_or_else(|| "Add selected presentation".to_owned());
        menu = menu.child(popup_menu_row(
            "service-add-presentation",
            title,
            false,
            true,
            cx,
            move |this, _| {
                this.service_add_open = false;
                this.dispatch_content(ContentAction::AddPresentationToService {
                    presentation_id: presentation_id.clone(),
                    after_item_id: None,
                });
            },
        ));
    }
    menu = menu.child(div().h(px(1.)).my(px(3.)).bg(rgb(t::border())));
    for (id, label, kind) in [
        ("service-add-header", "Section heading", ServiceItemKind::Header),
        ("service-add-generic-song", "Song", ServiceItemKind::Song),
        ("service-add-scripture", "Scripture", ServiceItemKind::BiblePassage),
        ("service-add-media", "Media", ServiceItemKind::Media),
        ("service-add-sermon", "Sermon deck", ServiceItemKind::Sermon),
        ("service-add-announcement", "Announcement", ServiceItemKind::Announcement),
        ("service-add-countdown", "Countdown", ServiceItemKind::Countdown),
    ] {
        let title = match kind {
            ServiceItemKind::Header => "Section",
            other => other.label(),
        };
        menu = menu.child(popup_menu_row(
            id,
            label,
            false,
            true,
            cx,
            move |this, _| {
                this.service_add_open = false;
                this.dispatch_content(ContentAction::AddServiceItem {
                    item: ServiceItem::new(kind, title),
                    after_item_id: None,
                });
            },
        ));
    }
    menu = menu.on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()));
    menu.into_any_element()
}

fn render_service_options_popup(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
) -> AnyElement {
    let (x, y) = app.service_options_position.unwrap_or((1180.0, 100.0));
    let service = selected_service(content).cloned();
    let item_ids: Vec<String> = service
        .as_ref()
        .map(|service| service.items.iter().map(|item| item.id.clone()).collect())
        .unwrap_or_default();
    let any_expanded = item_ids.iter().any(|id| app.service_expanded.contains(id));
    let mut menu = div()
        .id("service-options-popup")
        .absolute()
        .left(px((x - 220.0).max(8.0)))
        .top(px(y + 4.0))
        .w(px(236.))
        .flex()
        .flex_col()
        .gap(px(1.))
        .p(px(4.))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .occlude()
        .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .child(popup_menu_row(
            "service-options-expand",
            if any_expanded {
                "Collapse all slides"
            } else {
                "Expand all slides"
            },
            false,
            !item_ids.is_empty(),
            cx,
            move |this, _| {
                this.service_options_open = false;
                this.service_options_position = None;
                if any_expanded {
                    this.service_expanded.clear();
                } else {
                    for id in &item_ids {
                        this.service_expanded.insert(id.clone());
                    }
                }
            },
        ))
        .child(div().h(px(1.)).my(px(3.)).bg(rgb(t::border())))
        .child(
            div()
                .px(px(6.))
                .py(px(4.))
                .text_size(px(t::TEXT_2XS))
                .font_weight(t::WEIGHT_SEMIBOLD)
                .text_color(rgb(t::muted_fg()))
                .child("SERVICE TEMPLATES"),
        );
    for template in &content.service_templates {
        let template_id = template.id.clone();
        menu = menu.child(popup_menu_row(
            format!("service-template-{}", template.id),
            template.name.clone(),
            false,
            true,
            cx,
            move |this, _| {
                this.service_options_open = false;
                this.service_options_position = None;
                this.dispatch_content(ContentAction::ApplyServiceTemplate {
                    template_id: template_id.clone(),
                });
            },
        ));
    }
    if let Some(service) = service {
        if !service.items.is_empty() {
            menu = menu
                .child(div().h(px(1.)).my(px(3.)).bg(rgb(t::border())))
                .child(popup_menu_row(
                    "service-options-clear",
                    "Clear service items",
                    true,
                    true,
                    cx,
                    |this, _| {
                        this.service_options_open = false;
                        this.service_options_position = None;
                        this.dispatch_content(ContentAction::ClearServiceItems);
                    },
                ));
        }
        let service_id = service.id.clone();
        let can_delete = content.services.len() > 1;
        menu = menu.child(popup_menu_row(
            "service-options-delete",
            "Delete service",
            true,
            can_delete,
            cx,
            move |this, _| {
                this.service_options_open = false;
                this.service_options_position = None;
                this.dispatch_content(ContentAction::DeleteService {
                    id: service_id.clone(),
                });
            },
        ));
    }
    menu = menu.on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()));
    menu.into_any_element()
}

fn render_service_rename_modal(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
) -> AnyElement {
    let title = app.service_rename_title.clone();
    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_2))
        .w_full()
        .child(forms::text_field(
            app,
            cx,
            "service-rename-title",
            "Item title",
            &title,
            "Item title",
            |this, value| this.service_rename_title = value.to_owned(),
            |this, value, _| {
                this.service_rename_title = value.to_owned();
                this.commit_service_rename()
            },
        ));
    let footer = div()
        .flex()
        .items_center()
        .gap(px(t::GAP_2))
        .child(mini_btn(
            "service-rename-cancel",
            "Cancel",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.service_rename_id = None;
                this.service_rename_title.clear();
                cx.notify();
            }),
        ))
        .child(mini_btn(
            "service-rename-save",
            "Rename",
            BtnKind::Primary,
            cx.listener(|this, _, _, cx| {
                if let Err(error) = this.commit_service_rename() {
                    this.set_error(error);
                }
                cx.notify();
            }),
        ));
    let card = div()
        .id("service-rename-modal")
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w(px(360.))
        .p(px(t::GAP_4))
        .rounded(px(6.))
        .bg(rgb(t::card()))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .child(components::title("Rename service item"))
        .child(body)
        .child(footer);
    div()
        .id("service-rename-overlay")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x00000099))
        .occlude()
        .on_click(cx.listener(|this, _, _, cx| {
            this.service_rename_id = None;
            this.service_rename_title.clear();
            cx.notify();
        }))
        .child(card)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Bottom production bar
// ---------------------------------------------------------------------------

fn format_elapsed(seconds: u32) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}

fn format_clock_seconds(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}

fn transition_override_label(transition: Option<&Transition>) -> String {
    match transition {
        None => "Slide default".to_owned(),
        Some(transition) => match transition.kind {
            TransitionKind::None => "Cut",
            TransitionKind::Fade => "Fade",
            TransitionKind::Dissolve => "Dissolve",
            TransitionKind::SlideLeft => "Slide",
            TransitionKind::SlideRight => "Slide right",
            TransitionKind::SlideUp => "Slide up",
            TransitionKind::SlideDown => "Slide down",
        }
        .to_owned(),
    }
}

fn format_media_time(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "0:00".to_owned();
    }
    let whole = seconds.floor() as u64;
    let hours = whole / 3600;
    let minutes = (whole % 3600) / 60;
    let secs = whole % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

fn render_media_player_bar(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
) -> Option<AnyElement> {
    let program_state = content.runtime.program_state();
    if program_state.black || program_state.cleared || program_state.logo {
        return None;
    }
    let effective = resolve_effective_background(
        content.runtime.program_slide(),
        content.runtime.program_theme(),
        content.runtime.program_item_background(),
        content.runtime.global_background(),
    )?;
    if !(effective.is_video() && effective.is_pure_media) {
        return None;
    }
    let slide_name = content
        .runtime
        .program_slide()
        .map(|slide| slide.name.clone())
        .unwrap_or_else(|| "Live video".to_owned());
    let name = content
        .media_assets
        .iter()
        .find(|asset| asset.source == effective.source)
        .map(|asset| asset.name.clone())
        .unwrap_or(slide_name);
    let snapshot = app.core.studio_media_playback();
    let playing = snapshot
        .as_ref()
        .is_some_and(|snapshot| snapshot.state == broadcast_core::media::PlaybackState::Playing);
    let position_ms = snapshot.as_ref().map(|snapshot| snapshot.position_ms).unwrap_or(0);
    let duration_ms = snapshot.as_ref().map(|snapshot| snapshot.duration_ms).unwrap_or(0);
    let loop_on = snapshot
        .as_ref()
        .is_some_and(|snapshot| snapshot.loop_playback);
    let rate = app.core.studio_media_rate();
    let volume = app.core.studio_media_volume();
    let muted = app.media_muted || volume <= 0.0;
    let position = position_ms as f64 / 1000.0;
    let duration = duration_ms as f64 / 1000.0;
    let remaining = (duration - position).max(0.0);
    let ending_soon = playing && duration > 0.0 && remaining <= 10.0;
    let minimized = app.media_transport_minimized;

    let content_row = if minimized {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(40.))
            .px(px(12.))
            .w_full()
            .child(div().flex_1().min_w(px(0.)).child(body_text(name)))
            .child(
                div()
                    .flex_none()
                    .font_family("DejaVu Sans Mono")
                    .text_size(px(t::TEXT_2XS))
                    .text_color(rgb(t::muted_fg()))
                    .child(format!(
                        "{} / {} (-{})",
                        format_media_time(position),
                        format_media_time(duration),
                        format_media_time(remaining)
                    )),
            )
            .child(mini_btn(
                "media-bar-play-mini",
                if playing { "Pause" } else { "Play" },
                BtnKind::Secondary,
                cx.listener(|this, _, _, cx| {
                    this.media_transport_play_pause();
                    cx.notify();
                }),
            ))
            .child(mini_btn(
                "media-bar-stop-mini",
                "Stop",
                BtnKind::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.media_transport_stop_and_clear();
                    cx.notify();
                }),
            ))
            .child(mini_btn(
                "media-bar-expand",
                "Expand",
                BtnKind::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.media_transport_minimized = false;
                    cx.notify();
                }),
            ))
            .into_any_element()
    } else {
        let timeline = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .max_w(px(180.))
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(t::TEXT_XS))
                            .font_weight(t::WEIGHT_MEDIUM)
                            .text_color(rgb(t::fg()))
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(px(t::TEXT_2XS))
                            .font_weight(t::WEIGHT_SEMIBOLD)
                            .text_color(rgb(if playing { t::live() } else { t::muted_fg() }))
                            .child(if playing { "On air" } else { "Paused" }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .font_family("DejaVu Sans Mono")
                    .text_size(px(t::TEXT_2XS))
                    .text_color(rgb(t::muted_fg()))
                    .child(format_media_time(position)),
            )
            .child(
                div().flex_1().min_w(px(120.)).child(forms::slider_track(
                    cx,
                    "media-bar-seek",
                    position as f32,
                    0.0,
                    (duration.max(0.05)) as f32,
                    0.05,
                    420.0,
                    |this, value| {
                        this.media_transport_seek((f64::from(value).max(0.0) * 1000.0) as u64);
                    },
                )),
            )
            .child(
                div()
                    .flex_none()
                    .font_family("DejaVu Sans Mono")
                    .text_size(px(t::TEXT_2XS))
                    .text_color(rgb(t::muted_fg()))
                    .child(format_media_time(duration)),
            )
            .child(
                div()
                    .flex_none()
                    .font_family("DejaVu Sans Mono")
                    .text_size(px(t::TEXT_2XS))
                    .text_color(rgb(if ending_soon { t::warning() } else { t::muted_fg() }))
                    .child(format!("-{}", format_media_time(remaining))),
            );
        let rate_options: Vec<(String, f32)> = [0.5_f32, 0.75, 1.0, 1.25, 1.5, 2.0]
            .iter()
            .map(|rate| (format!("{rate}x"), *rate))
            .collect();
        let end_options: Vec<(String, MediaEndBehavior)> = MediaEndBehavior::ALL
            .iter()
            .map(|behavior| (behavior.label().to_owned(), *behavior))
            .collect();
        let transport = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(mini_btn(
                        "media-bar-play",
                        if playing { "Pause" } else { "Play" },
                        if playing { BtnKind::Secondary } else { BtnKind::Primary },
                        cx.listener(|this, _, _, cx| {
                            this.media_transport_play_pause();
                            cx.notify();
                        }),
                    ))
                    .child(mini_btn(
                        "media-bar-restart",
                        "Restart",
                        BtnKind::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.media_transport_restart();
                            cx.notify();
                        }),
                    ))
                    .child(mini_btn(
                        "media-bar-back",
                        "-10s",
                        BtnKind::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.media_transport_skip(-10_000);
                            cx.notify();
                        }),
                    ))
                    .child(mini_btn(
                        "media-bar-forward",
                        "+10s",
                        BtnKind::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.media_transport_skip(10_000);
                            cx.notify();
                        }),
                    ))
                    .child(mini_btn(
                        "media-bar-stop",
                        "Stop",
                        BtnKind::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.media_transport_stop_and_clear();
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(mini_btn(
                        "media-bar-loop",
                        "Loop",
                        if loop_on || app.media_end_behavior == MediaEndBehavior::Loop {
                            BtnKind::Secondary
                        } else {
                            BtnKind::Ghost
                        },
                        cx.listener(|this, _, _, cx| {
                            this.media_transport_toggle_loop();
                            cx.notify();
                        }),
                    ))
                    .child(components::field_label("Speed"))
                    .child(div().w(px(64.)).child(forms::compact_select_field(
                        app,
                        cx,
                        "media-bar-speed",
                        format!("{rate}x"),
                        rate_options,
                        rate,
                        |this, rate| {
                            this.set_media_rate(rate);
                        },
                    )))
                    .child(components::field_label("At the end"))
                    .child(div().w(px(128.)).child(forms::compact_select_field(
                        app,
                        cx,
                        "media-bar-end",
                        app.media_end_behavior.label().to_owned(),
                        end_options,
                        app.media_end_behavior,
                        |this, behavior| {
                            this.set_media_end_behavior(behavior);
                        },
                    ))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(mini_btn(
                        "media-bar-mute",
                        if muted { "Unmute" } else { "Mute" },
                        BtnKind::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.toggle_media_mute();
                            cx.notify();
                        }),
                    ))
                    .child(forms::slider_track(
                        cx,
                        "media-bar-volume",
                        if muted { 0.0 } else { volume },
                        0.0,
                        1.0,
                        0.05,
                        72.0,
                        |this, volume| this.set_media_volume(volume),
                    ))
                    .child(mini_btn(
                        "media-bar-minimize",
                        "Minimize",
                        BtnKind::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.media_transport_minimized = true;
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element();
        div()
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(4.))
            .h(px(72.))
            .px(px(12.))
            .py(px(6.))
            .w_full()
            .child(timeline)
            .child(transport)
            .into_any_element()
    };
    Some(
        div()
            .flex()
            .flex_none()
            .w_full()
            .overflow_hidden()
            .border_t_1()
            .border_color(rgb(t::border()))
            .bg(rgb(t::card()))
            .child(content_row)
            .into_any_element(),
    )
}

fn render_live_scene_media_controls(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
) -> Option<AnyElement> {
    let scene = app.core.active_scene().cloned()?;
    let media: Vec<broadcast_core::scene::model::MediaElement> = scene
        .elements
        .iter()
        .filter(|element| element.visible())
        .filter_map(|element| match element {
            SceneElement::Media(media)
                if !media.src.trim().is_empty() || media.asset_id.is_some() =>
            {
                Some(media.clone())
            }
            _ => None,
        })
        .collect();
    if media.is_empty() {
        return None;
    }
    let show_names = media.len() > 1;
    let mut info_items = Vec::new();
    let mut rows = Vec::new();
    for media in &media {
        let element_id = media.base.id.clone();
        let name = if media.base.name.trim().is_empty() {
            "Media".to_owned()
        } else {
            media.base.name.clone()
        };
        let playback = app.core.media_playback_for_element(&element_id);
        let state = playback
            .as_ref()
            .map(|snapshot| snapshot.state)
            .unwrap_or(broadcast_core::media::PlaybackState::Stopped);
        let position = playback
            .as_ref()
            .map(|snapshot| snapshot.position_ms)
            .unwrap_or(0);
        let duration = playback
            .as_ref()
            .map(|snapshot| snapshot.duration_ms)
            .unwrap_or(0);
        let rate = playback.as_ref().map(|snapshot| snapshot.playback_rate).unwrap_or(1.0);
        let loop_on = playback.as_ref().is_some_and(|snapshot| snapshot.loop_playback);
        let playing = state == broadcast_core::media::PlaybackState::Playing;
        info_items.push(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .text_size(px(10.))
                .text_color(rgb(0xffffff))
                .when(show_names, |el| {
                    el.child(
                        div()
                            .max_w(px(140.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(rgba(0xffffffa6))
                            .child(name.clone()),
                    )
                })
                .child(
                    div()
                        .font_family("DejaVu Sans Mono")
                        .child(format!(
                            "{} / {}",
                            format_media_time(position as f64 / 1000.0),
                            format_media_time(duration as f64 / 1000.0)
                        )),
                )
                .into_any_element(),
        );
        let eid_back = element_id.clone();
        let eid_play = element_id.clone();
        let eid_restart = element_id.clone();
        let eid_forward = element_id.clone();
        let eid_loop = element_id.clone();
        let eid_seek = element_id.clone();
        let eid_rate = element_id.clone();
        let rate_options: Vec<(String, f32)> = [0.5_f32, 0.75, 1.0, 1.25, 1.5, 2.0]
            .iter()
            .map(|rate| (format!("{rate}x"), *rate))
            .collect();
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .child(mini_btn(
                format!("live-media-back-{}", element_id),
                "◀5s",
                BtnKind::Ghost,
                cx.listener(move |this, _, _, cx| {
                    this.media_seek_element_by(&eid_back, -5_000);
                    cx.notify();
                }),
            ))
            .child(mini_btn(
                format!("live-media-play-{}", element_id),
                if playing { "Pause" } else { "Play" },
                BtnKind::Ghost,
                cx.listener(move |this, _, _, cx| {
                    if playing {
                        this.media_pause(&eid_play);
                    } else {
                        this.media_play(&eid_play);
                    }
                    cx.notify();
                }),
            ))
            .child(mini_btn(
                format!("live-media-restart-{}", element_id),
                "↺",
                BtnKind::Ghost,
                cx.listener(move |this, _, _, cx| {
                    this.media_restart_element(&eid_restart);
                    cx.notify();
                }),
            ))
            .child(mini_btn(
                format!("live-media-forward-{}", element_id),
                "5s▶",
                BtnKind::Ghost,
                cx.listener(move |this, _, _, cx| {
                    this.media_seek_element_by(&eid_forward, 5_000);
                    cx.notify();
                }),
            ))
            .child(div().w(px(110.)).child(forms::slider_track(
                cx,
                &format!("live-media-seek-{}", element_id),
                (position as f32 / 1000.0).min(duration as f32 / 1000.0),
                0.0,
                (duration as f32 / 1000.0).max(0.01),
                0.05,
                110.0,
                move |this, value| {
                    let now = this.now();
                    if let Err(error) =
                        this.core
                            .media_seek_element(&eid_seek, (f64::from(value).max(0.0) * 1000.0) as u64, now)
                    {
                        this.set_error(error);
                    }
                },
            )))
            .child(div().w(px(54.)).child(forms::compact_select_field(
                app,
                cx,
                &format!("live-media-rate-{}", element_id),
                format!("{rate}x"),
                rate_options,
                rate,
                move |this, value| this.media_set_rate_element(&eid_rate, value),
            )))
            .child(mini_btn(
                format!("live-media-loop-{}", element_id),
                "Loop",
                if loop_on { BtnKind::Secondary } else { BtnKind::Ghost },
                cx.listener(move |this, _, _, cx| {
                    this.media_toggle_loop_element(&eid_loop);
                    cx.notify();
                }),
            ))
            .into_any_element();
        rows.push(row);
    }
    Some(
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .absolute()
                    .left(px(8.))
                    .right(px(8.))
                    .top(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgba(0xffffff26))
                            .bg(rgba(0x000000b3))
                            .px(px(8.))
                            .py(px(2.))
                            .children(info_items),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(8.))
                    .right(px(8.))
                    .bottom(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgba(0xffffff26))
                            .bg(rgba(0x000000b3))
                            .px(px(5.))
                            .py(px(2.))
                            .children(rows),
                    ),
            )
            .into_any_element(),
    )
}

fn render_footer(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
) -> AnyElement {
    let broadcast = app.core.broadcast_snapshot();
    let streaming_active = broadcast.streaming_active();
    let phase_label = match broadcast.phase {
        broadcast_core::broadcast_engine::BroadcastSessionPhase::Active => "Live",
        broadcast_core::broadcast_engine::BroadcastSessionPhase::Starting => "Starting",
        broadcast_core::broadcast_engine::BroadcastSessionPhase::Stopping => "Stopping",
        broadcast_core::broadcast_engine::BroadcastSessionPhase::Failed => "Error",
        _ => "Offline",
    };
    let enabled_destinations = app
        .core
        .outputs()
        .destinations()
        .iter()
        .filter(|destination| destination.enabled)
        .count();

    let stream_button = if streaming_active {
        components::btn(
            "footer-stop-stream",
            "End stream",
            BtnKind::Live,
            cx.listener(|this, _, _, cx| {
                this.confirm_end_stream = true;
                cx.notify();
            }),
        )
    } else {
        components::btn(
            "footer-start-stream",
            "Start stream",
            BtnKind::Live,
            cx.listener(|this, _, _, cx| {
                if this.streaming.current_key().trim().is_empty() {
                    this.open_streaming_setup();
                } else {
                    this.streaming_go_live();
                }
                cx.notify();
            }),
        )
    };

    let current_override = content.runtime.transition_override().cloned();
    let transition_options = vec![
        ("Slide default".to_owned(), None),
        (
            "Fade".to_owned(),
            Some(Transition {
                kind: TransitionKind::Fade,
                duration_ms: 400,
            }),
        ),
        (
            "Cut".to_owned(),
            Some(Transition {
                kind: TransitionKind::None,
                duration_ms: 0,
            }),
        ),
        (
            "Dissolve".to_owned(),
            Some(Transition {
                kind: TransitionKind::Dissolve,
                duration_ms: 400,
            }),
        ),
        (
            "Slide".to_owned(),
            Some(Transition {
                kind: TransitionKind::SlideLeft,
                duration_ms: 400,
            }),
        ),
        (
            "Slide right".to_owned(),
            Some(Transition {
                kind: TransitionKind::SlideRight,
                duration_ms: 400,
            }),
        ),
        (
            "Slide up".to_owned(),
            Some(Transition {
                kind: TransitionKind::SlideUp,
                duration_ms: 400,
            }),
        ),
        (
            "Slide down".to_owned(),
            Some(Transition {
                kind: TransitionKind::SlideDown,
                duration_ms: 400,
            }),
        ),
    ];
    let transition_field = forms::compact_select_field(
        app,
        cx,
        "footer-transition",
        transition_override_label(current_override.as_ref()),
        transition_options,
        current_override.clone(),
        |this, transition| {
            this.dispatch_content(ContentAction::SetTransitionOverride { transition });
        },
    );

    let program_state = content.runtime.program_state();
    let black = program_state.black;
    let cleared = program_state.cleared;
    let logo_active = program_state.logo;

    let mut timer_box = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(36.))
        .px(px(8.))
        .rounded(px(4.))
        .border_1()
        .border_color(if app.shell_timer_running {
            rgba(t::success_line())
        } else {
            rgb(t::border())
        })
        .bg(rgba(t::alpha(t::bg(), 0x80)))
        .child(mini_btn(
            "timer-direction",
            if app.shell_timer_count_up { "↑" } else { "↓" },
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.shell_timer_count_up = !this.shell_timer_count_up;
                cx.notify();
            }),
        ))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .min_w(px(58.))
                .font_family("DejaVu Sans Mono")
                .text_size(px(15.))
                .font_weight(t::WEIGHT_MEDIUM)
                .text_color(rgb(t::fg()))
                .child(format_elapsed(app.shell_timer_remaining)),
        );
    if app.shell_timer_running {
        timer_box = timer_box
            .child(mini_btn(
                "timer-toggle",
                "Pause",
                BtnKind::Secondary,
                cx.listener(|this, _, _, cx| {
                    this.shell_timer_running = false;
                    cx.notify();
                }),
            ))
            .child(mini_btn(
                "timer-stop",
                "Stop",
                BtnKind::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.shell_timer_running = false;
                    this.shell_timer_remaining = 0;
                    cx.notify();
                }),
            ));
    } else if app.shell_timer_remaining != 0 {
        timer_box = timer_box
            .child(mini_btn(
                "timer-resume",
                "Resume",
                BtnKind::Secondary,
                cx.listener(|this, _, _, cx| {
                    this.shell_timer_running = true;
                    this.shell_timer_last_ms = this.now();
                    cx.notify();
                }),
            ))
            .child(mini_btn(
                "timer-reset",
                "Reset",
                BtnKind::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.shell_timer_running = false;
                    this.shell_timer_remaining = 0;
                    cx.notify();
                }),
            ));
    } else {
        for (id, label, seconds) in [
            ("timer-1m", "1m", 60u32),
            ("timer-5m", "5m", 300),
            ("timer-10m", "10m", 600),
        ] {
            timer_box = timer_box.child(mini_btn(
                id,
                label,
                BtnKind::Ghost,
                cx.listener(move |this, _, _, cx| {
                    this.shell_timer_count_up = false;
                    this.shell_timer_remaining = seconds;
                    this.shell_timer_running = true;
                    this.shell_timer_last_ms = this.now();
                    cx.notify();
                }),
            ));
        }
    }
    timer_box = timer_box.child(mini_btn(
        "timer-options",
        "Options",
        BtnKind::Ghost,
        cx.listener(|this, _, _, cx| {
            this.shell_timer_options_open = !this.shell_timer_options_open;
            this.more_menu_open = false;
            this.service_add_open = false;
            cx.notify();
        }),
    ));

    let _ = enabled_destinations;
    let stream_elapsed = broadcast
        .started_at_ms
        .map(|started| app.now().saturating_sub(started) / 1000)
        .unwrap_or(0);
    let stream_bitrate = broadcast
        .encoders
        .first()
        .map(|encoder| encoder.measured_total_kbps)
        .unwrap_or(0.0);
    let stream_fps = broadcast
        .encoders
        .first()
        .map(|encoder| encoder.encoded_fps)
        .unwrap_or(0.0);
    let stream_dropped = broadcast
        .encoders
        .first()
        .map(|encoder| encoder.source_dropped_frames)
        .unwrap_or(0);
    let stream_encoded = broadcast
        .encoders
        .first()
        .map(|encoder| encoder.encoded_frames)
        .unwrap_or(0);
    let dropped_pct = if stream_encoded + stream_dropped > 0 {
        format!(
            "{:.1}% dropped",
            stream_dropped as f64 / (stream_encoded + stream_dropped) as f64 * 100.0
        )
    } else {
        "—".to_owned()
    };
    let live_label = if phase_label == "Live" {
        format!(
            "Live · {} · {} · {:.0} fps · {}",
            format_clock_seconds(stream_elapsed),
            if stream_bitrate >= 1000.0 {
                format!("{:.1} Mbps", stream_bitrate / 1000.0)
            } else if stream_bitrate > 0.0 {
                format!("{:.0} kbps", stream_bitrate)
            } else {
                "—".to_owned()
            },
            stream_fps,
            dropped_pct
        )
    } else if phase_label == "Starting" {
        "Connecting · waiting for encoder".to_owned()
    } else if phase_label == "Error" {
        broadcast
            .errors
            .last()
            .cloned()
            .unwrap_or_else(|| "Stream error".to_owned())
    } else {
        phase_label.to_owned()
    };

    div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(t::GAP_3))
        .h(px(t::SHELL_FOOTER_H))
        .px(px(t::GAP_3))
        .bg(rgb(t::card()))
        .border_t_1()
        .border_color(rgb(t::border()))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(t::GAP_3))
                .child(stream_button)
                .child(
                    div()
                        .flex_none()
                        .w(px(1.))
                        .h(px(24.))
                        .bg(rgb(t::border())),
                )
                .child(
                    div()
                        .id("footer-stream-status")
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .h(px(28.))
                        .px(px(8.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(t::border()))
                        .bg(rgba(t::alpha(t::bg(), 0x80)))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(t::accent())))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_streaming_setup();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .size(px(6.))
                                .rounded_full()
                                .bg(rgb(match broadcast.phase {
                                    broadcast_core::broadcast_engine::BroadcastSessionPhase::Active => {
                                        t::live()
                                    }
                                    broadcast_core::broadcast_engine::BroadcastSessionPhase::Starting
                                    | broadcast_core::broadcast_engine::BroadcastSessionPhase::Stopping => {
                                        t::warning()
                                    }
                                    broadcast_core::broadcast_engine::BroadcastSessionPhase::Failed => {
                                        t::live()
                                    }
                                    _ => t::alpha(t::muted_fg(), 0x66),
                                })),
                        )
                        .child(
                            div()
                                .max_w(px(310.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(t::TEXT_2XS))
                                .text_color(rgb(if streaming_active {
                                    t::live()
                                } else {
                                    t::muted_fg()
                                }))
                                .child(live_label),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .gap(px(t::GAP_2))
                .child(
                    div()
                        .text_size(px(t::TEXT_XS))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .text_color(rgb(t::muted_fg()))
                        .child("Transition"),
                )
                .child(
                    div()
                        .w(px(104.))
                        .child(transition_field),
                ),
        )
        .child(
            div()
                .flex()
                .flex_1()
                .min_w(px(280.))
                .items_center()
                .justify_end()
                .gap(px(t::GAP_2))
                .child(timer_box)
                .child(
                    div()
                        .flex_none()
                        .w(px(1.))
                        .h(px(24.))
                        .bg(rgb(t::border())),
                )
                .child(
                    div()
                        .text_size(px(t::TEXT_XS))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .text_color(rgb(t::muted_fg()))
                        .child("Screen"),
                )
                .child(mini_btn(
                    "footer-black",
                    "Black",
                    if black { BtnKind::Live } else { BtnKind::Ghost },
                    cx.listener(move |this, _, _, cx| {
                        this.dispatch_content(ContentAction::ProgramBlack { black: !black });
                        cx.notify();
                    }),
                ))
                .child(mini_btn(
                    "footer-clear",
                    "Clear",
                    if cleared { BtnKind::Live } else { BtnKind::Ghost },
                    cx.listener(move |this, _, _, cx| {
                        this.dispatch_content(ContentAction::ProgramClear {
                            cleared: !cleared,
                        });
                        cx.notify();
                    }),
                ))
                .child(mini_btn(
                    "footer-logo",
                    "Logo",
                    if logo_active { BtnKind::Live } else { BtnKind::Ghost },
                    cx.listener(move |this, _, _, cx| {
                        this.dispatch_content(ContentAction::ProgramLogo {
                            logo: !logo_active,
                        });
                        cx.notify();
                    }),
                ))
                .child(mini_btn(
                    "footer-freeze",
                    "Freeze",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.set_warning(
                            "Freeze frame control connects with the unified Programme outputs phase.",
                        );
                        cx.notify();
                    }),
                )),
        )
        .into_any_element()
}

fn render_timer_options(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let count_up = app.shell_timer_count_up;
    div()
        .id("timer-options")
        .absolute()
        .right(px(t::GAP_3))
        .bottom(px(t::SHELL_FOOTER_H + 8.0))
        .w(px(300.))
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .p(px(t::GAP_3))
        .rounded(px(4.))
        .bg(rgb(t::card()))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .occlude()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .child("Countdown"),
                )
                .child(mini_btn(
                    "timer-options-close",
                    "Close",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.shell_timer_options_open = false;
                        cx.notify();
                    }),
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(t::TEXT_XS))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .text_color(rgb(t::muted_fg()))
                        .child("Count direction"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(t::TEXT_XS))
                                .text_color(rgb(t::muted_fg()))
                                .child("Count up for elapsed service time."),
                        )
                        .child(components::toggle_group(vec![
                            components::choice(
                                "timer-dir-down",
                                "Down",
                                !count_up,
                                cx.listener(|this, _, _, cx| {
                                    this.shell_timer_count_up = false;
                                    cx.notify();
                                }),
                            ),
                            components::choice(
                                "timer-dir-up",
                                "Up",
                                count_up,
                                cx.listener(|this, _, _, cx| {
                                    this.shell_timer_count_up = true;
                                    cx.notify();
                                }),
                            ),
                        ])),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(t::GAP_2))
                .child(components::btn(
                    "timer-options-reset",
                    "Reset",
                    BtnKind::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.shell_timer_running = false;
                        this.shell_timer_remaining = 0;
                        this.shell_timer_options_open = false;
                        cx.notify();
                    }),
                )),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Settings overlay
// ---------------------------------------------------------------------------

fn render_end_stream_confirm(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let platform = app.streaming.platform.name();
    let body = div()
        .text_size(px(t::TEXT_SM))
        .text_color(rgb(t::muted_fg()))
        .child(format!(
            "Stop the broadcast to {platform}? Viewers will be disconnected immediately."
        ));
    let footer = div()
        .flex()
        .items_center()
        .gap(px(t::GAP_2))
        .child(components::btn(
            "end-stream-keep",
            "Keep streaming",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.confirm_end_stream = false;
                cx.notify();
            }),
        ))
        .child(components::btn(
            "end-stream-confirm",
            "End stream",
            BtnKind::Live,
            cx.listener(|this, _, _, cx| {
                this.confirm_end_stream = false;
                this.streaming_stop();
                cx.notify();
            }),
        ))
        .into_any_element();
    crate::ui::phase3::modal_overlay(
        app,
        cx,
        "end-stream",
        "End live stream?",
        "",
        440.0,
        |app| {
            app.confirm_end_stream = false;
        },
        body,
        Some(footer),
    )
}

fn render_scene_options_popup(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let Some(scene_id) = app.scene_menu_scene_id.clone() else {
        return div().into_any_element();
    };
    let Some(scene) = app.core.scene(&scene_id).cloned() else {
        app.scene_menu_scene_id = None;
        return div().into_any_element();
    };
    let (x, y) = app.scene_menu_position.unwrap_or((420.0, 220.0));
    let scene_count = app.core.library().scenes.len();
    let scene_index = app
        .core
        .library()
        .scenes
        .iter()
        .position(|candidate| candidate.id == scene_id)
        .unwrap_or(0);
    let mut menu = div()
        .id("scene-options-popup")
        .absolute()
        .left(px((x - 150.0).max(8.0)))
        .top(px(y + 6.0))
        .w(px(178.))
        .flex()
        .flex_col()
        .gap(px(1.))
        .p(px(4.))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .occlude()
        .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()));
    let entries: [(&str, bool); 8] = [
        ("Take to programme", true),
        ("Preview", true),
        ("Edit in editor", true),
        ("Rename", true),
        ("Duplicate", true),
        ("Move up", scene_index > 0),
        ("Move down", scene_index + 1 < scene_count),
        ("Delete", scene_count > 1),
    ];
    for (index, (label, enabled)) in entries.into_iter().enumerate() {
        let sid = scene_id.clone();
        let next_name = format!("{} copy", scene.name);
        let row_id = format!("scene-options-{index}");
        let destructive = label == "Delete";
        let mut row = div()
            .id(row_id)
            .flex()
            .items_center()
            .w_full()
            .h(px(26.))
            .px(px(8.))
            .rounded(px(2.))
            .text_size(px(t::TEXT_2XS))
            .font_weight(t::WEIGHT_MEDIUM)
            .text_color(rgb(if destructive { t::live() } else { t::fg() }));
        if enabled {
            row = row
                .cursor_pointer()
                .hover(|style| style.bg(rgb(t::accent())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let sid = sid.clone();
                    match label {
                        "Take to programme" => {
                            this.preview_scene(&sid);
                            this.take_live();
                        }
                        "Preview" => {
                            this.preview_scene(&sid);
                            this.set_programme_source(ProgrammeSource::Scene);
                        }
                        "Edit in editor" => {
                            this.edit_scene_in_editor(&sid, cx);
                        }
                        "Rename" => {
                            this.begin_scene_rename(&sid);
                        }
                        "Duplicate" => {
                            this.duplicate_scene(&sid);
                        }
                        "Move up" => this.move_scene(&sid, true),
                        "Move down" => this.move_scene(&sid, false),
                        "Delete" => this.delete_scene(&sid),
                        _ => {}
                    }
                    this.scene_menu_scene_id = None;
                    this.scene_menu_position = None;
                    cx.notify();
                }));
        } else {
            row = row.opacity(0.4);
        }
        row = row.child(label.to_owned());
        let _ = &next_name;
        menu = menu.child(row);
    }
    menu.into_any_element()
}

fn render_scene_rename_modal(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let name = app.scene_rename_name.clone();
    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_2))
        .w_full()
        .child(forms::text_field(
            app,
            cx,
            "scene-rename-name",
            "Scene name",
            &name,
            "Scene name",
            |this, value| this.scene_rename_name = value.to_owned(),
            |this, value, _| {
                this.scene_rename_name = value.to_owned();
                this.commit_scene_rename()
            },
        ));
    let footer = div()
        .flex()
        .items_center()
        .gap(px(t::GAP_2))
        .child(mini_btn(
            "scene-rename-cancel",
            "Cancel",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.scene_rename_id = None;
                this.scene_rename_name.clear();
                cx.notify();
            }),
        ))
        .child(mini_btn(
            "scene-rename-save",
            "Rename",
            BtnKind::Primary,
            cx.listener(|this, _, _, cx| {
                match this.commit_scene_rename() {
                    Ok(()) => {}
                    Err(error) => this.set_error(error),
                }
                cx.notify();
            }),
        ))
        .into_any_element();
    crate::ui::phase3::modal_overlay(
        app,
        cx,
        "scene-rename",
        "Rename scene",
        "",
        420.0,
        |app| {
            app.scene_rename_id = None;
            app.scene_rename_name.clear();
        },
        body,
        Some(footer),
    )
}
