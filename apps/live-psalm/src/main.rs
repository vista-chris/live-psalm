//! Live Psalm 2.0 native desktop application entry point.
//!
//! The binary is a composition root only: it selects the platform adapter,
//! starts the application core, creates the Slint window, bridges Slint
//! callbacks to typed commands and forwards core events back to the UI. It
//! contains no domain rules or persistence logic.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app_commands::{AppCommand, ContentAction};
use app_core::{CoreHandle, CoreHost, CoreOptions};
use app_events::CorrelationId;
use platform::PlatformAdapter;
use slint::{ComponentHandle, Timer, TimerMode};
use thiserror::Error;
use ui::MainWindow;
use ui_models::UiState;

const SMOKE_TEST_DURATION: Duration = Duration::from_millis(1_500);

const HELP: &str = "\
Live Psalm 2.0 — native foundation

USAGE:
  live-psalm [OPTIONS]

OPTIONS:
  --smoke-test    Launch, initialize and close the native window after 1.5 seconds
                  for automated verification; exits successfully only when the
                  core reports a clean shutdown
  -h, --help      Print this help and exit
  -V, --version   Print the version and exit

ENVIRONMENT:
  LIVE_PSALM_LOG         Tracing filter (default: info; for example: info or live_psalm=debug)
  LIVE_PSALM_CONFIG_DIR  Override the configuration directory
  LIVE_PSALM_DATA_DIR    Override the data directory (SQLite database and backups)
  LIVE_PSALM_CACHE_DIR   Override the cache directory
  LIVE_PSALM_LOG_DIR     Override the diagnostic log directory

The interface is native Slint; it starts no HTTP server and embeds no browser.
";

#[derive(Debug, Error)]
enum AppError {
    #[error(transparent)]
    Platform(#[from] platform::PlatformError),
    #[error(transparent)]
    Core(#[from] app_core::CoreError),
    #[error("{0}")]
    Usage(String),
    #[error("the native interface failed: {0}")]
    Interface(String),
    #[error("the application core failed during shutdown: {0}")]
    Shutdown(String),
    #[error("the active session could not be closed cleanly during shutdown")]
    SessionNotClosed,
    #[error("the native interface failed: {interface}; shutdown also failed: {shutdown}")]
    InterfaceAndShutdown { interface: String, shutdown: String },
}

#[derive(Debug, Clone, Copy)]
struct Cli {
    smoke_test: bool,
}

#[derive(Debug)]
enum ParsedArgs {
    Run(Cli),
    Help,
    Version,
}

fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<ParsedArgs, AppError> {
    let mut smoke_test = false;
    for argument in args {
        let Some(argument) = argument.to_str() else {
            return Err(AppError::Usage(
                "arguments must be valid UTF-8\n\nTry `live-psalm --help`.".to_owned(),
            ));
        };
        match argument {
            "-h" | "--help" => return Ok(ParsedArgs::Help),
            "-V" | "--version" => return Ok(ParsedArgs::Version),
            "--smoke-test" => smoke_test = true,
            other => {
                return Err(AppError::Usage(format!(
                    "unknown argument {other:?}\n\nTry `live-psalm --help`."
                )));
            }
        }
    }
    Ok(ParsedArgs::Run(Cli { smoke_test }))
}

fn main() -> ExitCode {
    let parsed = match parse_args(std::env::args_os().skip(1)) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("Live Psalm: {error}");
            return ExitCode::from(2);
        }
    };

    match parsed {
        ParsedArgs::Help => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        ParsedArgs::Version => {
            println!("live-psalm {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        ParsedArgs::Run(cli) => match run(cli) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Live Psalm: {error}");
                ExitCode::from(1)
            }
        },
    }
}

fn run(cli: Cli) -> Result<(), AppError> {
    let platform = platform::current()?;
    let options = CoreOptions::new(Arc::clone(&platform)).with_file_logging(true);
    let host = CoreHost::bootstrap(options)?;
    let handle = host.handle();

    let ui_outcome = run_ui(&host, &handle, &platform, cli.smoke_test);
    if let Err(error) = &ui_outcome {
        tracing::error!(error = %error, "native interface stopped with an error");
    }

    let shutdown_outcome = match ui_outcome.as_ref().ok().copied() {
        Some((width, height)) => host.shutdown_with_window_size(width, height),
        None => host.shutdown(),
    };

    match (ui_outcome, shutdown_outcome) {
        (Ok(_), Ok(report)) if report.session_closed => Ok(()),
        (Ok(_), Ok(_)) => Err(AppError::SessionNotClosed),
        (Ok(_), Err(error)) => Err(AppError::Shutdown(error.to_string())),
        (Err(interface), Ok(report)) if report.session_closed => {
            Err(AppError::Interface(interface))
        }
        (Err(interface), Ok(_)) => Err(AppError::InterfaceAndShutdown {
            interface,
            shutdown: "the active session was not closed".to_owned(),
        }),
        (Err(interface), Err(shutdown)) => Err(AppError::InterfaceAndShutdown {
            interface,
            shutdown: shutdown.to_string(),
        }),
    }
}

fn run_ui(
    host: &CoreHost,
    handle: &CoreHandle,
    platform: &Arc<dyn PlatformAdapter>,
    smoke_test: bool,
) -> Result<(u16, u16), String> {
    // Subscribe before reading the snapshot: the history returned with the
    // subscription and the snapshot are captured atomically enough for startup
    // because the actor has not received any UI command yet. Events published
    // after this point are buffered in `subscription.receiver`.
    let subscription = handle.subscribe_events();
    let snapshot = handle
        .snapshot()
        .map_err(|error| format!("could not read the startup snapshot: {error}"))?;
    let initial_width = snapshot.settings.window_width;
    let initial_height = snapshot.settings.window_height;
    let state = UiState::new(snapshot, &subscription.history);
    let model = Arc::new(Mutex::new(state));

    let ui = MainWindow::new()
        .map_err(|error| format!("could not create the native window: {error}"))?;
    ui.window().set_size(slint::LogicalSize::new(
        f32::from(initial_width),
        f32::from(initial_height),
    ));
    {
        let state = model
            .lock()
            .map_err(|_| "the interface model lock is poisoned".to_owned())?;
        ui::present(&ui, &state);
    }

    let command_handle = handle.clone();
    ui::install_callbacks(&ui, move |command: AppCommand| {
        command_handle
            .submit(command)
            .map(|_correlation: CorrelationId| ())
            .map_err(|error| error.to_string())
    });

    spawn_event_pump(
        host,
        handle.clone(),
        ui.as_weak(),
        Arc::clone(&model),
        subscription.receiver,
    );
    let window_running = Arc::new(AtomicBool::new(true));
    spawn_shutdown_listener(host, platform, Arc::clone(&window_running));
    enumerate_displays(handle, platform);

    let smoke_timer = smoke_test.then(install_smoke_timer);
    if smoke_test {
        tracing::info!(
            close_after_ms = SMOKE_TEST_DURATION.as_millis(),
            "smoke-test mode: the native window will close automatically"
        );
    }

    let run_result = ui.run();
    window_running.store(false, Ordering::SeqCst);
    if let Some(timer) = smoke_timer {
        drop(timer);
    }
    ui::shutdown_output_windows();
    let geometry = window_geometry(&ui);
    run_result.map_err(|error| format!("the native window event loop failed: {error}"))?;
    Ok(geometry)
}

/// Query the operating-system display topology once at startup and publish it
/// to the content workspace. Failures, including headless sessions, are logged
/// and leave the output manager without fabricated displays.
fn enumerate_displays(handle: &CoreHandle, platform: &Arc<dyn PlatformAdapter>) {
    match platform.displays() {
        Ok(displays) => {
            let displays: Vec<content::Display> = displays
                .into_iter()
                .map(|display| content::Display {
                    id: display.id,
                    name: display.name,
                    width: display.width,
                    height: display.height,
                    x: display.x,
                    y: display.y,
                    scale_factor: display.scale_factor,
                    primary: display.primary,
                    connected: true,
                })
                .collect();
            if let Err(error) = handle.submit(AppCommand::Content {
                action: Box::new(ContentAction::RefreshDisplays { displays }),
            }) {
                tracing::warn!(%error, "could not publish detected displays to the core");
            }
        }
        Err(error) => {
            tracing::info!(%error, "native display enumeration is unavailable in this session");
        }
    }
}

fn spawn_event_pump(
    host: &CoreHost,
    handle: CoreHandle,
    window: slint::Weak<MainWindow>,
    model: Arc<Mutex<UiState>>,
    mut receiver: tokio::sync::broadcast::Receiver<app_events::EventEnvelope>,
) {
    host.runtime_handle().spawn(async move {
        loop {
            match receiver.recv().await {
                Ok(envelope) => {
                    let model = Arc::clone(&model);
                    let window = window.clone();
                    let delivered = slint::invoke_from_event_loop(move || {
                        let Ok(mut state) = model.lock() else {
                            tracing::error!(
                                "the interface model lock is poisoned; event discarded"
                            );
                            return;
                        };
                        state.apply(&envelope);
                        if let Some(ui) = window.upgrade() {
                            ui::present(&ui, &state);
                        }
                    });
                    if delivered.is_err() {
                        tracing::debug!(
                            "interface event loop is closed; stopping the UI event pump"
                        );
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!(
                        skipped,
                        "interface event stream lagged; requesting full state resynchronization"
                    );
                    if let Err(error) = handle.submit(AppCommand::RequestSnapshot) {
                        tracing::error!(
                            error = %error,
                            "could not request state resynchronization from the core"
                        );
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

fn spawn_shutdown_listener(
    host: &CoreHost,
    platform: &Arc<dyn PlatformAdapter>,
    window_running: Arc<AtomicBool>,
) {
    let source = platform.shutdown_source();
    host.runtime_handle().spawn(async move {
        match source.wait().await {
            Ok(reason) => {
                tracing::info!(
                    reason = reason.as_str(),
                    "operating system requested shutdown"
                );
                let running = Arc::clone(&window_running);
                let delivered = slint::invoke_from_event_loop(move || {
                    if running.load(Ordering::SeqCst)
                        && let Err(error) = slint::quit_event_loop()
                    {
                        tracing::error!(
                            error = %error,
                            "could not stop the interface event loop for OS shutdown"
                        );
                    }
                });
                if let Err(error) = delivered {
                    tracing::debug!(
                        error = %error,
                        "OS shutdown arrived after the interface event loop had closed"
                    );
                }
            }
            Err(error) => {
                tracing::error!(
                    error = %error,
                    "operating system shutdown listener failed; window close still shuts down gracefully"
                );
            }
        }
    });
}

fn install_smoke_timer() -> Timer {
    let timer = Timer::default();
    timer.start(TimerMode::SingleShot, SMOKE_TEST_DURATION, move || {
        tracing::info!("smoke-test window has been visible; requesting graceful close");
        if let Err(error) = slint::quit_event_loop() {
            tracing::error!(error = %error, "smoke-test timer could not stop the event loop");
        }
    });
    timer
}

/// Read the window's logical size after the event loop returns. Slint exposes
/// physical pixels plus the scale factor; the core clamps the result to the
/// supported range when it stores the final geometry.
fn window_geometry(ui: &MainWindow) -> (u16, u16) {
    let physical = ui.window().size();
    let scale = ui.window().scale_factor();
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let max = f32::from(u16::MAX);
    let width = (physical.width as f32 / scale).round().clamp(1.0, max) as u16;
    let height = (physical.height as f32 / scale).round().clamp(1.0, max) as u16;
    (width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn default_run_has_smoke_test_disabled() {
        let parsed = parse_args(args(&[])).expect("default args");
        assert!(matches!(parsed, ParsedArgs::Run(Cli { smoke_test: false })));
    }

    #[test]
    fn smoke_test_flag_is_recognized() {
        let parsed = parse_args(args(&["--smoke-test"])).expect("smoke-test args");
        assert!(matches!(parsed, ParsedArgs::Run(Cli { smoke_test: true })));
    }

    #[test]
    fn help_and_version_short_circuit() {
        assert!(matches!(
            parse_args(args(&["--help"])).expect("help"),
            ParsedArgs::Help
        ));
        assert!(matches!(
            parse_args(args(&["--version"])).expect("version"),
            ParsedArgs::Version
        ));
    }

    #[test]
    fn unknown_arguments_are_usage_errors() {
        let error = parse_args(args(&["--not-a-flag"])).expect_err("unknown flag");
        assert!(matches!(error, AppError::Usage(_)));
    }
}
