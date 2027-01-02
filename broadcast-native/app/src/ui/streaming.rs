//! Broadcast & Streaming Setup dialog, matching the original Electron
//! `StreamingModal`: platform destination tabs, stream key (masked by default),
//! RTMP endpoint, custom server, five quality presets, engine/encoder summary,
//! log and Test connection / Go live / Stop stream / Record scene actions.
//!
//! The dialog writes non-secret preferences to application metadata. Stream
//! keys stay in memory for the live session and are never written to TOML,
//! SQLite metadata, diagnostics or logs.

use std::time::Duration;

use gpui::{AnyElement, Context, div, prelude::*, px, rgb};
use serde::{Deserialize, Serialize};

use crate::app::BroadcastApp;
use crate::ui::components::{self, BtnKind, Tone};
use crate::ui::forms;
use crate::ui::theme as t;

pub const STREAM_SETUP_KEY: &str = "stream.setup";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamingPlatform {
    YouTube,
    Twitch,
    Facebook,
}

impl StreamingPlatform {
    pub const ALL: [Self; 3] = [Self::YouTube, Self::Twitch, Self::Facebook];

    pub const fn index(self) -> usize {
        match self {
            Self::YouTube => 0,
            Self::Twitch => 1,
            Self::Facebook => 2,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube Live",
            Self::Twitch => "Twitch",
            Self::Facebook => "Facebook Live",
        }
    }

    pub const fn rtmp_base(self) -> &'static str {
        match self {
            Self::YouTube => "rtmp://a.rtmp.youtube.com/live2",
            Self::Twitch => "rtmp://live.twitch.tv/live",
            Self::Facebook => "rtmps://live-api-s.facebook.com:443/rtmp",
        }
    }

    pub const fn key_placeholder(self) -> &'static str {
        match self {
            Self::YouTube => "xxxx-xxxx-xxxx-xxxx-xxxx",
            Self::Twitch => "live_xxxxxxxxxxxxxxxxxxxxxxxxxx",
            Self::Facebook => "FB-xxxxxxxxxxxxxxxxxxxx-x-xxxxxxxxxx",
        }
    }

    pub const fn key_help(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube Studio → Go Live → Stream key",
            Self::Twitch => "Twitch Dashboard → Settings → Stream → Primary stream key",
            Self::Facebook => "Facebook → Create a live video → Use stream key",
        }
    }

    pub const fn docs_url(self) -> &'static str {
        match self {
            Self::YouTube => "https://support.google.com/youtube/answer/2907883",
            Self::Twitch => "https://dashboard.twitch.tv/u/YOUR_USERNAME/settings/stream",
            Self::Facebook => "https://www.facebook.com/live/producer",
        }
    }

    pub const fn default_quality(self) -> usize {
        match self {
            Self::YouTube => 1,  // 1080p 30fps
            Self::Twitch => 2,   // 720p 60fps
            Self::Facebook => 3, // 720p 30fps
        }
    }

    pub const fn destination_platform(
        self,
    ) -> broadcast_core::config::DestinationPlatform {
        use broadcast_core::config::DestinationPlatform as P;
        match self {
            Self::YouTube => P::YouTube,
            Self::Twitch => P::Twitch,
            Self::Facebook => P::Facebook,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QualityPreset {
    pub value: &'static str,
    pub label: &'static str,
    pub resolution: &'static str,
    pub fps: u32,
    pub bitrate_kbps: u32,
}

/// The original five quality presets.
pub const QUALITY_OPTIONS: [QualityPreset; 5] = [
    QualityPreset {
        value: "1080p60",
        label: "1080p 60fps",
        resolution: "1920x1080",
        fps: 60,
        bitrate_kbps: 4500,
    },
    QualityPreset {
        value: "1080p",
        label: "1080p 30fps",
        resolution: "1920x1080",
        fps: 30,
        bitrate_kbps: 3500,
    },
    QualityPreset {
        value: "720p60",
        label: "720p 60fps",
        resolution: "1280x720",
        fps: 60,
        bitrate_kbps: 3500,
    },
    QualityPreset {
        value: "720p",
        label: "720p 30fps",
        resolution: "1280x720",
        fps: 30,
        bitrate_kbps: 2500,
    },
    QualityPreset {
        value: "480p",
        label: "480p 30fps",
        resolution: "854x480",
        fps: 30,
        bitrate_kbps: 1500,
    },
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedStreamSetup {
    #[serde(default)]
    platform: Option<StreamingPlatform>,
    #[serde(default)]
    qualities: Vec<usize>,
    #[serde(default)]
    custom_rtmp: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct StreamingSetupState {
    pub open: bool,
    pub platform: StreamingPlatform,
    /// Per-platform stream keys. Deliberately in-memory only.
    pub keys: [String; 3],
    pub custom_rtmp: [String; 3],
    pub quality: [usize; 3],
    pub show_key: bool,
    pub log: Vec<String>,
    pub connection_result: Option<(bool, String)>,
    pub copied: Option<String>,
}

impl Default for StreamingSetupState {
    fn default() -> Self {
        Self {
            open: false,
            platform: StreamingPlatform::YouTube,
            keys: std::array::from_fn(|_| String::new()),
            custom_rtmp: std::array::from_fn(|_| String::new()),
            quality: [
                StreamingPlatform::YouTube.default_quality(),
                StreamingPlatform::Twitch.default_quality(),
                StreamingPlatform::Facebook.default_quality(),
            ],
            show_key: false,
            log: Vec::new(),
            connection_result: None,
            copied: None,
        }
    }
}

impl StreamingSetupState {
    pub fn from_metadata(metadata: &std::collections::BTreeMap<String, String>) -> Self {
        let mut state = Self::default();
        if let Some(raw) = metadata.get(STREAM_SETUP_KEY)
            && let Ok(saved) = serde_json::from_str::<PersistedStreamSetup>(raw)
        {
            if let Some(platform) = saved.platform {
                state.platform = platform;
            }
            for (index, quality) in saved.qualities.into_iter().take(3).enumerate() {
                if quality < QUALITY_OPTIONS.len() {
                    state.quality[index] = quality;
                }
            }
            for (index, custom) in saved.custom_rtmp.into_iter().take(3).enumerate() {
                state.custom_rtmp[index] = custom;
            }
        }
        state
    }

    pub fn persist_json(&self) -> String {
        // Never persist URL userinfo or query tokens as part of the custom
        // server preference.
        let custom_rtmp = self
            .custom_rtmp
            .iter()
            .map(|url| {
                if url.contains('@') || url.contains('?') || url.chars().any(char::is_whitespace) {
                    String::new()
                } else {
                    url.clone()
                }
            })
            .collect();
        let persisted = PersistedStreamSetup {
            platform: Some(self.platform),
            qualities: self.quality.to_vec(),
            custom_rtmp,
        };
        serde_json::to_string(&persisted).unwrap_or_else(|_| "{}".to_owned())
    }

    pub fn push_log(&mut self, line: impl Into<String>) {
        self.log.push(line.into());
        if self.log.len() > 120 {
            let excess = self.log.len() - 120;
            self.log.drain(0..excess);
        }
    }

    pub fn current_quality(&self) -> QualityPreset {
        QUALITY_OPTIONS
            .get(self.quality[self.platform.index()])
            .copied()
            .unwrap_or(QUALITY_OPTIONS[1])
    }

    pub fn current_key(&self) -> &str {
        &self.keys[self.platform.index()]
    }

    pub fn current_custom_rtmp(&self) -> &str {
        &self.custom_rtmp[self.platform.index()]
    }

    pub fn endpoint(&self, reveal_key: bool) -> String {
        let mut base = self.current_custom_rtmp().trim().replace("//", "//");
        while base.ends_with('/') {
            base.pop();
        }
        let base = if base.is_empty() {
            self.platform.rtmp_base().to_owned()
        } else {
            base
        };
        let key = self.current_key().trim();
        let shown_key = if reveal_key || key.is_empty() {
            key.to_owned()
        } else {
            mask_key(key)
        };
        if shown_key.is_empty() {
            format!("{base}/…")
        } else {
            format!("{base}/{shown_key}")
        }
    }

    pub fn masked_key(&self) -> String {
        let key = self.current_key().trim();
        if key.is_empty() {
            "(not set)".to_owned()
        } else {
            mask_key(key)
        }
    }
}

fn mask_key(key: &str) -> String {
    let tail: String = key
        .chars()
        .rev()
        .take(4)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if key.chars().count() <= 4 {
        "••••".to_owned()
    } else {
        format!("••••{tail}")
    }
}

/// Validate and TCP-connect to an RTMP(S) endpoint host. This is the native
/// equivalent of the Electron "Test connection" action; the stream key is
/// never logged or included in error messages.
pub fn test_endpoint_reachable(endpoint: &str) -> Result<String, String> {
    let (scheme, rest) = endpoint
        .split_once("://")
        .ok_or_else(|| "Enter a server URL starting with rtmp://, rtmps:// or srt://.".to_owned())?;
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err("Enter a server host without credentials in the URL.".to_owned());
    }
    let default_port = match scheme.to_ascii_lowercase().as_str() {
        "rtmp" => 1935,
        "rtmps" => 443,
        "srt" => 9000,
        other => return Err(format!("Unsupported streaming scheme '{other}'.")),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !host.ends_with(']') || host.starts_with('[') => {
            let parsed = port
                .parse::<u16>()
                .map_err(|_| format!("Invalid port '{port}' in server URL."))?;
            (host, parsed)
        }
        _ => (authority, default_port),
    };
    use std::net::ToSocketAddrs;
    let address = (host, port)
        .to_socket_addrs()
        .map_err(|error| format!("Could not resolve {host}:{error}"))?
        .next()
        .ok_or_else(|| format!("No address found for {host}."))?;
    std::net::TcpStream::connect_timeout(&address, Duration::from_millis(1500))
        .map(|_| format!("TCP connection accepted by {host}:{port}."))
        .map_err(|error| format!("Connection to {host}:{port} failed: {error}"))
}

pub fn render(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let state = app.streaming.clone();
    let platform = state.platform;
    let index = platform.index();
    let quality = state.current_quality();
    let broadcast = app.core.broadcast_snapshot();
    let streaming_active = broadcast.streaming_active();
    let recording_active = broadcast.recording_active();
    let output_settings = app.core.output_settings().clone();
    let audio = app.core.audio_config().clone();
    let active_scene = app
        .core
        .active_scene()
        .map(|scene| (scene.name.clone(), scene.elements.len()));
    let elapsed = broadcast
        .started_at_ms
        .map(|started| app.now().saturating_sub(started) / 1000)
        .unwrap_or(0);
    let record_elapsed = broadcast.recording.started_at_ms.map(|started| {
        broadcast
            .recording
            .ended_at_ms
            .unwrap_or_else(|| app.now())
            .saturating_sub(started)
            / 1000
    }).unwrap_or(0);
    let active_destination = app
        .core
        .outputs()
        .destination(app.core.outputs().selected_destination_id())
        .map(|destination| destination.platform);
    let this_platform_live = streaming_active
        && active_destination == Some(platform.destination_platform());
    let other_platform_live = streaming_active && !this_platform_live;

    let status_strip = {
        let mut row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(t::GAP_2))
            .w_full()
            .pb(px(t::GAP_3))
            .border_b_1()
            .border_color(rgb(t::border()))
            .child(components::badge(
                if streaming_active { "Live" } else { "Idle" },
                if streaming_active { Tone::Live } else { Tone::Neutral },
            ));
        if streaming_active {
            row = row
                .child(components::meta(platform.name()))
                .child(components::meta(format_elapsed_clock(elapsed)));
        } else {
            row = row.child(components::meta("No stream is running."));
        }
        if recording_active {
            row = row
                .child(components::badge("REC", Tone::Live))
                .child(components::meta(format_elapsed_clock(record_elapsed)));
        }
        let ffmpeg_state = match &broadcast.capabilities {
            Some(capabilities) if capabilities.error.is_none() => {
                capability_summary(capabilities)
            }
            Some(capabilities) => capabilities
                .error
                .clone()
                .unwrap_or_else(|| "Encoder unavailable".to_owned()),
            None => "Encoder probes when streaming starts".to_owned(),
        };
        row.child(
            div()
                .flex()
                .flex_1()
                .justify_end()
                .items_center()
                .gap(px(t::GAP_2))
                .flex_wrap()
                .child(components::badge("Native Rust Engine", Tone::Success))
                .child(components::meta(format!("ffmpeg · {ffmpeg_state}"))),
        )
    };

    let scene_title = active_scene
        .as_ref()
        .map(|(name, _)| name.clone())
        .unwrap_or_else(|| "No scene".to_owned());
    let scene_elements = active_scene.as_ref().map(|(_, count)| *count).unwrap_or(0);
    let record_label = if recording_active {
        "Stop recording"
    } else {
        "Record scene"
    };
    let last_recording = broadcast.recording.path.clone();
    let mut scene_card = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_2))
        .w_full()
        .p(px(t::GAP_3))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .border_1()
        .border_color(rgb(t::border()))
        .child(components::field_label("Broadcast Scene & Native Broadcast Engine"))
        .child(components::meta(
            "Scenes are prepared in the Scenes panel and follow the Audience Layout. The stream sends the active Broadcast Scene.",
        ))
        .child(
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
                        .child(
                            div()
                                .text_size(px(t::TEXT_SM))
                                .font_weight(t::WEIGHT_SEMIBOLD)
                                .text_color(rgb(t::fg()))
                                .child(scene_title),
                        )
                        .child(components::badge(
                            if streaming_active { "On air" } else { "Ready" },
                            if streaming_active { Tone::Live } else { Tone::Neutral },
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(components::btn(
                            "stream-record-toggle",
                            record_label,
                            if recording_active {
                                BtnKind::Live
                            } else {
                                BtnKind::Secondary
                            },
                            cx.listener(|this, _, _, cx| {
                                this.streaming_toggle_recording();
                                cx.notify();
                            }),
                        )),
                ),
        )
        .child(components::meta(format!(
            "{scene_elements} element{} · Native Rust FFmpeg Broadcast Pipeline",
            if scene_elements == 1 { "" } else { "s" }
        )));
    if let Some(path) = last_recording {
        scene_card = scene_card.child(components::meta(format!("Last recording: {path}")));
    }

    // ---- Destination card -------------------------------------------------
    let platform_key = state.keys[index].clone();
    let custom_rtmp = state.custom_rtmp[index].clone();
    let show_key = state.show_key;
    let key_control = if show_key {
        forms::text_field(
            app,
            cx,
            "stream-key",
            "Stream key",
            &platform_key,
            platform.key_placeholder(),
            |this, value| {
                let index = this.streaming.platform.index();
                this.streaming.keys[index] = value.to_owned();
                this.streaming.connection_result = None;
            },
            |this, _, _| {
                this.persist_stream_setup();
                Ok(())
            },
        )
    } else {
        forms::secret_field(
            app,
            cx,
            "stream-key",
            "Stream key",
            state.masked_key(),
            platform_key.clone(),
            platform.key_placeholder(),
            |this, value| {
                let index = this.streaming.platform.index();
                this.streaming.keys[index] = value.to_owned();
                this.streaming.connection_result = None;
            },
        )
    };
    let key_action_row = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .justify_end()
        .w_full()
        .child(components::btn(
            "stream-key-toggle",
            if show_key { "Hide" } else { "Show" },
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.streaming.show_key = !this.streaming.show_key;
                cx.notify();
            }),
        ))
        .child(components::btn(
            "stream-key-copy",
            if state.copied.as_deref() == Some("key") {
                "Copied"
            } else {
                "Copy"
            },
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                let index = this.streaming.platform.index();
                let key = this.streaming.keys[index].clone();
                if !key.is_empty() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(key));
                    this.streaming.copied = Some("key".to_owned());
                    cx.notify();
                }
            }),
        ));

    let tabs = components::toggle_group(
        StreamingPlatform::ALL
            .iter()
            .map(|candidate| {
                let value = *candidate;
                components::choice(
                    format!("stream-platform-{}", value.name()),
                    value.name(),
                    platform == value,
                    cx.listener(move |this, _, _, cx| {
                        this.streaming.platform = value;
                        this.streaming.show_key = false;
                        this.streaming.connection_result = None;
                        this.persist_stream_setup();
                        cx.notify();
                    }),
                )
            })
            .collect(),
    );

    let endpoint_display = state.endpoint(show_key);
    let endpoint_row = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .w_full()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(components::field_label("RTMP endpoint"))
                .child(components::btn(
                    "stream-endpoint-copy",
                    if state.copied.as_deref() == Some("rtmp") {
                        "Copied"
                    } else {
                        "Copy"
                    },
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        let endpoint = this.streaming.endpoint(false);
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(endpoint));
                        this.streaming.copied = Some("rtmp".to_owned());
                        cx.notify();
                    }),
                )),
        )
        .child(
            div()
                .w_full()
                .px(px(9.))
                .py(px(7.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(t::border()))
                .bg(rgb(t::bg()))
                .font_family("DejaVu Sans Mono")
                .text_size(px(t::TEXT_2XS))
                .text_color(rgb(t::muted_fg()))
                .child(endpoint_display),
        )
        .child(components::meta(
            "Read-only. The stream key is appended to this address.",
        ));

    let destination_card = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .p(px(t::GAP_3))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .border_1()
        .border_color(rgb(t::border()))
        .child(components::field_label("Destination"))
        .child(components::meta(platform.key_help()))
        .child(tabs)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .w_full()
                .child(key_control)
                .child(key_action_row),
        )
        .child(endpoint_row)
        .child(forms::text_field(
            app,
            cx,
            "stream-custom-rtmp",
            "Custom server",
            &custom_rtmp,
            "rtmp://your-server/live",
            |this, value| {
                let index = this.streaming.platform.index();
                this.streaming.custom_rtmp[index] = value.to_owned();
            },
            |this, _, _| {
                this.persist_stream_setup();
                Ok(())
            },
        ))
        .child(components::meta(format!(
            "Leave blank to use the {} default.",
            platform.name()
        )))
        .child(components::meta(format!(
            "Where to find the stream key: {}",
            platform.docs_url()
        )));

    // ---- Encoding card ----------------------------------------------------
    let quality_options = QUALITY_OPTIONS
        .iter()
        .enumerate()
        .map(|(quality_index, option)| (option.label.to_owned(), quality_index))
        .collect::<Vec<_>>();
    let audio_source = match audio.source {
        broadcast_core::audio::AudioSourceSetting::Silent => "Silent",
        _ if audio.muted => "Muted",
        broadcast_core::audio::AudioSourceSetting::Device => "device",
        broadcast_core::audio::AudioSourceSetting::Program => "program",
        broadcast_core::audio::AudioSourceSetting::Mix => "mix",
    };
    let encoding_card = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .p(px(t::GAP_3))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .border_1()
        .border_color(rgb(t::border()))
        .child(components::field_label("Encoding"))
        .child(forms::select_field(
            app,
            cx,
            "stream-quality",
            "Quality",
            quality.label.to_owned(),
            quality_options,
            state.quality[index],
            |this, value| {
                let index = this.streaming.platform.index();
                this.streaming.quality[index] = value;
                this.persist_stream_setup();
            },
        ))
        .child(components::meta("Higher presets need more upload bandwidth."))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .w_full()
                .child(components::field_label("Output"))
                .child(
                    div()
                        .w_full()
                        .px(px(9.))
                        .py(px(7.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(t::border()))
                        .bg(rgb(t::bg()))
                        .font_family("DejaVu Sans Mono")
                        .text_size(px(t::TEXT_2XS))
                        .text_color(rgb(t::muted_fg()))
                        .child(format!(
                            "{} · {} fps · {} kbps",
                            quality.resolution, quality.fps, quality.bitrate_kbps
                        )),
                )
                .child(components::meta(
                    "Captured from the live Broadcast Scene canvas.",
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .w_full()
                .child(components::field_label("Input & Output"))
                .child(
                    div()
                        .w_full()
                        .px(px(9.))
                        .py(px(7.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(t::border()))
                        .bg(rgb(t::bg()))
                        .font_family("DejaVu Sans Mono")
                        .text_size(px(t::TEXT_2XS))
                        .text_color(rgb(t::muted_fg()))
                        .child(format!(
                            "native-ffmpeg · {} · Audio: {audio_source}",
                            output_settings.encoder.id()
                        )),
                )
                .child(components::meta(
                    "Audio input, monitor output, streaming engine and encoder are configured in Settings → Input & Output.",
                )),
        );

    // ---- Connection result + log -----------------------------------------
    let mut connection_row = div().flex().flex_col().gap(px(4.)).w_full();
    if let Some((ok, message)) = &state.connection_result {
        connection_row = connection_row.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(t::TEXT_2XS))
                .font_weight(t::WEIGHT_MEDIUM)
                .text_color(rgb(if *ok { t::success() } else { t::live() }))
                .child(message.clone()),
        );
    }
    if !state.log.is_empty() {
        let mut log_card = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .w_full()
            .p(px(t::GAP_3))
            .rounded(px(4.))
            .bg(rgb(t::bg()))
            .border_1()
            .border_color(rgb(t::border()))
            .child(components::field_label("Log"));
        for line in state.log.iter().rev().take(8).rev() {
            let color = if line.starts_with('✅') {
                t::success()
            } else if line.starts_with('❌') {
                t::live()
            } else if line.starts_with('⚠') {
                t::warning()
            } else {
                t::muted_fg()
            };
            log_card = log_card.child(
                div()
                    .font_family("DejaVu Sans Mono")
                    .text_size(px(t::TEXT_2XS))
                    .text_color(rgb(color))
                    .child(line.clone()),
            );
        }
        connection_row = connection_row.child(log_card);
    }

    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(status_strip)
        .child(scene_card)
        .child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(t::GAP_3))
                .w_full()
                .child(div().flex_1().min_w_0().child(destination_card))
                .child(div().flex_1().min_w_0().child(encoding_card)),
        )
        .child(connection_row);

    // ---- Footer -----------------------------------------------------------
    let footer = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_3))
        .w_full()
        .child(
            components::meta(
                "Streams the active Broadcast Scene via the native Rust FFmpeg Broadcast Engine.",
            ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(components::btn(
                    "stream-test",
                    "Test connection",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.streaming_test_connection();
                        cx.notify();
                    }),
                ))
                .when(this_platform_live, |el| {
                    el.child(components::btn(
                        "stream-stop",
                        "Stop stream",
                        BtnKind::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.streaming_stop();
                            cx.notify();
                        }),
                    ))
                })
                .when(!this_platform_live, |el| {
                    el.child(components::btn(
                        "stream-go-live",
                        if other_platform_live {
                            "Go live"
                        } else {
                            "Go live"
                        },
                        if other_platform_live {
                            BtnKind::Secondary
                        } else {
                            BtnKind::Primary
                        },
                        cx.listener(|this, _, _, cx| {
                            this.streaming_go_live();
                            cx.notify();
                        }),
                    ))
                }),
        );

    crate::ui::phase3::modal_overlay(
        app,
        cx,
        "streaming",
        "Broadcast & Streaming Setup",
        "Stream or record the live Broadcast Scene canvas over RTMP using the native Rust broadcast engine.",
        820.0,
        |app| app.streaming.open = false,
        body,
        Some(footer.into_any_element()),
    )
}

fn format_elapsed_clock(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    format!("{hours:02}:{minutes:02}:{secs:02}")
}

fn capability_summary(
    capabilities: &broadcast_core::broadcast_engine::EncoderCapabilities,
) -> String {
    let available = capabilities
        .video_encoders
        .iter()
        .filter(|encoder| encoder.available)
        .map(|encoder| encoder.kind.id().to_owned())
        .collect::<Vec<_>>();
    if available.is_empty() {
        "Ready".to_owned()
    } else {
        available.join(", ")
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_and_persisted_state_never_store_stream_keys() {
        let mut state = StreamingSetupState::default();
        state.platform = StreamingPlatform::YouTube;
        state.keys[0] = "secret-youtube-key-1234".to_owned();
        state.custom_rtmp[0] = "rtmp://ingest.example/live".to_owned();
        state.quality[0] = 2;
        assert_eq!(
            state.endpoint(false),
            "rtmp://ingest.example/live/••••1234"
        );
        assert_eq!(
            state.endpoint(true),
            "rtmp://ingest.example/live/secret-youtube-key-1234"
        );
        let json = state.persist_json();
        assert!(!json.contains("secret-youtube-key"));
        let mut unsafe_state = state.clone();
        unsafe_state.custom_rtmp[0] = "rtmp://user:pass@ingest.example/live?token=abc".to_owned();
        let unsafe_json = unsafe_state.persist_json();
        assert!(!unsafe_json.contains("pass"));
        assert!(!unsafe_json.contains("token"));
        assert!(!unsafe_json.contains("ingest.example"));
        let mut metadata = std::collections::BTreeMap::new();
        metadata.insert(STREAM_SETUP_KEY.to_owned(), json);
        let restored = StreamingSetupState::from_metadata(&metadata);
        assert!(restored.current_key().is_empty());
        assert_eq!(restored.current_custom_rtmp(), "rtmp://ingest.example/live");
        assert_eq!(restored.quality[0], 2);
        assert_eq!(restored.platform, StreamingPlatform::YouTube);
    }

    #[test]
    fn endpoint_validation_rejects_credentials_and_unknown_schemes() {
        assert!(test_endpoint_reachable("http://example.com/live").is_err());
        assert!(test_endpoint_reachable("rtmp://user:pass@example.com/live").is_err());
        assert!(test_endpoint_reachable("not-a-url").is_err());
    }

    #[test]
    fn platform_defaults_match_electron_presets() {
        assert_eq!(StreamingPlatform::YouTube.rtmp_base(), "rtmp://a.rtmp.youtube.com/live2");
        assert_eq!(StreamingPlatform::Twitch.rtmp_base(), "rtmp://live.twitch.tv/live");
        assert_eq!(
            StreamingPlatform::Facebook.rtmp_base(),
            "rtmps://live-api-s.facebook.com:443/rtmp"
        );
        assert_eq!(QUALITY_OPTIONS.len(), 5);
        assert_eq!(QUALITY_OPTIONS[1].label, "1080p 30fps");
        assert_eq!(QUALITY_OPTIONS[4].resolution, "854x480");
    }
}
