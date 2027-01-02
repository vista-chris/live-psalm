//! Typed application-core bridge used by the GPUI shell.
//!
//! The GPUI frontend never owns durable content: presentations, songs, Bible,
//! services, config and Preview/Programme live behind `CoreHost` and are read
//! through an immutable `UiState` projection. Commands are submitted through
//! the bounded core command queue; confirmed changes arrive as typed events.

use std::sync::Arc;

use app_commands::{AppCommand, ContentAction};
use app_config::{ThemePreference};
use app_core::{CoreHost, CoreOptions};
use app_events::EventEnvelope;
use app_state::AppSnapshot;
use content::ContentReadModel;
use platform::PlatformAdapter;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::TryRecvError;
use ui_models::{Tone, UiNotice, UiState};

/// Owned core host, event subscription and UI projection.
pub struct CoreServices {
    host: Option<CoreHost>,
    handle: app_core::CoreHandle,
    ui: UiState,
    receiver: broadcast::Receiver<EventEnvelope>,
    data_dir: std::path::PathBuf,
}

impl CoreServices {
    /// Bootstrap with the current operating-system adapter and persistent file
    /// logging. Used by the desktop application.
    pub fn bootstrap() -> Result<Self, String> {
        let platform = platform::current().map_err(|error| error.to_string())?;
        Self::bootstrap_with(platform, true)
    }

    /// Bootstrap with an explicit platform adapter.
    pub fn bootstrap_with(
        platform: Arc<dyn PlatformAdapter>,
        file_logging: bool,
    ) -> Result<Self, String> {
        let data_dir = platform.directories().data_dir.clone();
        let host = CoreHost::bootstrap(CoreOptions::new(platform).with_file_logging(file_logging))
            .map_err(|error| error.to_string())?;
        let handle = host.handle();
        let subscription = handle.subscribe_events();
        let snapshot = handle.snapshot().map_err(|error| error.to_string())?;
        let ui = UiState::new(snapshot, &subscription.history);
        Ok(Self {
            host: Some(host),
            handle,
            ui,
            receiver: subscription.receiver,
            data_dir,
        })
    }

    /// Application data directory (SQLite database, media vault, backups).
    pub fn data_dir(&self) -> &std::path::Path {
        &self.data_dir
    }

    /// Latest immutable application snapshot.
    pub fn snapshot(&self) -> &AppSnapshot {
        &self.ui.snapshot
    }

    /// Latest UI projection including activity history and notices.
    #[allow(dead_code)]
    pub fn ui(&self) -> &UiState {
        &self.ui
    }

    /// Latest durable content read model.
    #[allow(dead_code)]
    pub fn content(&self) -> &ContentReadModel {
        &self.ui.snapshot.content
    }

    /// Whether the active configuration requests the light theme.
    pub fn is_light_theme(&self) -> bool {
        self.ui.snapshot.settings.theme == ThemePreference::Light
    }

    /// Queue a typed application command without blocking the UI thread.
    pub fn submit(&self, command: AppCommand) -> Result<(), String> {
        self.handle
            .submit(command)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// Queue a typed content action.
    pub fn content_action(&self, action: ContentAction) -> Result<(), String> {
        self.submit(AppCommand::Content {
            action: Box::new(action),
        })
    }

    /// Drain pending events into the immutable UI projection. Returns whether
    /// any state-bearing update was applied.
    pub fn poll_events(&mut self) -> bool {
        let mut changed = false;
        loop {
            match self.receiver.try_recv() {
                Ok(envelope) => {
                    self.ui.apply(&envelope);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Lagged(_)) => {
                    // A slow UI missed events; ask the core for a complete
                    // resynchronization snapshot.
                    let _ = self.handle.submit(AppCommand::RequestSnapshot);
                    changed = true;
                }
                Err(TryRecvError::Closed) => break,
            }
        }
        changed
    }

    /// Take the latest transient core notice for display in the shell banner.
    pub fn take_notice(&mut self) -> Option<UiNotice> {
        self.ui.notice.take()
    }

    /// Convert a UI-model tone for shell presentation.
    pub fn notice_tone(tone: Tone) -> crate::app::NoticeTone {
        match tone {
            Tone::Success => crate::app::NoticeTone::Success,
            Tone::Warning => crate::app::NoticeTone::Warning,
            Tone::Error => crate::app::NoticeTone::Error,
            Tone::Neutral => crate::app::NoticeTone::Success,
        }
    }

    /// Gracefully stop the core and flush logs. Idempotent.
    pub fn shutdown(&mut self) {
        if let Some(host) = self.host.take() {
            if let Err(error) = host.shutdown() {
                eprintln!("Live Psalms core shutdown failed: {error}");
            }
        }
    }
}

impl Drop for CoreServices {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use app_commands::{AppCommand, ContentAction};
    use app_config::ThemePreference;
    use content::ContentReadModel;
    use platform::{AppDirectories, PlatformAdapter};

    use super::CoreServices;

    fn platform_for(directory: &tempfile::TempDir) -> (Arc<dyn PlatformAdapter>, AppDirectories) {
        let directories = AppDirectories {
            config_dir: directory.path().join("config"),
            data_dir: directory.path().join("data"),
            cache_dir: directory.path().join("cache"),
            log_dir: directory.path().join("logs"),
        };
        (platform::with_directories(directories.clone()), directories)
    }

    fn wait_for<F: FnMut(&ContentReadModel) -> bool>(services: &mut CoreServices, mut ready: F) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            services.poll_events();
            if ready(services.content()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for content update");
    }

    #[test]
    fn shell_bridge_bootstraps_persists_content_and_publishes_events() {
        let directory = tempfile::tempdir().expect("temp directory");
        let (platform, _directories) = platform_for(&directory);
        let mut services =
            CoreServices::bootstrap_with(platform, false).expect("bootstrap core services");

        assert!(services.content().presentations.len() >= 2);
        assert!(services.content().songs.len() >= 2);
        assert_eq!(services.content().bible.translations.len(), 14);
        assert_eq!(
            services.snapshot().settings.active_section,
            app_config::NavigationSection::Dashboard
        );

        services
            .content_action(ContentAction::CreatePresentation {
                title: "Phase 1 bridge presentation".to_owned(),
            })
            .expect("submit create presentation");
        wait_for(&mut services, |content| {
            content
                .presentations
                .iter()
                .any(|presentation| presentation.metadata.title == "Phase 1 bridge presentation")
        });
        let created = services
            .content()
            .presentations
            .iter()
            .find(|presentation| presentation.metadata.title == "Phase 1 bridge presentation")
            .expect("created presentation")
            .id
            .clone();

        services
            .content_action(ContentAction::EditPresentation {
                edit: app_commands::PresentationEdit::AddSlide,
            })
            .expect("submit add slide");
        wait_for(&mut services, |content| {
            content
                .presentations
                .iter()
                .find(|presentation| presentation.id == created)
                .is_some_and(|presentation| presentation.slides.len() == 2)
        });

        services
            .submit(AppCommand::SetTheme {
                theme: ThemePreference::Light,
            })
            .expect("submit theme");
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline && services.snapshot().settings.theme != ThemePreference::Light
        {
            services.poll_events();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(services.snapshot().settings.theme, ThemePreference::Light);
        assert!(services.is_light_theme());

        services.shutdown();

        // Reopening the same native directories loads the persisted content and
        // config without any Electron or Slint runtime.
        let (platform, _) = platform_for(&directory);
        let mut reopened =
            CoreServices::bootstrap_with(platform, false).expect("reopen core services");
        assert!(
            reopened
                .content()
                .presentations
                .iter()
                .any(|presentation| presentation.id == created
                    && presentation.slides.len() == 2),
            "presentation and slide edit must survive restart"
        );
        assert_eq!(
            reopened.snapshot().settings.theme,
            ThemePreference::Light,
            "theme preference must survive restart"
        );
        reopened.shutdown();
    }

    #[test]
    fn shell_song_go_live_workflow_updates_service_preview_programme_and_persists() {
        let directory = tempfile::tempdir().expect("temp directory");
        let (platform, _) = platform_for(&directory);
        let mut services =
            CoreServices::bootstrap_with(platform, false).expect("bootstrap core services");

        let song = services
            .content()
            .songs
            .iter()
            .find(|song| song.title == "Holy, Holy, Holy")
            .cloned()
            .expect("seed song");
        let initial_service_items = services
            .content()
            .services
            .first()
            .map(|service| service.items.len())
            .unwrap_or(0);

        services
            .content_action(ContentAction::UseSong {
                song_id: song.id.clone(),
                usage: content::SongUsageAction::GoLive,
            })
            .expect("submit go live");
        wait_for(&mut services, |content| {
            let service_added = content
                .services
                .first()
                .is_some_and(|service| {
                    service.items.len() == initial_service_items + 1
                        && service
                            .items
                            .last()
                            .is_some_and(|item| item.title == "Holy, Holy, Holy")
                });
            let slide_count = content.runtime.preview_state().slide_count;
            service_added
                && slide_count >= 2
                && content.runtime.program_state().slide_id.is_some()
                && content.runtime.program_state().title.as_deref() == Some("Holy, Holy, Holy")
        });

        let content = services.content().clone();
        let generated = content
            .presentations
            .iter()
            .find(|presentation| presentation.metadata.title == "Holy, Holy, Holy")
            .expect("generated song presentation");
        let generated_id = generated.id.clone();
        let generated_slides = generated.slides.len();
        assert!(generated_slides >= 2);
        assert_eq!(
            content.runtime.program_state().presentation_id.as_deref(),
            Some(generated_id.as_str())
        );
        assert_eq!(
            content.runtime.preview_state().presentation_id.as_deref(),
            Some(generated_id.as_str())
        );
        assert!(!content.runtime.program_state().black);

        services.shutdown();

        let (platform, _) = platform_for(&directory);
        let mut reopened =
            CoreServices::bootstrap_with(platform, false).expect("reopen core services");
        assert!(reopened.content().presentations.iter().any(|presentation| {
            presentation.id == generated_id && presentation.slides.len() == generated_slides
        }));
        assert!(reopened.content().services.first().is_some_and(|service| {
            service.items.len() == initial_service_items + 1
                && service.items.last().is_some_and(|item| item.title == "Holy, Holy, Holy")
        }));
        reopened.shutdown();
    }
}
