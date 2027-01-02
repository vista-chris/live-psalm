//! Diagnostics screen: runtime/adapter state, measured compositor and frame
//! output queue health, activation snapshot, Phase 4 encoding/streaming/
//! recording metrics, legacy simulated transport telemetry, output settings
//! summary, mock device catalogue and the event log.

use broadcast_core::compositor::SurfaceKind;
use broadcast_core::diagnostics::DiagnosticSeverity;
use gpui::{AnyElement, Context, div, prelude::*, px, rgb};

use crate::app::BroadcastApp;
use crate::ui::components::{self, BtnKind, Tone};
use crate::ui::theme as t;

pub fn render(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let now = app.now();
    let snapshot = app.core.diagnostics_snapshot(now);
    let worker = app.render_worker_snapshot();
    let activation = app.core.activation_snapshot();

    let scene_name = |id: &str| -> String {
        app.core
            .scene(id)
            .map(|scene| format!("{} ({id})", scene.name))
            .unwrap_or_else(|| id.to_string())
    };

    let preview_surface = activation
        .elements_by_surface
        .get(SurfaceKind::Preview.as_str())
        .map(|ids| ids.len())
        .unwrap_or(0);
    let programme_surface = activation
        .elements_by_surface
        .get(SurfaceKind::Programme.as_str())
        .map(|ids| ids.len())
        .unwrap_or(0);

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .p(px(t::GAP_4))
        .w_full();

    // --- Top strip: backend / transport / session ---------------------------
    body = body.child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(t::GAP_2))
            .child(components::badge(
                format!("Backend: {}", snapshot.backend_name),
                if snapshot.backend_produces_pixels {
                    Tone::Success
                } else {
                    Tone::Warning
                },
            ))
            .child(components::badge(
                format!(
                    "Network: {}",
                    if snapshot.network.running {
                        "running"
                    } else {
                        "stopped"
                    }
                ),
                if snapshot.network.running {
                    Tone::Success
                } else {
                    Tone::Neutral
                },
            ))
            .child(components::badge(
                format!("Broadcast: {}", snapshot.broadcast.phase.label()),
                match snapshot.broadcast.phase {
                    broadcast_core::broadcast_engine::BroadcastSessionPhase::Active => {
                        Tone::Success
                    }
                    broadcast_core::broadcast_engine::BroadcastSessionPhase::Starting
                    | broadcast_core::broadcast_engine::BroadcastSessionPhase::Stopping => {
                        Tone::Warning
                    }
                    broadcast_core::broadcast_engine::BroadcastSessionPhase::Failed => Tone::Live,
                    _ => Tone::Neutral,
                },
            ))
            .child(components::meta(format!(
                "Snapshot generated at {} ms · revision {}",
                snapshot.generated_at_ms, activation.revision
            ))),
    );

    // --- Compositor & adapters ------------------------------------------------
    let adapters = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .w_full()
        .child(components::kv(
            "Compositor backend",
            snapshot.backend_name.clone(),
        ))
        .child(components::kv(
            "Produces media pixels",
            if snapshot.backend_produces_pixels {
                "Yes — CPU software compositor"
            } else {
                "No — plan-only test backend"
            },
        ))
        .child(components::kv(
            "Broadcast phase",
            format!(
                "{} · {} enabled destination(s) · {} encoder profile(s)",
                snapshot.broadcast.phase.label(),
                snapshot
                    .broadcast
                    .destinations
                    .iter()
                    .filter(|destination| destination.enabled)
                    .count(),
                snapshot.broadcast.stats.active_encoder_profiles
            ),
        ))
        .child(components::kv(
            "Audio input",
            snapshot
                .audio_input
                .clone()
                .unwrap_or_else(|| "(none)".into()),
        ))
        .child(components::kv(
            "Recording status",
            format!(
                "{} · {}{}",
                snapshot.broadcast.recording.status.label(),
                snapshot.broadcast.recording.format.label(),
                snapshot
                    .broadcast
                    .recording
                    .path
                    .as_ref()
                    .map(|path| format!(" · {path}"))
                    .unwrap_or_default()
            ),
        ))
        .child(components::kv(
            "Native media engine",
            if snapshot.media.engine_started {
                format!("Running · {}", snapshot.media.platform)
            } else {
                "Stopped".into()
            },
        ))
        .child(components::kv(
            "Media devices",
            format!(
                "{} input(s) · {} output(s) · {} camera(s)",
                snapshot.media.devices.audio_inputs.len(),
                snapshot.media.devices.audio_outputs.len(),
                snapshot.media.devices.cameras.len()
            ),
        ))
        .child(components::divider())
        .child(
            div()
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::fg()))
                .child(snapshot.adapters_note.clone()),
        );
    body = body.child(components::panel(
        "Compositor & adapters",
        Some(components::badge(
            if snapshot.backend_produces_pixels {
                "Rendering"
            } else {
                "Plan-only"
            },
            if snapshot.backend_produces_pixels {
                Tone::Success
            } else {
                Tone::Warning
            },
        )),
        adapters.into_any_element(),
    ));

    // --- Compositor measurements & Programme output queue ------------------------
    let compositor = &worker.compositor;
    let queue = &snapshot.programme_queue;
    let sources = &worker.sources;
    let worker_stats = &worker.stats;
    let unsupported = if compositor.unsupported_sources.is_empty() {
        "(none)".to_string()
    } else {
        compositor.unsupported_sources.join(", ")
    };
    let last_warnings = if compositor.last_warnings.is_empty() {
        "(none)".to_string()
    } else {
        compositor
            .last_warnings
            .iter()
            .map(|warning| warning.message.clone())
            .collect::<Vec<_>>()
            .join(" · ")
    };
    let compositor_body = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .w_full()
        .child(components::kv(
            "Backend",
            format!(
                "{} ({})",
                compositor.backend,
                if compositor.produces_pixels {
                    "pixel-producing"
                } else {
                    "plan-only"
                }
            ),
        ))
        .child(components::kv(
            "UI-thread rendering",
            "Offloaded — background render worker owns compositor caches",
        ))
        .child(components::kv(
            "Worker cycle rate (avg) / last cycle",
            format!(
                "{:.1} cycles/s · {:.2} ms",
                worker_stats.measured_cycle_fps, worker_stats.last_cycle_ms
            ),
        ))
        .child(components::kv(
            "Worker last render ms (Preview / Programme / Editor / live)",
            format!(
                "{:.2} / {:.2} / {:.2} / {:.2} ms",
                worker_stats.preview_ms,
                worker_stats.programme_ms,
                worker_stats.editor_ms,
                worker_stats.live_ms
            ),
        ))
        .child(components::kv(
            "Worker cycles / view passes / live frames",
            format!(
                "{} / {} / {}",
                worker_stats.cycles,
                worker_stats.frames_rendered,
                worker_stats.live_frames_produced
            ),
        ))
        .child(components::kv(
            "Worker last error",
            worker_stats
                .last_error
                .clone()
                .unwrap_or_else(|| "(none)".into()),
        ))
        .child(components::divider())
        .child(components::kv(
            "Frames rendered / failed",
            format!("{} / {}", compositor.frames_rendered, compositor.frames_failed),
        ))
        .child(components::kv(
            "Measured render rate",
            format!("{:.1} fps", compositor.measured_fps),
        ))
        .child(components::kv(
            "Render time last / avg / max",
            format!(
                "{:.2} / {:.2} / {:.2} ms",
                compositor.last_render_ms, compositor.average_render_ms, compositor.max_render_ms
            ),
        ))
        .child(components::kv(
            "Last frame",
            format!(
                "{}×{} · seq {}",
                compositor.last_width, compositor.last_height, compositor.last_sequence
            ),
        ))
        .child(components::kv(
            "Warnings emitted",
            compositor.warnings_emitted.to_string(),
        ))
        .child(components::kv("Unsupported sources", unsupported))
        .child(components::kv("Last frame warnings", last_warnings))
        .child(components::divider())
        .child(components::kv(
            "Programme queue",
            format!(
                "{} / {} frames (high water {}, pressure {:.0}%)",
                queue.depth,
                queue.capacity,
                queue.high_water_mark,
                queue.pressure * 100.0
            ),
        ))
        .child(components::kv(
            "Queue pushed / popped / dropped",
            format!("{} / {} / {}", queue.pushed, queue.popped, queue.dropped_frames),
        ))
        .child(components::kv(
            "Latest output sequence",
            queue
                .latest_sequence
                .map(|sequence| sequence.to_string())
                .unwrap_or_else(|| "(none)".into()),
        ))
        .child(components::kv(
            "Preview transition preview",
            if snapshot.preview_transition_active {
                "Active (Preview only)"
            } else {
                "Idle"
            },
        ))
        .child(components::divider())
        .child(components::kv(
            "Image cache",
            format!(
                "{} cached · {} hits / {} misses",
                sources.cached_images, sources.image_cache_hits, sources.image_cache_misses
            ),
        ))
        .child(components::kv(
            "Source acquire / reuse / release",
            format!(
                "{} / {} / {} ({} failed)",
                sources.acquired_count,
                sources.reused_count,
                sources.released_count,
                sources.failed_acquires
            ),
        ))
        .child(components::kv(
            "Held source keys",
            if sources.acquired_keys.is_empty() {
                "(none)".into()
            } else {
                sources.acquired_keys.join(", ")
            },
        ))
        .child(components::kv(
            "Plan cache",
            format!(
                "{} / {} entries · {} hits / {} misses",
                worker.plan_cache.entries,
                worker.plan_cache.capacity,
                worker.plan_cache.hits,
                worker.plan_cache.misses
            ),
        ))
        .child(components::meta(
            "Measurements come from the background render worker's software backend. The UI thread only snapshots state and ingests live Programme frames into the authoritative bounded Programme output queue and Phase 4 Programme hub; monitor previews render at display resolution and never publish. The legacy mock transport does not drain the queue, so drop-oldest counts reflect deliberate bounded backpressure while live.",
        ));
    body = body.child(components::panel(
        "Compositor & frame output",
        Some(components::badge(
            if queue.dropped_frames > 0 {
                format!("{} dropped", queue.dropped_frames)
            } else {
                format!("{} queued", queue.depth)
            },
            if queue.dropped_frames > 0 || queue.is_full() {
                Tone::Warning
            } else {
                Tone::Success
            },
        )),
        compositor_body.into_any_element(),
    ));

    // --- Native audio engine ---------------------------------------------------
    let audio = &snapshot.media.audio;
    let mut audio_body = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .w_full()
        .child(components::kv("Backend", audio.backend.clone()))
        .child(components::kv(
            "Selected input device",
            format!(
                "{} ({}) · {} Hz/{} ch{}{}",
                audio.input_device_name,
                if audio.input_device_id.is_empty() {
                    "default"
                } else {
                    &audio.input_device_id
                },
                audio.input_device_sample_rate,
                audio.input_device_channels,
                if audio.input_active {
                    " · capturing"
                } else {
                    " · idle"
                },
                audio
                    .input_error
                    .as_ref()
                    .map(|error| format!(" · {error}"))
                    .unwrap_or_default()
            ),
        ))
        .child(components::kv(
            "Monitoring",
            format!(
                "{} · {} ({}) · {} Hz/{} ch{}",
                if audio.monitor_enabled { "On" } else { "Off" },
                audio.monitor_device_name,
                if audio.monitor_device_id.is_empty() {
                    "default"
                } else {
                    &audio.monitor_device_id
                },
                audio.monitor_device_sample_rate,
                audio.monitor_device_channels,
                if audio.monitor_active {
                    " · active"
                } else if audio.monitor_error.is_some() {
                    " · error"
                } else {
                    " · inactive"
                }
            ),
        ))
        .child(components::kv(
            "Mixer format",
            format!(
                "{} Hz · {} ch · {} frame blocks ({} ms)",
                audio.sample_rate,
                audio.channels,
                audio.buffer_frames,
                (audio.buffer_frames as f32 / audio.sample_rate.max(1) as f32 * 1000.0).round()
            ),
        ))
        .child(components::kv(
            "Operating mode / A/V offset",
            format!(
                "{} · delay {} ms · configured {:.0} ms",
                audio.mode.label(),
                audio.delay_ms,
                audio.configured_offset_ms
            ),
        ))
        .child(components::kv(
            "Input level (L / R)",
            format!(
                "{:.3} / {:.3} (peak {:.1} dBFS)",
                audio.input_left,
                audio.input_right,
                if audio.input_left.max(audio.input_right) <= 0.001 {
                    -60.0
                } else {
                    20.0 * audio.input_left.max(audio.input_right).min(1.0).log10()
                }
            ),
        ))
        .child(components::kv(
            "Programme level (L / R / RMS)",
            format!(
                "{:.3} / {:.3} / {:.3} ({:.1} dBFS)",
                audio.programme_left, audio.programme_right, audio.programme_rms, audio.peak_db
            ),
        ))
        .child(components::kv(
            "Audio clock",
            format!(
                "{} µs · drift {:.1} ms",
                audio.audio_clock_us, audio.drift_ms
            ),
        ))
        .child(components::kv(
            "Underruns / overruns / errors",
            format!(
                "{} / {} / {}",
                audio.underruns, audio.overruns, audio.errors
            ),
        ))
        .child(components::kv(
            "Device restarts (input / monitor)",
            format!("{} / {}", audio.input_restarts, audio.monitor_restarts),
        ))
        .child(components::kv(
            "Last audio error",
            audio.last_error.clone().unwrap_or_else(|| "(none)".into()),
        ));
    if !audio.channel_levels.is_empty() {
        audio_body = audio_body
            .child(components::divider())
            .child(components::kv(
                "Programme channels",
                format!("{} channel strip(s)", audio.channel_levels.len()),
            ));
        for level in &audio.channel_levels {
            audio_body = audio_body.child(components::kv(
                format!("Channel · {}", level.label),
                format!(
                    "{} · gain {:.0}% · {}{} · peak {:.3}",
                    level.kind.label(),
                    level.gain * 100.0,
                    if level.muted {
                        "muted"
                    } else if level.active {
                        "active"
                    } else {
                        "off"
                    },
                    if let Some(error) = &audio.monitor_error {
                        if audio.monitor_enabled {
                            format!(" · monitor error: {error}")
                        } else {
                            String::new()
                        }
                    } else {
                        String::new()
                    },
                    level.peak
                ),
            ));
        }
    }
    audio_body = audio_body.child(components::meta(
        "Levels are measured by the real-time mixer thread from captured/media PCM; peak is a safety-limited programme measurement. Device loss retries use the 500/1000/2000/5000 ms backoff and release stale streams on mode changes.",
    ));
    body = body.child(components::panel(
        "Native audio engine",
        Some(components::badge(
            if audio.input_active || audio.monitor_active {
                "Active"
            } else {
                "Idle"
            },
            if audio.last_error.is_some() {
                Tone::Warning
            } else if audio.input_active || audio.monitor_active {
                Tone::Success
            } else {
                Tone::Neutral
            },
        )),
        audio_body.into_any_element(),
    ));

    // --- Native video and synchronisation -------------------------------------
    let video = &snapshot.media.video;
    let sync = &snapshot.media.sync;
    let mut video_body = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .w_full()
        .child(components::kv("Backend", video.backend.clone()))
        .child(components::kv(
            "Active / error sources",
            format!("{} / {}", video.active_sources, video.error_sources),
        ));
    if video.sources.is_empty() {
        video_body = video_body.child(components::meta(
            "No camera, video device or media file is active in Preview, Programme or the editor.",
        ));
    } else {
        for source in &video.sources {
            video_body = video_body
                .child(components::divider())
                .child(components::kv(
                    format!("{} · {}", source.kind.label(), source.label),
                    format!(
                        "{} · {}{}{}{}",
                        source.phase.label(),
                        if source.width > 0 && source.height > 0 {
                            format!("{}×{}", source.width, source.height)
                        } else if source.requested_width > 0 && source.requested_height > 0 {
                            format!(
                                "requested {}×{}",
                                source.requested_width, source.requested_height
                            )
                        } else {
                            "no frame yet".into()
                        },
                        if source.requested_fps > 0 && source.fps <= 0.0 {
                            format!(" · requested {} fps", source.requested_fps)
                        } else {
                            String::new()
                        },
                        source
                            .message
                            .as_ref()
                            .map(|message| format!(" · {message}"))
                            .unwrap_or_default(),
                        source
                            .device_id
                            .is_empty()
                            .then_some(String::new())
                            .unwrap_or_else(|| format!(" · {}", source.device_id))
                    ),
                ))
                .child(components::kv(
                    format!("  {}", source.key),
                    format!(
                        "fps {:.1} · received {} · dropped {} · pressure {:.0}% · age {:.0} ms · process {:.2} ms · restarts {}{}",
                        source.fps,
                        source.frames_received,
                        source.frames_dropped,
                        source.queue_pressure * 100.0,
                        source.last_frame_age_ms,
                        source.processing_ms,
                        source.restart_count,
                        if source.duration_ms > 0 {
                            format!(
                                " · play {:.1}s/{:.1}s{}",
                                source.position_ms as f32 / 1000.0,
                                source.duration_ms as f32 / 1000.0,
                                if source.loop_playback { " loop" } else { "" }
                            )
                        } else {
                            String::new()
                        }
                    ),
                ));
        }
    }
    video_body = video_body
        .child(components::divider())
        .child(components::kv(
            "Sync offset (configured / measured)",
            format!(
                "{:.0} ms / {:.1} ms (peak {:.1} ms)",
                sync.configured_offset_ms, sync.av_offset_ms, sync.peak_av_offset_ms
            ),
        ))
        .child(components::kv(
            "Video / audio timestamps",
            format!(
                "{} µs / {} µs",
                sync.last_video_timestamp_us
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "(none)".into()),
                sync.last_audio_timestamp_us
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "(none)".into()),
            ),
        ))
        .child(components::kv(
            "Audio drift / peak / rate",
            format!(
                "{:.1} ms / {:.1} ms / {:.3}",
                sync.audio_drift_ms, sync.audio_peak_drift_ms, sync.audio_rate
            ),
        ))
        .child(components::kv(
            "Discontinuities / recovered segments",
            format!(
                "{} / {}",
                sync.audio_discontinuities + sync.video_discontinuities,
                sync.recovered_segments
            ),
        ))
        .child(components::kv(
            "Variable frame gap",
            format!("{:.1} ms", sync.variable_frame_gap_ms),
        ))
        .child(components::meta(
            "Camera/V4L2 and media-file frames share the compositor's media store (one capture session per logical source). Audio samples and video frame timestamps use a monotonic session timebase; delay shifts programme audio presentation and drift is measured against the mixer clock. Remote/NDI/browser video remains interface-only.",
        ));
    body = body.child(components::panel(
        "Native video & synchronisation",
        Some(components::badge(
            if video.error_sources > 0 {
                format!("{} error(s)", video.error_sources)
            } else {
                format!("{} source(s)", video.sources.len())
            },
            if video.error_sources > 0 {
                Tone::Warning
            } else if video.active_sources > 0 {
                Tone::Success
            } else {
                Tone::Neutral
            },
        )),
        video_body.into_any_element(),
    ));

    // --- Phase 4 encoding, streaming & recording -------------------------------
    let broadcast = &snapshot.broadcast;
    let mut broadcast_body = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .w_full()
        .child(components::kv(
            "Session",
            format!(
                "{} · {}{}",
                broadcast.phase.label(),
                broadcast.session_id.as_deref().unwrap_or("(not started)"),
                broadcast
                    .started_at_ms
                    .map(|start| format!(
                        " · {}",
                        format_duration_ms(snapshot.generated_at_ms.saturating_sub(start))
                    ))
                    .unwrap_or_default()
            ),
        ))
        .child(components::kv(
            "Encoder profiles / restarts / adaptive steps",
            format!(
                "{} / {} / {}",
                broadcast.stats.active_encoder_profiles,
                broadcast.stats.encoder_restarts,
                broadcast.stats.adaptive_bitrate_steps
            ),
        ))
        .child(components::kv(
            "Destinations active / streaming / failed",
            format!(
                "{} / {} / {}",
                broadcast.stats.active_destinations,
                broadcast.stats.streaming_destinations,
                broadcast.stats.failed_destinations
            ),
        ))
        .child(components::kv(
            "Reconnects / recovery attempts / output bytes",
            format!(
                "{} / {} / {}",
                broadcast.stats.reconnects,
                broadcast.recovery_attempts,
                broadcast.stats.total_output_bytes
            ),
        ));
    if let Some(capabilities) = &broadcast.capabilities {
        let encoders_summary = capabilities
            .video_encoders
            .iter()
            .map(|capability| {
                format!(
                    "{}{}",
                    capability.kind.id(),
                    if capability.available { " ✓" } else { " ✗" }
                )
            })
            .collect::<Vec<_>>()
            .join(" · ");
        broadcast_body = broadcast_body
            .child(components::kv(
                "FFmpeg",
                capabilities.ffmpeg_version.clone(),
            ))
            .child(components::kv("Video encoders", encoders_summary))
            .child(components::kv(
                "Audio encoders",
                if capabilities.audio_encoders.is_empty() {
                    "(none detected)".into()
                } else {
                    capabilities.audio_encoders.join(", ")
                },
            ));
        if let Some(error) = &capabilities.error {
            broadcast_body = broadcast_body.child(
                div()
                    .text_size(px(t::TEXT_XS))
                    .text_color(rgb(t::live()))
                    .child(error.clone()),
            );
        }
    }
    if broadcast.encoders.is_empty() {
        broadcast_body = broadcast_body.child(components::meta(
            "No encoder is running. Start streaming or recording in Outputs/Broadcast.",
        ));
    } else {
        for encoder in &broadcast.encoders {
            broadcast_body = broadcast_body
                .child(components::divider())
                .child(components::kv(
                    "Encoder profile",
                    encoder.profile_key.clone(),
                ))
                .child(components::kv(
                    "Active / requested encoder & codecs",
                    format!(
                        "{} (requested {}) · {} / {} · {} @ {} fps{}",
                        encoder.active_encoder.id(),
                        encoder.requested_encoder.id(),
                        encoder.video_codec,
                        encoder.audio_codec,
                        &encoder.resolution,
                        encoder.fps,
                        encoder
                            .fallback_note
                            .as_ref()
                            .map(|note| format!(" · {note}"))
                            .unwrap_or_default()
                    ),
                ))
                .child(components::kv(
                    "Video bitrate target / current / measured",
                    format!(
                        "{} / {} / {:.0} kbps · audio measured {:.0} kbps · total {:.0} kbps",
                        encoder.target_video_bitrate_kbps,
                        encoder.current_video_bitrate_kbps,
                        encoder.measured_video_kbps,
                        encoder.measured_audio_kbps,
                        encoder.measured_total_kbps
                    ),
                ))
                .child(components::kv(
                    "Encoded frames / fps / keyframes / audio tags",
                    format!(
                        "{} / {:.1} / {} / {}",
                        encoder.encoded_frames,
                        encoder.encoded_fps,
                        encoder.keyframes,
                        encoder.encoded_audio_tags
                    ),
                ))
                .child(components::kv(
                    "Encoding latency last / avg / max · feeder lag",
                    format!(
                        "{:.1} / {:.1} / {:.1} ms · {:.1} ms",
                        encoder.last_encoding_latency_ms,
                        encoder.encoding_latency_ms,
                        encoder.max_encoding_latency_ms,
                        encoder.feeder_lag_ms
                    ),
                ))
                .child(components::kv(
                    "Feeder frames / duplicated / source dropped",
                    format!(
                        "{} / {} / {}",
                        encoder.feeder_frames_written,
                        encoder.feeder_duplicated_frames,
                        encoder.source_dropped_frames
                    ),
                ))
                .child(components::kv(
                    "Audio underruns / errors / consumers",
                    format!(
                        "{} / {} / {}",
                        encoder.audio_underruns, encoder.encoder_errors, encoder.consumers
                    ),
                ))
                .child(components::kv(
                    "Adaptive bitrate",
                    format!(
                        "{} · {} step(s){}",
                        if encoder.adaptive_bitrate_enabled {
                            "enabled"
                        } else {
                            "disabled"
                        },
                        encoder.adaptive_bitrate_steps,
                        encoder
                            .last_adaptive_reason
                            .as_ref()
                            .map(|reason| format!(" · {reason}"))
                            .unwrap_or_default()
                    ),
                ))
                .child(components::kv(
                    "Encoder last error",
                    encoder
                        .last_error
                        .clone()
                        .unwrap_or_else(|| "(none)".into()),
                ));
        }
    }
    if !broadcast.destinations.is_empty() {
        broadcast_body = broadcast_body
            .child(components::divider())
            .child(components::kv(
                "Destinations",
                format!("{} configured", broadcast.destinations.len()),
            ));
        for destination in &broadcast.destinations {
            broadcast_body = broadcast_body
                .child(components::kv(
                    format!("Destination · {}", destination.name),
                    format!(
                        "{} · {} · {:.0} kbps actual · {:.0} kbps throughput · {:.1} fps · {} frames · {} bytes{}",
                        destination.status.label(),
                        destination.protocol.label(),
                        destination.actual_bitrate_kbps,
                        destination.throughput_kbps,
                        destination.fps,
                        destination.packets_sent,
                        destination.bytes_sent,
                        if destination.reconnects > 0 || destination.retry_attempt > 0 {
                            format!(
                                " · reconnects {} · retry {}{}",
                                destination.reconnects,
                                destination.retry_attempt,
                                destination
                                    .next_retry_in_ms
                                    .map(|ms| format!(" in {:.1}s", ms as f32 / 1000.0))
                                    .unwrap_or_default()
                            )
                        } else {
                            String::new()
                        }
                    ),
                ))
                .child(components::kv(
                    "  queue / pressure / dropped",
                    format!(
                        "{} / {} tags · {:.0}% · {} dropped · {:.1}s",
                        destination.queue_depth,
                        destination.queue_capacity,
                        destination.queue_pressure * 100.0,
                        destination.dropped_packets,
                        destination.duration_ms as f32 / 1000.0
                    ),
                ));
            if let Some(error) = &destination.error {
                broadcast_body = broadcast_body.child(
                    div()
                        .text_size(px(t::TEXT_XS))
                        .text_color(rgb(t::warning()))
                        .child(error.clone()),
                );
            }
        }
    }
    broadcast_body = broadcast_body
        .child(components::divider())
        .child(components::kv(
            "Recording",
            format!(
                "{} · {}{}{}",
                broadcast.recording.status.label(),
                broadcast.recording.format.label(),
                broadcast
                    .recording
                    .path
                    .as_ref()
                    .map(|path| format!(" · {path}"))
                    .unwrap_or_default(),
                if broadcast.recording.status
                    != broadcast_core::broadcast_engine::BroadcastRecordingStatus::Stopped
                    || broadcast.recording.duration_ms > 0
                {
                    format!(
                        " · {} / {} bytes / {:.0} kbps{}{}",
                        format_duration_ms(broadcast.recording.duration_ms),
                        broadcast.recording.file_size_bytes,
                        broadcast.recording.write_throughput_kbps,
                        broadcast
                            .recording
                            .finalized_valid
                            .map(|valid| format!(
                                " · ffprobe {}",
                                if valid { "valid" } else { "invalid" }
                            ))
                            .unwrap_or_default(),
                        broadcast
                            .recording
                            .error
                            .as_ref()
                            .map(|error| format!(" · {error}"))
                            .unwrap_or_default()
                    )
                } else {
                    String::new()
                }
            ),
        ));
    broadcast_body = broadcast_body
        .child(components::kv(
            "Sync: configured / measured / drift",
            format!(
                "{:.0} ms / {:.1} ms / {:.1} ms · discontinuities {} · overwritten source frames {} · max feed lag {:.0} ms",
                broadcast.sync.configured_offset_ms,
                broadcast.sync.measured_av_offset_ms,
                broadcast.sync.sync_drift_ms,
                broadcast.sync.timestamp_discontinuities,
                broadcast.sync.source_overwritten_frames,
                broadcast.sync.max_feeder_lag_ms
            ),
        ))
        .child(components::kv(
            "Encoded timestamps (video / audio)",
            format!(
                "{} ms / {} ms",
                broadcast
                    .sync
                    .last_video_timestamp_ms
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "(none)".into()),
                broadcast
                    .sync
                    .last_audio_timestamp_ms
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "(none)".into())
            ),
        ));
    if !broadcast.errors.is_empty() {
        broadcast_body = broadcast_body.child(components::divider());
        for error in broadcast.errors.iter().rev().take(6) {
            broadcast_body = broadcast_body.child(
                div()
                    .text_size(px(t::TEXT_XS))
                    .text_color(rgb(t::warning()))
                    .child(error.clone()),
            );
        }
    }
    broadcast_body = broadcast_body.child(components::meta(
        "All metrics above are measured from supervised FFmpeg encoder/muxer processes and FLV tag parsing. Stream keys are redacted from logs, diagnostics and errors. Adaptive bitrate restarts a streaming encoder only when configured on; recording uses a continuous profile.",
    ));
    body = body.child(components::panel(
        "Encoding, streaming & recording",
        Some(components::badge(
            match broadcast.phase {
                broadcast_core::broadcast_engine::BroadcastSessionPhase::Active => "Active",
                broadcast_core::broadcast_engine::BroadcastSessionPhase::Starting => "Starting",
                broadcast_core::broadcast_engine::BroadcastSessionPhase::Stopping => "Stopping",
                broadcast_core::broadcast_engine::BroadcastSessionPhase::Failed => "Failed",
                _ => "Idle",
            },
            match broadcast.phase {
                broadcast_core::broadcast_engine::BroadcastSessionPhase::Active => Tone::Success,
                broadcast_core::broadcast_engine::BroadcastSessionPhase::Starting
                | broadcast_core::broadcast_engine::BroadcastSessionPhase::Stopping => {
                    Tone::Warning
                }
                broadcast_core::broadcast_engine::BroadcastSessionPhase::Failed => Tone::Live,
                _ => Tone::Neutral,
            },
        )),
        broadcast_body.into_any_element(),
    ));

    // --- Phase 5 network distribution & NDI ------------------------------------
    let network = &snapshot.network;
    let mut network_body = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .w_full()
        .child(components::kv(
            "Server",
            format!(
                "{} · {} · protocol {} v{}",
                if network.running {
                    "Running"
                } else {
                    "Stopped"
                },
                network
                    .listening_addr
                    .clone()
                    .unwrap_or_else(|| format!("{}:{}", network.bind_address, network.port)),
                network.protocol,
                network.version
            ),
        ))
        .child(components::kv(
            "Clients / connections / bytes",
            format!(
                "{} active / {} total / {} bytes · {} frames sent · {} dropped · {} JPEG encoded",
                network.active_clients,
                network.total_connections,
                network.total_bytes_sent,
                network.total_frames_sent,
                network.total_frames_dropped,
                network.encoded_frames
            ),
        ))
        .child(components::kv(
            "Uptime",
            format_duration_ms(network.uptime_ms),
        ))
        .child(components::kv(
            "Discovery",
            format!(
                "{} · {}",
                if network.discovery_enabled {
                    "enabled"
                } else {
                    "disabled"
                },
                network.discovery_status
            ),
        ))
        .child(components::kv(
            "LED output / TLS proxy",
            format!(
                "{}×{} · {}",
                network.led_width,
                network.led_height,
                if network.tls_terminated || network.public_url.is_some() {
                    format!(
                        "behind TLS proxy {}",
                        network.public_url.clone().unwrap_or_default()
                    )
                } else {
                    "direct HTTP (LAN)".into()
                }
            ),
        ))
        .child(components::kv(
            "Credentials",
            format!(
                "{} active · owner-only vault + metadata only (token values never shown in diagnostics)",
                network.tokens.len()
            ),
        ))
        .child(components::kv(
            "Stage state",
            format!(
                "{} · current {} · next {} · countdown {} ({})",
                if network.stage.programme_source.is_empty() {
                    "Scene"
                } else {
                    network.stage.programme_source.as_str()
                },
                if network.stage.current_reference.is_empty() {
                    "(none)"
                } else {
                    network.stage.current_reference.as_str()
                },
                if network.stage.next_reference.is_empty() {
                    "(none)"
                } else {
                    network.stage.next_reference.as_str()
                },
                network.stage.countdown_remaining,
                network.stage.countdown_title
            ),
        ))
        .child(components::kv(
            "Remote audit",
            format!(
                "{} entries · latest: {}",
                network.audit.len(),
                network
                    .audit
                    .last()
                    .map(|entry| format!("{} {} ({})", entry.action, entry.outcome, entry.remote_addr))
                    .unwrap_or_else(|| "(none)".into())
            ),
        ));
    for client in &network.clients {
        network_body = network_body.child(components::kv(
            format!("Client #{} · {}", client.id, client.kind.id()),
            format!(
                "{} · {} · {} · {} frames · {} dropped · {:.0} ms · {:.1} fps · queue {:.0}% · {} bytes",
                client.remote_addr,
                client.transport,
                client.status,
                client.frames_sent,
                client.frames_dropped,
                client.delivery_latency_ms,
                client.frame_rate,
                client.queue_pressure * 100.0,
                client.bytes_sent
            ),
        ));
    }
    network_body = network_body
        .child(components::divider())
        .child(components::kv(
            "NDI runtime",
            network
                .ndi
                .runtime
                .clone()
                .unwrap_or_else(|| "Not installed / not loaded".into()),
        ))
        .child(components::kv(
            "NDI sources",
            format!("{} discovered", network.ndi.sources.len()),
        ))
        .child(components::kv(
            "NDI receive settings",
            format!(
                "{} · {} · audio {}",
                network.ndi.config.bandwidth.label(),
                network.ndi.config.color_format.label(),
                if network.ndi.config.audio_enabled {
                    "enabled"
                } else {
                    "disabled"
                }
            ),
        ));
    let capabilities = &snapshot.media.devices.capabilities;
    network_body = network_body
        .child(components::kv(
            "External media capabilities",
            format!(
                "X11 display {} · X11 window {} · Browser {} · NDI receive {} · NDI send {} · Wayland {} · native TLS {}",
                if capabilities.screen_capture { "on" } else { "off" },
                if capabilities.window_capture { "on" } else { "off" },
                if capabilities.browser_source { "on" } else { "off" },
                if capabilities.ndi_receive { "on" } else { "off" },
                if capabilities.ndi_send { "on" } else { "off" },
                if capabilities.wayland_capture { "on" } else { "off" },
                if capabilities.native_tls { "on" } else { "off" },
            ),
        ));
    if let Some(error) = &network.ndi.error {
        network_body = network_body.child(
            div()
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::warning()))
                .child(error.clone()),
        );
    }
    for source in &network.ndi.sources {
        network_body = network_body.child(components::kv(
            format!("NDI · {}", source.name),
            if source.url.is_empty() {
                "(no URL)".into()
            } else {
                source.url.clone()
            },
        ));
    }
    for video in snapshot
        .media
        .video
        .sources
        .iter()
        .filter(|source| source.kind == broadcast_core::media::VideoSourceKind::Ndi)
    {
        network_body = network_body.child(components::kv(
            format!("NDI capture · {}", video.label),
            format!(
                "{} · {}×{} · {:.1} fps · {} frames · {} dropped · {} restarts{}{}",
                video.phase.label(),
                video.width,
                video.height,
                video.fps,
                video.frames_received,
                video.frames_dropped,
                video.restart_count,
                video
                    .message
                    .as_ref()
                    .map(|message| format!(" · {message}"))
                    .unwrap_or_default(),
                if video.duration_ms > 0 {
                    format!(" · {} ms", video.duration_ms)
                } else {
                    String::new()
                }
            ),
        ));
    }
    for error in network.errors.iter().rev().take(3) {
        network_body = network_body.child(
            div()
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::warning()))
                .child(error.clone()),
        );
    }
    network_body = network_body.child(components::meta(
        "Network displays consume the authoritative Programme output. Remote operator commands are versioned and operator-token only; display tokens are read-only.",
    ));
    body = body.child(components::panel(
        "Network distribution & NDI",
        Some(components::badge(
            if network.running {
                "Running"
            } else {
                "Stopped"
            },
            if network.running {
                Tone::Success
            } else {
                Tone::Neutral
            },
        )),
        network_body.into_any_element(),
    ));

    // --- Activation graph -------------------------------------------------------
    let activation_body = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .w_full()
        .child(components::kv(
            "Preview scene",
            scene_name(&snapshot.preview_scene_id),
        ))
        .child(components::kv(
            "Programme scene",
            scene_name(&snapshot.active_scene_id),
        ))
        .child(components::kv(
            "Visible elements",
            format!("Preview {preview_surface} · Programme {programme_surface}"),
        ))
        .child(components::kv(
            "Active source keys",
            if snapshot.active_source_keys.is_empty() {
                "(none)".into()
            } else {
                snapshot.active_source_keys.join(", ")
            },
        ))
        .child(components::kv(
            "Reachable scenes",
            if snapshot.active_scene_ids.is_empty() {
                "(none)".into()
            } else {
                snapshot
                    .active_scene_ids
                    .iter()
                    .map(|id| scene_name(id))
                    .collect::<Vec<_>>()
                    .join(", ")
            },
        ))
        .child(components::kv("Library scenes", snapshot.scene_count.to_string()))
        .child(components::meta(
            "Preview and Programme are computed independently. Activation follows visible layers and nested scenes up to depth 3, with cycle protection.",
        ));
    body = body.child(components::panel(
        "Activation snapshot",
        None,
        activation_body.into_any_element(),
    ));

    // --- Output settings summary ---------------------------------------------------
    let settings = &snapshot.output_settings;
    let settings_body = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .w_full()
        .child(components::kv("Resolution", settings.resolution.clone()))
        .child(components::kv(
            "Frame rate",
            format!("{} fps", settings.fps),
        ))
        .child(components::kv(
            "Video bitrate",
            format!("{} kbps", settings.bitrate_kbps),
        ))
        .child(components::kv(
            "Audio bitrate",
            format!("{} kbps", settings.audio_bitrate_kbps),
        ))
        .child(components::kv("Encoder", settings.encoder.label()))
        .child(components::kv("Encoder preset", settings.preset.label()))
        .child(components::kv(
            "Keyframe interval",
            format!(
                "{} s ({} frames at {} fps)",
                settings.keyframe_interval_sec,
                settings.keyframe_interval_frames(settings.fps),
                settings.fps
            ),
        ))
        .child(components::kv("Protocol", settings.protocol.label()))
        .child(components::kv(
            "Recording",
            format!(
                "{} · {} · {}",
                settings.recording_format.label(),
                settings.recording_quality.label(),
                settings.recording_dir
            ),
        ));
    body = body.child(components::panel(
        "Applied output settings",
        Some(components::btn(
            "diag-open-outputs",
            "Edit in Outputs",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| this.go_to(crate::app::Screen::Outputs, cx)),
        )),
        settings_body.into_any_element(),
    ));

    // --- Media device catalogue (native discovery; no placeholders) -------------
    let devices = &snapshot.media.devices;
    let join_devices = |items: Vec<String>| -> String {
        if items.is_empty() {
            "(none detected)".into()
        } else {
            items.join(", ")
        }
    };
    let catalog_body = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .w_full()
        .child(components::meta(format!(
            "{} · refreshed {} ms ago · capability states are explicit; unavailable paths are not fabricated",
            devices.platform,
            now.saturating_sub(devices.refreshed_at_ms)
        )))
        .child(components::kv(
            "Audio inputs",
            join_devices(
                devices
                    .audio_inputs
                    .iter()
                    .map(|device| format!("{} [{}]", device.name, device.id))
                    .collect(),
            ),
        ))
        .child(components::kv(
            "Audio outputs",
            join_devices(
                devices
                    .audio_outputs
                    .iter()
                    .map(|device| format!("{} [{}]", device.name, device.id))
                    .collect(),
            ),
        ))
        .child(components::kv(
            "Cameras",
            join_devices(
                devices
                    .cameras
                    .iter()
                    .map(|device| format!("{} [{}]", device.name, device.id))
                    .collect(),
            ),
        ))
        .child(components::kv(
            "Desktop displays",
            join_devices(
                devices
                    .desktop_displays
                    .iter()
                    .map(|display| {
                        format!(
                            "{} ({}×{}) [{}]",
                            display.name, display.width, display.height, display.id
                        )
                    })
                    .collect(),
            ),
        ))
        .child(components::kv(
            "Desktop windows",
            join_devices(
                devices
                    .desktop_windows
                    .iter()
                    .map(|window| format!("{} ({}×{}) [{}]", window.title, window.width, window.height, window.id))
                    .collect(),
            ),
        ))
        .child(components::kv(
            "NDI sources",
            join_devices(
                devices
                    .ndi_sources
                    .iter()
                    .map(|source| source.name.clone())
                    .collect(),
            ),
        ));
    body = body.child(components::panel(
        "Native media device catalogue",
        Some(components::badge(
            if snapshot.media.engine_started {
                "Engine running"
            } else {
                "Stopped"
            },
            if snapshot.media.engine_started {
                Tone::Success
            } else {
                Tone::Neutral
            },
        )),
        catalog_body.into_any_element(),
    ));

    // --- Diagnostics log ---------------------------------------------------------------
    let mut log_body = div().flex().flex_col().gap(px(0.)).w_full();
    if snapshot.entries.is_empty() {
        log_body = log_body.child(components::hint("No diagnostics recorded yet."));
    }
    for (index, entry) in snapshot.entries.iter().enumerate() {
        let tone = match entry.severity {
            DiagnosticSeverity::Info => Tone::Neutral,
            DiagnosticSeverity::Success => Tone::Success,
            DiagnosticSeverity::Warning => Tone::Warning,
            DiagnosticSeverity::Error => Tone::Live,
        };
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(t::GAP_2))
            .w_full()
            .py(px(5.))
            .min_w_0()
            .child(components::badge(entry.severity.label(), tone))
            .child(
                div()
                    .flex_none()
                    .w(px(70.))
                    .text_size(px(t::TEXT_2XS))
                    .text_color(rgb(t::faint_fg()))
                    .child(format!("#{}", entry.seq)),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(96.))
                    .text_size(px(t::TEXT_XS))
                    .text_color(rgb(t::muted_fg()))
                    .text_ellipsis()
                    .child(entry.category.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(t::TEXT_SM))
                    .text_color(rgb(t::fg()))
                    .child(entry.message.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(t::TEXT_2XS))
                    .text_color(rgb(t::faint_fg()))
                    .child(format!("{} ms", entry.timestamp_ms)),
            );
        if index > 0 {
            row = row.border_t_1().border_color(rgb(t::border()));
        }
        log_body = log_body.child(row);
    }
    let log_actions = div()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(components::btn(
            "diag-refresh",
            "Refresh",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.refresh_diagnostics();
                cx.notify();
            }),
        ))
        .child(components::btn(
            "diag-clear",
            "Clear",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.clear_diagnostics();
                cx.notify();
            }),
        ))
        .into_any_element();
    body = body.child(components::panel(
        format!(
            "Diagnostics log ({} entries, newest first)",
            snapshot.entries.len()
        ),
        Some(log_actions),
        log_body.into_any_element(),
    ));

    div()
        .id("diagnostics-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .child(body)
        .into_any_element()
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
