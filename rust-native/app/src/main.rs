//! Native Live Psalm broadcast workspace (GPUI operator app).
//!
//! Run `broadcast-native` to open the window, `--check` to exercise the
//! broadcast core headlessly without a display or GPU, or `--help` for usage.

mod app;
mod headless;
mod output_feed;
mod render_worker;
mod services;
mod ui;
mod update;

use gpui::{App, Bounds, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_platform::application;

use crate::app::BroadcastApp;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--help") | Some("-h") => {
            print_help();
        }
        Some("--import-legacy") => {
            let dry_run = args.iter().any(|argument| argument == "--dry-run");
            let json_output = args.iter().any(|argument| argument == "--json");
            let path = args.iter().skip(1).find(|argument| !argument.starts_with("--"));
            match path {
                Some(path) => {
                    if let Err(message) = run_legacy_import(path, dry_run, json_output) {
                        eprintln!("broadcast-native --import-legacy FAILED: {message}");
                        std::process::exit(1);
                    }
                }
                None => {
                    eprintln!(
                        "Usage: broadcast-native --import-legacy <path> [--dry-run] [--json]"
                    );
                    std::process::exit(2);
                }
            }
        }
        Some("--check-update") => {
            let path = args
                .iter()
                .skip(1)
                .find(|argument| !argument.starts_with("--"));
            let path = path.map(std::path::PathBuf::from).unwrap_or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|home| std::path::PathBuf::from(home).join(".config/live-psalm/update.json"))
                    .unwrap_or_else(|| std::path::PathBuf::from("update.json"))
            });
            match update::check_from_path(&path, env!("CARGO_PKG_VERSION")) {
                Ok(check) => println!("{}", check.summary()),
                Err(error) => {
                    eprintln!("broadcast-native --check-update FAILED: {error}");
                    std::process::exit(1);
                }
            }
        }
        Some("--check") => {
            if let Err(message) = headless::run_smoke() {
                eprintln!("broadcast-native --check FAILED: {message}");
                std::process::exit(1);
            }
            if let Err(message) = headless::run_core_smoke() {
                eprintln!("broadcast-native --check FAILED: {message}");
                std::process::exit(1);
            }
            println!(
                "broadcast-native --check OK: broadcast engine and typed core persistence smoke sequences passed"
            );
        }
        Some(other) => {
            eprintln!("Unknown argument '{other}'.\n");
            print_help();
            std::process::exit(2);
        }
        None => {
            run_gui();
        }
    }
}

fn print_help() {
    println!(
        "broadcast-native {} — native Live Psalms studio (GPUI + Rust)\n\n\
         USAGE:\n  \
           broadcast-native           Open the operator window (needs a display and GPU/software renderer)\n  \
           broadcast-native --check   Run the GPUI-independent broadcast core smoke sequence headlessly\n  \
           broadcast-native --check-update [manifest]  Compare app version with a local update manifest\n  \
           broadcast-native --help    Show this help\n\n\
         The GPUI window is a thin view over the `broadcast-core` crate. Phase 2's CPU\n\
         software compositor (tiny-skia/cosmic-text/image) remains the authoritative\n\
         Programme video output with independent Preview/Programme surfaces and six\n\
         transitions. Phase 3 adds a native Linux ALSA audio engine (capture, mixing,\n\
         gain/mute, modes, monitoring, real meters), V4L2 camera capture, local\n\
         ffmpeg video/audio file playback and a shared monotonic A/V media clock.\n\
         Phase 4 adds supervised system FFmpeg H.264/AAC encoding, shared-profile\n\
         fan-out, independent RTMP/RTMPS muxers with retry/reconnect isolation,\n\
         optional adaptive bitrate profile restarts and verified local MP4/MKV/FLV\n\
         recording. Phase 5 adds authenticated network display distribution\n\
         (audience, stage, LED over MJPEG/SSE), remote operator protocol v5,\n\
         mDNS discovery, real X11 display/window capture, headless-Chrome\n\
         browser sources and optional NDI 6 receive integration. Legacy\n\
         session/transport telemetry and SRT remain labelled mocks or deferred.",
        env!("CARGO_PKG_VERSION")
    );
}

fn run_gui() {
    application().run(|cx: &mut App| {
        cx.on_window_closed(|cx, _window_id| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1400.0), px(900.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1024.0), px(700.0))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("Live Psalms".into()),
                    ..Default::default()
                }),
                app_id: Some("live-psalms".to_owned()),
                ..Default::default()
            },
            |_, cx| cx.new(BroadcastApp::new),
        )
        .detach_and_log_err(cx);
        const INTER_FONT: &[u8] =
            include_bytes!("../../crates/render/assets/Inter-Variable.ttf");
        if let Err(error) = cx
            .text_system()
            .add_fonts(vec![std::borrow::Cow::Borrowed(INTER_FONT)])
        {
            eprintln!("warning: could not register bundled Inter font: {error}");
        }
        cx.refresh_windows();
        cx.activate(true);
    });
}


fn run_legacy_import(path: &str, dry_run: bool, json_output: bool) -> Result<(), String> {
    let platform = platform::current().map_err(|error| error.to_string())?;
    let directories = platform.directories().clone();
    directories.ensure_created().map_err(|error| error.to_string())?;
    let storage = storage::Storage::open(
        directories.data_dir.join("live-psalm.db"),
        directories.data_dir.join("backups"),
    )
    .map_err(|error| error.to_string())?;
    let options = legacy_import::LegacyImportOptions {
        dry_run,
        media_dir: Some(directories.data_dir.join("media").join("legacy")),
        fonts_dir: Some(directories.data_dir.join("fonts").join("legacy")),
    };
    let report = legacy_import::import_legacy_electron(
        std::path::Path::new(path),
        &storage,
        &options,
    )
    .map_err(|error| error.to_string())?;
    let mut applied_changes = Vec::new();
    if !dry_run {
        let store = app_config::ConfigStore::new(
            directories.config_dir.join(app_config::CONFIG_FILE_NAME),
        );
        let loaded = store.load().map_err(|error| error.to_string())?;
        let mut config = loaded.config;
        let changes = legacy_import::apply_config_hints(&report.config_hints, &mut config)
            .map_err(|error| error.to_string())?;
        if !changes.is_empty() {
            store.save(&config).map_err(|error| error.to_string())?;
            applied_changes = changes;
        }
    }
    if json_output {
        let mut output = serde_json::to_value(&report).map_err(|error| error.to_string())?;
        if let Some(object) = output.as_object_mut() {
            object.insert(
                "applied_config_changes".to_owned(),
                serde_json::json!(applied_changes),
            );
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&output).map_err(|error| error.to_string())?
        );
    } else {
        println!(
            "Legacy import {}: {} imported, {} updated, {} skipped, {} unsupported, {} corrupt (total {})",
            match report.status {
                legacy_import::LegacyImportStatus::DryRun => "dry-run",
                legacy_import::LegacyImportStatus::Completed => "completed",
                legacy_import::LegacyImportStatus::CompletedWithWarnings => "completed with warnings",
                legacy_import::LegacyImportStatus::Failed => "failed",
            },
            report.counts.imported,
            report.counts.updated,
            report.counts.skipped,
            report.counts.unsupported,
            report.counts.corrupt,
            report.counts.total
        );
        if let Some(run_id) = report.run_id {
            println!("Journal run: #{run_id} ({}resumed)", if report.resumed { "" } else { "not " });
        }
        println!("Source fingerprint: {}", report.source_fingerprint);
        if !applied_changes.is_empty() {
            println!("Applied config hints: {}", applied_changes.join(", "));
        }
        for item in report
            .items
            .iter()
            .filter(|item| matches!(item.outcome, legacy_import::ImportOutcome::Unsupported | legacy_import::ImportOutcome::Corrupt))
            .take(20)
        {
            println!(
                "  {:?} {} — {}",
                item.outcome,
                item.item_key,
                item.message.as_deref().unwrap_or("no detail")
            );
        }
        if !report.warnings.is_empty() {
            println!("Warnings: {}", report.warnings.len());
        }
    }
    Ok(())
}
