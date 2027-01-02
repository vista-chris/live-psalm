//! Command handlers and their registry.

use std::collections::HashMap;

use app_config::{AppConfig, ConfigStore};
use app_events::{AppEvent, EventBus, NoticeLevel};
use app_state::{
    AppState, LifecycleState, SlideBackground, SlidePatch, SlideTextAlign, WorkspaceChange,
    WorkspaceState,
};
use chrono::Utc;
use content::{
    Background, Bounds, Color, ContentError, ContentWorkspace, HorizontalAlign, TextStyle,
    TextStylePatch,
};
use storage::{Storage, StoredDocument};

use crate::{
    AppCommand, CommandEnvelope, CommandError, CommandErrorCode, CommandKind, CommandOutcome,
    ContentAction, PresentationEdit,
};

/// Everything a handler may use while one command is executing.
///
/// The core holds the state lock for the duration of `handle`, so handlers see
/// a consistent state and commands are applied in order.
pub struct CommandContext<'a> {
    /// Authoritative application state.
    pub state: &'a mut AppState,
    /// Versioned configuration persistence.
    pub config: &'a ConfigStore,
    /// SQLite persistence.
    pub storage: &'a Storage,
    /// Event bus for confirmed changes.
    pub events: &'a EventBus,
    /// Correlation identifier of the command being handled.
    pub correlation_id: app_events::CorrelationId,
}

/// A handler for one command kind.
pub trait CommandHandler: Send + Sync {
    /// Command kind serviced by this handler.
    fn kind(&self) -> CommandKind;

    /// Validate, persist and apply one command.
    ///
    /// # Errors
    ///
    /// Returns a [`CommandError`] without leaving partial state changes.
    fn handle(
        &self,
        context: &mut CommandContext<'_>,
        command: &AppCommand,
    ) -> Result<CommandOutcome, CommandError>;
}

/// Registry from command kind to handler.
pub struct CommandDispatcher {
    handlers: HashMap<CommandKind, Box<dyn CommandHandler>>,
}

impl std::fmt::Debug for CommandDispatcher {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut names: Vec<_> = self.handlers.keys().map(|kind| kind.name()).collect();
        names.sort_unstable();
        formatter
            .debug_struct("CommandDispatcher")
            .field("handlers", &names)
            .finish()
    }
}

impl CommandDispatcher {
    /// Create an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            handlers: HashMap::new(),
        }
    }

    /// Registry with one handler for every command in this build.
    #[must_use]
    pub fn with_default_handlers() -> Self {
        let mut dispatcher = Self::new();
        dispatcher.register(Box::new(SetThemeHandler));
        dispatcher.register(Box::new(NavigateHandler));
        dispatcher.register(Box::new(SetMetadataHandler));
        dispatcher.register(Box::new(SetWindowSizeHandler));
        dispatcher.register_fn(CommandKind::SelectPresentation, cmd_select_presentation);
        dispatcher.register_fn(CommandKind::SelectSlide, cmd_select_slide);
        dispatcher.register_fn(CommandKind::StepSlide, cmd_step_slide);
        dispatcher.register_fn(CommandKind::UpdateSlide, cmd_update_slide);
        dispatcher.register_fn(CommandKind::SelectScene, cmd_select_scene);
        dispatcher.register_fn(CommandKind::SelectLayer, cmd_select_layer);
        dispatcher.register_fn(CommandKind::UpdateLayer, cmd_update_layer);
        dispatcher.register_fn(CommandKind::NudgeLayer, cmd_nudge_layer);
        dispatcher.register_fn(CommandKind::AlignSelection, cmd_align_selection);
        dispatcher.register_fn(CommandKind::SetSnapEnabled, cmd_set_snap_enabled);
        dispatcher.register_fn(CommandKind::AddMediaLayer, cmd_add_media_layer);
        dispatcher.register_fn(CommandKind::SelectMedia, cmd_select_media);
        dispatcher.register_fn(CommandKind::SetMediaFolder, cmd_set_media_folder);
        dispatcher.register_fn(CommandKind::SetMediaQuery, cmd_set_media_query);
        dispatcher.register_fn(CommandKind::SelectSong, cmd_select_song);
        dispatcher.register_fn(CommandKind::SetSongQuery, cmd_set_song_query);
        dispatcher.register_fn(
            CommandKind::UpdateBibleSelection,
            cmd_update_bible_selection,
        );
        dispatcher.register_fn(CommandKind::SelectServiceItem, cmd_select_service_item);
        dispatcher.register_fn(
            CommandKind::ResetPreviewWorkspace,
            cmd_reset_preview_workspace,
        );
        dispatcher.register(Box::new(ContentHandler));
        dispatcher.register(Box::new(RequestSnapshotHandler));
        dispatcher.register(Box::new(ShutdownHandler));
        dispatcher
    }

    fn register_fn(&mut self, kind: CommandKind, apply: CommandFn) -> bool {
        self.register(Box::new(FnHandler { kind, apply }))
    }

    /// Register a handler. Registering the same kind twice replaces the
    /// previous handler and returns whether a replacement occurred.
    pub fn register(&mut self, handler: Box<dyn CommandHandler>) -> bool {
        self.handlers.insert(handler.kind(), handler).is_some()
    }

    /// Whether a handler is registered for `kind`.
    #[must_use]
    pub fn contains(&self, kind: CommandKind) -> bool {
        self.handlers.contains_key(&kind)
    }

    /// Dispatch one envelope to its handler.
    ///
    /// Events emitted before a later failure are prevented by the handlers:
    /// they persist and validate before mutating state or publishing. The core
    /// turns an `Err` result into a `CommandFailed` event.
    ///
    /// # Errors
    ///
    /// Returns [`CommandError`] for an unregistered command or a handler error.
    pub fn dispatch(
        &self,
        context: &mut CommandContext<'_>,
        envelope: &CommandEnvelope,
    ) -> Result<CommandOutcome, CommandError> {
        let kind = envelope.command.kind();
        let Some(handler) = self.handlers.get(&kind) else {
            return Err(CommandError::new(
                CommandErrorCode::Internal,
                format!("no command handler is registered for {}", kind.name()),
            ));
        };
        handler.handle(context, &envelope.command)
    }
}

impl Default for CommandDispatcher {
    fn default() -> Self {
        Self::with_default_handlers()
    }
}

fn emit(context: &CommandContext<'_>, event: AppEvent) -> Result<(), CommandError> {
    context
        .events
        .emit(event, Some(context.correlation_id))
        .map(|_| ())
        .map_err(|error| CommandError::internal(format!("could not publish event: {error}")))
}

/// Persist `next`, apply it to state and publish `SettingsChanged`.
fn apply_settings(
    context: &mut CommandContext<'_>,
    next: AppConfig,
    outcome: CommandOutcome,
) -> Result<CommandOutcome, CommandError> {
    if !context.state.settings_differ(&next) {
        return Ok(outcome);
    }
    next.validate()?;
    // Persist first: if this fails, no in-memory or observed state changes.
    context.config.save(&next)?;
    let (changed, revision) = context.state.apply_config(next)?;
    let settings = context.state.settings();
    emit(
        context,
        AppEvent::SettingsChanged {
            settings,
            changed: changed.clone(),
            revision,
        },
    )?;
    tracing::info!(
        correlation_id = %context.correlation_id,
        changed = ?changed,
        revision,
        "settings applied"
    );
    Ok(outcome)
}

struct SetThemeHandler;

impl CommandHandler for SetThemeHandler {
    fn kind(&self) -> CommandKind {
        CommandKind::SetTheme
    }

    fn handle(
        &self,
        context: &mut CommandContext<'_>,
        command: &AppCommand,
    ) -> Result<CommandOutcome, CommandError> {
        let AppCommand::SetTheme { theme } = command else {
            return Err(CommandError::invalid_command(
                "set_theme handler received a different command",
            ));
        };
        let mut next = context.state.config().clone();
        next.appearance.theme = *theme;
        let outcome = CommandOutcome::ThemeSet { theme: *theme };
        apply_settings(context, next, outcome)
    }
}

struct NavigateHandler;

impl CommandHandler for NavigateHandler {
    fn kind(&self) -> CommandKind {
        CommandKind::Navigate
    }

    fn handle(
        &self,
        context: &mut CommandContext<'_>,
        command: &AppCommand,
    ) -> Result<CommandOutcome, CommandError> {
        let AppCommand::Navigate { section } = command else {
            return Err(CommandError::invalid_command(
                "navigate handler received a different command",
            ));
        };
        let mut next = context.state.config().clone();
        next.navigation.active_section = *section;
        let outcome = CommandOutcome::Navigated { section: *section };
        apply_settings(context, next, outcome)
    }
}

struct SetMetadataHandler;

impl CommandHandler for SetMetadataHandler {
    fn kind(&self) -> CommandKind {
        CommandKind::SetMetadata
    }

    fn handle(
        &self,
        context: &mut CommandContext<'_>,
        command: &AppCommand,
    ) -> Result<CommandOutcome, CommandError> {
        let AppCommand::SetMetadata { key, value } = command else {
            return Err(CommandError::invalid_command(
                "set_metadata handler received a different command",
            ));
        };
        let key = key.trim();
        if key.is_empty() || key.len() > 128 {
            return Err(CommandError::invalid_command(
                "metadata key must be 1..=128 bytes",
            ));
        }
        if value.len() > 512 * 1024 {
            return Err(CommandError::invalid_command(
                "metadata value exceeds the 512 KiB limit",
            ));
        }
        let lowered = key.to_ascii_lowercase();
        if lowered.contains("stream_key") || lowered.contains("secret") || lowered == "token" {
            return Err(CommandError::invalid_command(
                "secret values must not be stored in plain application metadata",
            ));
        }
        context.storage.set_metadata(key, value)?;
        let (stored_key, revision) = context.state.set_metadata(key, value.clone());
        emit(
            context,
            AppEvent::MetadataChanged {
                key: stored_key.clone(),
                value: value.clone(),
                revision,
            },
        )?;
        Ok(CommandOutcome::MetadataSet { key: stored_key })
    }
}

struct SetWindowSizeHandler;

impl CommandHandler for SetWindowSizeHandler {
    fn kind(&self) -> CommandKind {
        CommandKind::SetWindowSize
    }

    fn handle(
        &self,
        context: &mut CommandContext<'_>,
        command: &AppCommand,
    ) -> Result<CommandOutcome, CommandError> {
        let AppCommand::SetWindowSize { width, height } = command else {
            return Err(CommandError::invalid_command(
                "set_window_size handler received a different command",
            ));
        };
        let next = context
            .state
            .config()
            .clone()
            .with_window_size(*width, *height);
        let width = next.window.width;
        let height = next.window.height;
        let outcome = CommandOutcome::WindowSizeSet { width, height };
        apply_settings(context, next, outcome)
    }
}

struct RequestSnapshotHandler;

impl CommandHandler for RequestSnapshotHandler {
    fn kind(&self) -> CommandKind {
        CommandKind::RequestSnapshot
    }

    fn handle(
        &self,
        context: &mut CommandContext<'_>,
        command: &AppCommand,
    ) -> Result<CommandOutcome, CommandError> {
        if !matches!(command, AppCommand::RequestSnapshot) {
            return Err(CommandError::invalid_command(
                "request_snapshot handler received a different command",
            ));
        }
        let snapshot = context.state.snapshot();
        emit(
            context,
            AppEvent::StateResynced {
                snapshot: Box::new(snapshot.clone()),
            },
        )?;
        Ok(CommandOutcome::Snapshot(Box::new(snapshot)))
    }
}

struct ShutdownHandler;

impl CommandHandler for ShutdownHandler {
    fn kind(&self) -> CommandKind {
        CommandKind::Shutdown
    }

    fn handle(
        &self,
        context: &mut CommandContext<'_>,
        command: &AppCommand,
    ) -> Result<CommandOutcome, CommandError> {
        if !matches!(command, AppCommand::Shutdown) {
            return Err(CommandError::invalid_command(
                "shutdown handler received a different command",
            ));
        }
        if context.state.lifecycle() != LifecycleState::Ready {
            return Err(CommandError::invalid_state(format!(
                "cannot shut down while lifecycle is {}",
                context.state.lifecycle()
            )));
        }

        let shutting_down = context.state.transition(LifecycleState::ShuttingDown)?;
        emit(
            context,
            AppEvent::LifecycleChanged {
                previous: shutting_down.previous,
                current: shutting_down.current,
                revision: shutting_down.revision,
            },
        )?;

        let session_id = context.state.snapshot().session.id;
        let session_closed = match context.storage.end_session(session_id, Utc::now()) {
            Ok(()) => true,
            Err(error) => {
                tracing::error!(
                    correlation_id = %context.correlation_id,
                    session_id,
                    error = %error,
                    "could not close the active session during shutdown"
                );
                // Best effort: the notice fails only if the bus itself is
                // poisoned, in which case the error is still in the log and
                // the shutdown continues.
                let _ = context.events.emit(
                    AppEvent::Notice {
                        level: NoticeLevel::Error,
                        code: "session_close_failed".to_owned(),
                        message: format!("The application session could not be closed: {error}"),
                    },
                    Some(context.correlation_id),
                );
                false
            }
        };

        let stopped = context.state.transition(LifecycleState::Stopped)?;
        emit(
            context,
            AppEvent::LifecycleChanged {
                previous: stopped.previous,
                current: stopped.current,
                revision: stopped.revision,
            },
        )?;
        tracing::info!(
            correlation_id = %context.correlation_id,
            session_id,
            session_closed,
            "graceful shutdown accepted"
        );
        Ok(CommandOutcome::ShutdownComplete { session_closed })
    }
}

/// Function-pointer handler used by the compact workspace command registrations.
type CommandFn =
    for<'a, 'b> fn(&'a mut CommandContext<'b>, &AppCommand) -> Result<CommandOutcome, CommandError>;

struct FnHandler {
    kind: CommandKind,
    apply: CommandFn,
}

impl CommandHandler for FnHandler {
    fn kind(&self) -> CommandKind {
        self.kind
    }

    fn handle(
        &self,
        context: &mut CommandContext<'_>,
        command: &AppCommand,
    ) -> Result<CommandOutcome, CommandError> {
        (self.apply)(context, command)
    }
}

/// Apply a validated workspace mutation, publish `WorkspaceChanged` and return
/// a typed outcome. If validation fails, no state revision is bumped and no
/// event is published.
fn apply_workspace(
    context: &mut CommandContext<'_>,
    change: impl FnOnce(&mut WorkspaceState) -> Result<WorkspaceChange, app_state::StateError>,
) -> Result<CommandOutcome, CommandError> {
    let (workspace, changed, revision) = context.state.update_workspace(change)?;
    emit(
        context,
        AppEvent::WorkspaceChanged {
            workspace: Box::new(workspace),
            changed: changed.clone(),
            revision,
        },
    )?;
    tracing::info!(
        correlation_id = %context.correlation_id,
        change = changed.name(),
        revision,
        "workspace updated"
    );
    Ok(CommandOutcome::WorkspaceUpdated { change: changed })
}

macro_rules! workspace_command {
    ($fn_name:ident, $variant:ident { $($field:ident),+ $(,)? }, |$workspace:ident| $body:expr) => {
        fn $fn_name(
            context: &mut CommandContext<'_>,
            command: &AppCommand,
        ) -> Result<CommandOutcome, CommandError> {
            let AppCommand::$variant { $($field),+ } = command else {
                return Err(CommandError::invalid_command(concat!(
                    stringify!($variant),
                    " handler received a different command"
                )));
            };
            apply_workspace(context, |$workspace| $body)
        }
    };
}

workspace_command!(cmd_select_scene, SelectScene { id }, |workspace| workspace
    .select_scene(id));
workspace_command!(
    cmd_select_layer,
    SelectLayer {
        scene_id,
        layer_id,
        additive
    },
    |workspace| workspace.select_layer(scene_id, layer_id.as_deref(), *additive)
);
workspace_command!(
    cmd_update_layer,
    UpdateLayer {
        scene_id,
        layer_id,
        patch
    },
    |workspace| workspace.update_layer(scene_id, layer_id, patch.clone())
);
workspace_command!(
    cmd_nudge_layer,
    NudgeLayer {
        scene_id,
        layer_id,
        dx,
        dy
    },
    |workspace| workspace.nudge_layer(scene_id, layer_id, *dx, *dy)
);
workspace_command!(cmd_align_selection, AlignSelection { mode }, |workspace| {
    workspace.align_selection(*mode)
});
workspace_command!(
    cmd_set_snap_enabled,
    SetSnapEnabled { enabled },
    |workspace| Ok(workspace.set_snap_enabled(*enabled))
);
workspace_command!(
    cmd_add_media_layer,
    AddMediaLayer { scene_id, media_id },
    |workspace| workspace.add_media_layer(scene_id, media_id)
);
workspace_command!(cmd_select_media, SelectMedia { id }, |workspace| workspace
    .select_media(id.as_deref()));
workspace_command!(
    cmd_set_media_folder,
    SetMediaFolder { folder },
    |workspace| workspace.set_media_folder(*folder)
);
workspace_command!(cmd_set_media_query, SetMediaQuery { query }, |workspace| {
    workspace.set_media_query(query.clone())
});
/// Persist the workspace's pending records, install the new content state and
/// publish the combined content/workspace event. Returns the text payload for
/// actions that produce one.
fn apply_content_outcome(
    context: &mut CommandContext<'_>,
    action_name: String,
    content: ContentWorkspace,
    text: Option<String>,
) -> Result<CommandOutcome, CommandError> {
    let mut content = content;
    let changes = content.take_pending_changes()?;
    let upserts: Vec<StoredDocument> = changes
        .upserts
        .iter()
        .map(|record| StoredDocument {
            kind: record.kind.clone(),
            id: record.id.clone(),
            schema_version: i64::from(record.schema_version),
            data: record.data.clone(),
            updated_at: record.updated_at.clone(),
        })
        .collect();
    context
        .storage
        .apply_content_changes(&upserts, &changes.deletes)?;
    let (workspace, model, revision) = context.state.replace_content(content);
    let changed = WorkspaceChange::ContentChanged {
        summary: action_name.clone(),
    };
    emit(
        context,
        AppEvent::ContentChanged {
            workspace: Box::new(workspace),
            content: Box::new(model),
            changed: changed.clone(),
            revision,
        },
    )?;
    tracing::info!(
        correlation_id = %context.correlation_id,
        action = %action_name,
        revision,
        "content updated"
    );
    Ok(match text {
        Some(text) => CommandOutcome::ContentText {
            action: action_name,
            text,
        },
        None => CommandOutcome::ContentUpdated {
            action: action_name,
        },
    })
}

/// Clone the current content, apply a mutation and persist/publish the result.
fn mutate_content(
    context: &mut CommandContext<'_>,
    action_name: &str,
    mutate: impl FnOnce(&mut ContentWorkspace) -> Result<Option<String>, ContentError>,
) -> Result<CommandOutcome, CommandError> {
    let mut content = context.state.content().clone();
    let text = mutate(&mut content)?;
    apply_content_outcome(context, action_name.to_owned(), content, text)
}

fn content_action_name(action: &ContentAction) -> String {
    serde_json::to_value(action)
        .ok()
        .and_then(|value| {
            value
                .get("type")
                .and_then(|kind| kind.as_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "content".to_owned())
}

fn legacy_background(background: SlideBackground) -> Background {
    match background {
        SlideBackground::Midnight => Background::Solid {
            color: Color::rgb(18, 22, 28),
        },
        SlideBackground::Slate => Background::Gradient {
            start: Color::rgb(31, 62, 86),
            end: Color::rgb(15, 32, 46),
            angle_degrees: 135.0,
        },
        SlideBackground::Paper => Background::Solid {
            color: Color::rgb(245, 241, 232),
        },
        SlideBackground::Forest => Background::Gradient {
            start: Color::rgb(22, 64, 48),
            end: Color::rgb(9, 28, 22),
            angle_degrees: 160.0,
        },
    }
}

fn legacy_align(align: SlideTextAlign) -> HorizontalAlign {
    match align {
        SlideTextAlign::Left => HorizontalAlign::Left,
        SlideTextAlign::Center => HorizontalAlign::Center,
        SlideTextAlign::Right => HorizontalAlign::Right,
    }
}

fn presentation_and_theme(
    content: &ContentWorkspace,
    id: &str,
) -> Result<(content::Presentation, content::Theme), ContentError> {
    let presentation = content
        .presentations()
        .iter()
        .find(|presentation| presentation.id == id)
        .cloned()
        .ok_or_else(|| ContentError::NotFound(format!("presentation {id}")))?;
    let theme = content
        .themes()
        .iter()
        .find(|theme| theme.id == presentation.theme_id)
        .cloned()
        .unwrap_or_else(|| content::builtin_themes()[0].clone());
    Ok((presentation, theme))
}

fn export_presentation_pngs(
    content: &ContentWorkspace,
    id: &str,
    path: &std::path::Path,
) -> Result<(), ContentError> {
    let (presentation, theme) = presentation_and_theme(content, id)?;
    let fonts = render::FontBook::embedded_only();
    let config = render::RenderConfig::full_hd();
    let frames = render::render_presentation_frames(&theme, &presentation, &config, &fonts)
        .map_err(|error| ContentError::Io(error.to_string()))?;
    if frames.len() == 1 {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        frames[0]
            .save_png(path)
            .map_err(|error| ContentError::Io(error.to_string()))?;
        return Ok(());
    }
    let paths = if path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
    {
        let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("slide");
        std::fs::create_dir_all(parent)?;
        (0..frames.len())
            .map(|index| parent.join(format!("{stem}-{}.png", index + 1)))
            .collect::<Vec<_>>()
    } else {
        std::fs::create_dir_all(path)?;
        (0..frames.len())
            .map(|index| path.join(format!("slide-{:02}.png", index + 1)))
            .collect::<Vec<_>>()
    };
    for (frame, target) in frames.iter().zip(paths) {
        frame
            .save_png(&target)
            .map_err(|error| ContentError::Io(error.to_string()))?;
    }
    Ok(())
}

fn export_presentation_pdf(
    content: &ContentWorkspace,
    id: &str,
    path: &std::path::Path,
) -> Result<(), ContentError> {
    let (presentation, theme) = presentation_and_theme(content, id)?;
    let fonts = render::FontBook::embedded_only();
    let config = render::RenderConfig::full_hd();
    let bytes = render::render_presentation_pdf(&theme, &presentation, &config, &fonts)
        .map_err(|error| ContentError::Io(error.to_string()))?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

fn apply_editor_edit(
    content: &mut ContentWorkspace,
    edit: &PresentationEdit,
) -> Result<(), ContentError> {
    let layout_theme = if matches!(edit, PresentationEdit::ApplyLayout { .. }) {
        let theme_id = content
            .editor()
            .map(|editor| editor.presentation().theme_id.clone())
            .unwrap_or_default();
        Some(
            content
                .themes()
                .iter()
                .find(|theme| theme.id == theme_id)
                .cloned()
                .unwrap_or_else(|| content::builtin_themes()[0].clone()),
        )
    } else {
        None
    };
    content.edit_open(|editor| {
        match edit {
            PresentationEdit::AddSlide => {
                editor.add_slide()?;
            }
            PresentationEdit::DuplicateSelectedSlides => {
                editor.duplicate_selected_slides()?;
            }
            PresentationEdit::DeleteSelectedSlides => {
                editor.delete_selected_slides()?;
            }
            PresentationEdit::MoveSlide {
                slide_id,
                new_index,
            } => editor.move_slide(slide_id, *new_index)?,
            PresentationEdit::ReorderSlides { order } => editor.reorder_slides(order)?,
            PresentationEdit::SelectSlide { slide_id, additive } => {
                editor.select_slide(slide_id, *additive)?;
            }
            PresentationEdit::SelectSlides { slide_ids } => editor.select_slides(slide_ids)?,
            PresentationEdit::SelectElement {
                element_id,
                additive,
            } => editor.select_element(element_id, *additive)?,
            PresentationEdit::SelectAllElements => editor.select_all_elements()?,
            PresentationEdit::ClearElementSelection => editor.clear_element_selection(),
            PresentationEdit::StepSlide { delta } => editor.step_slide(*delta)?,
            PresentationEdit::AddText {
                content,
                bounds,
                style,
                name,
            } => {
                editor.add_text(content.clone(), *bounds, style.clone(), name.clone())?;
            }
            PresentationEdit::AddImage {
                source,
                bounds,
                fit,
                alt_text,
            } => {
                editor.add_image(source.clone(), *bounds, *fit, alt_text.clone())?;
            }
            PresentationEdit::AddVideo {
                source,
                bounds,
                poster,
            } => {
                editor.add_video(source.clone(), *bounds, poster.clone())?;
            }
            PresentationEdit::SetTextContent {
                element_id,
                content,
            } => editor.set_text_content(element_id, content.clone())?,
            PresentationEdit::UpdateTextStyle { element_id, patch } => {
                editor.update_text_style(element_id, patch.clone())?;
            }
            PresentationEdit::SetElementBounds { element_id, bounds } => {
                editor.set_element_bounds(element_id, *bounds)?;
            }
            PresentationEdit::UpdateImage {
                element_id,
                source,
                fit,
                alt_text,
            } => {
                editor.update_image(element_id, source.clone(), *fit, alt_text.clone())?;
            }
            PresentationEdit::UpdateVideo {
                element_id,
                source,
                poster,
                autoplay,
                loop_playback,
                muted,
            } => {
                editor.update_video(
                    element_id,
                    source.clone(),
                    poster.clone(),
                    *autoplay,
                    *loop_playback,
                    *muted,
                )?;
            }
            PresentationEdit::AddShape {
                shape,
                bounds,
                fill,
                name,
            } => {
                editor.add_shape(*shape, *bounds, *fill, name.clone())?;
            }
            PresentationEdit::UpdateShape { element_id, patch } => {
                editor.update_shape(element_id, patch.clone())?;
            }
            PresentationEdit::UpdateImageEffects { element_id, patch } => {
                editor.update_image_effects(element_id, patch.clone())?;
            }
            PresentationEdit::UpdateVideoEffects { element_id, patch } => {
                editor.update_video_effects(element_id, patch.clone())?;
            }
            PresentationEdit::SetElementName { element_id, name } => {
                editor.set_element_name(element_id, name.clone())?;
            }
            PresentationEdit::SetElementTransform {
                element_id,
                bounds,
                rotation_degrees,
                opacity,
            } => {
                editor.set_element_transform(
                    element_id,
                    *bounds,
                    *rotation_degrees,
                    *opacity,
                )?;
            }
            PresentationEdit::ReorderElement {
                element_id,
                new_index,
            } => {
                editor.reorder_element(element_id, *new_index)?;
            }
            PresentationEdit::GroupSelectedElements => {
                editor.group_selected_elements()?;
            }
            PresentationEdit::UngroupSelectedElements => {
                editor.ungroup_selected_elements()?;
            }
            PresentationEdit::DuplicateSelectedElements => {
                editor.duplicate_selected_elements()?;
            }
            PresentationEdit::AlignSelectedElements { alignment } => {
                editor.align_selected_elements(*alignment)?;
            }
            PresentationEdit::ApplyLayout {
                layout_id,
                replace,
            } => {
                let theme = layout_theme
                    .clone()
                    .unwrap_or_else(|| content::builtin_themes()[0].clone());
                editor.apply_layout(layout_id, &theme, *replace)?;
            }
            PresentationEdit::SetElementVisible {
                element_id,
                visible,
            } => editor.set_element_visible(element_id, *visible)?,
            PresentationEdit::SetElementLocked { element_id, locked } => {
                editor.set_element_locked(element_id, *locked)?;
            }
            PresentationEdit::DeleteSelectedElements => {
                editor.delete_selected_elements()?;
            }
            PresentationEdit::NudgeSelectedElements { dx, dy } => {
                editor.nudge_selected_elements(*dx, *dy)?;
            }
            PresentationEdit::CopySelection => {
                editor.copy()?;
            }
            PresentationEdit::Paste => editor.paste()?,
            PresentationEdit::Undo => editor.undo()?,
            PresentationEdit::Redo => editor.redo()?,
            PresentationEdit::SetSlideName { slide_id, name } => {
                editor.set_slide_name(slide_id, name.clone())?;
            }
            PresentationEdit::SetSlideNotes { slide_id, notes } => {
                editor.set_slide_notes(slide_id, notes.clone())?;
            }
            PresentationEdit::SetSlideHidden { slide_id, hidden } => {
                editor.set_slide_hidden(slide_id, *hidden)?;
            }
            PresentationEdit::SetSlideAutoAdvance { slide_id, seconds } => {
                editor.set_slide_auto_advance(slide_id, *seconds)?;
            }
            PresentationEdit::SetPresentationSettings { settings } => {
                editor.set_settings(settings.clone())?;
            }
            PresentationEdit::SetSlideBackground {
                slide_id,
                background,
            } => {
                editor.set_slide_background(slide_id, background.clone())?;
            }
            PresentationEdit::SetSlideTransition {
                slide_id,
                transition,
            } => {
                editor.set_slide_transition(slide_id, transition.clone())?;
            }
            PresentationEdit::SetAllTransitions { transition } => {
                editor.set_all_transitions(transition.clone())?;
            }
            PresentationEdit::SetTheme { theme_id } => {
                editor.set_theme(theme_id.clone())?;
            }
            PresentationEdit::SetMetadata { metadata } => {
                editor.set_metadata(metadata.clone())?;
            }
        }
        Ok(())
    })
}

fn apply_content_action(
    content: &mut ContentWorkspace,
    action: &ContentAction,
) -> Result<Option<String>, ContentError> {
    let text = match action {
        ContentAction::CreatePresentation { title } => {
            content.create_presentation(title.clone())?;
            None
        }
        ContentAction::OpenPresentation { id } => {
            content.open_presentation(id)?;
            None
        }
        ContentAction::DuplicatePresentation { id } => {
            content.duplicate_presentation(id)?;
            None
        }
        ContentAction::DeletePresentation { id } => {
            content.delete_presentation(id)?;
            None
        }
        ContentAction::Refresh => None,
        ContentAction::SetPresentationQuery { query } => {
            content.set_presentation_query(query.clone());
            None
        }
        ContentAction::ImportPresentationJson { json } => {
            content.import_presentation(json)?;
            None
        }
        ContentAction::ImportPresentationFromPath { path } => {
            content.import_presentation_from_path(std::path::Path::new(path))?;
            None
        }
        ContentAction::ExportPresentationToPath { id, path } => {
            content.export_presentation_to_path(id, std::path::Path::new(path))?;
            None
        }
        ContentAction::ExportPresentationPngToPath { id, path } => {
            export_presentation_pngs(content, id, std::path::Path::new(path))?;
            None
        }
        ContentAction::ExportPresentationPdfToPath { id, path } => {
            export_presentation_pdf(content, id, std::path::Path::new(path))?;
            None
        }
        ContentAction::EditPresentation { edit } => {
            apply_editor_edit(content, edit)?;
            None
        }
        ContentAction::CreateTheme {
            name,
            base_theme_id,
        } => {
            content.create_theme(name.clone(), base_theme_id)?;
            None
        }
        ContentAction::UpdateTheme { theme } => {
            content.update_theme(theme.clone())?;
            None
        }
        ContentAction::DeleteTheme { id } => {
            content.delete_theme(id)?;
            None
        }
        ContentAction::SetActiveTheme { theme_id } => {
            content.set_active_theme(theme_id)?;
            None
        }
        ContentAction::UpdateSlideSettings { scope, patch } => {
            content.update_slide_settings(*scope, patch)?;
            None
        }
        ContentAction::ResetSlideSettings { scope } => {
            content.reset_slide_settings(*scope);
            None
        }
        ContentAction::UpdatePreviewSlideContent {
            content: main_text,
            top_line,
            bottom_line,
            notes,
        } => {
            content.update_preview_slide_content(
                main_text.clone(),
                top_line.clone(),
                bottom_line.clone(),
                notes.clone(),
            )?;
            None
        }
        ContentAction::InstallMediaAsset { asset } => {
            content.install_media_asset(asset.clone())?;
            None
        }
        ContentAction::DeleteMediaAsset { id } => {
            content.delete_media_asset(id)?;
            None
        }
        ContentAction::SetGlobalBackground { background } => {
            content.set_global_background(background.clone())?;
            None
        }
        ContentAction::SetServiceItemBackground {
            item_id,
            background,
        } => {
            content.set_item_background(item_id.as_deref(), background.clone())?;
            None
        }
        ContentAction::SetSlideMediaBackground {
            slide_id,
            background,
        } => {
            content.set_slide_media_background(slide_id.as_deref(), background.clone())?;
            None
        }
        ContentAction::ClearAllBackgrounds => {
            content.clear_all_backgrounds();
            None
        }
        ContentAction::PreviewMediaAsset { asset_id } => {
            content.preview_media_asset(asset_id.as_deref())?;
            None
        }
        ContentAction::AddMediaAssetToService {
            asset_id,
            after_item_id,
            go_live,
        } => {
            content.add_media_asset_to_service(asset_id, after_item_id.as_deref(), *go_live)?;
            None
        }
        ContentAction::CreateSong { song } => {
            content.create_song(song.clone())?;
            None
        }
        ContentAction::UpdateSong { song } => {
            content.update_song(song.clone())?;
            None
        }
        ContentAction::DeleteSong { id } => {
            content.delete_song(id)?;
            None
        }
        ContentAction::SelectSong { id } => {
            content.select_song(id)?;
            None
        }
        ContentAction::SetSongQuery { query } => {
            content.set_song_query(query.clone());
            None
        }
        ContentAction::SetSongFilter { filter } => {
            content.set_song_filter(filter.clone());
            None
        }
        ContentAction::ConvertSong {
            song_id,
            arrangement_id,
        } => {
            content.convert_song_to_presentation(song_id, arrangement_id.as_deref())?;
            None
        }
        ContentAction::SaveSong { song, usage } => {
            content.save_song_with_usage(song.clone(), *usage)?;
            None
        }
        ContentAction::UseSong { song_id, usage } => {
            content.use_song(song_id, *usage)?;
            None
        }
        ContentAction::ImportSongs { json, policy } => {
            let (imported, skipped) = content.import_songs(json, *policy)?;
            Some(format!(
                "Imported {imported} song(s); skipped {skipped} existing song(s)."
            ))
        }
        ContentAction::ImportSongsFromPath { path, policy } => {
            let (imported, skipped) =
                content.import_songs_from_path(std::path::Path::new(path), *policy)?;
            Some(format!(
                "Imported {imported} song(s); skipped {skipped} existing song(s)."
            ))
        }
        ContentAction::ExportSongsToPath { path } => {
            content.export_songs_to_path(std::path::Path::new(path))?;
            None
        }
        ContentAction::ExportSongs => None,
        ContentAction::InstallBibleTranslation { json } => {
            content.install_bible_translation(json)?;
            None
        }
        ContentAction::ImportBibleTranslationFromPath { path } => {
            content.install_bible_translation_from_path(std::path::Path::new(path))?;
            None
        }
        ContentAction::ImportBibleTranslationFile {
            path,
            name,
            abbreviation,
        } => {
            content.import_bible_translation_file(
                std::path::Path::new(path),
                name,
                abbreviation,
            )?;
            None
        }
        ContentAction::InstallBundledBibleTranslation { id } => {
            content.install_bundled_bible_translation(id)?;
            None
        }
        ContentAction::ExportActiveBibleTranslationToPath { path } => {
            let active_id = content
                .bible()
                .active_translation_id
                .clone()
                .ok_or_else(|| {
                    content::ContentError::Empty("no Bible translation is selected".to_owned())
                })?;
            content.export_bible_translation_to_path(&active_id, std::path::Path::new(path))?;
            None
        }
        ContentAction::ExportBibleTranslationToPath { id, path } => {
            content.export_bible_translation_to_path(id, std::path::Path::new(path))?;
            None
        }
        ContentAction::UninstallBibleTranslation { id } => {
            content.uninstall_bible_translation(id)?;
            None
        }
        ContentAction::SelectBibleTranslation { id } => {
            content.select_bible_translation(id)?;
            None
        }
        ContentAction::SelectBiblePassage {
            translation_id,
            book,
            chapter,
            verse,
            end_verse,
        } => {
            content.select_bible_passage(
                translation_id.as_deref(),
                book.as_deref(),
                *chapter,
                *verse,
                *end_verse,
            )?;
            None
        }
        ContentAction::SetBibleWholeChapter { enabled } => {
            content.set_bible_whole_chapter(*enabled)?;
            None
        }
        ContentAction::SetBibleParallel {
            enabled,
            translation_id,
        } => {
            content.set_bible_parallel(*enabled, translation_id.as_deref())?;
            None
        }
        ContentAction::ClearBibleParallel => {
            content.clear_bible_parallel()?;
            None
        }
        ContentAction::TranslateBibleToParallel => {
            content.translate_bible_to_parallel()?;
            None
        }
        ContentAction::SetBibleSearch { query } => {
            content.set_bible_search(query)?;
            None
        }
        ContentAction::UseBiblePassage {
            options,
            add_to_service,
            go_live,
        } => {
            content.use_selected_bible_passage(options, *add_to_service, *go_live)?;
            None
        }
        ContentAction::SearchBible { .. } => None,
        ContentAction::ExportBibleTranslation { .. } => None,
        ContentAction::CreateBiblePresentation { options } => {
            content.add_bible_passage_to_presentation(options)?;
            None
        }
        ContentAction::AddBibleChapterToService { book, chapter } => {
            content.add_bible_chapter_to_service(book, *chapter)?;
            None
        }
        ContentAction::AddBibleVerseToService {
            book,
            chapter,
            verse,
        } => {
            content.add_bible_verse_to_service(book, *chapter, *verse)?;
            None
        }
        ContentAction::CreateBiblePresentationForPassage {
            book,
            chapter,
            start_verse,
            end_verse,
        } => {
            content.create_bible_presentation_for_passage(
                book,
                *chapter,
                *start_verse,
                *end_verse,
            )?;
            None
        }
        ContentAction::PreviewBibleVerse {
            book,
            chapter,
            verse,
        } => {
            content.preview_bible_verse(book, *chapter, *verse)?;
            None
        }
        ContentAction::TakeBibleVerseLive {
            book,
            chapter,
            verse,
        } => {
            content.take_bible_verse_live(book, *chapter, *verse)?;
            None
        }
        ContentAction::AppendBibleVerseToActiveItem {
            book,
            chapter,
            verse,
        } => {
            content.append_bible_verse_to_active_item(book, *chapter, *verse)?;
            None
        }
        ContentAction::CreateService { title, template_id } => {
            content.create_service(title.clone(), template_id.as_deref())?;
            None
        }
        ContentAction::DuplicateService { id } => {
            content.duplicate_service(id)?;
            None
        }
        ContentAction::DeleteService { id } => {
            content.delete_service(id)?;
            None
        }
        ContentAction::ApplyServiceTemplate { template_id } => {
            content.apply_service_template(template_id)?;
            None
        }
        ContentAction::ClearServiceItems => {
            content.clear_service_items()?;
            None
        }
        ContentAction::SelectService { id } => {
            content.select_service(id)?;
            None
        }
        ContentAction::SelectServiceItem { id } => {
            content.select_service_item(id)?;
            None
        }
        ContentAction::AddServiceItem {
            item,
            after_item_id,
        } => {
            content.add_service_item(item.clone(), after_item_id.as_deref())?;
            None
        }
        ContentAction::UpdateServiceItemFields {
            item_id,
            title,
            detail,
            duration_minutes,
            cue,
            notes,
        } => {
            content.update_service_item_fields(
                item_id,
                title.clone(),
                detail.clone(),
                *duration_minutes,
                cue.clone(),
                notes.clone(),
            )?;
            None
        }
        ContentAction::DuplicateServiceItem { item_id } => {
            content.duplicate_service_item(item_id)?;
            None
        }
        ContentAction::RemoveServiceItem { item_id } => {
            content.remove_service_item(item_id)?;
            None
        }
        ContentAction::MoveServiceItem { item_id, new_index } => {
            content.move_service_item(item_id, *new_index)?;
            None
        }
        ContentAction::ReorderServiceItems { order } => {
            content.reorder_service_items(order)?;
            None
        }
        ContentAction::UpdateServiceItem { item } => {
            content.update_service_item(item.clone())?;
            None
        }
        ContentAction::SetServiceNotes { notes } => {
            content.set_service_notes(notes.clone())?;
            None
        }
        ContentAction::UpdateServiceMeta {
            title,
            scheduled_for,
        } => {
            content.update_service_meta(title.clone(), scheduled_for.clone())?;
            None
        }
        ContentAction::AddSongToService {
            song_id,
            arrangement_id,
            after_item_id,
        } => {
            content.add_song_to_service(
                song_id,
                arrangement_id.clone(),
                after_item_id.as_deref(),
            )?;
            None
        }
        ContentAction::AddSelectedBibleToService { after_item_id } => {
            content.add_selected_bible_to_service(after_item_id.as_deref())?;
            None
        }
        ContentAction::AddPresentationToService {
            presentation_id,
            after_item_id,
        } => {
            content.add_presentation_to_service(presentation_id, after_item_id.as_deref())?;
            None
        }
        ContentAction::AddServiceTemplate { template } => {
            content.add_service_template(template.clone())?;
            None
        }
        ContentAction::LaunchServiceItem { item_id } => {
            let outcome = content.launch_service_item(item_id.as_deref())?;
            Some(serde_json::to_string(&outcome)?)
        }
        ContentAction::SelectPreviewSlide { slide_id } => {
            content.select_preview_slide(slide_id)?;
            None
        }
        ContentAction::StepPreview { delta } => {
            content.step_preview(*delta)?;
            None
        }
        ContentAction::SendPreviewToProgram => {
            content.send_preview_to_program()?;
            None
        }
        ContentAction::ProgramNext => {
            content.program_next()?;
            None
        }
        ContentAction::ProgramPrevious => {
            content.program_previous()?;
            None
        }
        ContentAction::ProgramGoto { index } => {
            content.program_goto(*index)?;
            None
        }
        ContentAction::ProgramBlack { black } => {
            content.set_program_black(*black);
            None
        }
        ContentAction::ProgramClear { cleared } => {
            content.set_program_clear(*cleared);
            None
        }
        ContentAction::ProgramLogo { logo } => {
            content.set_program_logo(*logo);
            None
        }
        ContentAction::ProgramRestore => {
            content.restore_program_output();
            None
        }
        ContentAction::SetTransitionOverride { transition } => {
            content.set_transition_override(transition.clone())?;
            None
        }
        ContentAction::RefreshDisplays { displays } => {
            let events = content.refresh_displays(displays.clone());
            Some(serde_json::to_string(&events)?)
        }
        ContentAction::AssignOutput {
            display_id,
            role,
            resolution,
            aspect_ratio,
            fullscreen,
        } => {
            content.assign_output(display_id, *role, *resolution, *aspect_ratio, *fullscreen)?;
            None
        }
        ContentAction::UnassignOutput { assignment_id } => {
            content.unassign_output(assignment_id)?;
            None
        }
        ContentAction::SetOutputEnabled {
            assignment_id,
            enabled,
        } => {
            content.set_output_enabled(assignment_id, *enabled)?;
            None
        }
        ContentAction::SetOutputResolution {
            assignment_id,
            resolution,
        } => {
            content.set_output_resolution(assignment_id, *resolution)?;
            None
        }
        ContentAction::SetOutputAspect {
            assignment_id,
            aspect_ratio,
        } => {
            content.set_output_aspect(assignment_id, *aspect_ratio)?;
            None
        }
        ContentAction::SetOutputFullscreen {
            assignment_id,
            fullscreen,
        } => {
            content.set_output_fullscreen(assignment_id, *fullscreen)?;
            None
        }
        ContentAction::ExportProject => None,
        ContentAction::ExportProjectToPath { .. } => None,
        ContentAction::ImportProject { json, policy } => {
            let report = content.import_project(json, *policy)?;
            Some(serde_json::to_string(&report)?)
        }
        ContentAction::ImportProjectFromPath { path, policy } => {
            let report = content.import_project_from_path(std::path::Path::new(path), *policy)?;
            Some(serde_json::to_string(&report)?)
        }
    };
    Ok(text)
}

struct ContentHandler;

impl CommandHandler for ContentHandler {
    fn kind(&self) -> CommandKind {
        CommandKind::Content
    }

    fn handle(
        &self,
        context: &mut CommandContext<'_>,
        command: &AppCommand,
    ) -> Result<CommandOutcome, CommandError> {
        let AppCommand::Content { action } = command else {
            return Err(CommandError::invalid_command(
                "content handler received a different command",
            ));
        };
        let action_name = content_action_name(action);
        // Read-only actions answer directly and never bump state or cause
        // persistence writes.
        match action.as_ref() {
            ContentAction::SearchBible {
                query,
                scope,
                limit,
            } => {
                let hits = context
                    .state
                    .content()
                    .search_bible(query, *scope, *limit)?;
                let text = serde_json::to_string(&hits)
                    .map_err(|error| CommandError::internal(error.to_string()))?;
                return Ok(CommandOutcome::ContentText {
                    action: action_name,
                    text,
                });
            }
            ContentAction::ExportSongs => {
                let text = context.state.content().export_songs()?;
                return Ok(CommandOutcome::ContentText {
                    action: action_name,
                    text,
                });
            }
            ContentAction::ExportBibleTranslation { id } => {
                let text = context.state.content().export_bible_translation(id)?;
                return Ok(CommandOutcome::ContentText {
                    action: action_name,
                    text,
                });
            }
            ContentAction::ExportProject => {
                let text = context.state.content().export_project()?;
                return Ok(CommandOutcome::ContentText {
                    action: action_name,
                    text,
                });
            }
            ContentAction::ExportProjectToPath { path } => {
                let path = std::path::Path::new(path);
                context.state.content().export_project_to_path(path)?;
                return Ok(CommandOutcome::ContentText {
                    action: action_name,
                    text: path.display().to_string(),
                });
            }
            _ => {}
        }
        mutate_content(context, &action_name, |content| {
            apply_content_action(content, action)
        })
    }
}

fn cmd_select_presentation(
    context: &mut CommandContext<'_>,
    command: &AppCommand,
) -> Result<CommandOutcome, CommandError> {
    let AppCommand::SelectPresentation { id } = command else {
        return Err(CommandError::invalid_command(
            "select_presentation handler received a different command",
        ));
    };
    mutate_content(context, "select_presentation", |content| {
        content.open_presentation(id)?;
        Ok(None)
    })
}

fn cmd_select_slide(
    context: &mut CommandContext<'_>,
    command: &AppCommand,
) -> Result<CommandOutcome, CommandError> {
    let AppCommand::SelectSlide {
        presentation_id,
        slide_id,
    } = command
    else {
        return Err(CommandError::invalid_command(
            "select_slide handler received a different command",
        ));
    };
    mutate_content(context, "select_slide", |content| {
        if content.runtime().preview_state().presentation_id.as_deref()
            != Some(presentation_id.as_str())
        {
            content.open_presentation(presentation_id)?;
        }
        content.select_preview_slide(slide_id)?;
        Ok(None)
    })
}

fn cmd_step_slide(
    context: &mut CommandContext<'_>,
    command: &AppCommand,
) -> Result<CommandOutcome, CommandError> {
    let AppCommand::StepSlide { delta } = command else {
        return Err(CommandError::invalid_command(
            "step_slide handler received a different command",
        ));
    };
    mutate_content(context, "step_slide", |content| {
        content.step_preview(*delta)?;
        Ok(None)
    })
}

fn cmd_update_slide(
    context: &mut CommandContext<'_>,
    command: &AppCommand,
) -> Result<CommandOutcome, CommandError> {
    let AppCommand::UpdateSlide {
        presentation_id,
        slide_id,
        patch,
    } = command
    else {
        return Err(CommandError::invalid_command(
            "update_slide handler received a different command",
        ));
    };
    let patch: SlidePatch = patch.clone();
    mutate_content(context, "update_slide", |content| {
        if content.runtime().preview_state().presentation_id.as_deref()
            != Some(presentation_id.as_str())
        {
            content.open_presentation(presentation_id)?;
        }
        if content.runtime().preview_state().slide_id.as_deref() != Some(slide_id.as_str()) {
            content.select_preview_slide(slide_id)?;
        }
        let first_text_id = content
            .presentations()
            .iter()
            .find(|presentation| &presentation.id == presentation_id)
            .and_then(|presentation| presentation.slide(slide_id))
            .and_then(|slide| {
                slide
                    .elements
                    .iter()
                    .find_map(|element| element.is_text().then(|| element.id.clone()))
            });
        let style_patch = TextStylePatch {
            font_size: patch.font_size.map(f32::from),
            bold: patch.bold,
            italic: patch.italic,
            align: patch.align.map(legacy_align),
            ..TextStylePatch::default()
        };
        let has_style_patch = patch.font_size.is_some()
            || patch.bold.is_some()
            || patch.italic.is_some()
            || patch.align.is_some();
        content.edit_open(|editor| {
            if let Some(title) = &patch.title {
                editor.set_slide_name(slide_id, title.clone())?;
            }
            if let Some(body) = &patch.body {
                match &first_text_id {
                    Some(element_id) => editor.set_text_content(element_id, body.clone())?,
                    None => {
                        let mut style = TextStyle::default();
                        style.font_size = patch.font_size.map(f32::from).unwrap_or(style.font_size);
                        style.bold = patch.bold.unwrap_or(style.bold);
                        style.italic = patch.italic.unwrap_or(style.italic);
                        if let Some(align) = patch.align {
                            style.align = legacy_align(align);
                        }
                        editor.add_text(
                            body.clone(),
                            Bounds::new(160.0, 170.0, 1600.0, 740.0),
                            style,
                            Some("Body".to_owned()),
                        )?;
                    }
                }
            }
            if has_style_patch && let Some(element_id) = &first_text_id {
                editor.update_text_style(element_id, style_patch.clone())?;
            }
            if let Some(background) = patch.background {
                editor.set_slide_background(slide_id, legacy_background(background))?;
            }
            Ok(())
        })?;
        Ok(None)
    })
}

fn cmd_select_song(
    context: &mut CommandContext<'_>,
    command: &AppCommand,
) -> Result<CommandOutcome, CommandError> {
    let AppCommand::SelectSong { id } = command else {
        return Err(CommandError::invalid_command(
            "select_song handler received a different command",
        ));
    };
    mutate_content(context, "select_song", |content| {
        content.select_song(id)?;
        Ok(None)
    })
}

fn cmd_set_song_query(
    context: &mut CommandContext<'_>,
    command: &AppCommand,
) -> Result<CommandOutcome, CommandError> {
    let AppCommand::SetSongQuery { query } = command else {
        return Err(CommandError::invalid_command(
            "set_song_query handler received a different command",
        ));
    };
    mutate_content(context, "set_song_query", |content| {
        content.set_song_query(query.clone());
        Ok(None)
    })
}

fn cmd_update_bible_selection(
    context: &mut CommandContext<'_>,
    command: &AppCommand,
) -> Result<CommandOutcome, CommandError> {
    let AppCommand::UpdateBibleSelection {
        translation_id,
        book,
        chapter,
        verse,
    } = command
    else {
        return Err(CommandError::invalid_command(
            "update_bible_selection handler received a different command",
        ));
    };
    mutate_content(context, "update_bible_selection", |content| {
        content.select_bible_passage(
            translation_id.as_deref(),
            book.as_deref(),
            *chapter,
            *verse,
            None,
        )?;
        Ok(None)
    })
}

fn cmd_select_service_item(
    context: &mut CommandContext<'_>,
    command: &AppCommand,
) -> Result<CommandOutcome, CommandError> {
    let AppCommand::SelectServiceItem { id } = command else {
        return Err(CommandError::invalid_command(
            "select_service_item handler received a different command",
        ));
    };
    mutate_content(context, "select_service_item", |content| {
        content.select_service_item(id)?;
        Ok(None)
    })
}

fn cmd_reset_preview_workspace(
    context: &mut CommandContext<'_>,
    command: &AppCommand,
) -> Result<CommandOutcome, CommandError> {
    if !matches!(command, AppCommand::ResetPreviewWorkspace) {
        return Err(CommandError::invalid_command(
            "reset_preview_workspace handler received a different command",
        ));
    }
    apply_workspace(context, |workspace| Ok(workspace.reset()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CommandSource;
    use app_config::{ConfigSource, NavigationSection, ThemePreference};
    use app_events::CorrelationId;
    use app_state::{
        AppInfo, ConfigSummary, PlatformSummary, SessionInfo, SessionSummary, StorageSummary,
        SubsystemState,
    };
    use chrono::DateTime;
    use storage::Storage;

    struct Fixture {
        _directory: tempfile::TempDir,
        state: AppState,
        config: ConfigStore,
        storage: Storage,
        events: EventBus,
        dispatcher: CommandDispatcher,
        session_id: i64,
    }

    impl Fixture {
        fn new() -> Self {
            let directory = tempfile::tempdir().expect("temp directory");
            let config_path = directory.path().join("config.toml");
            let config = ConfigStore::new(&config_path);
            config.save(&AppConfig::default()).expect("seed config");
            let database_path = directory.path().join("app.db");
            let storage =
                Storage::open(&database_path, directory.path().join("backups")).expect("storage");
            let session = storage
                .begin_session("0.1.0", "test platform")
                .expect("session");
            let info = AppInfo {
                app_version: "0.1.0".to_owned(),
                platform: PlatformSummary {
                    operating_system: "TestOS".to_owned(),
                    version: Some("1".to_owned()),
                    architecture: "test-arch".to_owned(),
                    display_enumeration: false,
                    device_enumeration: false,
                    system_notifications: false,
                },
                config: ConfigSummary {
                    version: app_config::CONFIG_VERSION,
                    path: config_path.display().to_string(),
                    source: ConfigSource::File,
                    backup_path: None,
                },
                storage: StorageSummary {
                    schema_version: storage.schema_version(),
                    path: database_path.display().to_string(),
                    migration_backup_path: None,
                    previous_session: Some(SessionSummary {
                        id: 0,
                        started_at: DateTime::from_timestamp(0, 0).expect("epoch"),
                        ended_at: Some(DateTime::from_timestamp(1, 0).expect("epoch")),
                    }),
                    session_count: 1,
                },
                log_directory: directory.path().join("logs").display().to_string(),
                session: SessionInfo {
                    id: session.id,
                    started_at: session.started_at,
                },
            };
            let mut state = AppState::new(
                AppConfig::default(),
                info,
                vec![SubsystemState::initialized(
                    "storage",
                    "Storage",
                    "SQLite",
                    "schema v1",
                    None,
                )],
                Vec::new(),
            );
            state.mark_ready().expect("ready");

            Self {
                _directory: directory,
                state,
                config,
                storage,
                events: EventBus::default(),
                dispatcher: CommandDispatcher::with_default_handlers(),
                session_id: session.id,
            }
        }

        fn dispatch(
            &mut self,
            command: AppCommand,
        ) -> (CorrelationId, Result<CommandOutcome, CommandError>) {
            let envelope = CommandEnvelope::new(CommandSource::Api, command);
            let correlation = envelope.id;
            let mut context = CommandContext {
                state: &mut self.state,
                config: &self.config,
                storage: &self.storage,
                events: &self.events,
                correlation_id: correlation,
            };
            let result = self.dispatcher.dispatch(&mut context, &envelope);
            (correlation, result)
        }

        fn history(&self) -> Vec<app_events::EventEnvelope> {
            self.events.subscribe_with_history().history
        }
    }

    #[test]
    fn default_dispatcher_registers_every_command_kind() {
        let fixture = Fixture::new();
        for kind in CommandKind::ALL {
            assert!(
                fixture.dispatcher.contains(kind),
                "missing handler for {}",
                kind.name()
            );
        }
    }

    #[test]
    fn set_theme_persists_mutates_and_emits_a_correlated_event() {
        let mut fixture = Fixture::new();
        let (correlation, result) = fixture.dispatch(AppCommand::SetTheme {
            theme: ThemePreference::Light,
        });
        assert_eq!(
            result.expect("theme command"),
            CommandOutcome::ThemeSet {
                theme: ThemePreference::Light
            }
        );

        assert_eq!(fixture.state.settings().theme, ThemePreference::Light);
        assert_eq!(fixture.state.revision(), 2);
        let history = fixture.history();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].correlation_id, Some(correlation));
        match &history[0].event {
            AppEvent::SettingsChanged {
                settings,
                changed,
                revision,
            } => {
                assert_eq!(settings.theme, ThemePreference::Light);
                assert_eq!(changed, &vec![app_state::SettingKey::Theme]);
                assert_eq!(*revision, 2);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        let saved = fixture.config.load().expect("saved config");
        assert_eq!(saved.config.appearance.theme, ThemePreference::Light);
    }

    #[test]
    fn repeating_the_same_setting_is_idempotent_and_emits_nothing() {
        let mut fixture = Fixture::new();
        let (_, result) = fixture.dispatch(AppCommand::SetTheme {
            theme: ThemePreference::Dark,
        });
        assert_eq!(
            result.expect("no-op theme command"),
            CommandOutcome::ThemeSet {
                theme: ThemePreference::Dark
            }
        );
        assert_eq!(fixture.state.revision(), 1);
        assert!(fixture.history().is_empty());
    }

    #[test]
    fn persistence_failure_leaves_state_and_events_unchanged() {
        let mut fixture = Fixture::new();
        std::fs::remove_file(fixture.config.path()).expect("remove config");
        std::fs::create_dir(fixture.config.path()).expect("block config path with a directory");

        let (correlation, result) = fixture.dispatch(AppCommand::SetTheme {
            theme: ThemePreference::Light,
        });
        let error = result.expect_err("persistence must fail");
        assert_eq!(error.code, CommandErrorCode::Persistence);
        assert_eq!(fixture.state.settings().theme, ThemePreference::Dark);
        assert_eq!(fixture.state.revision(), 1);
        assert!(
            fixture
                .history()
                .iter()
                .all(|envelope| envelope.correlation_id != Some(correlation)),
            "a failed command must not publish a confirmed change"
        );
        assert!(fixture.history().is_empty());
    }

    #[test]
    fn navigate_updates_the_active_section() {
        let mut fixture = Fixture::new();
        let (_, result) = fixture.dispatch(AppCommand::Navigate {
            section: NavigationSection::Activity,
        });
        assert_eq!(
            result.expect("navigate"),
            CommandOutcome::Navigated {
                section: NavigationSection::Activity
            }
        );
        assert_eq!(
            fixture.state.settings().active_section,
            NavigationSection::Activity
        );
        assert_eq!(
            fixture
                .config
                .load()
                .expect("config")
                .config
                .navigation
                .active_section,
            NavigationSection::Activity
        );
    }

    #[test]
    fn request_snapshot_emits_resync_without_changing_revision() {
        let mut fixture = Fixture::new();
        let revision = fixture.state.revision();
        let (correlation, result) = fixture.dispatch(AppCommand::RequestSnapshot);
        match result.expect("snapshot") {
            CommandOutcome::Snapshot(snapshot) => assert_eq!(snapshot.revision, revision),
            other => panic!("unexpected outcome: {other:?}"),
        }
        assert_eq!(fixture.state.revision(), revision);
        let history = fixture.history();
        assert_eq!(history.len(), 1);
        assert!(matches!(history[0].event, AppEvent::StateResynced { .. }));
        assert_eq!(history[0].correlation_id, Some(correlation));
    }

    #[test]
    fn shutdown_closes_the_session_and_publishes_both_lifecycle_transitions() {
        let mut fixture = Fixture::new();
        let (_, result) = fixture.dispatch(AppCommand::Shutdown);
        assert_eq!(
            result.expect("shutdown"),
            CommandOutcome::ShutdownComplete {
                session_closed: true
            }
        );
        assert_eq!(fixture.state.lifecycle(), LifecycleState::Stopped);
        assert_eq!(fixture.state.revision(), 3);

        let history = fixture.history();
        let lifecycle: Vec<_> = history
            .iter()
            .filter_map(|envelope| match envelope.event {
                AppEvent::LifecycleChanged {
                    previous,
                    current,
                    revision,
                } => Some((previous, current, revision)),
                _ => None,
            })
            .collect();
        assert_eq!(
            lifecycle,
            vec![
                (LifecycleState::Ready, LifecycleState::ShuttingDown, 2),
                (LifecycleState::ShuttingDown, LifecycleState::Stopped, 3),
            ]
        );
        let session = fixture
            .storage
            .latest_session()
            .expect("latest session")
            .expect("session row");
        assert_eq!(session.id, fixture.session_id);
        assert!(session.ended_at.is_some());
    }

    #[test]
    fn shutdown_still_stops_when_the_session_was_already_closed() {
        let mut fixture = Fixture::new();
        fixture
            .storage
            .end_session(fixture.session_id, Utc::now())
            .expect("pre-close session");

        let (_, result) = fixture.dispatch(AppCommand::Shutdown);
        assert_eq!(
            result.expect("shutdown continues"),
            CommandOutcome::ShutdownComplete {
                session_closed: false
            }
        );
        assert_eq!(fixture.state.lifecycle(), LifecycleState::Stopped);
        let history = fixture.history();
        assert!(
            history
                .iter()
                .any(|envelope| matches!(envelope.event, AppEvent::Notice { .. }))
        );
    }

    #[test]
    fn shutdown_is_rejected_before_the_core_is_ready() {
        let fixture = Fixture::new();
        let mut state = AppState::new(
            AppConfig::default(),
            AppInfo {
                app_version: "0.1.0".to_owned(),
                platform: PlatformSummary {
                    operating_system: "TestOS".to_owned(),
                    version: None,
                    architecture: "test-arch".to_owned(),
                    display_enumeration: false,
                    device_enumeration: false,
                    system_notifications: false,
                },
                config: ConfigSummary {
                    version: 1,
                    path: fixture.config.path().display().to_string(),
                    source: ConfigSource::File,
                    backup_path: None,
                },
                storage: StorageSummary {
                    schema_version: 1,
                    path: fixture.storage.path().display().to_string(),
                    migration_backup_path: None,
                    previous_session: None,
                    session_count: 1,
                },
                log_directory: "logs".to_owned(),
                session: SessionInfo {
                    id: fixture.session_id,
                    started_at: DateTime::from_timestamp(0, 0).expect("epoch"),
                },
            },
            Vec::new(),
            Vec::new(),
        );
        assert_eq!(state.lifecycle(), LifecycleState::Initializing);
        let mut context = CommandContext {
            state: &mut state,
            config: &fixture.config,
            storage: &fixture.storage,
            events: &fixture.events,
            correlation_id: CorrelationId::new(),
        };
        let envelope = CommandEnvelope::new(CommandSource::Host, AppCommand::Shutdown);
        let error = fixture
            .dispatcher
            .dispatch(&mut context, &envelope)
            .expect_err("shutdown before ready");
        assert_eq!(error.code, CommandErrorCode::InvalidState);
        assert_eq!(state.lifecycle(), LifecycleState::Initializing);
    }

    fn command(action: ContentAction) -> AppCommand {
        AppCommand::Content {
            action: Box::new(action),
        }
    }

    #[test]
    fn content_presentation_editing_persists_and_emits() {
        let mut fixture = Fixture::new();
        let (_, result) = fixture.dispatch(command(ContentAction::CreatePresentation {
            title: "Easter Sunday".to_owned(),
        }));
        assert!(matches!(result, Ok(CommandOutcome::ContentUpdated { .. })));
        let snapshot = fixture.state.snapshot();
        let created = snapshot
            .content
            .presentations
            .iter()
            .find(|presentation| presentation.metadata.title == "Easter Sunday")
            .expect("created presentation");
        let id = created.id.clone();
        assert_eq!(
            snapshot.content.editor.presentation_id.as_deref(),
            Some(id.as_str())
        );
        assert!(matches!(
            fixture.history().last().map(|event| &event.event),
            Some(AppEvent::ContentChanged { .. })
        ));

        let (_, result) = fixture.dispatch(command(ContentAction::EditPresentation {
            edit: PresentationEdit::AddSlide,
        }));
        assert!(result.is_ok());
        let (_, result) = fixture.dispatch(command(ContentAction::EditPresentation {
            edit: PresentationEdit::AddText {
                content: "He is risen".to_owned(),
                bounds: content::Bounds::new(160.0, 300.0, 1600.0, 400.0),
                style: content::TextStyle::default(),
                name: None,
            },
        }));
        assert!(result.is_ok());
        let (_, result) = fixture.dispatch(command(ContentAction::EditPresentation {
            edit: PresentationEdit::UpdateTextStyle {
                element_id: fixture
                    .state
                    .content()
                    .editor()
                    .expect("editor")
                    .selected_element_ids()
                    .iter()
                    .next()
                    .cloned()
                    .expect("selected element"),
                patch: content::TextStylePatch {
                    bold: Some(true),
                    font_size: Some(96.0),
                    ..content::TextStylePatch::default()
                },
            },
        }));
        assert!(result.is_ok());
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::CopySelection,
            }))
            .1
            .expect("copy");
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::Paste,
            }))
            .1
            .expect("paste");
        let editor = fixture.state.content().editor().expect("editor");
        assert_eq!(editor.active_slide().expect("slide").elements.len(), 2);
        assert_eq!(editor.undo_len(), 4);
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::Undo,
            }))
            .1
            .expect("undo");
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::Redo,
            }))
            .1
            .expect("redo");

        // The generated persistence records rebuild the same content.
        let documents = fixture.storage.list_content_documents().expect("documents");
        let records: Vec<content::ContentRecord> = documents
            .into_iter()
            .map(|document| content::ContentRecord {
                kind: document.kind,
                id: document.id,
                schema_version: u32::try_from(document.schema_version).expect("version"),
                data: document.data,
                updated_at: document.updated_at,
            })
            .collect();
        let restored = ContentWorkspace::from_records(&records).expect("restore content");
        let presentation = restored
            .presentations()
            .iter()
            .find(|presentation| presentation.id == id)
            .expect("restored presentation");
        assert_eq!(presentation.slides.len(), 2);
        assert_eq!(presentation.slides[1].elements.len(), 2);
        assert!(presentation.slides[1].first_text().is_some());
    }

    #[test]
    fn content_song_bible_service_and_program_actions_work() {
        let mut fixture = Fixture::new();
        let song_id = fixture
            .state
            .content()
            .songs()
            .first()
            .expect("seed song")
            .id
            .clone();
        let (_, result) = fixture.dispatch(command(ContentAction::ConvertSong {
            song_id: song_id.clone(),
            arrangement_id: None,
        }));
        assert!(matches!(result, Ok(CommandOutcome::ContentUpdated { .. })));
        let converted_id = fixture
            .state
            .content()
            .runtime()
            .preview_state()
            .presentation_id
            .clone()
            .expect("preview presentation");
        assert!(converted_id != song_id);
        assert!(fixture.state.content().presentations().len() >= 3);

        let (_, result) = fixture.dispatch(command(ContentAction::SelectBiblePassage {
            translation_id: None,
            book: Some("John".to_owned()),
            chapter: Some(3),
            verse: Some(16),
            end_verse: Some(17),
        }));
        assert!(result.is_ok());
        assert_eq!(
            fixture
                .state
                .content()
                .bible()
                .selected_reference()
                .as_deref(),
            Some("John 3:16-17")
        );
        let (_, result) = fixture.dispatch(command(ContentAction::CreateBiblePresentation {
            options: content::BibleFormatOptions::default(),
        }));
        assert!(result.is_ok());
        let bible_title = fixture
            .state
            .content()
            .presentations()
            .last()
            .expect("bible presentation")
            .metadata
            .title
            .clone();
        assert!(bible_title.contains("John 3:16-17"));

        // Launching a seeded service song item produces slides in Preview.
        let outcome = fixture
            .dispatch(command(ContentAction::LaunchServiceItem { item_id: None }))
            .1
            .expect("launch selected item");
        let CommandOutcome::ContentText { text, .. } = outcome else {
            panic!("launch should return a text report");
        };
        assert!(text.contains("presentation_id"));
        assert!(
            fixture
                .state
                .content()
                .runtime()
                .preview_state()
                .presentation_id
                .is_some()
        );

        // Open a multi-slide presentation, send it to air and advance Program
        // independently from Preview.
        fixture
            .dispatch(command(ContentAction::OpenPresentation {
                id: "pres-welcome".to_owned(),
            }))
            .1
            .expect("open");
        fixture
            .dispatch(command(ContentAction::SelectPreviewSlide {
                slide_id: fixture
                    .state
                    .content()
                    .runtime()
                    .preview_state()
                    .slide_id
                    .clone()
                    .expect("slide"),
            }))
            .1
            .expect("select");
        let preview_index = fixture
            .state
            .content()
            .runtime()
            .preview_state()
            .slide_index;
        fixture
            .dispatch(command(ContentAction::SendPreviewToProgram))
            .1
            .expect("send");
        fixture
            .dispatch(command(ContentAction::ProgramNext))
            .1
            .expect("next");
        let snapshot = fixture.state.snapshot();
        assert_eq!(
            snapshot.content.runtime.program_state().slide_index,
            Some(1)
        );
        assert_eq!(
            snapshot.content.runtime.preview_state().slide_index,
            preview_index
        );
        fixture
            .dispatch(command(ContentAction::ProgramBlack { black: true }))
            .1
            .expect("black");
        fixture
            .dispatch(command(ContentAction::ProgramClear { cleared: true }))
            .1
            .expect("clear");
        assert!(fixture.state.content().runtime().program_state().black);
        assert!(fixture.state.content().runtime().program_state().cleared);
        fixture
            .dispatch(command(ContentAction::ProgramRestore))
            .1
            .expect("restore");
        assert!(!fixture.state.content().runtime().program_state().black);

        // Display enumeration, assignment and output plans.
        let display = content::Display {
            id: "test-display".to_owned(),
            name: "Test Projector".to_owned(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            scale_factor: Some(1.0),
            primary: true,
            connected: true,
        };
        fixture
            .dispatch(command(ContentAction::RefreshDisplays {
                displays: vec![display],
            }))
            .1
            .expect("displays");
        fixture
            .dispatch(command(ContentAction::AssignOutput {
                display_id: "test-display".to_owned(),
                role: content::OutputRole::Audience,
                resolution: Some(content::OutputResolution::HD),
                aspect_ratio: content::AspectRatio::Ratio16x9,
                fullscreen: true,
            }))
            .1
            .expect("assign output");
        let snapshot = fixture.state.snapshot();
        assert_eq!(snapshot.content.outputs.assignments.len(), 1);
        let plans = snapshot
            .content
            .outputs
            .output_plans(&snapshot.content.runtime);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].surface.resolution, content::OutputResolution::HD);
        assert_eq!(
            plans[0].program_revision,
            snapshot.content.runtime.program_state().revision
        );
    }

    #[test]
    fn phase3_metadata_and_bible_catalog_actions_work() {
        let mut fixture = Fixture::new();
        let profile = r#"{"name":"Grace Church","tagline":"Welcome","logoUrl":""}"#;
        let (_, result) = fixture.dispatch(AppCommand::SetMetadata {
            key: "church.profile".to_owned(),
            value: profile.to_owned(),
        });
        assert!(matches!(
            result,
            Ok(CommandOutcome::MetadataSet { ref key }) if key == "church.profile"
        ));
        assert_eq!(
            fixture.state.metadata().get("church.profile").map(String::as_str),
            Some(profile)
        );
        let history = fixture.history();
        assert!(history.iter().any(|envelope| matches!(
            &envelope.event,
            AppEvent::MetadataChanged { key, value, .. }
                if key == "church.profile" && value == profile
        )));

        // Empty, oversized and secret metadata are rejected before persistence.
        assert!(fixture
            .dispatch(AppCommand::SetMetadata {
                key: "  ".to_owned(),
                value: "x".to_owned(),
            })
            .1
            .is_err());
        assert!(fixture
            .dispatch(AppCommand::SetMetadata {
                key: "stream_key".to_owned(),
                value: "secret".to_owned(),
            })
            .1
            .is_err());
        assert!(fixture
            .dispatch(AppCommand::SetMetadata {
                key: "ticker.announcements".to_owned(),
                value: "x".repeat(512 * 1024 + 1),
            })
            .1
            .is_err());
        assert!(!fixture.state.metadata().contains_key("stream_key"));

        // The 14-entry manifest catalogue is exposed through the read model.
        let snapshot = fixture.state.snapshot();
        assert_eq!(snapshot.content.bible.catalog.len(), 14);
        assert_eq!(snapshot.content.bible.translations.len(), 14);

        // Export the bundled ASV package, uninstall it, then re-import it from
        // the exported file and finally restore it via the bundled installer.
        let export_path = fixture._directory.path().join("asv-export.json");
        fixture
            .dispatch(command(ContentAction::ExportBibleTranslationToPath {
                id: "bible-eng-asv".to_owned(),
                path: export_path.display().to_string(),
            }))
            .1
            .expect("export ASV");
        assert!(export_path.is_file());
        fixture
            .dispatch(command(ContentAction::UninstallBibleTranslation {
                id: "bible-eng-asv".to_owned(),
            }))
            .1
            .expect("uninstall ASV");
        assert_eq!(fixture.state.content().bible().translations.len(), 13);
        fixture
            .dispatch(command(ContentAction::ImportBibleTranslationFromPath {
                path: export_path.display().to_string(),
            }))
            .1
            .expect("re-import ASV");
        assert_eq!(fixture.state.content().bible().translations.len(), 14);

        fixture
            .dispatch(command(ContentAction::UninstallBibleTranslation {
                id: "bible-eng-esv".to_owned(),
            }))
            .1
            .expect("uninstall ESV");
        assert_eq!(fixture.state.content().bible().translations.len(), 13);
        fixture
            .dispatch(command(ContentAction::InstallBundledBibleTranslation {
                id: "bible-eng-esv".to_owned(),
            }))
            .1
            .expect("restore bundled ESV");
        assert_eq!(fixture.state.content().bible().translations.len(), 14);
        let restored = fixture
            .state
            .snapshot()
            .content
            .bible
            .translations
            .into_iter()
            .find(|translation| translation.id == "bible-eng-esv")
            .expect("ESV summary");
        assert!(restored.bundled);
        assert!(restored.complete);
        assert!(!restored.redistributable);

        // Unknown identifiers are rejected instead of silently succeeding.
        let error = fixture
            .dispatch(command(ContentAction::InstallBundledBibleTranslation {
                id: "bible-eng-missing".to_owned(),
            }))
            .1
            .expect_err("unknown translation is not bundled");
        assert_eq!(error.code, CommandErrorCode::InvalidCommand);
        // The local export/import selection also accepts explicit export ids.
        fixture
            .dispatch(command(ContentAction::SelectBibleTranslation {
                id: "bible-eng-asv".to_owned(),
            }))
            .1
            .expect("select ASV");
        let asv_path = fixture._directory.path().join("asv-active-export.json");
        fixture
            .dispatch(command(ContentAction::ExportActiveBibleTranslationToPath {
                path: asv_path.display().to_string(),
            }))
            .1
            .expect("export active");
        assert!(asv_path.is_file());
    }

    #[test]
    fn bible_tab_file_import_browser_and_search_actions_work() {
        let mut fixture = Fixture::new();
        let xml_path = fixture._directory.path().join("custom-bible.xml");
        std::fs::write(
            &xml_path,
            r#"<XMLBIBLE biblename="Ignored Root"><BIBLEBOOK bname="John"><CHAPTER cnumber="3"><VERS vnumber="16">For God so loved the world.</VERS><VERS vnumber="17">Second verse.</VERS></CHAPTER></BIBLEBOOK></XMLBIBLE>"#,
        )
        .expect("write xml");
        fixture
            .dispatch(command(ContentAction::ImportBibleTranslationFile {
                path: xml_path.display().to_string(),
                name: "Workflow XML".to_owned(),
                abbreviation: "WXML".to_owned(),
            }))
            .1
            .expect("import custom xml");
        let bible = fixture.state.snapshot().content.bible;
        assert_eq!(bible.active_name, "Workflow XML");
        assert_eq!(bible.active_abbreviation, "WXML");
        assert!(!bible.redistributable);
        assert_eq!(bible.catalog.len(), 14);

        fixture
            .dispatch(command(ContentAction::SetBibleSearch {
                query: "John 3:16".to_owned(),
            }))
            .1
            .expect("reference search");
        let bible = fixture.state.snapshot().content.bible;
        assert_eq!(bible.search_hits.len(), 1);
        assert_eq!(bible.search_hits[0].book, "John");

        fixture
            .dispatch(command(ContentAction::SelectBiblePassage {
                translation_id: None,
                book: Some("John".to_owned()),
                chapter: Some(3),
                verse: None,
                end_verse: None,
            }))
            .1
            .expect("select chapter");
        fixture
            .dispatch(command(ContentAction::AddBibleChapterToService {
                book: "John".to_owned(),
                chapter: 3,
            }))
            .1
            .expect("add chapter");
        let selected_service = fixture
            .state
            .snapshot()
            .content
            .services
            .into_iter()
            .find(|service| {
                Some(&service.id) == fixture.state.snapshot().content.selected_service_id.as_ref()
            })
            .expect("service");
        assert!(selected_service.items.iter().any(|item| matches!(
            &item.source,
            Some(content::ServiceItemSource::Bible { passage })
                if passage.book == "John" && passage.end_verse == 17
        )));

        fixture
            .dispatch(command(ContentAction::AddBibleVerseToService {
                book: "John".to_owned(),
                chapter: 3,
                verse: 16,
            }))
            .1
            .expect("add verse");
        let presentations_before = fixture
            .state
            .snapshot()
            .content
            .presentations
            .len();
        fixture
            .dispatch(command(ContentAction::PreviewBibleVerse {
                book: "John".to_owned(),
                chapter: 3,
                verse: 16,
            }))
            .1
            .expect("preview verse");
        assert_eq!(
            fixture.state.snapshot().content.presentations.len(),
            presentations_before
        );
        fixture
            .dispatch(command(ContentAction::TakeBibleVerseLive {
                book: "John".to_owned(),
                chapter: 3,
                verse: 17,
            }))
            .1
            .expect("take live");
        assert!(fixture
            .state
            .snapshot()
            .content
            .runtime
            .program_state()
            .slide_id
            .is_some());

        fixture
            .dispatch(command(ContentAction::AppendBibleVerseToActiveItem {
                book: "John".to_owned(),
                chapter: 3,
                verse: 16,
            }))
            .1
            .expect("append verse");
        assert!(fixture
            .state
            .snapshot()
            .content
            .presentations
            .len()
            > presentations_before);

        fixture
            .dispatch(command(ContentAction::CreateBiblePresentationForPassage {
                book: "John".to_owned(),
                chapter: 3,
                start_verse: 16,
                end_verse: Some(16),
            }))
            .1
            .expect("make presentation");
        let snapshot = fixture.state.snapshot();
        assert!(snapshot
            .content
            .presentations
            .iter()
            .any(|presentation| presentation.metadata.title == "John 3:16"));
        assert_eq!(
            snapshot
                .content
                .runtime
                .preview_state()
                .presentation_id
                .as_deref(),
            snapshot.content.presentations.last().map(|p| p.id.as_str())
        );

        // Parallel clear/translate actions are wired through the typed command.
        fixture
            .dispatch(command(ContentAction::SetBibleParallel {
                enabled: false,
                translation_id: Some("bible-eng-esv".to_owned()),
            }))
            .1
            .expect("choose parallel");
        fixture
            .dispatch(command(ContentAction::TranslateBibleToParallel))
            .1
            .expect("translate");
        fixture
            .dispatch(command(ContentAction::ClearBibleParallel))
            .1
            .expect("clear parallel");
        let bible = fixture.state.snapshot().content.bible;
        assert!(bible.parallel_translation_id.is_none());
    }

    #[test]
    fn phase4_presentation_editor_actions_and_exports_work() {
        let mut fixture = Fixture::new();
        fixture
            .dispatch(command(ContentAction::CreatePresentation {
                title: "Phase 4 Export".to_owned(),
            }))
            .1
            .expect("create presentation");
        let snapshot = fixture.state.snapshot();
        let presentation_id = snapshot
            .content
            .presentations
            .iter()
            .find(|presentation| presentation.metadata.title == "Phase 4 Export")
            .expect("created presentation")
            .id
            .clone();
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::ApplyLayout {
                    layout_id: "announcement".to_owned(),
                    replace: true,
                },
            }))
            .1
            .expect("apply layout");
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::AddShape {
                    shape: content::ShapeKind::Star,
                    bounds: content::Bounds::new(100.0, 100.0, 400.0, 400.0),
                    fill: content::Color::rgb(240, 200, 50),
                    name: Some("Star".to_owned()),
                },
            }))
            .1
            .expect("add shape");
        let shape_id = fixture
            .state
            .content()
            .editor()
            .and_then(|editor| editor.presentation().slides.first())
            .and_then(|slide| slide.elements.iter().find(|el| el.name == "Star"))
            .expect("star element")
            .id
            .clone();
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::UpdateShape {
                    element_id: shape_id.clone(),
                    patch: content::ShapePatch {
                        gradient: Some(content::ShapeGradient {
                            enabled: true,
                            from: content::Color::rgb(250, 190, 40),
                            to: content::Color::rgb(240, 80, 40),
                            angle_degrees: 45.0,
                        }),
                        border_color: Some(content::Color::WHITE),
                        border_width: Some(5.0),
                        border_style: Some(content::BorderStyle::Dashed),
                        radius: Some(20.0),
                        shadow: Some(content::ShadowStyle {
                            enabled: true,
                            ..content::ShadowStyle::default()
                        }),
                        ..content::ShapePatch::default()
                    },
                },
            }))
            .1
            .expect("update shape");
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::SetElementTransform {
                    element_id: shape_id.clone(),
                    bounds: Some(content::Bounds::new(160.0, 140.0, 520.0, 520.0)),
                    rotation_degrees: Some(15.0),
                    opacity: Some(0.9),
                },
            }))
            .1
            .expect("transform shape");
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::AddText {
                    content: "Phase 4".to_owned(),
                    bounds: content::Bounds::new(700.0, 700.0, 1000.0, 200.0),
                    style: content::TextStyle::default(),
                    name: Some("Caption".to_owned()),
                },
            }))
            .1
            .expect("add text");
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::AlignSelectedElements {
                    alignment: content::ElementAlignment::Left,
                },
            }))
            .1
            .expect("align selection");
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::SelectElement {
                    element_id: shape_id,
                    additive: true,
                },
            }))
            .1
            .expect("multi-select");
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::GroupSelectedElements,
            }))
            .1
            .expect("group");
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::UngroupSelectedElements,
            }))
            .1
            .expect("ungroup");

        let directory = fixture._directory.path().to_path_buf();
        let json_path = directory.join("phase4.json");
        fixture
            .dispatch(command(ContentAction::ExportPresentationToPath {
                id: presentation_id.clone(),
                path: json_path.display().to_string(),
            }))
            .1
            .expect("export json");
        assert!(json_path.is_file());
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&json_path).expect("json"))
                .expect("parse json");
        assert_eq!(json["slides"][0]["elements"][0]["kind"]["kind"], "shape");

        let png_path = directory.join("phase4.png");
        fixture
            .dispatch(command(ContentAction::ExportPresentationPngToPath {
                id: presentation_id.clone(),
                path: png_path.display().to_string(),
            }))
            .1
            .expect("export png");
        let png = std::fs::read(&png_path).expect("png bytes");
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));

        let pdf_path = directory.join("phase4.pdf");
        fixture
            .dispatch(command(ContentAction::ExportPresentationPdfToPath {
                id: presentation_id.clone(),
                path: pdf_path.display().to_string(),
            }))
            .1
            .expect("export pdf");
        let pdf = String::from_utf8_lossy(&std::fs::read(&pdf_path).expect("pdf bytes")).into_owned();
        assert!(pdf.starts_with("%PDF-1.4"));
        assert!(pdf.contains("/Count 1"));

        // Multi-slide PNG export creates a numbered set.
        fixture
            .dispatch(command(ContentAction::EditPresentation {
                edit: PresentationEdit::AddSlide,
            }))
            .1
            .expect("add slide");
        let png_dir = directory.join("phase4-png");
        fixture
            .dispatch(command(ContentAction::ExportPresentationPngToPath {
                id: presentation_id,
                path: png_dir.display().to_string(),
            }))
            .1
            .expect("export png directory");
        assert!(png_dir.join("slide-01.png").is_file());
        assert!(png_dir.join("slide-02.png").is_file());
    }

    #[test]
    fn project_export_command_returns_portable_json_and_imports() {
        let mut fixture = Fixture::new();
        let (_, result) = fixture.dispatch(command(ContentAction::ExportProject));
        let CommandOutcome::ContentText { text, .. } = result.expect("export") else {
            panic!("expected text outcome");
        };
        let parsed: serde_json::Value = serde_json::from_str(&text).expect("project json");
        assert_eq!(parsed["format"], "live-psalm-project");
        let imported = text.replace("\"Sunday Worship\"", "\"Imported Sunday\"");
        let (_, result) = fixture.dispatch(command(ContentAction::ImportProject {
            json: imported,
            policy: content::ImportPolicy::ReplaceExisting,
        }));
        let CommandOutcome::ContentText { text: report, .. } = result.expect("import") else {
            panic!("expected report outcome");
        };
        assert!(report.contains("presentations_imported"));
        assert!(
            fixture
                .state
                .content()
                .presentations()
                .iter()
                .any(|presentation| presentation.metadata.title == "Imported Sunday")
        );
    }
}
