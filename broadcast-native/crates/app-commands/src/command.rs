//! Command definitions and envelopes.

use app_config::{NavigationSection, ThemePreference};
use app_events::CorrelationId;
use app_state::{AlignMode, LayerPatch, MediaFolder, SlidePatch};
use serde::{Deserialize, Serialize};

use crate::ContentAction;

/// Every operation the application core accepts from UI or host code.
///
/// Commands are requests. Their handlers validate, persist and apply changes
/// atomically with respect to other commands; confirmation arrives later as an
/// [`app_events::AppEvent`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AppCommand {
    /// Change and persist the interface theme.
    SetTheme {
        /// Requested theme.
        theme: ThemePreference,
    },
    /// Change and persist the active navigation section.
    Navigate {
        /// Requested section.
        section: NavigationSection,
    },
    /// Persist one durable application metadata key/value pair.
    SetMetadata {
        /// Metadata key (non-empty, bounded).
        key: String,
        /// Metadata value (JSON/text, bounded).
        value: String,
    },
    /// Persist the last outer window geometry in logical pixels.
    SetWindowSize {
        /// Requested width; clamped to the supported range.
        width: u16,
        /// Requested height; clamped to the supported range.
        height: u16,
    },
    /// Select a preview presentation and its first slide.
    SelectPresentation {
        /// Presentation identifier.
        id: String,
    },
    /// Select a slide inside a presentation.
    SelectSlide {
        /// Owning presentation identifier.
        presentation_id: String,
        /// Slide identifier.
        slide_id: String,
    },
    /// Move the selected slide by a relative step.
    StepSlide {
        /// Positive for next, negative for previous.
        delta: i32,
    },
    /// Update text or styling of a slide in the in-memory preview workspace.
    UpdateSlide {
        /// Owning presentation identifier.
        presentation_id: String,
        /// Slide identifier.
        slide_id: String,
        /// Partial slide update.
        patch: SlidePatch,
    },
    /// Select the scene used by Live Studio and the Scene Editor.
    SelectScene {
        /// Scene identifier.
        id: String,
    },
    /// Select, toggle or clear scene layers.
    SelectLayer {
        /// Scene identifier.
        scene_id: String,
        /// Layer identifier, or `None` to clear selection.
        layer_id: Option<String>,
        /// Toggle membership in the selection instead of replacing it.
        additive: bool,
    },
    /// Update geometry, crop, visibility or lock on one layer.
    UpdateLayer {
        /// Scene identifier.
        scene_id: String,
        /// Layer identifier.
        layer_id: String,
        /// Partial layer update.
        patch: LayerPatch,
    },
    /// Move one layer by a scene-space delta.
    NudgeLayer {
        /// Scene identifier.
        scene_id: String,
        /// Layer identifier.
        layer_id: String,
        /// Horizontal delta in scene pixels.
        dx: i32,
        /// Vertical delta in scene pixels.
        dy: i32,
    },
    /// Align selected scene layers.
    AlignSelection {
        /// Alignment mode.
        mode: AlignMode,
    },
    /// Enable or disable scene grid snapping.
    SetSnapEnabled {
        /// Requested snapping state.
        enabled: bool,
    },
    /// Add a visual scene layer from a media asset (native drag-and-drop).
    AddMediaLayer {
        /// Scene identifier.
        scene_id: String,
        /// Media asset identifier.
        media_id: String,
    },
    /// Select or clear the media asset shown in the preview/metadata panel.
    SelectMedia {
        /// Asset identifier, or `None` to clear selection.
        id: Option<String>,
    },
    /// Change the media library folder.
    SetMediaFolder {
        /// Folder to browse.
        folder: MediaFolder,
    },
    /// Change the media search query.
    SetMediaQuery {
        /// Search text.
        query: String,
    },
    /// Select a song in the preview library.
    SelectSong {
        /// Song identifier.
        id: String,
    },
    /// Change the song search query.
    SetSongQuery {
        /// Search text.
        query: String,
    },
    /// Update Bible translation or passage selection.
    UpdateBibleSelection {
        /// New translation identifier, if changing translation.
        translation_id: Option<String>,
        /// New book name, if changing book.
        book: Option<String>,
        /// New chapter number, if changing chapter.
        chapter: Option<u16>,
        /// New verse number, if changing verse.
        verse: Option<u16>,
    },
    /// Select a service-plan item.
    SelectServiceItem {
        /// Service item identifier.
        id: String,
    },
    /// Restore the starter preview workspace.
    ResetPreviewWorkspace,
    /// Execute a typed Phase 3 content action (presentations, songs, Bible,
    /// services, Preview/Program, outputs or project import/export).
    Content {
        /// Action to apply. Boxed to keep the command envelope compact.
        action: Box<ContentAction>,
    },
    /// Emit the complete current read model for resynchronization.
    RequestSnapshot,
    /// Gracefully end the active session and stop the command loop. This is a
    /// host-only command and is not exposed as a UI callback.
    Shutdown,
}

/// Discriminant used to route a command to its handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandKind {
    /// [`AppCommand::SetTheme`].
    SetTheme,
    /// [`AppCommand::Navigate`].
    Navigate,
    /// [`AppCommand::SetMetadata`].
    SetMetadata,
    /// [`AppCommand::SetWindowSize`].
    SetWindowSize,
    /// [`AppCommand::SelectPresentation`].
    SelectPresentation,
    /// [`AppCommand::SelectSlide`].
    SelectSlide,
    /// [`AppCommand::StepSlide`].
    StepSlide,
    /// [`AppCommand::UpdateSlide`].
    UpdateSlide,
    /// [`AppCommand::SelectScene`].
    SelectScene,
    /// [`AppCommand::SelectLayer`].
    SelectLayer,
    /// [`AppCommand::UpdateLayer`].
    UpdateLayer,
    /// [`AppCommand::NudgeLayer`].
    NudgeLayer,
    /// [`AppCommand::AlignSelection`].
    AlignSelection,
    /// [`AppCommand::SetSnapEnabled`].
    SetSnapEnabled,
    /// [`AppCommand::AddMediaLayer`].
    AddMediaLayer,
    /// [`AppCommand::SelectMedia`].
    SelectMedia,
    /// [`AppCommand::SetMediaFolder`].
    SetMediaFolder,
    /// [`AppCommand::SetMediaQuery`].
    SetMediaQuery,
    /// [`AppCommand::SelectSong`].
    SelectSong,
    /// [`AppCommand::SetSongQuery`].
    SetSongQuery,
    /// [`AppCommand::UpdateBibleSelection`].
    UpdateBibleSelection,
    /// [`AppCommand::SelectServiceItem`].
    SelectServiceItem,
    /// [`AppCommand::ResetPreviewWorkspace`].
    ResetPreviewWorkspace,
    /// [`AppCommand::Content`].
    Content,
    /// [`AppCommand::RequestSnapshot`].
    RequestSnapshot,
    /// [`AppCommand::Shutdown`].
    Shutdown,
}

impl CommandKind {
    /// All command kinds, in registration order.
    pub const ALL: [Self; 26] = [
        Self::SetTheme,
        Self::Navigate,
        Self::SetMetadata,
        Self::SetWindowSize,
        Self::SelectPresentation,
        Self::SelectSlide,
        Self::StepSlide,
        Self::UpdateSlide,
        Self::SelectScene,
        Self::SelectLayer,
        Self::UpdateLayer,
        Self::NudgeLayer,
        Self::AlignSelection,
        Self::SetSnapEnabled,
        Self::AddMediaLayer,
        Self::SelectMedia,
        Self::SetMediaFolder,
        Self::SetMediaQuery,
        Self::SelectSong,
        Self::SetSongQuery,
        Self::UpdateBibleSelection,
        Self::SelectServiceItem,
        Self::ResetPreviewWorkspace,
        Self::Content,
        Self::RequestSnapshot,
        Self::Shutdown,
    ];

    /// Stable command name used in logs and failure events.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::SetTheme => "set_theme",
            Self::Navigate => "navigate",
            Self::SetMetadata => "set_metadata",
            Self::SetWindowSize => "set_window_size",
            Self::SelectPresentation => "select_presentation",
            Self::SelectSlide => "select_slide",
            Self::StepSlide => "step_slide",
            Self::UpdateSlide => "update_slide",
            Self::SelectScene => "select_scene",
            Self::SelectLayer => "select_layer",
            Self::UpdateLayer => "update_layer",
            Self::NudgeLayer => "nudge_layer",
            Self::AlignSelection => "align_selection",
            Self::SetSnapEnabled => "set_snap_enabled",
            Self::AddMediaLayer => "add_media_layer",
            Self::SelectMedia => "select_media",
            Self::SetMediaFolder => "set_media_folder",
            Self::SetMediaQuery => "set_media_query",
            Self::SelectSong => "select_song",
            Self::SetSongQuery => "set_song_query",
            Self::UpdateBibleSelection => "update_bible_selection",
            Self::SelectServiceItem => "select_service_item",
            Self::ResetPreviewWorkspace => "reset_preview_workspace",
            Self::Content => "content",
            Self::RequestSnapshot => "request_snapshot",
            Self::Shutdown => "shutdown",
        }
    }
}

impl AppCommand {
    /// Stable command name used in logs and failure events.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.kind().name()
    }

    /// Command discriminant.
    #[must_use]
    pub const fn kind(&self) -> CommandKind {
        match self {
            Self::SetTheme { .. } => CommandKind::SetTheme,
            Self::Navigate { .. } => CommandKind::Navigate,
            Self::SetMetadata { .. } => CommandKind::SetMetadata,
            Self::SetWindowSize { .. } => CommandKind::SetWindowSize,
            Self::SelectPresentation { .. } => CommandKind::SelectPresentation,
            Self::SelectSlide { .. } => CommandKind::SelectSlide,
            Self::StepSlide { .. } => CommandKind::StepSlide,
            Self::UpdateSlide { .. } => CommandKind::UpdateSlide,
            Self::SelectScene { .. } => CommandKind::SelectScene,
            Self::SelectLayer { .. } => CommandKind::SelectLayer,
            Self::UpdateLayer { .. } => CommandKind::UpdateLayer,
            Self::NudgeLayer { .. } => CommandKind::NudgeLayer,
            Self::AlignSelection { .. } => CommandKind::AlignSelection,
            Self::SetSnapEnabled { .. } => CommandKind::SetSnapEnabled,
            Self::AddMediaLayer { .. } => CommandKind::AddMediaLayer,
            Self::SelectMedia { .. } => CommandKind::SelectMedia,
            Self::SetMediaFolder { .. } => CommandKind::SetMediaFolder,
            Self::SetMediaQuery { .. } => CommandKind::SetMediaQuery,
            Self::SelectSong { .. } => CommandKind::SelectSong,
            Self::SetSongQuery { .. } => CommandKind::SetSongQuery,
            Self::UpdateBibleSelection { .. } => CommandKind::UpdateBibleSelection,
            Self::SelectServiceItem { .. } => CommandKind::SelectServiceItem,
            Self::ResetPreviewWorkspace => CommandKind::ResetPreviewWorkspace,
            Self::Content { .. } => CommandKind::Content,
            Self::RequestSnapshot => CommandKind::RequestSnapshot,
            Self::Shutdown => CommandKind::Shutdown,
        }
    }
}

/// Origin of a command, used for diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandSource {
    /// A Slint user-interface callback.
    Ui,
    /// The application host process (startup and shutdown).
    Host,
    /// A programmatic caller or test.
    Api,
}

impl CommandSource {
    /// Stable identifier for logs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ui => "ui",
            Self::Host => "host",
            Self::Api => "api",
        }
    }
}

/// A command plus its identity and origin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandEnvelope {
    /// Correlation identifier copied into every event caused by this command.
    pub id: CorrelationId,
    /// Origin of the request.
    pub source: CommandSource,
    /// Requested operation.
    pub command: AppCommand,
}

impl CommandEnvelope {
    /// Wrap a command with a freshly generated correlation identifier.
    #[must_use]
    pub fn new(source: CommandSource, command: AppCommand) -> Self {
        Self {
            id: CorrelationId::new(),
            source,
            command,
        }
    }

    /// Wrap a command with an existing correlation identifier.
    #[must_use]
    pub const fn with_id(id: CorrelationId, source: CommandSource, command: AppCommand) -> Self {
        Self {
            id,
            source,
            command,
        }
    }
}
