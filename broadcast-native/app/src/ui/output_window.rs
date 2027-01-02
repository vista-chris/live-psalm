//! Native GPUI secondary output windows (Audience and Multiview).
//!
//! Each window is an independent GPUI entity/window with its own render pass.
//! It consumes the shared raw `Arc<[u8]>` Preview/Programme feed published by
//! the main window's background render worker; no JPEG/network round trip is
//! involved for local displays.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, ObjectFit, Render, RenderImage, SharedString, Task, Window, div, img,
    prelude::*, px, rgb,
};

use crate::output_feed::{OutputFeed, SharedOutputFeed};
use crate::ui::theme as t;

// Projected output surfaces always use the fixed near-black palette from the
// interface specification, independent of the operator console light/dark theme.
const OUT_BG: u32 = 0x05070a;
const OUT_CARD: u32 = 0x11141a;
const OUT_BORDER: u32 = 0x252a33;
const OUT_FG: u32 = 0xe4e4e8;
const OUT_MUTED: u32 = 0x8d8d96;
const OUT_LIVE: u32 = 0xd53434;
const OUT_PREVIEW: u32 = 0x628abc;
const OUT_WARNING: u32 = 0xce9331;
use crate::ui::widgets;

/// Secondary output window presentation mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutputWindowMode {
    /// Full-window Audience output showing the authoritative Programme frame.
    Audience,
    /// Stage confidence monitor with current/next frames and stage message.
    Stage,
    /// Dedicated LED wall output showing the Programme frame.
    LedWall,
    /// Operator multiview with Programme, Preview and coordinator metadata.
    Multiview,
}

impl OutputWindowMode {
    /// OS window title.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Audience => "Live Psalms — Audience Output",
            Self::Stage => "Live Psalms — Stage Display",
            Self::LedWall => "Live Psalms — LED Wall Output",
            Self::Multiview => "Live Psalms — Multiview",
        }
    }

    /// Stable application identifier.
    pub const fn app_id(self) -> &'static str {
        match self {
            Self::Audience => "live-psalms-audience",
            Self::Stage => "live-psalms-stage",
            Self::LedWall => "live-psalms-led",
            Self::Multiview => "live-psalms-multiview",
        }
    }

    /// Initial window dimensions.
    pub const fn size(self) -> (f32, f32) {
        match self {
            Self::Audience => (1280.0, 720.0),
            Self::Stage => (1280.0, 720.0),
            Self::LedWall => (1280.0, 720.0),
            Self::Multiview => (1120.0, 680.0),
        }
    }

    /// Output menu label used by the shell header.
    pub const fn menu_label(self) -> &'static str {
        match self {
            Self::Audience => "Audience screen",
            Self::Stage => "Stage display",
            Self::LedWall => "LED wall",
            Self::Multiview => "Multiview",
        }
    }

    /// Short explanation shown beside the output menu item.
    pub const fn menu_meta(self) -> &'static str {
        match self {
            Self::Audience => "Projector / main",
            Self::Stage => "Confidence monitor",
            Self::LedWall => "Wide format",
            Self::Multiview => "Operator layout",
        }
    }
}

/// Standalone output window entity.
pub struct OutputWindow {
    mode: OutputWindowMode,
    feed: SharedOutputFeed,
    revision: u64,
    programme_image: Option<Arc<RenderImage>>,
    preview_image: Option<Arc<RenderImage>>,
    _tick: Task<()>,
}

impl OutputWindow {
    /// Create an output window entity and subscribe it to the shared feed.
    pub fn new(mode: OutputWindowMode, feed: SharedOutputFeed, cx: &mut Context<Self>) -> Self {
        let task_feed = feed.clone();
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let updated = this.update(cx, |window, cx| {
                    if task_feed.revision() != window.revision {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        });
        Self {
            mode,
            feed,
            revision: 0,
            programme_image: None,
            preview_image: None,
            _tick: tick,
        }
    }

    fn refresh_images(&mut self, feed: &OutputFeed) {
        if feed.revision == self.revision {
            return;
        }
        self.revision = feed.revision;
        self.programme_image = feed.programme.as_ref().and_then(|frame| {
            widgets::raw_frame_image(frame.width, frame.height, &frame.pixels).ok()
        });
        self.preview_image = feed.preview.as_ref().and_then(|frame| {
            widgets::raw_frame_image(frame.width, frame.height, &frame.pixels).ok()
        });
    }
}

fn label(text: impl Into<SharedString>, color: u32) -> AnyElement {
    div()
        .text_size(px(t::TEXT_2XS))
        .font_weight(t::WEIGHT_SEMIBOLD)
        .text_color(rgb(color))
        .child(text.into())
        .into_any_element()
}

fn meta(text: impl Into<SharedString>) -> AnyElement {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(t::TEXT_2XS))
        .text_color(rgb(OUT_MUTED))
        .child(text.into())
        .into_any_element()
}

fn frame_view(image: Option<&Arc<RenderImage>>, empty: &str) -> AnyElement {
    if let Some(image) = image {
        img(image.clone())
            .w_full()
            .h_full()
            .object_fit(ObjectFit::Contain)
            .into_any_element()
    } else {
        div()
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .text_size(px(t::TEXT_XS))
            .text_color(rgb(0x9aa0aa))
            .child(empty.to_owned())
            .into_any_element()
    }
}

fn display_board(title: &str, body: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(rgb(OUT_BG))
        .font_family("Inter")
        .text_color(rgb(OUT_FG))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .px(px(14.))
                .py(px(10.))
                .border_b_1()
                .border_color(rgb(OUT_BORDER))
                .child(label(title, OUT_FG))
                .child(meta("Live Psalms")),
        )
        .child(body)
        .into_any_element()
}

fn format_countdown(seconds: i64) -> String {
    let negative = seconds < 0;
    let total = seconds.unsigned_abs();
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let secs = total % 60;
    let body = if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    };
    if negative {
        format!("+{body}")
    } else {
        body
    }
}

impl Render for OutputWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let feed = self.feed.snapshot();
        self.refresh_images(&feed);
        let mode = self.mode;
        let root = div()
            .id("output-window-root")
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(OUT_BG))
            .text_color(rgb(OUT_FG))
            .font_family("Inter")
            .overflow_hidden()
            .on_click(cx.listener(|_, event: &gpui::ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    window.toggle_fullscreen();
                    cx.notify();
                }
            }));
        match mode {
            OutputWindowMode::Audience | OutputWindowMode::LedWall => {
                let overlay = feed.programme.as_ref().and_then(|frame| {
                    if frame.black {
                        Some("BLACK")
                    } else if frame.cleared {
                        Some("CLEAR")
                    } else {
                        None
                    }
                });
                let image = if overlay.is_some() {
                    None
                } else {
                    self.programme_image.as_ref()
                };
                root.child(
                    div()
                        .relative()
                        .flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .w_full()
                        .h_full()
                        .bg(rgb(0x000000))
                        .child(frame_view(image, "No Programme frame"))
                        .when_some(overlay, |el, text| {
                            el.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(28.))
                                    .font_weight(t::WEIGHT_SEMIBOLD)
                                    .text_color(rgb(0xffffff))
                                    .child(text),
                            )
                        }),
                )
                .into_any_element()
            }
            OutputWindowMode::Stage => {
                let programme = feed.programme.as_ref();
                let preview = feed.preview.as_ref();
                let current_title = programme
                    .map(|frame| {
                        if frame.black {
                            "BLACK".to_owned()
                        } else if frame.cleared {
                            "CLEAR".to_owned()
                        } else if frame.title.is_empty() {
                            "Current".to_owned()
                        } else {
                            format!("{} · {}", frame.title, frame.subtitle)
                        }
                    })
                    .unwrap_or_else(|| "No current slide".to_owned());
                let next_title = preview
                    .map(|frame| format!("{} · {}", frame.title, frame.subtitle))
                    .unwrap_or_else(|| "No next slide".to_owned());
                let current_image = if programme.is_some_and(|frame| frame.black || frame.cleared) {
                    None
                } else {
                    self.programme_image.as_ref()
                };
                display_board(
                    "Stage confidence monitor",
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .gap(px(10.))
                        .p(px(14.))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(label("CURRENT", OUT_LIVE))
                                .child(meta(current_title)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_h_0()
                                .items_center()
                                .justify_center()
                                .bg(rgb(0x000000))
                                .rounded(px(4.))
                                .overflow_hidden()
                                .child(frame_view(current_image, "No current frame")),
                        )
                        .when_some(
                            feed.stage_message.as_ref().filter(|text| !text.trim().is_empty()),
                            |el, text| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .justify_center()
                                        .px(px(12.))
                                        .py(px(8.))
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(rgb(OUT_WARNING))
                                        .bg(rgb(0x1b1710))
                                        .text_size(px(18.))
                                        .font_weight(t::WEIGHT_SEMIBOLD)
                                        .text_color(rgb(OUT_WARNING))
                                        .child(text.clone()),
                                )
                            },
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_none()
                                .gap(px(6.))
                                .p(px(10.))
                                .rounded(px(4.))
                                .border_t_1()
                                .border_color(rgb(OUT_BORDER))
                                .bg(rgb(OUT_CARD))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(label("NEXT", OUT_PREVIEW))
                                        .child(meta(next_title)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .h(px(170.))
                                        .bg(rgb(0x000000))
                                        .rounded(px(4.))
                                        .overflow_hidden()
                                        .child(frame_view(
                                            self.preview_image.as_ref(),
                                            "No next frame",
                                        )),
                                ),
                        )
                        .into_any_element(),
                )
            }
            OutputWindowMode::Multiview => {
                let programme = feed.programme.as_ref();
                let preview = feed.preview.as_ref();
                let source_label = programme
                    .map(|frame| frame.source.label())
                    .unwrap_or("No source");
                let programme_title = programme
                    .map(|frame| {
                        if frame.black {
                            "BLACK".to_owned()
                        } else if frame.cleared {
                            "CLEAR".to_owned()
                        } else if frame.title.is_empty() {
                            "Programme".to_owned()
                        } else {
                            format!("{} · {}", frame.title, frame.subtitle)
                        }
                    })
                    .unwrap_or_else(|| "No Programme frame".to_owned());
                let preview_title = preview
                    .map(|frame| format!("{} · {}", frame.title, frame.subtitle))
                    .unwrap_or_else(|| "No Preview frame".to_owned());
                let programme_image = if programme.is_some_and(|frame| frame.black || frame.cleared)
                {
                    None
                } else {
                    self.programme_image.as_ref()
                };
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .bg(rgb(OUT_BG))
                    .font_family("Inter")
                    .text_color(rgb(OUT_FG))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_1()
                            .min_h_0()
                            .gap(px(8.))
                            .p(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(6.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(rgb(OUT_BORDER))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .px(px(8.))
                                            .py(px(5.))
                                            .bg(rgb(OUT_CARD))
                                            .child(label("PROGRAMME", OUT_LIVE))
                                            .child(meta(programme_title)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_1()
                                            .min_h_0()
                                            .items_center()
                                            .justify_center()
                                            .bg(rgb(0x000000))
                                            .child(frame_view(programme_image, "No Programme frame")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_none()
                                    .w(px(330.))
                                    .min_w_0()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_h_0()
                                            .gap(px(6.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(rgb(OUT_BORDER))
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .px(px(8.))
                                                    .py(px(5.))
                                                    .bg(rgb(OUT_CARD))
                                                    .child(label("PREVIEW", OUT_PREVIEW))
                                                    .child(meta(preview_title)),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_1()
                                                    .min_h_0()
                                                    .items_center()
                                                    .justify_center()
                                                    .bg(rgb(0x000000))
                                                    .child(frame_view(
                                                        self.preview_image.as_ref(),
                                                        "No Preview frame",
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_none()
                                            .gap(px(4.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(rgb(OUT_BORDER))
                                            .bg(rgb(OUT_CARD))
                                            .p(px(8.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(label("SOURCE", OUT_MUTED))
                                                    .child(meta(source_label)),
                                            )
                                            .child(meta("Unified Programme coordinator"))
                                            .child(meta(format!(
                                                "Shared raw RGBA feed · frame {} · double-click fullscreen",
                                                programme.map(|frame| frame.sequence).unwrap_or(0)
                                            )))
                                            .when_some(
                                                feed.stage_message
                                                    .as_ref()
                                                    .filter(|text| !text.trim().is_empty()),
                                                |el, text| el.child(meta(format!("Cue · {text}"))),
                                            )
                                            .when(!feed.stage.notes.trim().is_empty(), |el| {
                                                el.child(meta(format!(
                                                    "Notes · {}",
                                                    feed.stage.notes.replace('\n', " / ")
                                                )))
                                            })
                                            .when(
                                                feed.stage.countdown_running
                                                    || feed.stage.countdown_remaining != 0,
                                                |el| {
                                                    el.child(meta(format!(
                                                        "{} · {}",
                                                        feed.stage.countdown_title,
                                                        format_countdown(feed.stage.countdown_remaining)
                                                    )))
                                                },
                                            ),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
        }
    }
}
