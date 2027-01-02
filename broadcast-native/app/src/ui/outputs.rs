//! Outputs screen: shadcn-style forms for encoding, recording and destinations.
//! Draft values update live as the operator types; Apply validates through the
//! shared core config validators.

use broadcast_core::config::{
    DestinationPlatform, EncoderKind, EncoderPreset, MAX_AUDIO_BITRATE_KBPS, MAX_BITRATE_KBPS,
    MAX_KEYFRAME_INTERVAL_SEC, MIN_AUDIO_BITRATE_KBPS, MIN_BITRATE_KBPS, MIN_KEYFRAME_INTERVAL_SEC,
    RESOLUTION_PRESETS, RecordingFormat, RecordingQuality, SUPPORTED_FPS, StreamProtocol,
};
use gpui::{AnyElement, Context, div, prelude::*, px, rgb};

use crate::app::{BroadcastApp, OutputDraft};
use crate::ui::components::{self, BtnKind, Tone};
use crate::ui::forms;
use crate::ui::theme as t;

pub fn render(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    div()
        .id("outputs-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(t::GAP_4))
                .p(px(t::GAP_4))
                .w_full()
                .child(status_strip(app))
                .child(stream_settings_panel(app, cx))
                .child(recording_settings_panel(app, cx))
                .child(destinations_panel(app, cx)),
        )
        .into_any_element()
}

fn status_strip(app: &mut BroadcastApp) -> AnyElement {
    let settings = app.core.output_settings();
    let validated = settings.validated_stream();
    let broadcast = app.core.broadcast_snapshot();
    let locked = app.core.session().is_active()
        || broadcast.streaming_active()
        || broadcast.recording_active();
    let summary = match &validated {
        Ok(validated) => format!(
            "{} · {} fps · {} kbps · {} · {}",
            validated.resolution,
            validated.fps,
            validated.bitrate_kbps,
            settings.encoder.label(),
            settings.protocol.label()
        ),
        Err(error) => format!("Stored settings invalid: {}", error.message),
    };
    let mut row = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_3))
        .flex_wrap()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(t::GAP_2))
                .flex_wrap()
                .child(components::badge(
                    if locked {
                        "Locked while on air"
                    } else {
                        "Editable"
                    },
                    if locked { Tone::Warning } else { Tone::Success },
                ))
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .text_color(rgb(t::fg()))
                        .child(summary),
                ),
        )
        .child(components::meta(format!(
            "~{:.1} MB/min",
            settings.estimated_video_mb_per_minute()
        )));
    if let Some(error) = &app.output_error {
        if !matches!(
            error.field,
            "resolution"
                | "fps"
                | "bitrate"
                | "audio_bitrate"
                | "audio_sample_rate"
                | "audio_channels"
                | "keyframe_interval"
                | "recording_dir"
                | "recording_filename"
        ) {
            row = row.child(forms::error_line(Some(error.message.clone())).unwrap());
        }
    }
    row.into_any_element()
}

#[derive(Clone, Copy)]
enum OutputText {
    Resolution,
    Fps,
    Bitrate,
    AudioBitrate,
    AudioSampleRate,
    RecordingDir,
    RecordingFilename,
}

fn apply_output_text(app: &mut BroadcastApp, field: OutputText, value: &str) {
    let value = value.trim().to_string();
    match field {
        OutputText::Resolution => app.output_draft.resolution = value,
        OutputText::Fps => app.output_draft.fps = value,
        OutputText::Bitrate => app.output_draft.bitrate_kbps = value,
        OutputText::AudioBitrate => app.output_draft.audio_bitrate_kbps = value,
        OutputText::AudioSampleRate => app.output_draft.audio_sample_rate = value,
        OutputText::RecordingDir => app.output_draft.recording_dir = value,
        OutputText::RecordingFilename => app.output_draft.recording_filename = value,
    }
    app.output_error = None;
}

fn output_input(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    field: OutputText,
    value: String,
    placeholder: &str,
) -> AnyElement {
    let control = forms::text_field(
        app,
        cx,
        id,
        label,
        &value,
        placeholder,
        move |app, input| apply_output_text(app, field, input),
        move |app, input, _| {
            apply_output_text(app, field, input);
            Ok(())
        },
    );
    let error = app
        .output_error
        .as_ref()
        .filter(|error| output_error_field(field) == error.field)
        .map(|error| error.message.clone());
    match error {
        Some(error) => div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .w_full()
            .child(control)
            .child(forms::error_line(Some(error)).unwrap())
            .into_any_element(),
        None => control,
    }
}

fn output_error_field(field: OutputText) -> &'static str {
    match field {
        OutputText::Resolution => "resolution",
        OutputText::Fps => "fps",
        OutputText::Bitrate => "bitrate",
        OutputText::AudioBitrate => "audio_bitrate",
        OutputText::AudioSampleRate => "audio_sample_rate",
        OutputText::RecordingDir => "recording_dir",
        OutputText::RecordingFilename => "recording_filename",
    }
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

fn section_label(text: &str) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .w_full()
        .pt(px(4.))
        .child(components::field_label(text))
        .child(div().flex_1().h(px(1.)).bg(rgb(t::border())))
        .into_any_element()
}

fn stream_settings_panel(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let draft = app.output_draft.clone();
    let base_settings = app.core.output_settings().clone();

    let resolution_options: Vec<(String, String)> = RESOLUTION_PRESETS
        .iter()
        .map(|(label, w, h)| (format!("{label} · {w}×{h}"), format!("{w}x{h}")))
        .collect();
    let resolution_selected = draft.resolution.clone();
    let resolution_display = RESOLUTION_PRESETS
        .iter()
        .find(|(_, w, h)| format!("{w}x{h}") == draft.resolution.trim())
        .map(|(label, w, h)| format!("{label} · {w}×{h}"))
        .unwrap_or_else(|| "Custom".into());

    let fps_options: Vec<(String, String)> = SUPPORTED_FPS
        .iter()
        .map(|fps| (format!("{fps} fps"), fps.to_string()))
        .collect();
    let fps_display = SUPPORTED_FPS
        .iter()
        .find(|fps| fps.to_string() == draft.fps.trim())
        .map(|fps| format!("{fps} fps"))
        .unwrap_or_else(|| "Custom".into());

    let bitrate_value = draft
        .bitrate_kbps
        .trim()
        .parse::<f32>()
        .unwrap_or(base_settings.bitrate_kbps as f32);

    let audio_bitrate_value = draft
        .audio_bitrate_kbps
        .trim()
        .parse::<f32>()
        .unwrap_or(base_settings.audio_bitrate_kbps as f32);

    let keyframe_value = draft
        .keyframe_interval_sec
        .trim()
        .parse::<f32>()
        .unwrap_or(base_settings.keyframe_interval_sec as f32);

    let sample_rate_options = vec![
        ("48,000 Hz".to_string(), "48000".to_string()),
        ("44,100 Hz".to_string(), "44100".to_string()),
        ("32,000 Hz".to_string(), "32000".to_string()),
    ];
    let sample_rate_display = match draft.audio_sample_rate.trim() {
        "48000" => "48,000 Hz".to_string(),
        "44100" => "44,100 Hz".to_string(),
        "32000" => "32,000 Hz".to_string(),
        other => format!("Custom · {other} Hz"),
    };

    let encoder_options = EncoderKind::ALL
        .iter()
        .map(|encoder| (encoder.label().to_string(), *encoder))
        .collect::<Vec<_>>();
    let preset_options = EncoderPreset::ALL
        .iter()
        .map(|preset| (preset.label().to_string(), *preset))
        .collect::<Vec<_>>();
    let protocol_options = StreamProtocol::ALL
        .iter()
        .map(|protocol| {
            let label = if *protocol == StreamProtocol::Srt {
                "SRT (Phase 5)".to_string()
            } else {
                format!("{}", protocol.label())
            };
            (label, *protocol)
        })
        .collect::<Vec<_>>();

    let adaptive_switch = forms::switch_field(
        cx,
        "out-adaptive",
        "Adaptive bitrate",
        draft.adaptive_bitrate,
        Some(
            "Restarts the streaming encoder at a lower bitrate on congestion; recording keeps its own profile.",
        ),
        |app, on| {
            app.output_draft.adaptive_bitrate = on;
            app.output_error = None;
        },
    );

    let dirty = draft != OutputDraft::from_settings(app.core.output_settings());
    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(section_label("Video"))
        .child(row2(
            forms::select_field(
                app,
                cx,
                "out-resolution-select",
                "Resolution",
                resolution_display,
                resolution_options,
                resolution_selected,
                |app, value| {
                    app.output_draft.resolution = value;
                    app.output_error = None;
                },
            ),
            output_input(
                app,
                cx,
                "out-resolution",
                "Custom (WxH)",
                OutputText::Resolution,
                draft.resolution.clone(),
                "1920x1080",
            ),
        ))
        .child(row2(
            forms::select_field(
                app,
                cx,
                "out-fps-select",
                "Frame rate",
                fps_display,
                fps_options,
                draft.fps.clone(),
                |app, value| {
                    app.output_draft.fps = value;
                    app.output_error = None;
                },
            ),
            output_input(
                app,
                cx,
                "out-fps",
                "Custom (fps)",
                OutputText::Fps,
                draft.fps.clone(),
                "30",
            ),
        ))
        .child(row2(
            forms::slider_field(
                cx,
                "out-bitrate-slider",
                "Video bitrate (kbps)",
                bitrate_value,
                MIN_BITRATE_KBPS as f32,
                MAX_BITRATE_KBPS as f32,
                500.0,
                format!(
                    "{:.0} kbps",
                    bitrate_value.clamp(MIN_BITRATE_KBPS as f32, MAX_BITRATE_KBPS as f32)
                ),
                300.0,
                |app, value| {
                    app.output_draft.bitrate_kbps = format!("{:.0}", value.round());
                    app.output_error = None;
                },
            ),
            output_input(
                app,
                cx,
                "out-bitrate",
                "Exact (kbps)",
                OutputText::Bitrate,
                draft.bitrate_kbps.clone(),
                "6000",
            ),
        ))
        .child(row2(
            forms::select_field(
                app,
                cx,
                "out-encoder-select",
                "Encoder",
                draft.encoder.label().to_string(),
                encoder_options,
                draft.encoder,
                |app, value| {
                    app.output_draft.encoder = value;
                    app.output_error = None;
                },
            ),
            forms::select_field(
                app,
                cx,
                "out-preset-select",
                "Encoder preset",
                draft.preset.label().to_string(),
                preset_options,
                draft.preset,
                |app, value| {
                    app.output_draft.preset = value;
                    app.output_error = None;
                },
            ),
        ))
        .child(row2(
            forms::slider_field(
                cx,
                "out-keyframe-slider",
                "Keyframe interval (seconds)",
                keyframe_value,
                MIN_KEYFRAME_INTERVAL_SEC as f32,
                MAX_KEYFRAME_INTERVAL_SEC as f32,
                1.0,
                format!("{:.0} s", keyframe_value.round()),
                300.0,
                |app, value| {
                    app.output_draft.keyframe_interval_sec = format!("{:.0}", value.round());
                    app.output_error = None;
                },
            ),
            forms::select_field(
                app,
                cx,
                "out-protocol-select",
                "Stream protocol",
                draft.protocol.label().to_string(),
                protocol_options,
                draft.protocol,
                |app, value| {
                    app.output_draft.protocol = value;
                    app.output_error = None;
                },
            ),
        ))
        .child(section_label("Audio"))
        .child(row2(
            forms::slider_field(
                cx,
                "out-audio-bitrate-slider",
                "Audio bitrate (kbps)",
                audio_bitrate_value,
                MIN_AUDIO_BITRATE_KBPS as f32,
                MAX_AUDIO_BITRATE_KBPS as f32,
                8.0,
                format!(
                    "{:.0} kbps",
                    audio_bitrate_value
                        .clamp(MIN_AUDIO_BITRATE_KBPS as f32, MAX_AUDIO_BITRATE_KBPS as f32)
                ),
                300.0,
                |app, value| {
                    app.output_draft.audio_bitrate_kbps = format!("{:.0}", value.round());
                    app.output_error = None;
                },
            ),
            output_input(
                app,
                cx,
                "out-audio-bitrate",
                "Exact (kbps)",
                OutputText::AudioBitrate,
                draft.audio_bitrate_kbps.clone(),
                "160",
            ),
        ))
        .child(row2(
            forms::select_field(
                app,
                cx,
                "out-audio-rate-select",
                "Audio sample rate",
                sample_rate_display,
                sample_rate_options,
                draft.audio_sample_rate.clone(),
                |app, value| {
                    app.output_draft.audio_sample_rate = value;
                    app.output_error = None;
                },
            ),
            output_input(
                app,
                cx,
                "out-audio-rate",
                "Custom (Hz)",
                OutputText::AudioSampleRate,
                draft.audio_sample_rate.clone(),
                "48000",
            ),
        ))
        .child(row2(
            forms::toggle_group_field(
                cx,
                "out-audio-channels",
                "Audio channels",
                vec![("Mono".to_string(), 1u16), ("Stereo".to_string(), 2u16)],
                draft.audio_channels,
                |app, value| {
                    app.output_draft.audio_channels = value;
                    app.output_error = None;
                },
            ),
            adaptive_switch,
        ))
        .child(components::divider())
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .flex_wrap()
                .child(components::meta(if dirty {
                    "Unsaved changes"
                } else {
                    "Settings applied"
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(components::btn(
                            "out-revert",
                            "Revert",
                            BtnKind::Ghost,
                            cx.listener(|this, _, _, cx| {
                                this.revert_output_settings();
                                cx.notify();
                            }),
                        ))
                        .child(components::btn(
                            "out-apply",
                            "Apply settings",
                            BtnKind::Primary,
                            cx.listener(|this, _, _, cx| {
                                this.apply_output_settings();
                                cx.notify();
                            }),
                        )),
                ),
        );

    components::panel("Stream settings", None, body.into_any_element())
}

fn recording_settings_panel(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let draft = app.output_draft.clone();
    let format_options = RecordingFormat::ALL
        .iter()
        .map(|format| {
            (
                format!("{} (.{})", format.label(), format.extension()),
                *format,
            )
        })
        .collect::<Vec<_>>();
    let quality_options = RecordingQuality::ALL
        .iter()
        .map(|quality| (quality.label().to_string(), *quality))
        .collect::<Vec<_>>();
    let planned = if draft.recording_filename.trim().is_empty() {
        format!(
            "recording-<unix_seconds>.{}",
            draft.recording_format.extension()
        )
    } else {
        draft.recording_filename.trim().to_string()
    };
    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(row2(
            forms::select_field(
                app,
                cx,
                "out-recording-format",
                "Format",
                format!(
                    "{} (.{})",
                    draft.recording_format.label(),
                    draft.recording_format.extension()
                ),
                format_options,
                draft.recording_format,
                |app, value| {
                    app.output_draft.recording_format = value;
                    app.output_error = None;
                },
            ),
            forms::select_field(
                app,
                cx,
                "out-recording-quality",
                "Quality",
                draft.recording_quality.label().to_string(),
                quality_options,
                draft.recording_quality,
                |app, value| {
                    app.output_draft.recording_quality = value;
                    app.output_error = None;
                },
            ),
        ))
        .child(row2(
            output_input(
                app,
                cx,
                "out-recording-dir",
                "Recording folder",
                OutputText::RecordingDir,
                draft.recording_dir.clone(),
                "~/Videos/Live Psalm",
            ),
            output_input(
                app,
                cx,
                "out-recording-filename",
                "Filename (optional)",
                OutputText::RecordingFilename,
                draft.recording_filename.clone(),
                "auto-named",
            ),
        ))
        .child(components::meta(format!(
            "Planned file · {}/{}",
            draft.recording_dir.trim_end_matches('/'),
            planned
        )));
    components::panel("Recording", None, body.into_any_element())
}

#[derive(Clone)]
enum DestText {
    Name,
    ServerUrl,
    Resolution,
    Fps,
    VideoBitrate,
    AudioBitrate,
}

fn apply_dest_text(app: &mut BroadcastApp, field: &DestText, value: &str) {
    let value = value.trim().to_string();
    let Some(draft) = app.destination_draft.as_mut() else {
        return;
    };
    match field {
        DestText::Name => draft.name = value,
        DestText::ServerUrl => draft.server_url = value,
        DestText::Resolution => draft.resolution_override = value,
        DestText::Fps => draft.fps_override = value,
        DestText::VideoBitrate => draft.video_bitrate_override = value,
        DestText::AudioBitrate => draft.audio_bitrate_override = value,
    }
    app.destination_error = None;
}

fn destination_input(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    field: DestText,
    value: String,
    placeholder: &str,
) -> AnyElement {
    let change_field = field.clone();
    let commit_field = field.clone();
    forms::text_field(
        app,
        cx,
        id,
        label,
        &value,
        placeholder,
        move |app, input| apply_dest_text(app, &change_field, input),
        move |app, input, _| {
            apply_dest_text(app, &commit_field, input);
            Ok(())
        },
    )
}

fn destination_draft_editor(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let Some(draft) = app.destination_draft.clone() else {
        return div().into_any_element();
    };
    let platform_options = DestinationPlatform::ALL
        .iter()
        .map(|platform| (platform.label().to_string(), *platform))
        .collect::<Vec<_>>();
    let protocol_options = StreamProtocol::ALL
        .iter()
        .map(|protocol| {
            let label = if *protocol == StreamProtocol::Srt {
                "SRT (Phase 5)".to_string()
            } else {
                protocol.label().to_string()
            };
            (label, *protocol)
        })
        .collect::<Vec<_>>();
    let adaptive_options = vec![
        ("Inherit".to_string(), None),
        ("On".to_string(), Some(true)),
        ("Off".to_string(), Some(false)),
    ];
    let adaptive_display = match draft.adaptive_override {
        None => "Inherit",
        Some(true) => "On",
        Some(false) => "Off",
    };
    let key_display = draft.masked_key();
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(row2(
            destination_input(
                app,
                cx,
                "dest-name",
                "Name",
                DestText::Name,
                draft.name.clone(),
                "Destination name",
            ),
            forms::select_field(
                app,
                cx,
                "dest-platform",
                "Platform",
                draft.platform.label().to_string(),
                platform_options,
                draft.platform,
                |app, value| {
                    if let Some(draft) = app.destination_draft.as_mut() {
                        draft.platform = value;
                    }
                    app.destination_error = None;
                },
            ),
        ))
        .child(row2(
            forms::select_field(
                app,
                cx,
                "dest-protocol",
                "Protocol",
                draft.protocol.label().to_string(),
                protocol_options,
                draft.protocol,
                |app, value| {
                    if let Some(draft) = app.destination_draft.as_mut() {
                        draft.protocol = value;
                    }
                    app.destination_error = None;
                },
            ),
            destination_input(
                app,
                cx,
                "dest-url",
                "Server URL",
                DestText::ServerUrl,
                draft.server_url.clone(),
                "rtmps://…",
            ),
        ))
        .child(row2(
            forms::secret_field(
                app,
                cx,
                "dest-key",
                "Stream key",
                key_display,
                draft.stream_key.clone(),
                "Enter new key",
                |app, value| {
                    if let Some(draft) = app.destination_draft.as_mut() {
                        draft.stream_key = value.to_string();
                    }
                    app.destination_error = None;
                },
            ),
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .w_full()
                .child(forms::switch_field(
                    cx,
                    "dest-enabled",
                    "Enabled for streaming",
                    draft.enabled,
                    None,
                    |app, on| {
                        if let Some(draft) = app.destination_draft.as_mut() {
                            draft.enabled = on;
                        }
                        app.destination_error = None;
                    },
                ))
                .child(forms::switch_field(
                    cx,
                    "dest-tls",
                    "Verify RTMPS certificate",
                    draft.tls_verify,
                    Some("Turn off only for a self-signed test endpoint."),
                    |app, on| {
                        if let Some(draft) = app.destination_draft.as_mut() {
                            draft.tls_verify = on;
                        }
                        app.destination_error = None;
                    },
                ))
                .into_any_element(),
        ))
        .child(section_label("Overrides"))
        .child(row2(
            destination_input(
                app,
                cx,
                "dest-override-resolution",
                "Resolution override",
                DestText::Resolution,
                draft.resolution_override.clone(),
                "Inherit",
            ),
            destination_input(
                app,
                cx,
                "dest-override-fps",
                "Frame rate override",
                DestText::Fps,
                draft.fps_override.clone(),
                "Inherit",
            ),
        ))
        .child(row2(
            destination_input(
                app,
                cx,
                "dest-override-bitrate",
                "Video bitrate override (kbps)",
                DestText::VideoBitrate,
                draft.video_bitrate_override.clone(),
                "Inherit",
            ),
            destination_input(
                app,
                cx,
                "dest-override-audio",
                "Audio bitrate override (kbps)",
                DestText::AudioBitrate,
                draft.audio_bitrate_override.clone(),
                "Inherit",
            ),
        ))
        .child(row2(
            forms::select_field(
                app,
                cx,
                "dest-adaptive",
                "Adaptive bitrate override",
                adaptive_display.to_string(),
                adaptive_options,
                draft.adaptive_override,
                |app, value| {
                    if let Some(draft) = app.destination_draft.as_mut() {
                        draft.adaptive_override = value;
                    }
                    app.destination_error = None;
                },
            ),
            div().into_any_element(),
        ));
    if let Some(error) = &app.destination_error {
        body = body.child(forms::error_line(Some(error.message.clone())).unwrap());
    }
    let editing_existing = draft.id.is_some();
    body = body.child(
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .child(components::btn(
                "dest-cancel",
                "Cancel",
                BtnKind::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.cancel_destination_draft();
                    cx.notify();
                }),
            ))
            .child(components::btn(
                "dest-save",
                if editing_existing {
                    "Save destination"
                } else {
                    "Add destination"
                },
                BtnKind::Primary,
                cx.listener(|this, _, _, cx| {
                    this.edit = None;
                    this.open_select = None;
                    this.save_destination_draft();
                    cx.notify();
                }),
            )),
    );
    div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_2))
        .w_full()
        .p(px(t::GAP_3))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .child(
            div()
                .text_size(px(t::TEXT_SM))
                .font_weight(t::WEIGHT_SEMIBOLD)
                .text_color(rgb(t::fg()))
                .child(if editing_existing {
                    "Edit destination"
                } else {
                    "New destination"
                }),
        )
        .child(body)
        .into_any_element()
}

fn destination_status_tone(
    status: broadcast_core::broadcast_engine::BroadcastDestinationStatus,
) -> Tone {
    use broadcast_core::broadcast_engine::BroadcastDestinationStatus as S;
    match status {
        S::Connected | S::Streaming => Tone::Success,
        S::Connecting | S::Reconnecting => Tone::Warning,
        S::Failed | S::Stopping => Tone::Live,
        _ => Tone::Neutral,
    }
}

fn destinations_panel(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let destinations = app.core.outputs().destinations().to_vec();
    let selected_id = app.core.outputs().selected_destination_id().to_string();
    let broadcast = app.core.broadcast_snapshot();
    let locked = broadcast.streaming_active();
    let mut body = div().flex().flex_col().gap(px(t::GAP_2)).w_full();
    if app.destination_draft.is_some() {
        body = body.child(destination_draft_editor(app, cx));
    }
    if destinations.is_empty() {
        body = body.child(components::hint(
            "No destinations yet. Add one to start streaming.",
        ));
    }
    for destination in destinations {
        let id = destination.id.clone();
        let is_selected = id == selected_id;
        let runtime = broadcast.destinations.iter().find(|state| state.id == id);
        let (status_label, tone, error) = if let Some(runtime) = runtime {
            (
                runtime.status.label(),
                destination_status_tone(runtime.status),
                runtime.error.clone(),
            )
        } else if !destination.enabled {
            ("Disabled", Tone::Neutral, None)
        } else {
            ("Stopped", Tone::Neutral, None)
        };
        let id_select = id.clone();
        let id_enable = id.clone();
        let id_edit = id.clone();
        let id_remove = id.clone();
        let enabled = destination.enabled;
        let overrides = &destination.overrides;
        let mut override_bits = Vec::new();
        if let Some(resolution) = &overrides.resolution {
            override_bits.push(resolution.clone());
        }
        if let Some(fps) = overrides.fps {
            override_bits.push(format!("{fps} fps"));
        }
        if let Some(bitrate) = overrides.video_bitrate_kbps {
            override_bits.push(format!("{bitrate} kbps"));
        }
        if let Some(bitrate) = overrides.audio_bitrate_kbps {
            override_bits.push(format!("audio {bitrate} kbps"));
        }
        if let Some(adaptive) = overrides.adaptive_bitrate {
            override_bits.push(format!("adaptive {}", if adaptive { "on" } else { "off" }));
        }
        let meta = format!(
            "{} · {} · {} · key {}{}",
            destination.platform.label(),
            destination.protocol.label(),
            if enabled { "enabled" } else { "disabled" },
            destination.masked_key(),
            if override_bits.is_empty() {
                String::new()
            } else {
                format!(" · overrides {}", override_bits.join(", "))
            }
        );
        let mut row = div()
            .id(format!("dest-row-{id}"))
            .flex()
            .flex_col()
            .gap(px(4.))
            .w_full()
            .px(px(10.))
            .py(px(9.))
            .rounded(px(4.))
            .bg(rgb(if is_selected {
                t::accent()
            } else {
                t::card_raised()
            }))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_destination(&id_select);
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(t::GAP_2))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w_0()
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(t::TEXT_SM))
                                    .font_weight(t::WEIGHT_SEMIBOLD)
                                    .text_color(rgb(t::fg()))
                                    .child(destination.name.clone()),
                            )
                            .child(components::badge(status_label, tone)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(components::switch(
                                format!("dest-toggle-{id}"),
                                enabled,
                                locked,
                                cx.listener(move |this, _, _, cx| {
                                    this.toggle_destination_enabled(&id_enable);
                                    cx.notify();
                                }),
                            ))
                            .child(components::btn(
                                "dest-edit-row",
                                "Edit",
                                BtnKind::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    this.begin_edit_destination(&id_edit);
                                    cx.notify();
                                }),
                            ))
                            .child(components::btn(
                                "dest-remove-row",
                                "Remove",
                                BtnKind::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    this.remove_destination(&id_remove);
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(components::meta(meta));
        if let Some(runtime) = runtime {
            if runtime.status.is_active() {
                row = row.child(components::meta(format!(
                    "{:.0} kbps · {:.1} fps · queue {:.0}% · {} reconnects · {} dropped",
                    runtime.actual_bitrate_kbps.max(runtime.throughput_kbps),
                    runtime.fps,
                    runtime.queue_pressure * 100.0,
                    runtime.reconnects,
                    runtime.dropped_packets
                )));
            }
        }
        if let Some(error) = error {
            row = row.child(
                div()
                    .text_size(px(t::TEXT_XS))
                    .text_color(rgb(t::warning()))
                    .child(error),
            );
        }
        body = body.child(row);
    }
    body = body.child(components::meta(
        "Click a destination to make it active for the Broadcast panel. Enabled destinations start together; stream keys stay masked.",
    ));
    components::panel(
        "Destinations",
        Some(components::btn(
            "dest-add",
            "Add destination",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.begin_new_destination();
                cx.notify();
            }),
        )),
        body.into_any_element(),
    )
}
