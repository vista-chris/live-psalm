//! Broadcast workspace: scene library, Preview/Programme monitors, take-live
//! controls, audio mixer, broadcast session and status panels.

use std::sync::Arc;

use broadcast_core::audio::{AudioSourceSetting, MAX_AUDIO_DELAY_MS, MAX_AUDIO_GAIN};
use broadcast_core::broadcast_engine::{
    BroadcastDestinationStatus, BroadcastRecordingStatus, BroadcastSessionPhase,
};
use broadcast_core::compositor::ComposedFrame;
use broadcast_core::scene::model::{MAX_TRANSITION_MS, MIN_TRANSITION_MS, TransitionKind};
use gpui::{AnyElement, Context, ObjectFit, div, img, prelude::*, px, rgb};

use crate::app::BroadcastApp;
use crate::ui::components::{self, BtnKind, Tone};
use crate::ui::forms;
use crate::ui::theme as t;
use crate::ui::widgets;

pub const MONITOR_W: f32 = 352.0;
pub const MONITOR_H: f32 = 198.0;

pub fn render(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let preview = app.preview_frame();
    let programme = app.programme_frame();

    div()
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(library_column(app, cx))
        .child(centre_column(app, cx, preview, programme))
        .child(status_column(app, cx))
        .into_any_element()
}

fn broadcast_phase_tone(phase: BroadcastSessionPhase) -> Tone {
    match phase {
        BroadcastSessionPhase::Starting | BroadcastSessionPhase::Stopping => Tone::Warning,
        BroadcastSessionPhase::Active => Tone::Live,
        BroadcastSessionPhase::Failed => Tone::Live,
        _ => Tone::Neutral,
    }
}

fn broadcast_destination_tone(status: BroadcastDestinationStatus) -> Tone {
    match status {
        BroadcastDestinationStatus::Connected | BroadcastDestinationStatus::Streaming => {
            Tone::Success
        }
        BroadcastDestinationStatus::Connecting | BroadcastDestinationStatus::Reconnecting => {
            Tone::Warning
        }
        BroadcastDestinationStatus::Failed | BroadcastDestinationStatus::Stopping => Tone::Live,
        _ => Tone::Neutral,
    }
}

fn broadcast_recording_tone(status: BroadcastRecordingStatus) -> Tone {
    match status {
        BroadcastRecordingStatus::Recording | BroadcastRecordingStatus::Finalizing => Tone::Warning,
        BroadcastRecordingStatus::Finalized => Tone::Success,
        BroadcastRecordingStatus::Failed => Tone::Live,
        _ => Tone::Neutral,
    }
}

fn format_duration_ms(ms: u64) -> String {
    let total_seconds = ms / 1000;
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = total_seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

// ---------------------------------------------------------------------------
// Left: scene library
// ---------------------------------------------------------------------------

fn library_column(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let scenes = app.core.library().scenes.clone();
    let active_id = app.core.library().active_scene_id.clone();
    let preview_id = app.core.library().preview_scene_id.clone();

    let mut rows: Vec<AnyElement> = Vec::with_capacity(scenes.len());
    for scene in scenes {
        let id = scene.id.clone();
        let is_active = id == active_id;
        let is_preview = id == preview_id;
        let layer_count = scene.elements.len();
        let transition_meta = format!(
            "{} · {} ms",
            scene.transition.kind.label(),
            scene.transition.duration_ms
        );
        let menu_id = format!("scene-menu-{id}");
        let menu_open = app.open_select.as_deref() == Some(menu_id.as_str());

        let id_click = id.clone();
        let mut badges = div().flex().items_center().gap(px(4.));
        if is_active {
            badges = badges.child(components::badge("Programme", Tone::Live));
        }
        if is_preview {
            badges = badges.child(components::badge("Preview", Tone::Preview));
        }
        let menu_toggle_id = menu_id.clone();
        let menu_id_for_click = menu_id.clone();
        let name_row = div()
            .id(format!("scene-pick-{id}"))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.preview_scene(&id_click);
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(t::TEXT_SM))
                    .font_weight(t::WEIGHT_SEMIBOLD)
                    .text_color(rgb(t::fg()))
                    .child(scene.name.clone()),
            )
            .child(badges);

        let mut row = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .w_full()
            .px(px(t::GAP_2))
            .py(px(t::GAP_2))
            .rounded(px(4.))
            .when(is_preview, |el| el.bg(rgb(t::accent())))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(name_row)
                    .child(components::choice(
                        menu_toggle_id,
                        "⋯",
                        menu_open,
                        cx.listener(move |this, _, _, cx| {
                            this.open_select = if this.open_select.as_deref()
                                == Some(menu_id_for_click.as_str())
                            {
                                None
                            } else {
                                Some(menu_id_for_click.clone())
                            };
                            cx.notify();
                        }),
                    )),
            )
            .child(components::meta(format!(
                "{} layer{} · {transition_meta}",
                layer_count,
                if layer_count == 1 { "" } else { "s" }
            )));
        if menu_open {
            let id_edit = id.clone();
            let id_copy = id.clone();
            let id_up = id.clone();
            let id_down = id.clone();
            let id_remove = id.clone();
            let menu_close = menu_id.clone();
            row = row.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded(px(4.))
                    .bg(rgb(t::card_raised()))
                    .child(components::btn(
                        "scene-edit",
                        "Edit",
                        BtnKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            this.open_select = None;
                            this.edit_scene_in_editor(&id_edit, cx);
                        }),
                    ))
                    .child(components::btn(
                        "scene-copy",
                        "Duplicate",
                        BtnKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            this.duplicate_scene(&id_copy);
                            this.open_select = None;
                            cx.notify();
                        }),
                    ))
                    .child(components::btn(
                        "scene-up",
                        "Up",
                        BtnKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            this.move_scene(&id_up, true);
                            this.open_select = None;
                            cx.notify();
                        }),
                    ))
                    .child(components::btn(
                        "scene-down",
                        "Down",
                        BtnKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            this.move_scene(&id_down, false);
                            this.open_select = None;
                            cx.notify();
                        }),
                    ))
                    .child(components::btn(
                        "scene-remove",
                        "Remove",
                        BtnKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            this.delete_scene(&id_remove);
                            if this.open_select.as_deref() == Some(menu_close.as_str()) {
                                this.open_select = None;
                            }
                            cx.notify();
                        }),
                    )),
            );
        }
        rows.push(row.into_any_element());
    }

    let mut header = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .h(px(t::PANEL_HEADER_H))
        .px(px(t::GAP_3))
        .child(components::title("Scenes"));
    if !app.new_scene_open {
        header = header.child(components::btn(
            "new-scene",
            "New scene",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.begin_new_scene();
                cx.notify();
            }),
        ));
    }

    let mut column = div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(t::LIBRARY_W))
        .h_full()
        .bg(rgb(t::card()))
        .child(header);
    if app.new_scene_open {
        let draft = app.new_scene_name.clone();
        let field = forms::compact_text_field(
            app,
            cx,
            "new-scene-name",
            "New scene",
            &draft,
            "Scene name",
            |this, input| this.new_scene_name = input.to_string(),
            |this, input, _| {
                this.new_scene_name = input.to_string();
                this.commit_new_scene()
            },
        );
        column = column.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .px(px(t::GAP_2))
                .pb(px(t::GAP_2))
                .child(field)
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(components::btn(
                            "new-scene-cancel",
                            "Cancel",
                            BtnKind::Ghost,
                            cx.listener(|this, _, _, cx| {
                                this.cancel_new_scene();
                                cx.notify();
                            }),
                        ))
                        .child(components::btn(
                            "new-scene-add",
                            "Add",
                            BtnKind::Primary,
                            cx.listener(|this, _, _, cx| {
                                if let Err(error) = this.commit_new_scene() {
                                    this.set_error(error);
                                }
                                cx.notify();
                            }),
                        )),
                ),
        );
    }
    column
        .child(
            div()
                .id("scene-library-list")
                .flex()
                .flex_col()
                .gap(px(2.))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(t::GAP_2))
                .pb(px(t::GAP_2))
                .children(rows),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Centre: monitors, transition controls, session transport, audio
// ---------------------------------------------------------------------------

fn centre_column(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    preview: Result<Arc<ComposedFrame>, String>,
    programme: Result<Arc<ComposedFrame>, String>,
) -> AnyElement {
    let now = app.now();
    let live = app.core.session().is_live();
    let active_transition = app.core.active_transition().cloned();
    let preview_transition = app.core.preview_transition_active().cloned();

    let preview_card = {
        let preview_line = preview_transition.as_ref().map(|active| {
            (
                format!(
                    "Previewing {} · {:.0}% · {} ms left",
                    active.kind.label(),
                    active.progress(now) * 100.0,
                    active.remaining_ms(now)
                ),
                active.progress(now),
            )
        });
        let preview_ref = preview
            .as_ref()
            .map(|frame| frame.as_ref())
            .map_err(String::as_str);
        let body = monitor_body(preview_ref, preview_line);
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(components::panel("Preview", None, body))
            .into_any_element()
    };

    let programme_card = {
        let badge = live.then(|| components::badge("Live", Tone::Live));
        let transition_line = active_transition.as_ref().map(|active| {
            (
                format!(
                    "{} · {:.0}% · {} ms left",
                    active.kind.label(),
                    active.progress(now) * 100.0,
                    active.remaining_ms(now)
                ),
                active.progress(now),
            )
        });
        let programme_ref = programme
            .as_ref()
            .map(|frame| frame.as_ref())
            .map_err(String::as_str);
        let body = monitor_body(programme_ref, transition_line);
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(components::panel("Programme", badge, body))
            .into_any_element()
    };

    let monitors = div()
        .flex()
        .flex_row()
        .items_stretch()
        .gap(px(t::GAP_3))
        .child(preview_card)
        .child(programme_card);

    div()
        .id("broadcast-centre")
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(t::GAP_3))
                .p(px(t::GAP_3))
                .child(monitors)
                .child(programme_control_panel(app, cx))
                .child(session_panel(app, cx))
                .child(audio_panel(app, cx)),
        )
        .into_any_element()
}

fn monitor_body(
    frame: Result<&ComposedFrame, &str>,
    transition: Option<(String, f32)>,
) -> AnyElement {
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_2))
        .items_center()
        .w_full();
    match frame {
        Ok(frame) => {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(t::GAP_2))
                    .w_full()
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(t::TEXT_SM))
                            .font_weight(t::WEIGHT_SEMIBOLD)
                            .text_color(rgb(t::fg()))
                            .child(frame.plan.scene_name.clone()),
                    )
                    .child(components::meta(format!(
                        "{} layers · seq {}",
                        frame.plan.layers.len(),
                        frame.sequence
                    ))),
            );
            match widgets::frame_image(frame) {
                Ok(image) => {
                    body = body.child(
                        div()
                            .w(px(MONITOR_W))
                            .h(px(MONITOR_H))
                            .flex_none()
                            .bg(rgb(t::surface_monitor()))
                            .rounded(px(4.))
                            .overflow_hidden()
                            .child(
                                img(image)
                                    .w(px(MONITOR_W))
                                    .h(px(MONITOR_H))
                                    .object_fit(ObjectFit::Fill),
                            ),
                    );
                }
                Err(message) => {
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(MONITOR_W))
                            .h(px(MONITOR_H))
                            .bg(rgb(t::surface_monitor()))
                            .rounded(px(4.))
                            .text_size(px(t::TEXT_XS))
                            .text_color(rgb(t::warning()))
                            .child(format!("Frame unavailable: {message}")),
                    );
                }
            }
            let (w, h) = frame.rgba().map(|(w, h, _)| (w, h)).unwrap_or((0, 0));
            body = body.child(components::meta(format!(
                "{w}×{h} · {:.1} ms",
                frame.render_duration_us as f32 / 1000.0
            )));
            if !frame.warnings.is_empty() {
                let first = frame
                    .warnings
                    .first()
                    .map(|warning| warning.message.clone())
                    .unwrap_or_default();
                body = body.child(
                    div()
                        .min_w_0()
                        .max_w(px(MONITOR_W))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(t::TEXT_XS))
                        .text_color(rgb(t::warning()))
                        .child(format!(
                            "{} warning{} · {}",
                            frame.warnings.len(),
                            if frame.warnings.len() == 1 { "" } else { "s" },
                            first
                        )),
                );
            }
        }
        Err(message) => {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(MONITOR_W))
                    .h(px(MONITOR_H))
                    .bg(rgb(t::surface_monitor()))
                    .rounded(px(4.))
                    .text_size(px(t::TEXT_XS))
                    .text_color(rgb(t::warning()))
                    .child(format!("Surface unavailable: {message}")),
            );
        }
    }
    if let Some((line, progress)) = transition {
        let clamped = progress.clamp(0.0, 1.0);
        body = body.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .w_full()
                .child(components::meta(line))
                .child(
                    div()
                        .w(px(120.))
                        .h(px(3.))
                        .flex_none()
                        .bg(rgb(t::accent()))
                        .rounded(px(2.))
                        .child(
                            div()
                                .h_full()
                                .w(px(120.0 * clamped))
                                .bg(rgb(t::fg()))
                                .rounded(px(2.)),
                        ),
                ),
        );
    }
    body.into_any_element()
}

fn row2(left: AnyElement, right: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(t::GAP_3))
        .w_full()
        .child(div().flex_1().min_w_0().child(left))
        .child(div().flex_1().min_w_0().child(right))
        .into_any_element()
}

fn programme_control_panel(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let now = app.now();
    let active_name = app
        .core
        .active_scene()
        .map(|scene| scene.name.clone())
        .unwrap_or_else(|| "(none)".into());
    let preview_name = app
        .core
        .preview_scene()
        .map(|scene| scene.name.clone())
        .unwrap_or_else(|| "(none)".into());
    let settings = app.core.transition_settings().clone();
    let active_line = app.core.active_transition().map(|active| {
        format!(
            "{} · {:.0}% · {} ms remaining",
            active.kind.label(),
            active.progress(now) * 100.0,
            active.remaining_ms(now)
        )
    });
    let preview_active = app.core.preview_transition_active().map(|active| {
        format!(
            "Previewing {} · {:.0}% · {} ms remaining",
            active.kind.label(),
            active.progress(now) * 100.0,
            active.remaining_ms(now)
        )
    });
    let has_preview_transition = preview_active.is_some();
    let kind_options = TransitionKind::ALL
        .iter()
        .map(|kind| (kind.label().to_string(), *kind))
        .collect::<Vec<_>>();
    let kind_select = forms::select_field(
        app,
        cx,
        "transition-kind",
        "Transition",
        settings.kind.label().to_string(),
        kind_options,
        settings.kind,
        |this, kind| this.set_transition_kind(kind),
    );
    let duration_slider = forms::slider_field(
        cx,
        "transition-duration",
        "Duration",
        settings.duration_ms as f32,
        MIN_TRANSITION_MS as f32,
        MAX_TRANSITION_MS as f32,
        50.0,
        format!("{} ms", settings.duration_ms),
        280.0,
        |this, value| this.set_transition_duration_ms(value.round() as u32),
    );
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_3))
                .flex_wrap()
                .w_full()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(t::TEXT_SM))
                                .text_color(rgb(t::fg()))
                                .child(format!("On air: {active_name}")),
                        )
                        .child(components::meta(format!("In Preview: {preview_name}"))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(components::btn(
                            "preview-transition",
                            "Preview transition",
                            BtnKind::Secondary,
                            cx.listener(|this, _, _, cx| {
                                this.start_preview_transition();
                                cx.notify();
                            }),
                        ))
                        .when(has_preview_transition, |el| {
                            el.child(components::btn(
                                "preview-transition-cancel",
                                "Cancel preview",
                                BtnKind::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.cancel_preview_transition();
                                    cx.notify();
                                }),
                            ))
                        })
                        .child(components::btn(
                            "take-live",
                            "Take live",
                            BtnKind::Primary,
                            cx.listener(|this, _, _, cx| {
                                this.take_live();
                                cx.notify();
                            }),
                        )),
                ),
        )
        .child(row2(kind_select, duration_slider));
    if let Some(line) = preview_active {
        body = body.child(components::meta(line));
    }
    if let Some(line) = active_line {
        body = body.child(components::meta(line));
    }
    components::panel("Programme control", None, body.into_any_element())
}

fn session_panel(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let broadcast = app.core.broadcast_snapshot();
    let phase = broadcast.phase;
    let now = app.now();
    let elapsed = broadcast
        .started_at_ms
        .map(|start| now.saturating_sub(start))
        .unwrap_or(0);
    let enabled_count = app
        .core
        .outputs()
        .destinations()
        .iter()
        .filter(|destination| destination.enabled)
        .count();
    let active = broadcast.any_destination_active()
        || matches!(
            phase,
            BroadcastSessionPhase::Starting | BroadcastSessionPhase::Stopping
        );
    let action = if active {
        components::btn(
            "session-stop",
            "Stop streaming",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.stop_stream();
                cx.notify();
            }),
        )
    } else {
        components::btn(
            "session-start",
            "Start streaming",
            BtnKind::Primary,
            cx.listener(|this, _, _, cx| {
                this.start_stream();
                cx.notify();
            }),
        )
    };
    let mut body = div().flex().flex_col().gap(px(t::GAP_2)).w_full().child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(t::GAP_2))
            .flex_wrap()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(t::GAP_2))
                    .flex_wrap()
                    .child(components::badge(
                        phase.label(),
                        broadcast_phase_tone(phase),
                    ))
                    .child(components::meta(format!(
                        "{} · {}{}",
                        broadcast.session_id.as_deref().unwrap_or("Not started"),
                        if elapsed > 0 {
                            format_duration_ms(elapsed)
                        } else {
                            "00:00".into()
                        },
                        if enabled_count == 0 {
                            " · no enabled destinations".into()
                        } else {
                            format!(
                                " · {} / {} destinations · {} encoder{}",
                                broadcast.stats.streaming_destinations,
                                enabled_count,
                                broadcast.stats.active_encoder_profiles,
                                if broadcast.stats.active_encoder_profiles == 1 {
                                    ""
                                } else {
                                    "s"
                                }
                            )
                        }
                    ))),
            )
            .child(action),
    );
    if enabled_count == 0 {
        body = body.child(components::meta(
            "Enable a destination in Outputs to start streaming.",
        ));
    }
    if !broadcast.destinations.is_empty() {
        for destination in &broadcast.destinations {
            let mut row = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .min_w_0()
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(t::TEXT_SM))
                                .text_color(rgb(t::fg()))
                                .child(destination.name.clone()),
                        )
                        .when(destination.status.is_active(), |el| {
                            el.child(components::meta(format!(
                                "{:.0} kbps · {:.1} fps · {} reconnects · queue {:.0}%",
                                destination
                                    .actual_bitrate_kbps
                                    .max(destination.throughput_kbps),
                                destination.fps,
                                destination.reconnects,
                                destination.queue_pressure * 100.0
                            )))
                        }),
                )
                .child(components::badge(
                    destination.status.label(),
                    broadcast_destination_tone(destination.status),
                ));
            if let Some(error) = &destination.error {
                row = row.child(
                    div()
                        .text_size(px(t::TEXT_XS))
                        .text_color(rgb(t::warning()))
                        .child(error.clone()),
                );
            }
            body = body.child(row);
        }
    }
    if let Some(encoder) = broadcast.encoders.first() {
        body = body.child(components::meta(format!(
            "{} · H.264/AAC · {:.0} kbps · {:.1} fps · {:.1} ms latency{}",
            encoder.active_encoder.id(),
            encoder.measured_total_kbps,
            encoder.encoded_fps,
            encoder.encoding_latency_ms,
            encoder
                .fallback_note
                .as_ref()
                .map(|note| format!(" · {note}"))
                .unwrap_or_default()
        )));
    }
    if !broadcast.errors.is_empty() {
        for error in broadcast.errors.iter().rev().take(3) {
            body = body.child(
                div()
                    .text_size(px(t::TEXT_XS))
                    .text_color(rgb(t::warning()))
                    .child(error.clone()),
            );
        }
    }
    components::panel("Broadcast session", None, body.into_any_element())
}

fn short_audio_source(source: AudioSourceSetting) -> &'static str {
    match source {
        AudioSourceSetting::Device => "Device",
        AudioSourceSetting::Program => "Programme",
        AudioSourceSetting::Mix => "Mix",
        AudioSourceSetting::Silent => "Silent",
    }
}

fn meter_color(level: f32) -> u32 {
    if level >= 0.98 {
        t::live()
    } else if level >= 0.75 {
        t::warning()
    } else {
        t::success()
    }
}

fn level_bar(level: f32, width: f32) -> AnyElement {
    let clamped = if level.is_finite() {
        level.clamp(0.0, 1.0)
    } else {
        0.0
    };
    div()
        .w(px(width))
        .h(px(4.))
        .flex_none()
        .bg(rgb(t::accent()))
        .rounded(px(2.))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(px(width * clamped))
                .bg(rgb(meter_color(clamped)))
                .rounded(px(2.)),
        )
        .into_any_element()
}

fn linear_db(level: f32) -> f32 {
    if level <= 0.001 {
        -60.0
    } else {
        (20.0 * level.min(1.0).log10()).clamp(-60.0, 0.0)
    }
}

fn stereo_meter_row(label: &str, left: f32, right: f32, db: f32) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(t::GAP_2))
        .w_full()
        .child(
            div()
                .flex_none()
                .w(px(72.))
                .child(components::field_label(label)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(level_bar(left, 168.))
                .child(level_bar(right, 168.)),
        )
        .child(components::meta(format!("{db:.1} dBFS")))
        .into_any_element()
}

fn audio_panel(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let config = app.core.audio_config().clone();
    let has_scene_audio = app.core.programme_has_scene_audio();
    let media = app.core.media_diagnostics();
    let audio_diag = media.audio.clone();
    let catalog = media.devices.clone();
    let monitor = app.core.audio_monitor_settings().clone();
    let monitor_enabled = monitor.enabled;
    let channels = app.core.programme_audio_channels();
    let channel_levels = audio_diag.channel_levels.clone();

    let source_group = forms::toggle_group_field(
        cx,
        "audio-source",
        "Audio source",
        AudioSourceSetting::ALL
            .iter()
            .map(|source| (short_audio_source(*source).to_string(), *source))
            .collect(),
        config.source,
        |this, source| this.set_audio_source(source),
    );

    let mut input_options = vec![("Default device".to_string(), String::new())];
    for device in &catalog.audio_inputs {
        input_options.push((device.name.clone(), device.id.clone()));
    }
    let input_display = if config.device_id.is_empty() {
        "Default device".to_string()
    } else {
        catalog
            .input_device(&config.device_id)
            .map(|device| device.name.clone())
            .unwrap_or_else(|| config.device_id.clone())
    };
    let input_select = forms::select_field(
        app,
        cx,
        "audio-input-device",
        "Input device",
        input_display,
        input_options,
        config.device_id.clone(),
        |this, id| {
            this.select_audio_input_device(&id);
        },
    );
    let input_status = if audio_diag.input_active {
        "capturing".to_string()
    } else if let Some(error) = &audio_diag.input_error {
        format!("error: {error}")
    } else {
        "idle".to_string()
    };

    let mic_gain = forms::slider_field(
        cx,
        "mic-gain",
        "Microphone gain",
        config.gain,
        0.0,
        MAX_AUDIO_GAIN,
        0.05,
        widgets::percent(config.gain),
        220.0,
        |this, value| {
            this.core
                .set_microphone_gain(value.clamp(0.0, MAX_AUDIO_GAIN), this.now());
        },
    );
    let mic_mute = forms::switch_field(
        cx,
        "mic-mute",
        "Mute microphone",
        config.muted,
        None,
        |this, muted| this.core.set_microphone_muted(muted, this.now()),
    );
    let scene_gain = forms::slider_field(
        cx,
        "scene-gain",
        "Programme scene gain",
        config.scene_gain,
        0.0,
        MAX_AUDIO_GAIN,
        0.05,
        widgets::percent(config.scene_gain),
        220.0,
        |this, value| {
            this.core
                .set_scene_gain(value.clamp(0.0, MAX_AUDIO_GAIN), this.now());
        },
    );
    let scene_mute = forms::switch_field(
        cx,
        "scene-mute",
        "Mute Programme scene audio",
        config.scene_muted,
        None,
        |this, muted| this.core.set_scene_muted(muted, this.now()),
    );
    let delay_slider = forms::slider_field(
        cx,
        "audio-delay",
        "A/V delay",
        config.delay_ms as f32,
        0.0,
        MAX_AUDIO_DELAY_MS as f32,
        50.0,
        format!("{} ms", config.delay_ms),
        280.0,
        |this, value| {
            this.core
                .set_audio_delay_ms(value.round() as i64, this.now());
        },
    );

    let monitor_switch = forms::switch_field(
        cx,
        "audio-monitor",
        "Monitor audio",
        monitor_enabled,
        None,
        |this, on| {
            if this.core.audio_monitor_settings().enabled != on {
                this.toggle_audio_monitor();
            }
        },
    );
    let mut output_options = vec![("Default output".to_string(), String::new())];
    for device in &catalog.audio_outputs {
        output_options.push((device.name.clone(), device.id.clone()));
    }
    let monitor_device_display = if monitor.device_id.is_empty() {
        "Default output".to_string()
    } else {
        catalog
            .output_device(&monitor.device_id)
            .map(|device| device.name.clone())
            .unwrap_or_else(|| monitor.device_id.clone())
    };
    let monitor_select = forms::select_field(
        app,
        cx,
        "audio-monitor-device",
        "Monitor output",
        monitor_device_display,
        output_options,
        monitor.device_id.clone(),
        |this, id| this.select_audio_monitor_device(&id),
    );
    let monitor_volume = forms::slider_field(
        cx,
        "monitor-volume",
        "Monitor volume",
        monitor.volume,
        0.0,
        1.0,
        0.05,
        widgets::percent(monitor.volume),
        220.0,
        |this, value| {
            this.core
                .set_audio_monitor_volume(value.clamp(0.0, 1.0), this.now());
        },
    );
    let monitor_status = if !monitor_enabled {
        "off".to_string()
    } else if audio_diag.mode == AudioSourceSetting::Silent {
        "disabled by Silent mode".to_string()
    } else if audio_diag.monitor_active {
        "monitoring".to_string()
    } else if let Some(error) = &audio_diag.monitor_error {
        format!("error: {error}")
    } else {
        "starting".to_string()
    };

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(row2(source_group, input_select))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .flex_wrap()
                .child(components::meta(format!(
                    "{} · {input_status} · {} Hz · {} ch · block {}{}",
                    audio_diag.input_device_name,
                    audio_diag.sample_rate,
                    audio_diag.channels,
                    audio_diag.buffer_frames,
                    if has_scene_audio {
                        " · scene audio"
                    } else {
                        " · no scene audio"
                    }
                )))
                .child(components::btn(
                    "audio-refresh-devices",
                    "Refresh devices",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.refresh_media_devices();
                        cx.notify();
                    }),
                )),
        )
        .child(row2(mic_gain, mic_mute))
        .child(row2(scene_gain, scene_mute))
        .child(delay_slider)
        .child(components::divider())
        .child(row2(monitor_switch, monitor_select))
        .child(row2(
            monitor_volume,
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .pt(px(22.))
                .child(components::meta(format!(
                    "{} · {monitor_status}",
                    audio_diag.monitor_device_name
                )))
                .into_any_element(),
        ))
        .child(components::divider())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .w_full()
                .child(stereo_meter_row(
                    "Input",
                    audio_diag.input_left,
                    audio_diag.input_right,
                    linear_db(audio_diag.input_left.max(audio_diag.input_right)),
                ))
                .child(stereo_meter_row(
                    "Scene",
                    audio_diag.scene_left,
                    audio_diag.scene_right,
                    linear_db(audio_diag.scene_left.max(audio_diag.scene_right)),
                ))
                .child(stereo_meter_row(
                    "Programme",
                    audio_diag.programme_left,
                    audio_diag.programme_right,
                    audio_diag.peak_db,
                ))
                .child(components::meta(format!(
                    "RMS {:.3} · drift {:.1} ms · underruns {} · overruns {} · restarts {}",
                    audio_diag.programme_rms,
                    audio_diag.drift_ms,
                    audio_diag.underruns,
                    audio_diag.overruns,
                    audio_diag.input_restarts + audio_diag.monitor_restarts
                ))),
        );
    if channels.is_empty() {
        body = body.child(components::meta("No audio-bearing layers in Programme."));
    } else {
        for channel in channels {
            let key = channel.key.clone();
            let key_gain = key.clone();
            let key_mute = key.clone();
            let muted = channel.muted;
            let peak = channel_levels
                .iter()
                .find(|level| level.key == key)
                .map(|level| level.peak)
                .unwrap_or(0.0);
            let state_text = if channel.intrinsic_muted {
                "muted at source"
            } else if channel.muted {
                "muted"
            } else if channel.on_air {
                "on air"
            } else {
                "off air"
            };
            let gain_slider = forms::slider_field(
                cx,
                &format!("channel-gain-{key}"),
                &format!(
                    "{} · {} · {}",
                    channel.name,
                    channel.kind.label(),
                    state_text
                ),
                channel.gain,
                0.0,
                MAX_AUDIO_GAIN,
                0.05,
                widgets::percent(channel.gain),
                200.0,
                move |this, value| {
                    this.core.set_channel_gain(
                        &key_gain,
                        value.clamp(0.0, MAX_AUDIO_GAIN),
                        this.now(),
                    );
                },
            );
            body = body.child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(t::GAP_3))
                    .w_full()
                    .child(div().flex_1().min_w_0().child(gain_slider))
                    .child(div().pb(px(8.)).child(level_bar(peak, 72.)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .pb(px(4.))
                            .child(components::meta("Mute"))
                            .child(components::switch(
                                format!("channel-mute-{key}"),
                                muted,
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    this.core.set_channel_muted(&key_mute, !muted, this.now());
                                    cx.notify();
                                }),
                            )),
                    ),
            );
        }
    }
    components::panel(
        "Audio",
        Some(components::meta(format!(
            "{} Hz · {} ch · {} block",
            audio_diag.sample_rate, audio_diag.channels, audio_diag.buffer_frames
        ))),
        body.into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// Right: destinations, recording and engine status
// ---------------------------------------------------------------------------

fn status_column(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let broadcast = app.core.broadcast_snapshot();
    let selected_id = app.core.outputs().selected_destination_id().to_string();
    let destinations = app.core.outputs().destinations().to_vec();

    let destinations_panel = {
        let mut body = div().flex().flex_col().gap(px(t::GAP_2)).w_full();
        if destinations.is_empty() {
            body = body.child(components::meta("No destinations configured."));
        }
        for destination in &destinations {
            let runtime = broadcast
                .destinations
                .iter()
                .find(|state| state.id == destination.id);
            let (label, tone) = if let Some(runtime) = runtime {
                (
                    runtime.status.label(),
                    broadcast_destination_tone(runtime.status),
                )
            } else if destination.enabled {
                ("Stopped", Tone::Neutral)
            } else {
                ("Disabled", Tone::Neutral)
            };
            let id_click = destination.id.clone();
            let is_selected = destination.id == selected_id;
            let mut row = div()
                .id(format!("selected-dest-{}", destination.id))
                .flex()
                .flex_col()
                .gap(px(3.))
                .w_full()
                .px(px(8.))
                .py(px(7.))
                .rounded(px(4.))
                .when(is_selected, |el| el.bg(rgb(t::accent())))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_destination(&id_click);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(t::TEXT_SM))
                                .text_color(rgb(t::fg()))
                                .child(destination.name.clone()),
                        )
                        .child(components::badge(label, tone)),
                )
                .child(components::meta(format!(
                    "{} · {} · key {}",
                    destination.platform.label(),
                    destination.protocol.label(),
                    destination.masked_key()
                )));
            if let Some(runtime) = runtime {
                if runtime.status.is_active() {
                    row = row.child(components::meta(format!(
                        "{:.0} kbps · {:.1} fps · {} reconnects",
                        runtime.actual_bitrate_kbps.max(runtime.throughput_kbps),
                        runtime.fps,
                        runtime.reconnects
                    )));
                }
                if let Some(error) = &runtime.error {
                    row = row.child(
                        div()
                            .text_size(px(t::TEXT_XS))
                            .text_color(rgb(t::warning()))
                            .child(error.clone()),
                    );
                }
            }
            body = body.child(row);
        }
        body = body.child(components::btn(
            "manage-outputs",
            "Manage outputs",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| this.go_to(crate::app::Screen::Outputs, cx)),
        ));
        components::panel("Destinations", None, body.into_any_element())
    };

    let recording_panel = {
        let recording = &broadcast.recording;
        let active = matches!(
            recording.status,
            BroadcastRecordingStatus::Starting
                | BroadcastRecordingStatus::Recording
                | BroadcastRecordingStatus::Finalizing
        );
        let mut body = div().flex().flex_col().gap(px(6.)).w_full();
        if let Some(path) = &recording.path {
            body = body.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(t::TEXT_XS))
                    .text_color(rgb(t::muted_fg()))
                    .child(path.clone()),
            );
        }
        if active || recording.status == BroadcastRecordingStatus::Finalized {
            body = body.child(components::meta(format!(
                "{} · {:.1} KB",
                format_duration_ms(recording.duration_ms),
                recording.file_size_bytes as f32 / 1024.0
            )));
        }
        if recording.status == BroadcastRecordingStatus::Finalized {
            body = body.child(components::meta(
                if recording.finalized_valid == Some(true) {
                    "Verified H.264/AAC"
                } else {
                    "Verification failed"
                },
            ));
        }
        if let Some(error) = &recording.error {
            body = body.child(
                div()
                    .text_size(px(t::TEXT_XS))
                    .text_color(rgb(t::live()))
                    .child(error.clone()),
            );
        }
        if active {
            if recording.status != BroadcastRecordingStatus::Finalizing {
                body = body.child(components::btn(
                    "recording-stop",
                    "Stop recording",
                    BtnKind::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.stop_recording();
                        cx.notify();
                    }),
                ));
            }
        } else {
            body = body.child(components::btn(
                "recording-start",
                "Start recording",
                BtnKind::Secondary,
                cx.listener(|this, _, _, cx| {
                    this.start_recording();
                    cx.notify();
                }),
            ));
        }
        components::panel(
            "Recording",
            Some(components::badge(
                recording.status.label(),
                broadcast_recording_tone(recording.status),
            )),
            body.into_any_element(),
        )
    };

    let engine_panel = {
        let encoder_label = broadcast
            .capabilities
            .as_ref()
            .and_then(|capabilities| {
                capabilities
                    .video_encoders
                    .iter()
                    .find(|capability| capability.available)
                    .map(|capability| capability.kind.label().to_string())
            })
            .unwrap_or_else(|| "FFmpeg (detecting…)".into());
        let body = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .w_full()
            .child(components::kv(
                "Compositor",
                app.core.backend_name().to_string(),
            ))
            .child(components::kv("Encoder", encoder_label))
            .child(components::kv(
                "Media engine",
                if app.core.media_engine_started() {
                    format!(
                        "{} in · {} out · {} camera{}",
                        app.core.media_device_catalog().audio_inputs.len(),
                        app.core.media_device_catalog().audio_outputs.len(),
                        app.core.media_device_catalog().cameras.len(),
                        if app.core.media_device_catalog().cameras.len() == 1 {
                            ""
                        } else {
                            "s"
                        }
                    )
                } else {
                    "Stopped".into()
                },
            ));
        components::panel("Engine", None, body.into_any_element())
    };

    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(t::STATUS_W))
        .h_full()
        .child(
            div()
                .id("broadcast-status")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(t::GAP_3))
                        .p(px(t::GAP_3))
                        .child(destinations_panel)
                        .child(recording_panel)
                        .child(engine_panel),
                ),
        )
        .into_any_element()
}
