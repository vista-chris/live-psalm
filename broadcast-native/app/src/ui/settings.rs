//! Electron-style Settings dialog with the original seven sections.
//!
//! The Input & Output section mirrors `SettingsModal.tsx`: audio input source /
//! device / gain / mute / programme gain / A/V delay, monitor output, and the
//! stream engine / video encoder settings. Values flow through the
//! authoritative broadcast core and non-secret preferences persist in durable
//! application metadata.

use app_state::AppSnapshot;
use broadcast_core::audio::AudioSourceSetting;
use broadcast_core::config::EncoderKind;
use broadcast_core::scene::model::{MAX_TRANSITION_MS, MIN_TRANSITION_MS, TransitionKind};
use broadcast_core::studio::ProgrammeSource;
use gpui::{AnyElement, Context, div, prelude::*, px, rgb, rgba};

use crate::app::BroadcastApp;
use crate::ui::components::{self, BtnKind, Tone};
use crate::ui::forms;
use crate::ui::theme as t;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Profile,
    Projection,
    InputOutput,
    BibleLibrary,
    NdiNetwork,
    Hotkeys,
    SystemBackup,
}

impl SettingsTab {
    pub const ALL: [Self; 7] = [
        Self::Profile,
        Self::Projection,
        Self::InputOutput,
        Self::BibleLibrary,
        Self::NdiNetwork,
        Self::Hotkeys,
        Self::SystemBackup,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Profile => "Church profile",
            Self::Projection => "Display and transitions",
            Self::InputOutput => "Input & Output",
            Self::BibleLibrary => "Bible and library",
            Self::NdiNetwork => "NDI and network",
            Self::Hotkeys => "Hotkeys",
            Self::SystemBackup => "System and backup",
        }
    }
}

fn group(title: &str, description: &str, children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_2))
        .w_full()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_SEMIBOLD)
                        .text_color(rgb(t::fg()))
                        .child(title.to_owned()),
                )
                .when(!description.is_empty(), |el| {
                    el.child(components::meta(description.to_owned()))
                }),
        )
        .children(children)
        .into_any_element()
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

pub fn render(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let active = app.settings_tab;
    let nav = SettingsTab::ALL
        .iter()
        .map(|tab| {
            let tab = *tab;
            let selected = active == tab;
            div()
                .id(format!("settings-tab-{}", tab.label()))
                .flex()
                .items_center()
                .w_full()
                .h(px(32.))
                .px(px(10.))
                .rounded(px(4.))
                .cursor_pointer()
                .text_size(px(t::TEXT_XS))
                .when(selected, |el| {
                    el.bg(rgb(t::accent()))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .text_color(rgb(t::fg()))
                })
                .when(!selected, |el| {
                    el.text_color(rgb(t::muted_fg()))
                        .hover(|s| s.bg(rgb(t::accent_hover())).text_color(rgb(t::fg())))
                })
                .child(tab.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings_tab = tab;
                    this.open_select = None;
                    this.edit = None;
                    cx.notify();
                }))
                .into_any_element()
        })
        .collect::<Vec<_>>();

    let content: AnyElement = match active {
        SettingsTab::Profile => render_profile(app, cx, snapshot),
        SettingsTab::Projection => render_projection(app, cx, snapshot),
        SettingsTab::InputOutput => render_input_output(app, cx),
        SettingsTab::BibleLibrary => render_bible_library(app, cx, snapshot),
        SettingsTab::NdiNetwork => render_ndi_network(app, cx, snapshot),
        SettingsTab::Hotkeys => render_hotkeys(),
        SettingsTab::SystemBackup => render_system(app, cx, snapshot),
    };

    let card = div()
        .id("settings-card")
        .flex()
        .flex_col()
        .w(px(860.))
        .max_h(px(680.))
        .rounded(px(6.))
        .bg(rgb(t::card()))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .overflow_hidden()
        .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .child(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(2.))
                .px(px(t::GAP_4))
                .py(px(t::GAP_3))
                .border_b_1()
                .border_color(rgb(t::border()))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(t::WEIGHT_SEMIBOLD)
                        .text_color(rgb(t::fg()))
                        .child("Settings"),
                )
                .child(components::meta(
                    "Displays, transitions, network outputs, Bible sources and backups.",
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .w(px(184.))
                        .gap(px(2.))
                        .p(px(t::GAP_2))
                        .border_r_1()
                        .border_color(rgb(t::border()))
                        .children(nav),
                )
                .child(
                    div()
                        .id("settings-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(t::GAP_4))
                        .p(px(t::GAP_4))
                        .overflow_y_scroll()
                        .child(content),
                ),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .px(px(t::GAP_4))
                .py(px(t::GAP_3))
                .border_t_1()
                .border_color(rgb(t::border()))
                .child(components::btn(
                    "settings-close",
                    "Close",
                    BtnKind::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.settings_open = false;
                        this.open_select = None;
                        this.edit = None;
                        cx.notify();
                    }),
                )),
        );

    div()
        .id("settings-overlay")
        .absolute()
        .left(px(0.))
        .top(px(0.))
        .w_full()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x000000a6))
        .occlude()
        .on_click(cx.listener(|this, _, _, cx| {
            this.settings_open = false;
            this.open_select = None;
            this.edit = None;
            cx.notify();
        }))
        .child(card)
        .into_any_element()
}

fn separator() -> AnyElement {
    components::divider()
}

fn render_profile(
    _app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let (name, tagline, logo) = crate::ui::phase3::read_church_profile(&snapshot.metadata);
    let announcements = crate::ui::phase3::read_announcements(&snapshot.metadata).len();
    let mut logo_block = div().flex().items_center().gap(px(t::GAP_3));
    if logo.trim().is_empty() {
        logo_block = logo_block.child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(64.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(t::border()))
                .text_size(px(t::TEXT_2XS))
                .text_color(rgb(t::muted_fg()))
                .child("No logo"),
        );
    } else {
        logo_block = logo_block.child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(64.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(t::border()))
                .text_size(px(t::TEXT_2XS))
                .text_color(rgb(t::fg()))
                .child(logo.clone()),
        );
    }
    logo_block = logo_block.child(
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .min_w_0()
            .child(
                div()
                    .text_size(px(t::TEXT_SM))
                    .font_weight(t::WEIGHT_MEDIUM)
                    .text_color(rgb(t::fg()))
                    .child(name.clone()),
            )
            .child(components::meta(tagline.clone()))
            .child(components::btn(
                "settings-edit-profile",
                "Edit profile",
                BtnKind::Secondary,
                cx.listener(move |this, _, _, cx| {
                    let (name, tagline, logo) =
                        crate::ui::phase3::read_church_profile(&this.metadata_snapshot());
                    this.settings_open = false;
                    this.phase3.close_all();
                    this.phase3.profile_name = name;
                    this.phase3.profile_tagline = tagline;
                    this.phase3.profile_logo = logo;
                    this.phase3.profile_open = true;
                    cx.notify();
                }),
            )),
    );

    let projector_row = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_2))
        .flex_wrap()
        .child(components::meta(
            "Native audience, stage, LED and multiview windows read the shared raw Programme feed.",
        ))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(components::btn(
                    "settings-open-audience",
                    "Open audience window",
                    BtnKind::Secondary,
                    cx.listener(|this, _, _, cx| {
                        let mode = crate::ui::output_window::OutputWindowMode::Audience;
                        if this.output_window_open(mode) {
                            this.set_ok("Audience output window is already open.");
                        } else {
                            this.open_output_window(mode, cx);
                        }
                        cx.notify();
                    }),
                ))
                .child(components::btn(
                    "settings-projector-close",
                    "Close output windows",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        let handles = std::mem::take(&mut this.output_windows);
                        for (_, handle) in handles {
                            let _ = handle.update(cx, |_, window, _| window.remove_window());
                        }
                        this.set_ok("Closed native output windows.");
                        cx.notify();
                    }),
                )),
        );

    div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_4))
        .w_full()
        .child(group(
            "Church identity",
            "",
            vec![
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .w_full()
                    .child(components::field_label("Church name"))
                    .child(
                        div()
                            .w_full()
                            .px(px(9.))
                            .py(px(7.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(t::border()))
                            .bg(rgb(t::bg()))
                            .text_size(px(t::TEXT_SM))
                            .text_color(rgb(t::fg()))
                            .child(name),
                    )
                    .into_any_element(),
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .w_full()
                    .child(components::field_label("Tagline"))
                    .child(
                        div()
                            .w_full()
                            .px(px(9.))
                            .py(px(7.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(t::border()))
                            .bg(rgb(t::bg()))
                            .text_size(px(t::TEXT_SM))
                            .text_color(rgb(t::fg()))
                            .child(tagline),
                    )
                    .into_any_element(),
                components::meta(format!(
                    "{announcements} ticker announcement(s) · profile stored in durable metadata."
                )),
            ],
        ))
        .child(separator())
        .child(group(
            "Native program projector (experimental)",
            "OBS-style native output windows share the compositor's raw RGBA Programme frame instead of a browser renderer. Double-click any output window to toggle fullscreen.",
            vec![projector_row.into_any_element()],
        ))
        .child(separator())
        .child(group(
            "Logo",
            "Used on the logo screen, welcome slides and lower thirds.",
            vec![logo_block.into_any_element()],
        ))
        .into_any_element()
}

fn render_projection(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let is_light = snapshot.settings.theme == app_config::ThemePreference::Light;
    let appearance = components::toggle_group(vec![
        components::choice(
            "settings-theme-dark",
            "Dark",
            !is_light,
            cx.listener(|this, _, _, cx| {
                this.dispatch_command(app_commands::AppCommand::SetTheme {
                    theme: app_config::ThemePreference::Dark,
                });
                cx.notify();
            }),
        ),
        components::choice(
            "settings-theme-light",
            "Light",
            is_light,
            cx.listener(|this, _, _, cx| {
                this.dispatch_command(app_commands::AppCommand::SetTheme {
                    theme: app_config::ThemePreference::Light,
                });
                cx.notify();
            }),
        ),
    ]);
    let display_count = snapshot.content.outputs.displays.len();
    let mut display_rows = Vec::new();
    for display in &snapshot.content.outputs.displays {
        display_rows.push(
            components::meta(format!(
                "{} · {}×{} · {}",
                display.name,
                display.width,
                display.height,
                if display.primary { "primary" } else { "secondary" }
            ))
            .into_any_element(),
        );
    }
    let gpui_displays = cx.displays();
    let display_options: Vec<(String, usize)> = if gpui_displays.is_empty() {
        vec![("Primary display".to_string(), 0usize)]
    } else {
        gpui_displays
            .iter()
            .enumerate()
            .map(|(index, display)| {
                let bounds = display.visible_bounds();
                (
                    format!(
                        "Display {} · {:.0}×{:.0}",
                        index + 1,
                        bounds.size.width.as_f32(),
                        bounds.size.height.as_f32()
                    ),
                    index,
                )
            })
            .collect()
    };
    let selected_display = app.output_display.min(display_options.len().saturating_sub(1));
    let display_display = display_options
        .iter()
        .find(|(_, index)| *index == selected_display)
        .map(|(label, _)| label.clone())
        .unwrap_or_else(|| "Primary display".into());
    let display_picker = forms::select_field(
        app,
        cx,
        "settings-output-display",
        "New output-window display",
        display_display,
        display_options,
        selected_display,
        |app, index| app.set_output_display(index),
    );
    let outputs = [
        (
            crate::ui::output_window::OutputWindowMode::Audience,
            "Audience output",
        ),
        (
            crate::ui::output_window::OutputWindowMode::Stage,
            "Stage monitor",
        ),
        (
            crate::ui::output_window::OutputWindowMode::LedWall,
            "LED wall",
        ),
        (
            crate::ui::output_window::OutputWindowMode::Multiview,
            "Multiview",
        ),
    ];
    let mut mapping_rows = Vec::new();
    for (mode, label) in outputs {
        let open = app.output_window_open(mode);
        mapping_rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(t::GAP_3))
                .w_full()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(t::TEXT_XS))
                                .font_weight(t::WEIGHT_MEDIUM)
                                .text_color(rgb(t::fg()))
                                .child(label),
                        )
                        .child(components::meta(format!(
                            "{} · {}",
                            mode.menu_meta(),
                            if open { "open" } else { "closed" }
                        ))),
                )
                .child(components::btn(
                    format!("settings-output-{}", mode.app_id()),
                    if open { "Close" } else { "Open" },
                    BtnKind::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        this.toggle_output_window(mode, cx);
                        cx.notify();
                    }),
                ))
                .into_any_element(),
        );
    }

    let transition = app.core.transition_settings().clone();
    let transition_options = TransitionKind::ALL
        .iter()
        .map(|kind| (kind.label().to_owned(), *kind))
        .collect::<Vec<_>>();
    let transition_kind = forms::select_field(
        app,
        cx,
        "settings-transition-kind",
        "Default transition",
        transition.kind.label().to_owned(),
        transition_options,
        transition.kind,
        |this, kind| this.set_transition_kind(kind),
    );
    let transition_duration = forms::slider_field(
        cx,
        "settings-transition-duration",
        "Duration",
        transition.duration_ms as f32,
        MIN_TRANSITION_MS as f32,
        MAX_TRANSITION_MS as f32,
        50.0,
        format!("{} ms", transition.duration_ms),
        320.0,
        |this, value| this.set_transition_duration_ms(value.round() as u32),
    );

    div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_4))
        .w_full()
        .child(group(
            "Appearance",
            "Lock the console to the dark graphite or light palette.",
            vec![appearance],
        ))
        .child(separator())
        .child(group(
            "Displays",
            "Where each output window opens.",
            vec![
                components::meta(if display_count == 0 {
                    "No displays detected yet.".to_owned()
                } else {
                    format!(
                        "{display_count} display{} detected.",
                        if display_count == 1 { "" } else { "s" }
                    )
                }),
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .children(display_rows)
                    .into_any_element(),
            ],
        ))
        .child(separator())
        .child(group(
            "Output mapping",
            "Choose the display used for newly opened output windows; existing windows move with the OS on display hotplug and double-click toggles fullscreen.",
            vec![
                display_picker,
                div()
                    .flex()
                    .flex_col()
                    .gap(px(t::GAP_2))
                    .children(mapping_rows)
                    .into_any_element(),
            ],
        ))
        .child(separator())
        .child(group(
            "Slide transitions",
            "Used for live slide and scene changes unless a slide overrides it.",
            vec![
                transition_kind,
                transition_duration,
                components::meta(format!(
                    "Active Programme source · {}",
                    match app.core.programme_source() {
                        ProgrammeSource::Studio => "Studio",
                        ProgrammeSource::Scene => "Scene",
                    }
                )),
            ],
        ))
        .into_any_element()
}

fn source_label(source: AudioSourceSetting) -> &'static str {
    match source {
        AudioSourceSetting::Mix => "Microphone + programme audio",
        AudioSourceSetting::Device => "Microphone / line only",
        AudioSourceSetting::Program => "Programme audio only",
        AudioSourceSetting::Silent => "Silent",
    }
}

fn render_input_output(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
) -> AnyElement {
    let audio = app.core.audio_config().clone();
    let monitor = app.core.audio_monitor_settings().clone();
    let settings = app.core.output_settings().clone();
    let catalog = app.core.media_device_catalog().clone();
    let capabilities = app.core.broadcast_snapshot().capabilities.clone();
    let levels = app.core.programme_mix_levels();

    let source_options = vec![
        (source_label(AudioSourceSetting::Mix).to_owned(), AudioSourceSetting::Mix),
        (source_label(AudioSourceSetting::Device).to_owned(), AudioSourceSetting::Device),
        (source_label(AudioSourceSetting::Program).to_owned(), AudioSourceSetting::Program),
        (source_label(AudioSourceSetting::Silent).to_owned(), AudioSourceSetting::Silent),
    ];
    let source_hint = match audio.source {
        AudioSourceSetting::Mix => "Mixes the selected microphone/line with the active Broadcast Scene’s media/NDI audio.",
        AudioSourceSetting::Program => "Uses the active Broadcast Scene’s media/NDI audio. Use a loopback device to send desktop audio to the stream.",
        AudioSourceSetting::Silent => "The stream carries no audio.",
        AudioSourceSetting::Device => "Meters the selected microphone/line input and sends it to the stream.",
    };
    let input_options = {
        let mut options = vec![("System default".to_owned(), String::new())];
        for device in &catalog.audio_inputs {
            options.push((device.name.clone(), device.id.clone()));
        }
        options
    };
    let input_device_field = if matches!(
        audio.source,
        AudioSourceSetting::Device | AudioSourceSetting::Mix
    ) {
        Some(forms::select_field(
            app,
            cx,
            "settings-audio-input",
            "Input device",
            catalog
                .input_device(&audio.device_id)
                .map(|device| device.name.clone())
                .unwrap_or_else(|| "System default".to_owned()),
            input_options,
            audio.device_id.clone(),
            |this, value| this.select_audio_input_device(&value),
        ))
    } else {
        None
    };

    let mut left_col = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .flex_1()
        .min_w_0()
        .child(forms::select_field(
            app,
            cx,
            "settings-audio-source",
            "Source",
            source_label(audio.source).to_owned(),
            source_options,
            audio.source,
            |this, value| this.set_audio_source(value),
        ));
    if let Some(input_device_field) = input_device_field {
        left_col = left_col.child(input_device_field);
    }
    left_col = left_col
        .child(components::meta(source_hint))
        .child(components::meta(if catalog.audio_inputs.is_empty() {
            "No audio inputs detected yet. Connect a device and refresh to list inputs.".to_owned()
        } else {
            format!(
                "{} input device(s) detected from the operating system.",
                catalog.audio_inputs.len()
            )
        }));

    let mut right_col = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .flex_1()
        .min_w_0();
    if matches!(
        audio.source,
        AudioSourceSetting::Device | AudioSourceSetting::Mix
    ) {
        right_col = right_col
            .child(forms::slider_field(
                cx,
                "settings-mic-gain",
                "Microphone gain",
                audio.gain * 100.0,
                0.0,
                200.0,
                5.0,
                format!("{}%", (audio.gain * 100.0).round()),
                300.0,
                |this, value| this.set_microphone_gain(value / 100.0),
            ))
            .child(forms::switch_field(
                cx,
                "settings-mic-mute",
                "Mute microphone",
                audio.muted,
                Some("Sends microphone silence while other mixer channels keep running."),
                |this, muted| this.set_microphone_muted(muted),
            ));
    }
    if matches!(
        audio.source,
        AudioSourceSetting::Program | AudioSourceSetting::Mix
    ) {
        right_col = right_col
            .child(forms::slider_field(
                cx,
                "settings-programme-gain",
                "Programme audio gain",
                audio.scene_gain * 100.0,
                0.0,
                200.0,
                5.0,
                format!("{}%", (audio.scene_gain * 100.0).round()),
                300.0,
                |this, value| this.set_scene_gain(value / 100.0),
            ))
            .child(forms::switch_field(
                cx,
                "settings-programme-mute",
                "Mute programme audio",
                audio.scene_muted,
                Some("Sends programme silence while other mixer channels keep running."),
                |this, muted| this.set_scene_muted(muted),
            ));
    }
    right_col = right_col
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .w_full()
                .child(components::field_label("Input level"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(t::GAP_2))
                        .text_size(px(t::TEXT_2XS))
                        .text_color(rgb(t::muted_fg()))
                        .child(format!(
                            "Mic {:.0}% · Programme {:.0}% · {} channel(s)",
                            levels.microphone_level * 100.0,
                            levels.scene_mix_level * 100.0,
                            levels.active_channel_count
                        )),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .w_full()
                .child(components::field_label("Sync offset"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(components::btn(
                            "settings-delay-dec",
                            "−",
                            BtnKind::Secondary,
                            cx.listener(|this, _, _, cx| {
                                let next = this.core.audio_config().delay_ms.saturating_sub(10);
                                this.set_audio_delay(next);
                                cx.notify();
                            }),
                        ))
                        .child(components::btn(
                            "settings-delay-inc",
                            "+",
                            BtnKind::Secondary,
                            cx.listener(|this, _, _, cx| {
                                let next = (this.core.audio_config().delay_ms + 10).min(5000);
                                this.set_audio_delay(next);
                                cx.notify();
                            }),
                        ))
                        .child(
                            div()
                                .font_family("DejaVu Sans Mono")
                                .text_size(px(t::TEXT_SM))
                                .text_color(rgb(t::fg()))
                                .child(format!("{} ms", audio.delay_ms)),
                        ),
                )
                .child(components::meta(
                    "Delays streamed audio against video, in milliseconds. Applies to the native encoder.",
                )),
        );

    let audio_input_group = group(
        "Audio input",
        "Select the microphone or line input fed into the stream and audio meter.",
        vec![row2(left_col.into_any_element(), right_col.into_any_element())],
    );

    let monitor_children = {
        let mut children = vec![forms::switch_field(
            cx,
            "settings-monitor-enabled",
            "Monitor audio",
            monitor.enabled,
            Some("Route live input audio to headphones or a studio monitor."),
            |this, _| this.toggle_audio_monitor(),
        )];
        if monitor.enabled {
            let output_options = {
                let mut options = vec![("System default".to_owned(), String::new())];
                for device in &catalog.audio_outputs {
                    options.push((device.name.clone(), device.id.clone()));
                }
                options
            };
            let device_display = catalog
                .output_device(&monitor.device_id)
                .map(|device| device.name.clone())
                .unwrap_or_else(|| "System default".to_owned());
            children.push(row2(
                forms::select_field(
                    app,
                    cx,
                    "settings-monitor-device",
                    "Output device",
                    device_display,
                    output_options,
                    monitor.device_id.clone(),
                    |this, value| this.select_audio_monitor_device(&value),
                ),
                forms::slider_field(
                    cx,
                    "settings-monitor-volume",
                    "Monitor volume",
                    monitor.volume * 100.0,
                    0.0,
                    100.0,
                    5.0,
                    format!("{}%", (monitor.volume * 100.0).round()),
                    300.0,
                    |this, value| this.set_audio_monitor_volume(value / 100.0),
                ),
            ));
        } else {
            children.push(
                components::meta("Where monitoring is played. Enable monitor audio to choose a device.")
                    .into_any_element(),
            );
        }
        children
    };
    let monitor_group = group(
        "Audio output (monitor)",
        "Plays the selected audio input on a local output device for confidence.",
        monitor_children,
    );

    let encoder_options = EncoderKind::ALL
        .iter()
        .map(|encoder| (encoder.label().to_owned(), *encoder))
        .collect::<Vec<_>>();
    let capability_hint = match &capabilities {
        Some(capabilities) => {
            let available = capabilities
                .video_encoders
                .iter()
                .filter(|encoder| encoder.available)
                .map(|encoder| encoder.kind.label().to_owned())
                .collect::<Vec<_>>();
            if let Some(error) = &capabilities.error {
                format!("FFmpeg probe: {error}")
            } else if available.is_empty() {
                "FFmpeg probed; no hardware encoders available, using x264 (CPU, safest).".to_owned()
            } else {
                format!("Detected encoders: {}", available.join(", "))
            }
        }
        None => "FFmpeg probes supported encoders when streaming starts and only lists encoders that initialise on this machine.".to_owned(),
    };
    let stream_children = vec![
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .w_full()
            .child(components::field_label("Engine"))
            .child(
                div()
                    .w_full()
                    .px(px(9.))
                    .py(px(7.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(t::border()))
                    .bg(rgb(t::bg()))
                    .text_size(px(t::TEXT_SM))
                    .text_color(rgb(t::fg()))
                    .child("Native Rust FFmpeg Engine (supervised H.264/AAC, CBR telemetry)"),
            )
            .child(components::meta(
                "Native Rust FFmpeg uses supervised encoder/muxer processes, hardware encoder probing and FLV fan-out. SRT remains an explicit Phase 5 transport label.",
            ))
            .into_any_element(),
        forms::select_field(
            app,
            cx,
            "settings-stream-encoder",
            "Video encoder",
            settings.encoder.label().to_owned(),
            encoder_options,
            settings.encoder,
            |this, encoder| this.set_output_encoder(encoder),
        ),
        components::meta(capability_hint),
    ];
    let stream_group = group(
        "Stream output & encoder",
        "Configure the video pipeline and hardware encoder used for streaming and recording.",
        stream_children,
    );

    div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_4))
        .w_full()
        .child(audio_input_group)
        .child(separator())
        .child(monitor_group)
        .child(separator())
        .child(stream_group)
        .into_any_element()
}

fn render_bible_library(
    _app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let installed = snapshot.content.bible.translations.len();
    let catalogue = content::bible_catalog().len();
    let media = crate::ui::phase3::read_legacy_media_index(&snapshot.metadata).len();
    let fonts = crate::ui::phase3::read_legacy_font_index(&snapshot.metadata).len();
    div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_4))
        .w_full()
        .child(group(
            "Bible translations",
            "Only public-domain texts are bundled; licensed and custom translations stay local.",
            vec![
                components::meta(format!(
                    "{installed} translation(s) installed · {catalogue} catalogue entries"
                )),
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(components::btn(
                        "settings-bible-manager",
                        "Bible translations",
                        BtnKind::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.settings_open = false;
                            this.phase3.close_all();
                            this.phase3.bible_manager_open = true;
                            cx.notify();
                        }),
                    ))
                    .child(components::btn(
                        "settings-slide-settings",
                        "Slide settings",
                        BtnKind::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.settings_open = false;
                            this.phase3.close_all();
                            this.phase3.slide_settings_open = true;
                            cx.notify();
                        }),
                    ))
                    .into_any_element(),
            ],
        ))
        .child(separator())
        .child(group(
            "Libraries",
            "Imported media and custom fonts remain available offline.",
            vec![
                components::meta(format!(
                    "{media} imported media asset(s) · {fonts} custom font(s)"
                )),
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(components::btn(
                        "settings-service-manager",
                        "Service manager",
                        BtnKind::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.settings_open = false;
                            this.phase3.close_all();
                            this.phase3.service_manager_open = true;
                            cx.notify();
                        }),
                    ))
                    .child(components::btn(
                        "settings-open-slides-tab",
                        "Open slides library",
                        BtnKind::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.settings_open = false;
                            this.library_tab = crate::ui::shell::LibraryTab::Slides;
                            cx.notify();
                        }),
                    ))
                    .into_any_element(),
            ],
        ))
        .into_any_element()
}

fn render_ndi_network(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_4))
        .w_full()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_SEMIBOLD)
                        .text_color(rgb(t::fg()))
                        .child("NDI and network"),
                )
                .child(components::meta(format!(
                    "Network server, display credentials, connected clients, NDI runtime and diagnostics · config: {}",
                    snapshot.config.path
                ))),
        )
        .child(crate::ui::network::render_panels(app, cx))
        .into_any_element()
}

fn render_hotkeys() -> AnyElement {
    let shortcuts = [
        ("Space / → / ↓", "Next slide and take it live"),
        ("← / ↑", "Previous slide and take it live"),
        ("Alt + ↑ / ↓", "Previous or next playlist item"),
        ("Enter", "Take the preview slide live"),
        ("1 – 9", "Jump to slide 1–9"),
        ("Ctrl + K", "Open search"),
        ("B", "Black screen"),
        ("L", "Logo screen"),
        ("F", "Freeze frame"),
        ("Esc", "Clear the text overlay"),
    ];
    let rows = shortcuts
        .iter()
        .map(|(keys, description)| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_3))
                .w_full()
                .child(
                    div()
                        .font_family("DejaVu Sans Mono")
                        .text_size(px(t::TEXT_XS))
                        .text_color(rgb(t::fg()))
                        .child(*keys),
                )
                .child(
                    div()
                        .flex_1()
                        .text_right()
                        .text_size(px(t::TEXT_XS))
                        .text_color(rgb(t::muted_fg()))
                        .child(*description),
                )
                .into_any_element()
        })
        .collect::<Vec<_>>();
    div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_2))
        .w_full()
        .child(group(
            "Keyboard shortcuts",
            "Operator shortcuts available from the main console.",
            rows,
        ))
        .into_any_element()
}

fn render_system(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let mut subsystems = Vec::new();
    for subsystem in &snapshot.subsystems {
        subsystems.push(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .py(px(4.))
                .border_b_1()
                .border_color(rgb(t::border()))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(t::TEXT_SM))
                                .font_weight(t::WEIGHT_MEDIUM)
                                .text_color(rgb(t::fg()))
                                .child(subsystem.name.clone()),
                        )
                        .child(components::meta(
                            subsystem
                                .detail
                                .clone()
                                .unwrap_or_else(|| subsystem.description.clone()),
                        )),
                )
                .child(components::badge(
                    format!("{:?}", subsystem.status),
                    Tone::Success,
                ))
                .into_any_element(),
        );
    }
    let _ = app;
    div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_4))
        .w_full()
        .child(group(
            "Application core",
            "",
            vec![
                components::meta(format!(
                    "Live Psalms {} · {} · revision {}",
                    snapshot.app_version,
                    snapshot.lifecycle.label(),
                    snapshot.revision
                )),
                components::meta(format!("Config: {}", snapshot.config.path)),
                components::meta(format!("Storage: {}", snapshot.storage.path)),
                components::meta(format!(
                    "Content: {} presentations · {} songs · {} services · {} Bible translations",
                    snapshot.content.presentations.len(),
                    snapshot.content.songs.len(),
                    snapshot.content.services.len(),
                    snapshot.content.bible.translations.len()
                )),
            ],
        ))
        .child(separator())
        .child(group(
            "Updates",
            "Offline-safe update check: reads LIVEPSALM_UPDATE_MANIFEST or update.json beside config.toml; never auto-downloads or executes.",
            vec![
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(t::GAP_3))
                    .w_full()
                    .child(components::meta(format!(
                        "Current version {} · manifest: {}",
                        snapshot.app_version,
                        crate::update::default_manifest_path(std::path::Path::new(
                            &snapshot.config.path
                        ))
                        .display()
                    )))
                    .child(components::btn(
                        "settings-check-updates",
                        "Check for updates",
                        BtnKind::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.check_for_updates();
                            cx.notify();
                        }),
                    ))
                    .into_any_element(),
                components::meta(
                    app.update_status
                        .clone()
                        .unwrap_or_else(|| "No update check has been run yet.".to_owned()),
                ),
            ],
        ))
        .child(separator())
        .child(group(
            "Subsystems",
            "",
            vec![div()
                .flex()
                .flex_col()
                .w_full()
                .children(subsystems)
                .into_any_element()],
        ))
        .child(separator())
        .child(group(
            "Startup warnings",
            "",
            if snapshot.warnings.is_empty() {
                vec![components::meta("No startup warnings.")]
            } else {
                snapshot
                    .warnings
                    .iter()
                    .map(|warning| {
                        components::meta(format!("{}: {}", warning.code, warning.message))
                    })
                    .collect()
            },
        ))
        .into_any_element()
}
