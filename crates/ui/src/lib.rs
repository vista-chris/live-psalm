//! Slint interface adapter for Live Psalm 2.0.
//!
//! The generated [`MainWindow`] and its reusable components live under
//! `crates/ui/ui`. This crate maps the read-only [`ui_models::UiState`] onto
//! Slint properties and turns user intent into typed [`AppCommand`] values. It
//! owns no domain state and performs no storage, network or platform work.

slint::include_modules!();

mod outputs;

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;

use app_commands::{AppCommand, ContentAction, PresentationEdit};
use app_config::{NavigationGroup, NavigationSection, ThemePreference};
use app_state::{
    AlignMode, AppSnapshot, LayerPatch, MediaFolder, MediaItem, MediaKind, Scene, SceneLayerKind,
    ServiceItemKind, SlideBackground, SlidePatch, SlideTextAlign, SubsystemState, SubsystemStatus,
    WorkspaceState,
};
use content::{
    AspectRatio, Background as ContentBackground, BibleFormatOptions, Bounds as ContentBounds,
    Color as ContentColor, HorizontalAlign as ContentAlign, ImageFit, ImportPolicy, OutputRole,
    ServiceItem as ContentServiceItem, ServiceItemKind as ContentServiceItemKind,
    SlideSettingsScope, SlideStyleOverrides, Song, SongUsageAction, TextStyle as ContentTextStyle,
    TextTransform, Transition as ContentTransition, TransitionKind,
    VerticalAlign as ContentVerticalAlign,
};
use render::{FontBook, RenderConfig, render_slide};
use slint::{
    Color, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel, Weak,
};
use ui_models::{ActivityItem, Tone, UiState};

#[derive(Default)]
struct MonitorRenderCache {
    preview_key: Option<u64>,
    preview: Image,
    program_key: Option<u64>,
    program: Image,
}

thread_local! {
    static MONITOR_FONTS: RefCell<Option<FontBook>> = const { RefCell::new(None) };
    static MONITOR_CACHE: RefCell<MonitorRenderCache> = RefCell::new(MonitorRenderCache::default());
}

fn monitor_fingerprint(
    kind: &str,
    presentation_id: Option<&str>,
    slide: &content::PresentationSlide,
    theme: &content::Theme,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    kind.hash(&mut hasher);
    presentation_id.hash(&mut hasher);
    if let Ok(bytes) = serde_json::to_vec(slide) {
        bytes.hash(&mut hasher);
    }
    if let Ok(bytes) = serde_json::to_vec(theme) {
        bytes.hash(&mut hasher);
    }
    hasher.finish()
}

fn render_monitor_image(
    kind: &str,
    presentation_id: Option<&str>,
    slide: &content::PresentationSlide,
    theme: &content::Theme,
) -> Option<Image> {
    let key = monitor_fingerprint(kind, presentation_id, slide, theme);
    MONITOR_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let cached_key = if kind == "program" {
            cache.program_key
        } else {
            cache.preview_key
        };
        if cached_key == Some(key) {
            return Some(if kind == "program" {
                cache.program.clone()
            } else {
                cache.preview.clone()
            });
        }
        let image = MONITOR_FONTS.with(|fonts| {
            let mut fonts = fonts.borrow_mut();
            if fonts.is_none() {
                *fonts = Some(FontBook::new());
            }
            let fonts = fonts.as_ref()?;
            let frame = render_slide(theme, slide, &RenderConfig::hd(), fonts).ok()?;
            let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                &frame.rgba,
                frame.width,
                frame.height,
            );
            Some(Image::from_rgba8(buffer))
        });
        if let Some(image) = &image {
            if kind == "program" {
                cache.program_key = Some(key);
                cache.program = image.clone();
            } else {
                cache.preview_key = Some(key);
                cache.preview = image.clone();
            }
        }
        image
    })
}

/// Update every bound property from the current UI projection.
///
/// This function must be called on the Slint UI thread. Dialog visibility and
/// panel widths are local presentation state and are deliberately not reset
/// here.
pub fn present(ui: &MainWindow, state: &UiState) {
    let snapshot = &state.snapshot;
    let workspace = &snapshot.workspace;
    let content = &snapshot.content;
    let theme = state.theme();
    let section = state.active_section();
    let ui_state = ui.global::<Ui>();

    ui.global::<Theme>()
        .set_dark(theme == ThemePreference::Dark);

    // ---- Shell and navigation --------------------------------------------
    ui_state.set_module(module_to_slint(section));
    ui_state.set_module_title(section.label().into());
    ui_state.set_module_subtitle(section.description().into());
    let core_ready = snapshot.lifecycle == app_state::LifecycleState::Ready;
    ui_state.set_core_ready(core_ready);
    ui_state.set_core_status(core_status(snapshot).into());
    ui_state.set_app_version(snapshot.app_version.clone().into());
    ui_state.set_busy(false);
    ui_state.set_status_left(
        if core_ready {
            "Core ready · Preview data is session-only · No browser runtime"
        } else {
            "Core is not ready"
        }
        .into(),
    );
    ui_state.set_status_right(format!("Native Slint · v{}", snapshot.app_version).into());

    let mut previous_group: Option<NavigationGroup> = None;
    let nav_rows: Vec<NavRow> = NavigationSection::ALL
        .iter()
        .map(|entry| {
            let group = entry.group();
            let show_group = previous_group != Some(group);
            previous_group = Some(group);
            NavRow {
                module: module_to_slint(*entry),
                label: entry.label().into(),
                shortcut: entry.shortcut().unwrap_or("").into(),
                group_label: group.label().into(),
                show_group,
                active: *entry == section,
            }
        })
        .collect();
    ui_state.set_nav_rows(model(nav_rows));

    // ---- Notices and warnings --------------------------------------------
    ui_state.set_has_notice(state.notice.is_some());
    match &state.notice {
        Some(notice) => {
            ui_state.set_notice_text(notice.message.clone().into());
            ui_state.set_notice_tone(notice.tone.as_str().into());
        }
        None => {
            ui_state.set_notice_text("".into());
            ui_state.set_notice_tone("info".into());
        }
    }
    let warnings = state.warnings();
    ui_state.set_has_warning(!warnings.is_empty());
    ui_state.set_warning_text(
        warnings
            .iter()
            .map(|warning| warning.message.as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .into(),
    );

    // ---- Environment and preferences -------------------------------------
    let platform_name = platform_name(snapshot);
    let storage_summary = format!(
        "Schema v{} · {} sessions recorded",
        snapshot.storage.schema_version, snapshot.storage.session_count
    );
    let config_summary = format!(
        "Config v{} · {}",
        snapshot.config.version,
        snapshot.config.source.label()
    );
    let data_directory = Path::new(&snapshot.config.path)
        .parent()
        .map(|parent| parent.display().to_string())
        .unwrap_or_else(|| "—".to_owned());

    ui_state.set_platform_name(platform_name.clone().into());
    ui_state.set_platform_summary(platform_name.clone().into());
    ui_state.set_storage_summary(storage_summary.clone().into());
    ui_state.set_config_summary(config_summary.clone().into());
    ui_state.set_log_directory(snapshot.log_directory.clone().into());
    ui_state.set_database_path(snapshot.storage.path.clone().into());
    ui_state.set_config_path(snapshot.config.path.clone().into());
    ui_state.set_data_directory(data_directory.into());
    ui_state.set_window_size_label(
        format!(
            "{} × {} logical pixels",
            snapshot.settings.window_width, snapshot.settings.window_height
        )
        .into(),
    );
    ui_state.set_theme_label(theme.label().into());
    ui_state.set_dark(theme == ThemePreference::Dark);
    ui_state.set_display_enumeration(snapshot.platform.display_enumeration);
    let connected_displays = snapshot
        .content
        .outputs
        .displays
        .iter()
        .filter(|display| display.connected)
        .count();
    ui_state.set_display_count_label(
        if connected_displays == 0 {
            "No displays".to_owned()
        } else {
            format!(
                "{connected_displays} {}",
                if connected_displays == 1 {
                    "screen"
                } else {
                    "screens"
                }
            )
        }
        .into(),
    );
    ui_state.set_device_enumeration(snapshot.platform.device_enumeration);
    ui_state.set_system_notifications(snapshot.platform.system_notifications);
    ui_state.set_about_version(format!("Live Psalm {}", snapshot.app_version).into());
    ui_state.set_about_platform(platform_name.clone().into());
    ui_state.set_dashboard_runtime_summary(
        format!(
            "{} of {} subsystems ready",
            state.ready_subsystem_count(),
            snapshot.subsystems.len()
        )
        .into(),
    );

    // ---- Activity ---------------------------------------------------------
    let activity = activity_rows(&state.activity);
    let activity_count = state.activity.len();
    ui_state.set_activity_count(
        format!(
            "{activity_count} {}",
            if activity_count == 1 {
                "event"
            } else {
                "events"
            }
        )
        .into(),
    );
    ui_state.set_has_activity(activity_count > 0);
    ui_state.set_activity(model(activity.clone()));
    ui_state.set_recent_activity(model(activity.into_iter().take(4).collect()));

    // ---- Dashboard --------------------------------------------------------
    let subsystems: Vec<SubsystemRow> = snapshot.subsystems.iter().map(subsystem_row).collect();
    ui_state.set_subsystems(model(subsystems));

    let presentation_cards: Vec<PresentationCardRow> = workspace
        .presentations
        .iter()
        .take(3)
        .map(|presentation| {
            let accent = presentation
                .slides
                .first()
                .map(|slide| slide_colors(slide.background).0)
                .unwrap_or_else(|| Color::from_rgb_u8(43, 58, 73));
            PresentationCardRow {
                id: presentation.id.clone().into(),
                title: presentation.title.clone().into(),
                subtitle: "Starter presentation".into(),
                meta: presentation.updated_label.clone().into(),
                detail: format!("{} slides", presentation.slides.len()).into(),
                accent,
                selected: workspace.selected_presentation_id.as_deref()
                    == Some(presentation.id.as_str()),
            }
        })
        .collect();
    ui_state.set_recent_presentations(model(presentation_cards));

    let project_cards: Vec<ProjectCardRow> = workspace
        .projects
        .iter()
        .enumerate()
        .map(|(index, project)| ProjectCardRow {
            name: project.name.clone().into(),
            kind: project.kind_label.clone().into(),
            updated: project.updated_label.clone().into(),
            progress_label: format!("{}%", project.progress).into(),
            progress: i32::from(project.progress),
            accent: project_accent(index),
        })
        .collect();
    ui_state.set_projects(model(project_cards));

    let service_cards: Vec<ServiceCardRow> = workspace
        .service_plan
        .iter()
        .take(4)
        .map(|item| ServiceCardRow {
            id: item.id.clone().into(),
            title: item.title.clone().into(),
            subtitle: item.detail.clone().into(),
            meta: format!("{} · {}", item.duration_label, item.cue_label).into(),
            accent: service_kind_color(item.kind),
            selected: workspace.selected_service_item_id.as_deref() == Some(item.id.as_str()),
        })
        .collect();
    ui_state.set_recent_services(model(service_cards));

    ui_state.set_connections(model(connection_rows(snapshot)));
    ui_state.set_dashboard_status_label(
        if core_ready {
            "Core ready".to_owned()
        } else {
            core_status(snapshot)
        }
        .into(),
    );
    ui_state.set_dashboard_status_detail(
        format!(
            "{} of {} subsystems initialized",
            state.ready_subsystem_count(),
            snapshot.subsystems.len()
        )
        .into(),
    );

    // ---- Presentations ----------------------------------------------------
    let presentation_options: Vec<SharedString> = workspace
        .presentations
        .iter()
        .map(|presentation| SharedString::from(presentation.title.clone()))
        .collect();
    let presentation_ids: Vec<SharedString> = workspace
        .presentations
        .iter()
        .map(|presentation| SharedString::from(presentation.id.clone()))
        .collect();
    let presentation_index = workspace
        .selected_presentation_id
        .as_deref()
        .and_then(|id| {
            workspace
                .presentations
                .iter()
                .position(|presentation| presentation.id == id)
        })
        .unwrap_or(0);
    ui_state.set_presentation_options(model(presentation_options));
    ui_state.set_presentation_ids(model(presentation_ids));
    ui_state.set_presentation_index(presentation_index as i32);

    let presentation_library: Vec<PresentationLibraryRow> = workspace
        .presentations
        .iter()
        .filter(|presentation| {
            content
                .filtered_presentation_ids
                .iter()
                .any(|id| id == &presentation.id)
        })
        .map(|presentation| {
            let first_slide = presentation.slides.first();
            let (background, foreground, content) = match first_slide {
                Some(slide) => {
                    let (background, foreground) = slide_colors(slide.background);
                    (background, foreground, snippet(&slide.body))
                }
                None => (
                    Color::from_rgb_u8(18, 22, 28),
                    Color::from_rgb_u8(242, 243, 244),
                    String::new(),
                ),
            };
            PresentationLibraryRow {
                id: presentation.id.clone().into(),
                title: presentation.title.clone().into(),
                subtitle: format!(
                    "{} {}",
                    presentation.slides.len(),
                    if presentation.slides.len() == 1 {
                        "slide"
                    } else {
                        "slides"
                    }
                )
                .into(),
                meta: presentation.updated_label.clone().into(),
                content: content.into(),
                background,
                foreground,
                selected: workspace.selected_presentation_id.as_deref()
                    == Some(presentation.id.as_str()),
            }
        })
        .collect();
    ui_state.set_presentation_library(model(presentation_library));
    ui_state.set_presentation_query(content.presentation_query.clone().into());

    let selected_slide = workspace.selected_slide();
    let selected_presentation = workspace.selected_presentation();
    ui_state.set_presentation_id(
        selected_presentation
            .map(|presentation| presentation.id.clone())
            .unwrap_or_default()
            .into(),
    );
    ui_state.set_presentation_title(
        selected_presentation
            .map(|presentation| presentation.title.clone())
            .unwrap_or_else(|| "No presentation selected".to_owned())
            .into(),
    );
    ui_state.set_presentation_subtitle(
        selected_presentation
            .map(|presentation| presentation.subtitle.clone())
            .unwrap_or_default()
            .into(),
    );
    ui_state.set_presentation_meta(
        selected_presentation
            .map(|presentation| {
                format!(
                    "{} · {} slides",
                    presentation.updated_label,
                    presentation.slides.len()
                )
            })
            .unwrap_or_default()
            .into(),
    );

    let mut slides: Vec<PresentationSlideRow> = Vec::new();
    let mut slide_number_label = "No slide selected".to_owned();
    if let Some(presentation) = selected_presentation {
        for (index, slide) in presentation.slides.iter().enumerate() {
            let (background, foreground) = slide_colors(slide.background);
            slides.push(PresentationSlideRow {
                id: slide.id.clone().into(),
                number_label: format!("{:02}", index + 1).into(),
                title: slide.title.clone().into(),
                snippet: snippet(&slide.body).into(),
                background,
                foreground,
                selected: workspace.selected_slide_id.as_deref() == Some(slide.id.as_str()),
            });
            if workspace.selected_slide_id.as_deref() == Some(slide.id.as_str()) {
                slide_number_label =
                    format!("Slide {} of {}", index + 1, presentation.slides.len());
            }
        }
        ui_state.set_slide_count(presentation.slides.len() as i32);
    } else {
        ui_state.set_slide_count(0);
    }
    ui_state.set_slide_number_label(slide_number_label.into());
    ui_state.set_slides(model(slides));

    let center_slides: Vec<PreviewCenterSlideRow> = selected_presentation
        .map(|presentation| {
            presentation
                .slides
                .iter()
                .enumerate()
                .map(|(index, slide)| {
                    let (background, foreground) = slide_colors(slide.background);
                    PreviewCenterSlideRow {
                        id: slide.id.clone().into(),
                        number_label: format!("{:02}", index + 1).into(),
                        section_label: if slide.title.is_empty() {
                            format!("Slide {}", index + 1).into()
                        } else {
                            slide.title.clone().into()
                        },
                        title: slide.title.clone().into(),
                        content: slide.body.clone().into(),
                        background,
                        foreground,
                        font_size: i32::from(slide.font_size),
                        bold: slide.bold,
                        italic: slide.italic,
                        align: slide.align.as_str().into(),
                        selected: workspace.selected_slide_id.as_deref() == Some(slide.id.as_str()),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    ui_state.set_center_slides(model(center_slides));
    ui_state.set_center_has_item(selected_presentation.is_some());
    ui_state.set_center_item_title(
        selected_presentation
            .map(|presentation| presentation.title.clone())
            .unwrap_or_else(|| "No service item selected".to_owned())
            .into(),
    );
    ui_state.set_center_item_meta(
        selected_presentation
            .map(|presentation| {
                format!(
                    "{} {} · Presentation",
                    presentation.slides.len(),
                    if presentation.slides.len() == 1 {
                        "slide"
                    } else {
                        "slides"
                    }
                )
            })
            .unwrap_or_default()
            .into(),
    );
    ui_state.set_center_item_presentation(selected_presentation.is_some());

    if let Some((presentation, slide)) = selected_slide {
        let slide_index = presentation
            .slides
            .iter()
            .position(|entry| entry.id == slide.id)
            .unwrap_or(0);
        let (background, foreground) = slide_colors(slide.background);
        ui_state.set_has_slide(true);
        ui_state.set_slide_id(slide.id.clone().into());
        ui_state.set_slide_title_editor(slide.title.clone().into());
        ui_state.set_slide_body_editor(slide.body.clone().into());
        ui_state.set_slide_preview_snippet(preview_snippet(&slide.body).into());
        ui_state.set_slide_font_size(i32::from(slide.font_size));
        ui_state.set_slide_font_size_label(format!("{} px", slide.font_size).into());
        ui_state.set_slide_bold(slide.bold);
        ui_state.set_slide_italic(slide.italic);
        ui_state.set_slide_align(slide.align.as_str().into());
        ui_state.set_slide_background(slide.background.as_str().into());
        ui_state.set_slide_background_label(slide.background.label().into());
        ui_state.set_slide_background_index(slide_background_index(slide.background));
        ui_state.set_slide_stage_background(background);
        ui_state.set_slide_stage_foreground(foreground);
        ui_state.set_has_previous_slide(slide_index > 0);
        ui_state.set_has_next_slide(slide_index + 1 < presentation.slides.len());
    } else {
        let (background, foreground) = slide_colors(SlideBackground::Midnight);
        ui_state.set_has_slide(false);
        ui_state.set_slide_id("".into());
        ui_state.set_slide_title_editor("".into());
        ui_state.set_slide_body_editor("".into());
        ui_state.set_slide_preview_snippet("".into());
        ui_state.set_slide_font_size(40);
        ui_state.set_slide_font_size_label("40 px".into());
        ui_state.set_slide_bold(false);
        ui_state.set_slide_italic(false);
        ui_state.set_slide_align(SlideTextAlign::Center.as_str().into());
        ui_state.set_slide_background(SlideBackground::Midnight.as_str().into());
        ui_state.set_slide_background_label(SlideBackground::Midnight.label().into());
        ui_state.set_slide_background_index(0);
        ui_state.set_slide_stage_background(background);
        ui_state.set_slide_stage_foreground(foreground);
        ui_state.set_has_previous_slide(false);
        ui_state.set_has_next_slide(false);
    }

    // ---- Phase 3 editor and live production state ------------------------
    let content = &snapshot.content;
    let editor_state = &content.editor;
    ui_state.set_editor_can_undo(editor_state.undo_len > 0);
    ui_state.set_editor_can_redo(editor_state.redo_len > 0);
    ui_state.set_editor_undo_label(format!("Undo ({} available)", editor_state.undo_len).into());
    ui_state.set_editor_redo_label(format!("Redo ({} available)", editor_state.redo_len).into());
    ui_state.set_editor_selection_has_elements(!editor_state.selected_element_ids.is_empty());
    ui_state.set_editor_clipboard_label(
        if editor_state.clipboard_len == 0 {
            "Clipboard empty".to_owned()
        } else {
            format!("{} copied", editor_state.clipboard_len)
        }
        .into(),
    );
    ui_state.set_editor_slide_count_label(
        format!(
            "{} {}",
            selected_presentation.map_or(0, |entry| entry.slides.len()),
            if selected_presentation.is_some_and(|entry| entry.slides.len() == 1) {
                "slide"
            } else {
                "slides"
            }
        )
        .into(),
    );
    ui_state.set_editor_objects_label(
        format!(
            "{} object(s) selected",
            editor_state.selected_element_ids.len()
        )
        .into(),
    );
    let editing_slide = content
        .editor
        .presentation_id
        .as_deref()
        .and_then(|id| {
            content
                .presentations
                .iter()
                .find(|presentation| presentation.id == id)
        })
        .and_then(|presentation| {
            content
                .editor
                .active_slide_id
                .as_deref()
                .and_then(|slide_id| presentation.slide(slide_id))
        });
    if let Some(slide) = editing_slide {
        ui_state.set_slide_notes_editor(slide.notes.clone().into());
        ui_state.set_slide_auto_advance_editor(slide.auto_advance_seconds.to_string().into());
    } else {
        ui_state.set_slide_notes_editor("".into());
        ui_state.set_slide_auto_advance_editor("0".into());
    }
    let runtime = &content.runtime;
    let program = runtime.program_state();
    ui_state.set_program_has_slide(program.slide_id.is_some());
    ui_state.set_program_black(program.black);
    ui_state.set_program_cleared(program.cleared);
    ui_state.set_program_title(
        program
            .title
            .clone()
            .unwrap_or_else(|| "Nothing on air".to_owned())
            .into(),
    );
    if let Some((_, slide)) = workspace.program_slide() {
        let (background, foreground) = slide_colors(slide.background);
        ui_state.set_program_content(slide.body.clone().into());
        ui_state.set_program_background(background);
        ui_state.set_program_foreground(foreground);
        ui_state.set_program_font_size(f32::from(slide.font_size));
        ui_state.set_program_bold(slide.bold);
        ui_state.set_program_italic(slide.italic);
        ui_state.set_program_align(
            match slide.align {
                SlideTextAlign::Left => "left",
                SlideTextAlign::Right => "right",
                SlideTextAlign::Center => "center",
            }
            .into(),
        );
    } else {
        ui_state.set_program_content("".into());
        ui_state.set_program_background(Color::from_rgb_u8(0, 0, 0));
        ui_state.set_program_foreground(Color::from_rgb_u8(255, 255, 255));
        ui_state.set_program_font_size(28.0);
        ui_state.set_program_bold(false);
        ui_state.set_program_italic(false);
        ui_state.set_program_align("center".into());
    }
    ui_state.set_program_slide_label(
        match (program.slide_index, program.slide_id.as_ref()) {
            (Some(index), Some(_)) => format!("Slide {} of {}", index + 1, program.slide_count),
            _ => "No slide on air".to_owned(),
        }
        .into(),
    );
    let program_image = runtime.program_presentation().and_then(|presentation| {
        presentation
            .slide(program.slide_id.as_deref()?)
            .and_then(|slide| {
                render_monitor_image(
                    "program",
                    Some(presentation.id.as_str()),
                    slide,
                    runtime.program_theme(),
                )
            })
    });
    if let Some(image) = program_image {
        ui_state.set_program_image(image);
        ui_state.set_program_image_ready(true);
    } else {
        ui_state.set_program_image(Image::default());
        ui_state.set_program_image_ready(false);
    }

    let preview_state = runtime.preview_state();
    ui_state.set_preview_has_slide(preview_state.slide_id.is_some());
    ui_state.set_preview_slide_label(
        match (preview_state.slide_index, preview_state.slide_id.as_ref()) {
            (Some(index), Some(_)) => format!(
                "Preview slide {} of {}",
                index + 1,
                preview_state.slide_count
            ),
            _ => "No slide in Preview".to_owned(),
        }
        .into(),
    );
    ui_state.set_editor_transition_label(
        runtime
            .preview_slide()
            .map(|slide| {
                format!(
                    "{} · {} ms",
                    slide.transition.kind.label(),
                    slide.transition.duration_ms
                )
            })
            .unwrap_or_else(|| "—".to_owned())
            .into(),
    );
    ui_state.set_program_transition_index(
        match runtime
            .transition_override()
            .map(|transition| transition.kind)
        {
            None => 0,
            Some(TransitionKind::Fade) => 1,
            Some(TransitionKind::None) => 2,
            Some(TransitionKind::SlideLeft) => 3,
            Some(_) => 1,
        },
    );

    let preview_image = runtime.preview_presentation().and_then(|presentation| {
        presentation
            .slide(runtime.preview_state().slide_id.as_deref()?)
            .and_then(|slide| {
                render_monitor_image(
                    "preview",
                    Some(presentation.id.as_str()),
                    slide,
                    runtime.preview_theme(),
                )
            })
    });
    if let Some(image) = preview_image {
        ui_state.set_preview_image(image);
        ui_state.set_preview_image_ready(true);
    } else {
        ui_state.set_preview_image(Image::default());
        ui_state.set_preview_image_ready(false);
    }

    // ---- Media ------------------------------------------------------------
    let media_folders: Vec<MediaFolderRow> = MediaFolder::ALL
        .iter()
        .map(|folder| {
            let count = if *folder == MediaFolder::All {
                workspace.media.len()
            } else {
                workspace
                    .media
                    .iter()
                    .filter(|item| item.folder == *folder)
                    .count()
            };
            MediaFolderRow {
                id: folder.as_str().into(),
                label: folder.label().into(),
                count: count as i32,
                count_label: count.to_string().into(),
                active: workspace.media_folder == *folder,
            }
        })
        .collect();
    ui_state.set_media_folders(model(media_folders));
    ui_state.set_media_folder(workspace.media_folder.as_str().into());
    ui_state.set_media_query(workspace.media_query.clone().into());

    let filtered_media = workspace.filtered_media();
    let media_items: Vec<MediaCardRow> = filtered_media
        .iter()
        .map(|item| {
            media_card(
                item,
                workspace.selected_media_id.as_deref() == Some(item.id.as_str()),
            )
        })
        .collect();
    ui_state.set_media_items(model(media_items));
    let total_media = workspace.media.len();
    ui_state.set_media_count_label(
        if filtered_media.len() == total_media {
            format!(
                "{total_media} {}",
                if total_media == 1 { "asset" } else { "assets" }
            )
        } else {
            format!("{} of {total_media} assets", filtered_media.len())
        }
        .into(),
    );

    let visual_media: Vec<MediaCardRow> = workspace
        .media
        .iter()
        .filter(|item| {
            matches!(
                item.kind,
                MediaKind::Image | MediaKind::Video | MediaKind::Logo
            )
        })
        .map(|item| {
            media_card(
                item,
                workspace.selected_media_id.as_deref() == Some(item.id.as_str()),
            )
        })
        .collect();
    ui_state.set_visual_media(model(visual_media));

    match workspace
        .selected_media_id
        .as_deref()
        .and_then(|id| workspace.media.iter().find(|item| item.id == id))
    {
        Some(item) => {
            ui_state.set_media_has_selection(true);
            ui_state.set_media_selected_id(item.id.clone().into());
            ui_state.set_media_selected_name(item.name.clone().into());
            ui_state.set_media_selected_kind(item.kind.label().into());
            ui_state.set_media_selected_tags(item.tags.join(" · ").into());
            ui_state.set_media_selected_color_a(hex_color(&item.color_a, (126, 166, 201)));
            ui_state.set_media_selected_color_b(hex_color(&item.color_b, (28, 38, 48)));
            ui_state.set_media_detail_rows(model(media_detail_rows(item)));
        }
        None => {
            ui_state.set_media_has_selection(false);
            ui_state.set_media_selected_id("".into());
            ui_state.set_media_selected_name("".into());
            ui_state.set_media_selected_kind("".into());
            ui_state.set_media_selected_tags("".into());
            ui_state.set_media_selected_color_a(Color::from_rgb_u8(49, 66, 82));
            ui_state.set_media_selected_color_b(Color::from_rgb_u8(25, 32, 40));
            ui_state.set_media_detail_rows(model(Vec::<KeyValueRow>::new()));
        }
    }

    // ---- Themes and Slide Settings ----------------------------------------
    let theme_rows: Vec<ThemeRow> = content
        .themes
        .iter()
        .map(|theme| ThemeRow {
            id: theme.id.clone().into(),
            name: theme.name.clone().into(),
            background: content_background_color(&theme.background),
            foreground: content_slint_color(theme.foreground),
            accent: content_slint_color(theme.accent),
            selected: content.active_theme_id == theme.id,
        })
        .collect();
    ui_state.set_theme_rows(model(theme_rows));
    ui_state.set_active_theme_id(content.active_theme_id.clone().into());
    let active_theme_name = content
        .themes
        .iter()
        .find(|theme| theme.id == content.active_theme_id)
        .map(|theme| theme.name.clone())
        .unwrap_or_default();
    ui_state.set_active_theme_name(active_theme_name.into());
    let settings_scope_string = ui_state.get_slide_settings_scope().to_string();
    let settings_scope = content::SlideSettingsScope::parse(&settings_scope_string)
        .unwrap_or(content::SlideSettingsScope::Global);
    let resolved_style = content.slide_styles.for_scope(settings_scope);
    let overrides = content.slide_settings.overrides(settings_scope);
    ui_state.set_slide_settings_scope_label(settings_scope.label().into());
    ui_state.set_slide_settings_theme_name(
        content
            .themes
            .iter()
            .find(|theme| theme.id == content.active_theme_id)
            .map(|theme| theme.name.clone())
            .unwrap_or_default()
            .into(),
    );
    const FONT_OPTIONS: [&str; 5] = [
        "Inter",
        "Cinzel",
        "Outfit",
        "Montserrat",
        "Playfair Display",
    ];
    let mut font_options: Vec<SharedString> = FONT_OPTIONS
        .iter()
        .map(|name| SharedString::from(*name))
        .collect();
    if !font_options
        .iter()
        .any(|option| option.as_str() == resolved_style.font_family)
    {
        font_options.push(resolved_style.font_family.clone().into());
    }
    let font_index = font_options
        .iter()
        .position(|option| option.as_str() == resolved_style.font_family)
        .unwrap_or(0);
    ui_state.set_slide_settings_font_options(model(font_options));
    ui_state.set_slide_settings_font_index(font_index as i32);
    ui_state.set_slide_settings_font_family(resolved_style.font_family.clone().into());
    ui_state.set_slide_settings_text_color_hex(content_color_hex(resolved_style.text_color).into());
    ui_state
        .set_slide_settings_accent_color_hex(content_color_hex(resolved_style.accent_color).into());
    ui_state.set_slide_settings_font_size(resolved_style.main_size);
    ui_state.set_slide_settings_bold(resolved_style.bold);
    ui_state.set_slide_settings_text_color(content_slint_color(resolved_style.text_color));
    ui_state.set_slide_settings_accent_color(content_slint_color(resolved_style.accent_color));
    ui_state.set_slide_settings_align(resolved_style.align.as_str().into());
    ui_state.set_slide_settings_vertical_align(
        match resolved_style.vertical_align {
            content::VerticalAlign::Top => "top",
            content::VerticalAlign::Middle => "middle",
            content::VerticalAlign::Bottom => "bottom",
        }
        .into(),
    );
    ui_state.set_slide_settings_show_top_band(resolved_style.show_top_band);
    ui_state.set_slide_settings_show_bottom_band(resolved_style.show_bottom_band);
    ui_state.set_slide_settings_top_size(resolved_style.top_band_size);
    ui_state.set_slide_settings_bottom_size(resolved_style.bottom_band_size);
    ui_state.set_slide_settings_transform(resolved_style.text_transform.as_str().into());
    ui_state.set_slide_settings_shadow(resolved_style.text_shadow);
    ui_state.set_slide_settings_line_height(resolved_style.line_height);
    ui_state.set_slide_settings_letter_spacing(resolved_style.letter_spacing);
    ui_state.set_slide_settings_scoped_active(!overrides.is_empty());

    // ---- Songs ------------------------------------------------------------
    let song_rows: Vec<SongRow> = content
        .filtered_song_ids
        .iter()
        .filter_map(|id| content.songs.iter().find(|song| &song.id == id))
        .map(|song| SongRow {
            id: song.id.clone().into(),
            title: song.title.clone().into(),
            author: song.authors.join(", ").into(),
            artist: song.artist.clone().into(),
            key: song.key.clone().into(),
            sections_label: format!(
                "{} {}",
                song.sections.len(),
                if song.sections.len() == 1 {
                    "section"
                } else {
                    "sections"
                }
            )
            .into(),
            selected: content.selected_song_id.as_deref() == Some(song.id.as_str()),
        })
        .collect();
    let filtered_song_count = song_rows.len();
    ui_state.set_song_rows(model(song_rows));
    ui_state.set_song_query(content.song_query.clone().into());
    ui_state.set_song_count_label(
        format!(
            "{filtered_song_count} {}",
            if filtered_song_count == 1 {
                "song"
            } else {
                "songs"
            }
        )
        .into(),
    );
    match content
        .selected_song_id
        .as_deref()
        .and_then(|id| content.songs.iter().find(|song| song.id == id))
    {
        Some(song) => {
            ui_state.set_song_has_selection(true);
            ui_state.set_song_id(song.id.clone().into());
            ui_state.set_song_title(song.title.clone().into());
            ui_state.set_song_author(song.authors.join(", ").into());
            ui_state.set_song_artist(song.artist.clone().into());
            ui_state.set_song_key(song.key.clone().into());
            ui_state.set_song_language(song.language.clone().into());
            ui_state.set_song_copyright(song.copyright.notice.clone().into());
            ui_state.set_song_categories(song.categories.join(", ").into());
            ui_state.set_song_plain_lyrics(song.to_plain_lyrics().into());
            ui_state.set_song_source_json(serde_json::to_string(song).unwrap_or_default().into());
            let mut meta = if song.key.trim().is_empty() {
                format!("{} sections", song.sections.len())
            } else {
                format!("Key {} · {} sections", song.key, song.sections.len())
            };
            if let Some(tempo) = song.tempo_bpm {
                meta.push_str(&format!(" · {tempo} bpm"));
            }
            ui_state.set_song_meta(meta.into());
            ui_state.set_song_tags(
                song.categories
                    .iter()
                    .chain(song.tags.iter())
                    .map(|tag| format!("#{tag}"))
                    .collect::<Vec<_>>()
                    .join("  ")
                    .into(),
            );
            let sections: Vec<SongSectionRow> = song
                .sections
                .iter()
                .map(|section| SongSectionRow {
                    label: section.label.clone().into(),
                    lyrics: section.lyrics.clone().into(),
                })
                .collect();
            ui_state.set_song_sections(model(sections));
        }
        None => {
            ui_state.set_song_has_selection(false);
            ui_state.set_song_id("".into());
            ui_state.set_song_title("".into());
            ui_state.set_song_author("".into());
            ui_state.set_song_artist("".into());
            ui_state.set_song_key("".into());
            ui_state.set_song_language("".into());
            ui_state.set_song_copyright("".into());
            ui_state.set_song_categories("".into());
            ui_state.set_song_plain_lyrics("".into());
            ui_state.set_song_source_json("".into());
            ui_state.set_song_meta("".into());
            ui_state.set_song_tags("".into());
            ui_state.set_song_sections(model(Vec::<SongSectionRow>::new()));
        }
    }

    // ---- Bible ------------------------------------------------------------
    present_bible(&ui_state, &snapshot.content.bible);

    // ---- Service ----------------------------------------------------------
    let selected_service = content
        .selected_service_id
        .as_deref()
        .and_then(|id| content.services.iter().find(|service| service.id == id));
    let service_rows: Vec<ServiceItemRow> = selected_service
        .map(|service| {
            service
                .items
                .iter()
                .enumerate()
                .map(|(index, item)| ServiceItemRow {
                    id: item.id.clone().into(),
                    index_label: format!("{}", index + 1).into(),
                    kind_label: item.kind.label().into(),
                    kind: item.kind.as_str().into(),
                    title: item.title.clone().into(),
                    detail: item.detail.clone().into(),
                    duration: if item.duration_minutes > 0 {
                        format!("{} min", item.duration_minutes)
                    } else {
                        "—".to_owned()
                    }
                    .into(),
                    cue: item.cue.clone().into(),
                    notes: item.notes.clone().into(),
                    selected: content.selected_item_id.as_deref() == Some(item.id.as_str()),
                })
                .collect()
        })
        .unwrap_or_default();
    let service_count = service_rows.len();
    ui_state.set_service_rows(model(service_rows));
    ui_state.set_service_id(
        content
            .selected_service_id
            .clone()
            .unwrap_or_default()
            .into(),
    );
    ui_state
        .set_service_selected_item_id(content.selected_item_id.clone().unwrap_or_default().into());
    ui_state.set_service_title(
        selected_service
            .map(|service| service.title.clone())
            .unwrap_or_else(|| "No service".to_owned())
            .into(),
    );
    let total_minutes: u32 = selected_service
        .map(|service| {
            service
                .items
                .iter()
                .map(|item| u32::from(item.duration_minutes))
                .sum()
        })
        .unwrap_or(0);
    ui_state.set_service_meta(
        format!(
            "{service_count} {} · {} planned{}",
            if service_count == 1 { "item" } else { "items" },
            format_duration(u64::from(total_minutes) * 60),
            selected_service
                .and_then(|service| service.scheduled_for.as_deref())
                .map(|scheduled| format!(" · {}", format_iso_date(scheduled)))
                .unwrap_or_default()
        )
        .into(),
    );
    let service_choices: Vec<ServiceChoiceRow> = content
        .services
        .iter()
        .map(|service| ServiceChoiceRow {
            id: service.id.clone().into(),
            label: service.title.clone().into(),
            detail: format!("{} items", service.items.len()).into(),
            selected: content.selected_service_id.as_deref() == Some(service.id.as_str()),
        })
        .collect();
    let service_index = content
        .services
        .iter()
        .position(|service| content.selected_service_id.as_deref() == Some(service.id.as_str()))
        .unwrap_or(0);
    ui_state.set_service_list(model(service_choices));
    ui_state.set_service_index(service_index as i32);
    let template_choices: Vec<ServiceChoiceRow> = content
        .service_templates
        .iter()
        .map(|template| ServiceChoiceRow {
            id: template.id.clone().into(),
            label: template.name.clone().into(),
            detail: template.description.clone().into(),
            selected: false,
        })
        .collect();
    ui_state.set_service_templates(model(template_choices));
    ui_state.set_service_manager_title(
        selected_service
            .map(|service| service.title.clone())
            .unwrap_or_default()
            .into(),
    );
    ui_state.set_service_manager_notes(
        selected_service
            .map(|service| service.notes.clone())
            .unwrap_or_default()
            .into(),
    );
    ui_state.set_service_manager_scheduled(
        selected_service
            .and_then(|service| service.scheduled_for.clone())
            .unwrap_or_default()
            .into(),
    );
    ui_state.set_service_manager_meta(
        format!(
            "{} service{} in library",
            content.services.len(),
            if content.services.len() == 1 { "" } else { "s" }
        )
        .into(),
    );
    ui_state.set_service_manager_status("Changes are saved to the local content store.".into());
    match selected_service.and_then(|service| {
        content
            .selected_item_id
            .as_deref()
            .and_then(|id| service.items.iter().find(|item| item.id == id))
    }) {
        Some(item) => {
            ui_state.set_service_has_selection(true);
            ui_state.set_service_selected_title(item.title.clone().into());
            ui_state.set_service_selected_kind(item.kind.label().into());
            ui_state.set_service_selected_detail(item.detail.clone().into());
            ui_state.set_service_selected_duration(
                if item.duration_minutes > 0 {
                    format!("{} min", item.duration_minutes)
                } else {
                    "—".to_owned()
                }
                .into(),
            );
            ui_state.set_service_selected_cue(item.cue.clone().into());
        }
        None => {
            ui_state.set_service_has_selection(false);
            ui_state.set_service_selected_title("".into());
            ui_state.set_service_selected_kind("".into());
            ui_state.set_service_selected_detail("".into());
            ui_state.set_service_selected_duration("".into());
            ui_state.set_service_selected_cue("".into());
        }
    }

    // ---- Scenes and layers ------------------------------------------------
    present_scenes(&ui_state, workspace);

    // ---- Outputs ----------------------------------------------------------
    let connected = |display: &&content::Display| display.connected;
    let primary_display = content
        .outputs
        .displays
        .iter()
        .filter(connected)
        .find(|display| display.primary)
        .or_else(|| {
            content
                .outputs
                .displays
                .iter()
                .find(|display| display.connected)
        });
    let primary_id = primary_display.map(|display| display.id.clone());
    let secondary_display = content
        .outputs
        .displays
        .iter()
        .filter(connected)
        .find(|display| Some(display.id.as_str()) != primary_id.as_deref());
    let audience_assignment = content
        .outputs
        .assignments
        .iter()
        .find(|assignment| assignment.role == OutputRole::Audience)
        .map(|assignment| assignment.id.clone());
    let stage_assignment = content
        .outputs
        .assignments
        .iter()
        .find(|assignment| assignment.role == OutputRole::Stage)
        .map(|assignment| assignment.id.clone());
    let active_outputs = content.outputs.active_assignments().len();
    let disconnected = content
        .outputs
        .displays
        .iter()
        .filter(|display| !display.connected)
        .count();
    ui_state.set_primary_output_display_id(primary_id.unwrap_or_default().into());
    ui_state.set_secondary_output_display_id(
        secondary_display
            .map(|display| display.id.clone())
            .unwrap_or_default()
            .into(),
    );
    ui_state.set_audience_assignment_id(audience_assignment.clone().unwrap_or_default().into());
    ui_state.set_stage_assignment_id(stage_assignment.clone().unwrap_or_default().into());
    ui_state.set_audience_output_active(audience_assignment.is_some());
    ui_state.set_stage_output_active(stage_assignment.is_some());
    ui_state.set_output_summary(
        if content.outputs.displays.is_empty() {
            "No displays detected".to_owned()
        } else if disconnected > 0 {
            format!(
                "{} display(s) · {active_outputs} output(s) active · {disconnected} disconnected (auto-recover)",
                content.outputs.displays.len()
            )
        } else {
            format!(
                "{} display(s) · {active_outputs} output(s) active",
                content.outputs.displays.len()
            )
        }
        .into(),
    );

    // Native audience/stage windows mirror the Program output plans. This is a
    // no-op when no outputs are assigned.
    outputs::sync(&snapshot.content);
}

/// Hide and drop all native output windows. Call when the main window closes.
pub fn shutdown_output_windows() {
    outputs::shutdown();
}

fn content_color_hex(color: content::Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

fn content_slint_color(color: content::Color) -> Color {
    Color::from_rgb_u8(color.r, color.g, color.b)
}

fn content_background_color(background: &content::Background) -> Color {
    match background {
        content::Background::Solid { color } => content_slint_color(*color),
        content::Background::Gradient { start, .. } => content_slint_color(*start),
        content::Background::Image { overlay, .. } => overlay
            .map(content_slint_color)
            .unwrap_or_else(|| Color::from_rgb_u8(20, 24, 30)),
        content::Background::Theme => Color::from_rgb_u8(20, 24, 30),
    }
}

fn format_iso_date(value: &str) -> String {
    value.get(..10).unwrap_or(value).to_owned()
}

fn present_bible(ui_state: &Ui, bible: &content::ContentBibleReadModel) {
    let translations: Vec<BibleTranslationRow> = bible
        .translations
        .iter()
        .map(|translation| BibleTranslationRow {
            id: translation.id.clone().into(),
            abbreviation: translation.abbreviation.clone().into(),
            name: translation.name.clone().into(),
            language: translation.language.clone().into(),
            active: bible.active_translation_id.as_deref() == Some(translation.id.as_str()),
            preview_loaded: translation.complete,
        })
        .collect();
    let translation_options: Vec<SharedString> = bible
        .translations
        .iter()
        .map(|translation| translation.abbreviation.clone().into())
        .collect();
    let translation_ids: Vec<SharedString> = bible
        .translations
        .iter()
        .map(|translation| translation.id.clone().into())
        .collect();
    let translation_index = bible
        .translations
        .iter()
        .position(|translation| {
            bible.active_translation_id.as_deref() == Some(translation.id.as_str())
        })
        .unwrap_or(0);
    ui_state.set_bible_translation_options(model(translation_options));
    ui_state.set_bible_translation_ids(model(translation_ids));
    ui_state.set_bible_translation_index(translation_index as i32);
    ui_state.set_bible_translations(model(translations));
    ui_state.set_bible_preview_status(
        format!(
            "{} translation{} installed · offline text",
            bible.translations.len(),
            if bible.translations.len() == 1 {
                ""
            } else {
                "s"
            }
        )
        .into(),
    );
    ui_state.set_bible_reference(bible.reference.clone().into());
    ui_state.set_bible_translation_label(
        if bible.active_translation_id.is_some() {
            format!("{} — {}", bible.active_abbreviation, bible.active_name)
        } else {
            "No translation selected".to_owned()
        }
        .into(),
    );
    ui_state.set_bible_translation_name(
        format!("{} · {}", bible.active_name, bible.active_language).into(),
    );
    ui_state.set_bible_translation_language(bible.active_language.clone().into());

    let books: Vec<BibleBookRow> = bible
        .books
        .iter()
        .map(|name| BibleBookRow {
            name: name.clone().into(),
            chapters: "".into(),
            active: bible.selected_book.as_deref() == Some(name.as_str()),
        })
        .collect();
    let book_options: Vec<SharedString> =
        bible.books.iter().map(|book| book.clone().into()).collect();
    let book_index = bible
        .selected_book
        .as_deref()
        .and_then(|selected| bible.books.iter().position(|book| book == selected))
        .unwrap_or(0);
    ui_state.set_bible_books(model(books));
    ui_state.set_bible_book_options(model(book_options));
    ui_state.set_bible_book_index(book_index as i32);

    let chapters: Vec<BibleChapterRow> = bible
        .chapters
        .iter()
        .map(|number| BibleChapterRow {
            number: i32::from(*number),
            label: number.to_string().into(),
            active: bible.selected_chapter == Some(*number),
        })
        .collect();
    let chapter_options: Vec<SharedString> = bible
        .chapters
        .iter()
        .map(|chapter| chapter.to_string().into())
        .collect();
    let chapter_index = bible
        .chapters
        .iter()
        .position(|chapter| bible.selected_chapter == Some(*chapter))
        .unwrap_or(0);
    ui_state.set_bible_chapters(model(chapters));
    ui_state.set_bible_chapter_options(model(chapter_options));
    ui_state.set_bible_chapter_index(chapter_index as i32);

    let start = bible.selected_verse.unwrap_or(0);
    let end = bible.selected_end_verse.unwrap_or(start);
    let verses: Vec<BibleVerseRow> = bible
        .verses
        .iter()
        .map(|verse| BibleVerseRow {
            number: i32::from(verse.number),
            number_label: verse.number.to_string().into(),
            text: verse.text.clone().into(),
            active: verse.number >= start && verse.number <= end,
        })
        .collect();
    ui_state.set_bible_verses(model(verses));

    let has_passage = bible.selection_error.is_none() && !bible.verses.is_empty();
    ui_state.set_bible_has_preview(has_passage);
    ui_state.set_bible_has_passage(has_passage);
    ui_state.set_bible_selected_verse(
        bible
            .verses
            .iter()
            .map(|verse| format!("{} {}", verse.number, verse.text))
            .collect::<Vec<_>>()
            .join("\n")
            .into(),
    );
    let empty_message = if bible.active_translation_id.is_none() {
        "No Bible translation is selected.".to_owned()
    } else if let Some(error) = &bible.selection_error {
        error.clone()
    } else if bible.verses.is_empty() {
        "No preview passage is available for this selection.".to_owned()
    } else {
        String::new()
    };
    ui_state.set_bible_empty_message(empty_message.into());
    ui_state.set_bible_whole_chapter(bible.whole_chapter);
    ui_state.set_bible_parallel_enabled(bible.parallel_enabled);
    ui_state.set_bible_range_mode(false);
    ui_state.set_bible_range_start(0);
    ui_state.set_bible_passage_summary(
        format!(
            "{} · {} verse{}",
            bible.reference,
            bible.verses.len(),
            if bible.verses.len() == 1 { "" } else { "s" }
        )
        .into(),
    );

    // Parallel translation selector: "None" plus every other installed
    // translation. Enabling parallel mode must never select the primary.
    let mut parallel_options: Vec<SharedString> = vec!["None".into()];
    let mut parallel_ids: Vec<SharedString> = vec![SharedString::new()];
    for translation in &bible.translations {
        if Some(translation.id.as_str()) == bible.active_translation_id.as_deref() {
            continue;
        }
        parallel_options
            .push(format!("{} — {}", translation.abbreviation, translation.name).into());
        parallel_ids.push(translation.id.clone().into());
    }
    let parallel_index = bible
        .parallel_translation_id
        .as_deref()
        .and_then(|id| {
            parallel_ids
                .iter()
                .position(|candidate| candidate.as_str() == id)
        })
        .unwrap_or(0);
    ui_state.set_bible_parallel_options(model(parallel_options));
    ui_state.set_bible_parallel_ids(model(parallel_ids));
    ui_state.set_bible_parallel_index(parallel_index as i32);
    let parallel_label = bible
        .parallel_translation_id
        .as_ref()
        .and_then(|id| {
            bible
                .translations
                .iter()
                .find(|translation| &translation.id == id)
        })
        .map(|translation| format!("{} ({})", translation.name, translation.abbreviation))
        .unwrap_or_else(|| "None".to_owned());
    ui_state.set_bible_parallel_label(parallel_label.into());

    let search_rows: Vec<BibleSearchRow> = bible
        .search_hits
        .iter()
        .map(|hit| BibleSearchRow {
            id: format!(
                "{}:{}:{}:{}",
                hit.translation_id, hit.book, hit.chapter, hit.verse
            )
            .into(),
            reference: format!("{} {}:{}", hit.book, hit.chapter, hit.verse).into(),
            text: hit.text.clone().into(),
            translation: hit.translation_abbreviation.clone().into(),
            book: hit.book.clone().into(),
            chapter: i32::from(hit.chapter),
            verse: i32::from(hit.verse),
        })
        .collect();
    ui_state.set_bible_search_results(model(search_rows));
    ui_state.set_bible_search_query(bible.search_query.clone().into());
    ui_state.set_bible_search_active(!bible.search_query.trim().is_empty());
}

fn present_scenes(ui_state: &Ui, workspace: &WorkspaceState) {
    let scene_options: Vec<SharedString> = workspace
        .scenes
        .iter()
        .map(|scene| SharedString::from(scene.name.clone()))
        .collect();
    let scene_ids: Vec<SharedString> = workspace
        .scenes
        .iter()
        .map(|scene| SharedString::from(scene.id.clone()))
        .collect();
    let scene_index = workspace
        .selected_scene_id
        .as_deref()
        .and_then(|id| workspace.scenes.iter().position(|scene| scene.id == id))
        .unwrap_or(0);
    ui_state.set_scene_options(model(scene_options));
    ui_state.set_scene_ids(model(scene_ids));
    ui_state.set_scene_index(scene_index as i32);

    let scenes: Vec<SceneRow> = workspace
        .scenes
        .iter()
        .map(|scene| SceneRow {
            id: scene.id.clone().into(),
            name: scene.name.clone().into(),
            subtitle: scene.subtitle.clone().into(),
            layer_count: layer_count_label(scene.layers.len()).into(),
            selected: workspace.selected_scene_id.as_deref() == Some(scene.id.as_str()),
            background: hex_color(&scene.background, (18, 22, 28)),
            accent: scene_accent(scene),
        })
        .collect();
    ui_state.set_scenes(model(scenes));
    ui_state.set_snap_enabled(workspace.snap_enabled);

    let Some(scene) = workspace.selected_scene() else {
        ui_state.set_scene_id("".into());
        ui_state.set_scene_name("No scene selected".into());
        ui_state.set_scene_subtitle("".into());
        ui_state.set_scene_meta("0 layers".into());
        ui_state.set_scene_background(Color::from_rgb_u8(18, 22, 28));
        ui_state.set_stage_layers(model(Vec::<StageLayerRow>::new()));
        ui_state.set_layer_rows(model(Vec::<LayerRow>::new()));
        ui_state.set_selected_layer_count(0);
        ui_state.set_has_selection(false);
        ui_state.set_has_single_layer(false);
        ui_state.set_selected_layer_id("".into());
        ui_state.set_selected_layer_name("".into());
        ui_state.set_selected_layer_kind("".into());
        ui_state.set_selected_layer_summary("No layer selected".into());
        ui_state.set_selected_layer_visible(true);
        ui_state.set_selected_layer_locked(false);
        clear_layer_fields(ui_state);
        return;
    };

    ui_state.set_scene_id(scene.id.clone().into());
    ui_state.set_scene_name(scene.name.clone().into());
    ui_state.set_scene_subtitle(scene.subtitle.clone().into());
    ui_state.set_scene_meta(layer_count_label(scene.layers.len()).into());
    ui_state.set_scene_background(hex_color(&scene.background, (18, 22, 28)));

    let stage_layers: Vec<StageLayerRow> = scene
        .layers
        .iter()
        .filter(|layer| layer.visible)
        .map(|layer| StageLayerRow {
            id: layer.id.clone().into(),
            kind: layer.kind.as_str().into(),
            kind_label: layer.kind.label().into(),
            name: layer.name.clone().into(),
            x: layer.x,
            y: layer.y,
            width: layer.width,
            height: layer.height,
            rotation: layer.rotation_deg,
            opacity: f32::from(layer.opacity) / 100.0,
            fill: hex_color(&layer.fill, (126, 166, 201)),
            text: layer.text.clone().into(),
            text_size: i32::from(layer.text_size),
            selected: workspace
                .selected_layer_ids
                .iter()
                .any(|id| id == &layer.id),
            visible: layer.visible,
            locked: layer.locked,
        })
        .collect();
    ui_state.set_stage_layers(model(stage_layers));

    let layer_rows: Vec<LayerRow> = scene
        .layers
        .iter()
        .rev()
        .map(|layer| LayerRow {
            id: layer.id.clone().into(),
            name: layer.name.clone().into(),
            kind_label: layer.kind.label().into(),
            kind: layer.kind.as_str().into(),
            visible: layer.visible,
            locked: layer.locked,
            selected: workspace
                .selected_layer_ids
                .iter()
                .any(|id| id == &layer.id),
            fill: hex_color(&layer.fill, (126, 166, 201)),
        })
        .collect();
    ui_state.set_layer_rows(model(layer_rows));

    let selected_count = workspace.selected_layer_ids.len();
    ui_state.set_selected_layer_count(selected_count as i32);
    ui_state.set_has_selection(selected_count > 0);
    ui_state.set_has_single_layer(workspace.selected_layer().is_some());
    ui_state.set_selected_layer_summary(
        match selected_count {
            0 => "No layer selected".to_owned(),
            1 => workspace
                .selected_layer()
                .map(|layer| format!("{} · {}", layer.kind.label(), layer.name))
                .unwrap_or_else(|| "1 layer selected".to_owned()),
            count => format!("{count} layers selected"),
        }
        .into(),
    );

    match workspace.selected_layer() {
        Some(layer) => {
            ui_state.set_selected_layer_id(layer.id.clone().into());
            ui_state.set_selected_layer_name(layer.name.clone().into());
            ui_state.set_selected_layer_kind(layer.kind.label().into());
            ui_state.set_selected_layer_visible(layer.visible);
            ui_state.set_selected_layer_locked(layer.locked);
            ui_state.set_layer_x(layer.x.to_string().into());
            ui_state.set_layer_y(layer.y.to_string().into());
            ui_state.set_layer_width(layer.width.to_string().into());
            ui_state.set_layer_height(layer.height.to_string().into());
            ui_state.set_layer_rotation(layer.rotation_deg.to_string().into());
            ui_state.set_layer_opacity(layer.opacity.to_string().into());
            ui_state.set_layer_crop_top(layer.crop_top.to_string().into());
            ui_state.set_layer_crop_right(layer.crop_right.to_string().into());
            ui_state.set_layer_crop_bottom(layer.crop_bottom.to_string().into());
            ui_state.set_layer_crop_left(layer.crop_left.to_string().into());
            ui_state.set_selected_layer_id(layer.id.clone().into());
        }
        None => {
            ui_state.set_selected_layer_id("".into());
            ui_state.set_selected_layer_name("".into());
            ui_state.set_selected_layer_kind("".into());
            ui_state.set_selected_layer_visible(true);
            ui_state.set_selected_layer_locked(false);
            clear_layer_fields(ui_state);
        }
    }
}

fn clear_layer_fields(ui_state: &Ui) {
    ui_state.set_layer_x("".into());
    ui_state.set_layer_y("".into());
    ui_state.set_layer_width("".into());
    ui_state.set_layer_height("".into());
    ui_state.set_layer_rotation("".into());
    ui_state.set_layer_opacity("".into());
    ui_state.set_layer_crop_top("".into());
    ui_state.set_layer_crop_right("".into());
    ui_state.set_layer_crop_bottom("".into());
    ui_state.set_layer_crop_left("".into());
}

/// Connect every Slint callback to typed core commands and local presentation
/// actions (dialog focus, panel resizing, drag/drop payload bridging).
///
/// The dispatch closure must only hand commands to the application core. It
/// returns an error string only when the in-process queue cannot accept the
/// request, in which case a local error banner is shown without changing any
/// application state.
pub fn install_callbacks<F>(ui: &MainWindow, dispatch: F)
where
    F: Fn(AppCommand) -> Result<(), String> + Send + Sync + 'static,
{
    let dispatch = Arc::new(dispatch);
    let ui_state = ui.global::<Ui>();

    macro_rules! bind {
        ($method:ident, |$weak:ident, $dispatch:ident $(, $arg:ident)*| $body:block) => {{
            let $weak = ui.as_weak();
            let $dispatch = Arc::clone(&dispatch);
            ui_state.$method(move |$($arg),*| {
                let _ = (&$weak, &$dispatch);
                $body
            });
        }};
    }

    // ---- Shell ------------------------------------------------------------
    bind!(on_navigate, |weak, dispatch, module| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::Navigate {
                section: section_from_slint(module),
            },
        );
    });
    bind!(on_open_presentation, |weak, dispatch, id| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::SelectPresentation { id: id.to_string() },
        );
        send_command(
            &weak,
            &dispatch,
            AppCommand::Navigate {
                section: NavigationSection::Presentations,
            },
        );
    });
    bind!(on_set_theme, |weak, dispatch, choice| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::SetTheme {
                theme: theme_from_slint(choice),
            },
        );
    });

    // ---- Presentations ----------------------------------------------------
    bind!(on_select_presentation, |weak, dispatch, id| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::SelectPresentation { id: id.to_string() },
        );
    });
    bind!(on_select_slide, |weak, dispatch, id| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::SelectSlide {
                presentation_id: current_presentation_id(&weak),
                slide_id: id.to_string(),
            },
        );
    });
    bind!(on_step_slide, |weak, dispatch, delta| {
        send_command(&weak, &dispatch, AppCommand::StepSlide { delta });
    });
    bind!(on_slide_title_edited, |weak, dispatch, value| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::UpdateSlide {
                presentation_id: current_presentation_id(&weak),
                slide_id: current_slide_id(&weak),
                patch: SlidePatch {
                    title: Some(value.to_string()),
                    ..SlidePatch::default()
                },
            },
        );
    });
    bind!(on_slide_body_edited, |weak, dispatch, value| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::UpdateSlide {
                presentation_id: current_presentation_id(&weak),
                slide_id: current_slide_id(&weak),
                patch: SlidePatch {
                    body: Some(value.to_string()),
                    ..SlidePatch::default()
                },
            },
        );
    });
    bind!(on_slide_notes_edited, |weak, dispatch, value| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::SetSlideNotes {
                    slide_id: current_slide_id(&weak),
                    notes: value.to_string(),
                },
            },
        );
    });
    bind!(on_slide_auto_advance_edited, |weak, dispatch, value| {
        let parsed = value.trim().parse::<u16>().unwrap_or(0);
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::SetSlideAutoAdvance {
                    slide_id: current_slide_id(&weak),
                    seconds: parsed,
                },
            },
        );
    });
    bind!(on_set_slide_font_size, |weak, dispatch, size| {
        let Ok(font_size) = u16::try_from(size.clamp(1, i32::from(u16::MAX))) else {
            show_local_error(&weak, "Font size must be a positive number.");
            return;
        };
        send_command(
            &weak,
            &dispatch,
            AppCommand::UpdateSlide {
                presentation_id: current_presentation_id(&weak),
                slide_id: current_slide_id(&weak),
                patch: SlidePatch {
                    font_size: Some(font_size),
                    ..SlidePatch::default()
                },
            },
        );
    });
    bind!(on_toggle_slide_bold, |weak, dispatch| {
        let bold = current_ui(&weak).is_some_and(|ui| ui.global::<Ui>().get_slide_bold());
        send_command(
            &weak,
            &dispatch,
            AppCommand::UpdateSlide {
                presentation_id: current_presentation_id(&weak),
                slide_id: current_slide_id(&weak),
                patch: SlidePatch {
                    bold: Some(!bold),
                    ..SlidePatch::default()
                },
            },
        );
    });
    bind!(on_toggle_slide_italic, |weak, dispatch| {
        let italic = current_ui(&weak).is_some_and(|ui| ui.global::<Ui>().get_slide_italic());
        send_command(
            &weak,
            &dispatch,
            AppCommand::UpdateSlide {
                presentation_id: current_presentation_id(&weak),
                slide_id: current_slide_id(&weak),
                patch: SlidePatch {
                    italic: Some(!italic),
                    ..SlidePatch::default()
                },
            },
        );
    });
    bind!(on_set_slide_align, |weak, dispatch, value| {
        let Some(align) = slide_align_from_slint(value.as_str()) else {
            show_local_error(&weak, "Unknown text alignment.");
            return;
        };
        send_command(
            &weak,
            &dispatch,
            AppCommand::UpdateSlide {
                presentation_id: current_presentation_id(&weak),
                slide_id: current_slide_id(&weak),
                patch: SlidePatch {
                    align: Some(align),
                    ..SlidePatch::default()
                },
            },
        );
    });
    bind!(on_set_slide_background, |weak, dispatch, value| {
        let Some(background) = slide_background_from_slint(value.as_str()) else {
            show_local_error(&weak, "Unknown slide background.");
            return;
        };
        send_command(
            &weak,
            &dispatch,
            AppCommand::UpdateSlide {
                presentation_id: current_presentation_id(&weak),
                slide_id: current_slide_id(&weak),
                patch: SlidePatch {
                    background: Some(background),
                    ..SlidePatch::default()
                },
            },
        );
    });

    // ---- Scenes and layers ------------------------------------------------
    bind!(on_select_scene, |weak, dispatch, id| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::SelectScene { id: id.to_string() },
        );
    });
    bind!(on_select_layer, |weak, dispatch, id, additive| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::SelectLayer {
                scene_id: current_scene_id(&weak),
                layer_id: Some(id.to_string()),
                additive,
            },
        );
    });
    bind!(on_clear_layer_selection, |weak, dispatch| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::SelectLayer {
                scene_id: current_scene_id(&weak),
                layer_id: None,
                additive: false,
            },
        );
    });
    bind!(
        on_toggle_layer_visible,
        |weak, dispatch, id, make_visible| {
            send_command(
                &weak,
                &dispatch,
                AppCommand::UpdateLayer {
                    scene_id: current_scene_id(&weak),
                    layer_id: id.to_string(),
                    patch: LayerPatch {
                        visible: Some(make_visible),
                        ..LayerPatch::default()
                    },
                },
            );
        }
    );
    bind!(on_toggle_layer_locked, |weak, dispatch, id, make_locked| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::UpdateLayer {
                scene_id: current_scene_id(&weak),
                layer_id: id.to_string(),
                patch: LayerPatch {
                    locked: Some(make_locked),
                    ..LayerPatch::default()
                },
            },
        );
    });
    bind!(on_update_layer_field, |weak, dispatch, field, value| {
        match layer_patch_from_field(field.as_str(), value.as_str()) {
            Ok(patch) => {
                send_command(
                    &weak,
                    &dispatch,
                    AppCommand::UpdateLayer {
                        scene_id: current_scene_id(&weak),
                        layer_id: current_selected_layer_id(&weak),
                        patch,
                    },
                );
            }
            Err(message) => show_local_error(&weak, &message),
        }
    });
    bind!(on_nudge_layer, |weak, dispatch, id, dx, dy| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::NudgeLayer {
                scene_id: current_scene_id(&weak),
                layer_id: id.to_string(),
                dx,
                dy,
            },
        );
    });
    bind!(on_align_selection, |weak, dispatch, mode| {
        let Some(mode) = align_mode_from_slint(mode.as_str()) else {
            show_local_error(&weak, "Unknown alignment.");
            return;
        };
        send_command(&weak, &dispatch, AppCommand::AlignSelection { mode });
    });
    bind!(on_set_snap_enabled, |weak, dispatch, enabled| {
        send_command(&weak, &dispatch, AppCommand::SetSnapEnabled { enabled });
    });
    bind!(on_add_media_layer, |weak, dispatch, transfer| {
        let media_id = transfer
            .as_str()
            .strip_prefix("media:")
            .unwrap_or(transfer.as_str())
            .to_owned();
        send_command(
            &weak,
            &dispatch,
            AppCommand::AddMediaLayer {
                scene_id: current_scene_id(&weak),
                media_id,
            },
        );
    });

    // ---- Media, songs, Bible, service ------------------------------------
    bind!(on_set_media_folder, |weak, dispatch, folder| {
        let Some(folder) = media_folder_from_slint(folder.as_str()) else {
            show_local_error(&weak, "Unknown media folder.");
            return;
        };
        send_command(&weak, &dispatch, AppCommand::SetMediaFolder { folder });
    });
    bind!(on_set_media_query, |weak, dispatch, query| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::SetMediaQuery {
                query: query.to_string(),
            },
        );
    });
    bind!(on_select_media, |weak, dispatch, id| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::SelectMedia {
                id: Some(id.to_string()),
            },
        );
    });
    bind!(on_select_song, |weak, dispatch, id| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::SelectSong { id: id.to_string() },
        );
    });
    bind!(on_set_song_query, |weak, dispatch, query| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::SetSongQuery {
                query: query.to_string(),
            },
        );
    });
    bind!(on_select_bible_translation, |weak, dispatch, id| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::UpdateBibleSelection {
                translation_id: Some(id.to_string()),
                book: None,
                chapter: None,
                verse: None,
            },
        );
    });
    bind!(on_select_bible_book, |weak, dispatch, book| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::UpdateBibleSelection {
                translation_id: None,
                book: Some(book.to_string()),
                chapter: None,
                verse: None,
            },
        );
    });
    bind!(on_select_bible_chapter, |weak, dispatch, chapter| {
        let Ok(chapter) = u16::try_from(chapter) else {
            show_local_error(&weak, "Chapter number is out of range.");
            return;
        };
        send_command(
            &weak,
            &dispatch,
            AppCommand::UpdateBibleSelection {
                translation_id: None,
                book: None,
                chapter: Some(chapter),
                verse: None,
            },
        );
    });
    bind!(on_select_bible_verse, |weak, dispatch, verse| {
        let Ok(verse) = u16::try_from(verse) else {
            show_local_error(&weak, "Verse number is out of range.");
            return;
        };
        send_command(
            &weak,
            &dispatch,
            AppCommand::UpdateBibleSelection {
                translation_id: None,
                book: None,
                chapter: None,
                verse: Some(verse),
            },
        );
    });
    bind!(on_select_service_item, |weak, dispatch, id| {
        send_command(
            &weak,
            &dispatch,
            AppCommand::SelectServiceItem { id: id.to_string() },
        );
    });

    // ---- Song authoring and usage ----------------------------------------
    bind!(on_open_new_song, |weak, _dispatch| {
        if let Some(ui) = weak.upgrade() {
            let state = ui.global::<Ui>();
            state.set_song_editor_id("".into());
            state.set_song_editor_title("".into());
            state.set_song_editor_artist("".into());
            state.set_song_editor_author("".into());
            state.set_song_editor_lyrics("".into());
            state.set_song_editor_language("en".into());
            state.set_song_editor_key("".into());
            state.set_song_editor_categories("".into());
            state.set_song_editor_copyright("".into());
            state.set_song_editor_source_json("".into());
            state.set_song_editor_open(true);
        }
    });
    bind!(on_open_edit_song, |weak, _dispatch, id| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let state = ui.global::<Ui>();
        if state.get_song_id() != id {
            show_local_error(&weak, "Select the song in the library before editing it.");
            return;
        }
        state.set_song_editor_id(state.get_song_id());
        state.set_song_editor_title(state.get_song_title());
        state.set_song_editor_artist(state.get_song_artist());
        state.set_song_editor_author(state.get_song_author());
        state.set_song_editor_lyrics(state.get_song_plain_lyrics());
        state.set_song_editor_language(state.get_song_language());
        state.set_song_editor_key(state.get_song_key());
        state.set_song_editor_categories(state.get_song_categories());
        state.set_song_editor_copyright(state.get_song_copyright());
        state.set_song_editor_source_json(state.get_song_source_json());
        state.set_song_editor_open(true);
    });
    bind!(on_close_song_editor, |weak, _dispatch| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Ui>().set_song_editor_open(false);
        }
    });
    bind!(on_save_song, |weak, dispatch, usage| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let state = ui.global::<Ui>();
        let title = state.get_song_editor_title().to_string();
        if title.trim().is_empty() {
            show_local_error(&weak, "Enter a song title before saving.");
            return;
        }
        let lyrics = state.get_song_editor_lyrics().to_string();
        if lyrics.trim().is_empty() {
            show_local_error(&weak, "Enter lyrics before saving the song.");
            return;
        }
        let editing_id = state.get_song_editor_id().to_string();
        let source_json = state.get_song_editor_source_json().to_string();
        let author = state.get_song_editor_author().to_string();
        let authors = if author.trim().is_empty() {
            vec!["Traditional".to_owned()]
        } else {
            parse_list(&author)
        };
        let mut song = if editing_id.is_empty() {
            Song::new(title.clone(), authors.clone())
        } else {
            serde_json::from_str::<Song>(&source_json)
                .unwrap_or_else(|_| Song::new(title.clone(), authors.clone()))
        };
        song.id = editing_id;
        song.title = title;
        let artist = state.get_song_editor_artist().to_string();
        song.artist = if artist.trim().is_empty() {
            "Unknown Artist".to_owned()
        } else {
            artist.trim().to_owned()
        };
        song.authors = authors;
        song.language = {
            let value = state.get_song_editor_language().to_string();
            if value.trim().is_empty() {
                "en".to_owned()
            } else {
                value.trim().to_owned()
            }
        };
        song.key = state.get_song_editor_key().to_string().trim().to_owned();
        song.categories = parse_list(&state.get_song_editor_categories());
        song.copyright.notice = state.get_song_editor_copyright().to_string();
        if let Err(error) = song.set_plain_lyrics(&lyrics) {
            show_local_error(&weak, &error.to_string());
            return;
        }
        if song.sections.is_empty() {
            show_local_error(&weak, "Add at least one lyric section before saving.");
            return;
        }
        let usage = match usage.as_str() {
            "library" => SongUsageAction::Library,
            "service" => SongUsageAction::Service,
            "go-live" => SongUsageAction::GoLive,
            other => {
                show_local_error(&weak, &format!("Unknown song save action {other:?}."));
                return;
            }
        };
        send_content(&weak, &dispatch, ContentAction::SaveSong { song, usage });
        if let Some(ui) = weak.upgrade() {
            ui.global::<Ui>().set_song_editor_open(false);
        }
    });
    bind!(on_use_song, |weak, dispatch, id, usage| {
        let usage = match usage.as_str() {
            "library" => SongUsageAction::Library,
            "service" => SongUsageAction::Service,
            "go-live" => SongUsageAction::GoLive,
            other => {
                show_local_error(&weak, &format!("Unknown song action {other:?}."));
                return;
            }
        };
        send_content(
            &weak,
            &dispatch,
            ContentAction::UseSong {
                song_id: id.to_string(),
                usage,
            },
        );
    });
    bind!(on_request_delete_song, |weak, _dispatch, id| {
        let title = current_ui(&weak)
            .filter(|ui| ui.global::<Ui>().get_song_id() == id)
            .map(|ui| ui.global::<Ui>().get_song_title().to_string())
            .unwrap_or_else(|| "this song".to_owned());
        set_confirm(
            &weak,
            "Delete song?",
            &format!(
                "Delete \"{title}\" from the song library? Songs referenced by a service cannot be deleted until the service item is removed."
            ),
            "delete-song",
            id.as_str(),
            "Delete song",
        );
    });

    // ---- Presentation library --------------------------------------------
    bind!(on_set_presentation_query, |weak, dispatch, query| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::SetPresentationQuery {
                query: query.to_string(),
            },
        );
    });
    bind!(on_duplicate_presentation, |weak, dispatch, id| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::DuplicatePresentation { id: id.to_string() },
        );
    });
    bind!(on_add_presentation_to_service, |weak, dispatch, id| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::AddPresentationToService {
                presentation_id: id.to_string(),
                after_item_id: None,
            },
        );
    });
    bind!(on_request_delete_presentation, |weak, _dispatch, id| {
        set_confirm(
            &weak,
            "Delete presentation?",
            "Delete this presentation from the library? Presentations referenced by a service cannot be deleted until the service item is removed.",
            "delete-presentation",
            id.as_str(),
            "Delete presentation",
        );
    });

    // ---- Bible workflow --------------------------------------------------
    bind!(on_set_bible_search, |weak, dispatch, query| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::SetBibleSearch {
                query: query.to_string(),
            },
        );
    });
    bind!(on_set_bible_whole_chapter, |weak, dispatch, enabled| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::SetBibleWholeChapter { enabled },
        );
    });
    bind!(on_set_bible_parallel_enabled, |weak, dispatch, enabled| {
        let parallel_id = current_ui(&weak).and_then(|ui| {
            let state = ui.global::<Ui>();
            let ids = state.get_bible_parallel_ids();
            ids.row_data(state.get_bible_parallel_index().max(0) as usize)
                .map(|value| value.to_string())
                .filter(|value| !value.is_empty())
        });
        send_content(
            &weak,
            &dispatch,
            ContentAction::SetBibleParallel {
                enabled,
                translation_id: if enabled { parallel_id } else { None },
            },
        );
    });
    bind!(on_select_bible_parallel, |weak, dispatch, id| {
        let enabled =
            current_ui(&weak).is_some_and(|ui| ui.global::<Ui>().get_bible_parallel_enabled());
        let translation_id = if id.is_empty() {
            None
        } else {
            Some(id.to_string())
        };
        send_content(
            &weak,
            &dispatch,
            ContentAction::SetBibleParallel {
                enabled: enabled && translation_id.is_some(),
                translation_id,
            },
        );
    });
    bind!(on_select_bible_range, |weak, dispatch, start, end| {
        let (Ok(start), Ok(end)) = (u16::try_from(start), u16::try_from(end)) else {
            show_local_error(&weak, "Verse range is out of bounds.");
            return;
        };
        send_content(
            &weak,
            &dispatch,
            ContentAction::SelectBiblePassage {
                translation_id: None,
                book: None,
                chapter: None,
                verse: Some(start),
                end_verse: Some(end),
            },
        );
    });
    bind!(on_preview_bible_passage, |weak, dispatch| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::UseBiblePassage {
                options: BibleFormatOptions::default(),
                add_to_service: false,
                go_live: false,
            },
        );
    });
    bind!(on_use_bible_passage, |weak, dispatch, add, live| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::UseBiblePassage {
                options: BibleFormatOptions::default(),
                add_to_service: add,
                go_live: live,
            },
        );
    });
    bind!(
        on_select_bible_search_result,
        |weak, dispatch, translation, book, chapter, verse| {
            let (Ok(chapter), Ok(verse)) = (u16::try_from(chapter), u16::try_from(verse)) else {
                show_local_error(&weak, "Bible search result is out of range.");
                return;
            };
            send_content(
                &weak,
                &dispatch,
                ContentAction::SelectBiblePassage {
                    translation_id: if translation.is_empty() {
                        None
                    } else {
                        Some(translation.to_string())
                    },
                    book: Some(book.to_string()),
                    chapter: Some(chapter),
                    verse: Some(verse),
                    end_verse: None,
                },
            );
        }
    );

    // ---- Service management ----------------------------------------------
    bind!(on_select_service, |weak, dispatch, id| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::SelectService { id: id.to_string() },
        );
    });
    bind!(on_open_service_manager, |weak, _dispatch| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Ui>().set_service_manager_open(true);
        }
    });
    bind!(on_close_service_manager, |weak, _dispatch| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Ui>().set_service_manager_open(false);
        }
    });
    bind!(
        on_save_service_details,
        |weak, dispatch, title, notes, scheduled| {
            if title.trim().is_empty() {
                show_local_error(&weak, "Enter a service title before saving.");
                return;
            }
            let scheduled_for = if scheduled.trim().is_empty() {
                None
            } else {
                Some(scheduled.to_string())
            };
            send_content(
                &weak,
                &dispatch,
                ContentAction::UpdateServiceMeta {
                    title: title.to_string(),
                    scheduled_for,
                },
            );
            send_content(
                &weak,
                &dispatch,
                ContentAction::SetServiceNotes {
                    notes: notes.to_string(),
                },
            );
        }
    );
    bind!(on_new_service, |weak, dispatch| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::CreateService {
                title: "New Service".to_owned(),
                template_id: None,
            },
        );
    });
    bind!(on_duplicate_service, |weak, dispatch| {
        let id = current_ui(&weak)
            .map(|ui| ui.global::<Ui>().get_service_id().to_string())
            .unwrap_or_default();
        if id.is_empty() {
            show_local_error(&weak, "Select a service to duplicate.");
            return;
        }
        send_content(&weak, &dispatch, ContentAction::DuplicateService { id });
    });
    bind!(on_delete_service, |weak, _dispatch| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let state = ui.global::<Ui>();
        let id = state.get_service_id().to_string();
        if id.is_empty() {
            show_local_error(&weak, "Select a service to delete.");
            return;
        }
        let title = state.get_service_title().to_string();
        set_confirm(
            &weak,
            "Delete service?",
            &format!("Delete \"{title}\" and its entire order of service? This cannot be undone."),
            "delete-service",
            &id,
            "Delete service",
        );
    });
    bind!(on_load_service_template, |weak, dispatch, template_id| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::ApplyServiceTemplate {
                template_id: template_id.to_string(),
            },
        );
    });
    bind!(on_add_service_item, |weak, dispatch, kind| {
        if kind == "bible_passage" {
            send_content(
                &weak,
                &dispatch,
                ContentAction::AddSelectedBibleToService {
                    after_item_id: None,
                },
            );
            return;
        }
        let Some(kind) = ContentServiceItemKind::parse(kind.as_str()) else {
            show_local_error(&weak, "Unknown service item type.");
            return;
        };
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let state = ui.global::<Ui>();
        let mut item = match kind {
            ContentServiceItemKind::Song if !state.get_song_id().is_empty() => {
                ContentServiceItem::song(
                    state.get_song_id().to_string(),
                    state.get_song_title().to_string(),
                    None,
                )
            }
            ContentServiceItemKind::Presentation if !state.get_presentation_id().is_empty() => {
                ContentServiceItem::presentation(
                    state.get_presentation_id().to_string(),
                    state.get_presentation_title().to_string(),
                )
            }
            ContentServiceItemKind::Header => ContentServiceItem::new(kind, "WORSHIP & PRAISE"),
            ContentServiceItemKind::Song => ContentServiceItem::new(kind, "New song"),
            ContentServiceItemKind::Presentation => {
                ContentServiceItem::new(kind, "New presentation")
            }
            ContentServiceItemKind::BiblePassage => ContentServiceItem::new(kind, "New scripture"),
            ContentServiceItemKind::Announcement => {
                ContentServiceItem::new(kind, "New announcement")
            }
            ContentServiceItemKind::Sermon => ContentServiceItem::new(kind, "New sermon"),
            ContentServiceItemKind::Media => ContentServiceItem::new(kind, "New media"),
            ContentServiceItemKind::Prayer => ContentServiceItem::new(kind, "Prayer"),
            ContentServiceItemKind::Countdown => ContentServiceItem::new(kind, "Countdown"),
            ContentServiceItemKind::Benediction => ContentServiceItem::new(kind, "Benediction"),
        };
        if kind == ContentServiceItemKind::Header {
            item.detail = "Section heading".to_owned();
        }
        send_content(
            &weak,
            &dispatch,
            ContentAction::AddServiceItem {
                item,
                after_item_id: None,
            },
        );
    });
    bind!(on_duplicate_service_item, |weak, dispatch, id| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::DuplicateServiceItem {
                item_id: id.to_string(),
            },
        );
    });
    bind!(on_move_service_item, |weak, dispatch, id, delta| {
        let Some(index) = service_item_index(&weak, &id) else {
            show_local_error(&weak, "The service item no longer exists.");
            return;
        };
        let target = index + delta;
        if target < 0 {
            return;
        }
        send_content(
            &weak,
            &dispatch,
            ContentAction::MoveServiceItem {
                item_id: id.to_string(),
                new_index: target as usize,
            },
        );
    });
    bind!(on_remove_service_item, |weak, dispatch, id| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::RemoveServiceItem {
                item_id: id.to_string(),
            },
        );
    });
    bind!(on_preview_service_item, |weak, dispatch, id| {
        let id = if id.is_empty() {
            current_ui(&weak)
                .map(|ui| ui.global::<Ui>().get_service_selected_item_id().to_string())
                .unwrap_or_default()
        } else {
            id.to_string()
        };
        if id.is_empty() {
            show_local_error(&weak, "Select a service item to preview.");
            return;
        }
        send_content(
            &weak,
            &dispatch,
            ContentAction::LaunchServiceItem { item_id: Some(id) },
        );
    });
    bind!(on_clear_service_items, |weak, dispatch| {
        send_content(&weak, &dispatch, ContentAction::ClearServiceItems);
    });
    bind!(on_open_service_item_editor, |weak, _dispatch, id| {
        let Some(row) = service_item_row(&weak, &id) else {
            show_local_error(&weak, "The service item no longer exists.");
            return;
        };
        if let Some(ui) = weak.upgrade() {
            let state = ui.global::<Ui>();
            state.set_service_item_editor_id(row.id);
            state.set_service_item_editor_kind(row.kind_label);
            state.set_service_item_editor_title(row.title);
            state.set_service_item_editor_detail(row.detail);
            state.set_service_item_editor_duration(row.duration);
            state.set_service_item_editor_cue(row.cue);
            state.set_service_item_editor_notes(row.notes);
            state.set_service_item_editor_open(true);
        }
    });
    bind!(on_close_service_item_editor, |weak, _dispatch| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Ui>().set_service_item_editor_open(false);
        }
    });
    bind!(on_save_service_item, |weak, dispatch| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let state = ui.global::<Ui>();
        if state.get_service_item_editor_title().trim().is_empty() {
            show_local_error(&weak, "Enter an item title.");
            return;
        }
        let duration =
            match parse_duration_minutes(state.get_service_item_editor_duration().as_str()) {
                Ok(value) => value,
                Err(error) => {
                    show_local_error(&weak, &error);
                    return;
                }
            };
        send_content(
            &weak,
            &dispatch,
            ContentAction::UpdateServiceItemFields {
                item_id: state.get_service_item_editor_id().to_string(),
                title: state.get_service_item_editor_title().to_string(),
                detail: state.get_service_item_editor_detail().to_string(),
                duration_minutes: duration,
                cue: state.get_service_item_editor_cue().to_string(),
                notes: state.get_service_item_editor_notes().to_string(),
            },
        );
        state.set_service_item_editor_open(false);
    });

    // ---- Slide Settings and base themes ---------------------------------
    bind!(on_open_slide_settings, |weak, dispatch| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Ui>().set_slide_settings_open(true);
        }
        send_content(&weak, &dispatch, ContentAction::Refresh);
    });
    bind!(on_close_slide_settings, |weak, _dispatch| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Ui>().set_slide_settings_open(false);
        }
    });
    bind!(on_set_slide_settings_scope, |weak, dispatch, scope| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Ui>().set_slide_settings_scope(scope);
        }
        send_content(&weak, &dispatch, ContentAction::Refresh);
    });
    bind!(on_set_slide_setting_text, |weak, dispatch, key, value| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let state = ui.global::<Ui>();
        let scope = slide_settings_scope(&state);
        let patch = match key.as_str() {
            "font-family" => {
                if value.trim().is_empty() {
                    show_local_error(&weak, "Font family must not be empty.");
                    return;
                }
                Ok(SlideStyleOverrides {
                    font_family: Some(value.to_string()),
                    ..SlideStyleOverrides::default()
                })
            }
            "text-color" => ContentColor::from_hex(value.as_str())
                .map(|color| SlideStyleOverrides {
                    text_color: Some(color),
                    ..SlideStyleOverrides::default()
                })
                .map_err(|error| error.to_string()),
            "accent-color" => ContentColor::from_hex(value.as_str())
                .map(|color| SlideStyleOverrides {
                    accent_color: Some(color),
                    ..SlideStyleOverrides::default()
                })
                .map_err(|error| error.to_string()),
            "align" => text_align_override(value.as_str()).map(|align| SlideStyleOverrides {
                align,
                ..SlideStyleOverrides::default()
            }),
            "vertical-align" => {
                vertical_align_override(value.as_str()).map(|vertical_align| SlideStyleOverrides {
                    vertical_align,
                    ..SlideStyleOverrides::default()
                })
            }
            "text-transform" => TextTransform::parse(value.as_str())
                .map(|text_transform| SlideStyleOverrides {
                    text_transform: Some(text_transform),
                    ..SlideStyleOverrides::default()
                })
                .ok_or_else(|| "Unknown text case.".to_owned()),
            other => Err(format!("Unknown Slide Settings text field {other:?}.")),
        };
        match patch {
            Ok(patch) => send_content(
                &weak,
                &dispatch,
                ContentAction::UpdateSlideSettings { scope, patch },
            ),
            Err(error) => show_local_error(&weak, &error.to_string()),
        }
    });
    bind!(on_set_slide_setting_number, |weak, dispatch, key, value| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let state = ui.global::<Ui>();
        let scope = slide_settings_scope(&state);
        let patch = match key.as_str() {
            "main-size" => Ok(SlideStyleOverrides {
                main_size: Some(value),
                ..SlideStyleOverrides::default()
            }),
            "top-size" => Ok(SlideStyleOverrides {
                top_band_size: Some(value),
                ..SlideStyleOverrides::default()
            }),
            "bottom-size" => Ok(SlideStyleOverrides {
                bottom_band_size: Some(value),
                ..SlideStyleOverrides::default()
            }),
            "line-height" => Ok(SlideStyleOverrides {
                line_height: Some(value),
                ..SlideStyleOverrides::default()
            }),
            "letter-spacing" => Ok(SlideStyleOverrides {
                letter_spacing: Some(value),
                ..SlideStyleOverrides::default()
            }),
            other => Err(format!("Unknown Slide Settings numeric field {other:?}.")),
        };
        match patch {
            Ok(patch) => send_content(
                &weak,
                &dispatch,
                ContentAction::UpdateSlideSettings { scope, patch },
            ),
            Err(error) => show_local_error(&weak, &error),
        }
    });
    bind!(on_set_slide_setting_flag, |weak, dispatch, key, value| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let state = ui.global::<Ui>();
        let scope = slide_settings_scope(&state);
        let patch = match key.as_str() {
            "bold" => SlideStyleOverrides {
                bold: Some(value),
                ..Default::default()
            },
            "shadow" => SlideStyleOverrides {
                text_shadow: Some(value),
                ..Default::default()
            },
            "show-top-band" => SlideStyleOverrides {
                show_top_band: Some(value),
                ..Default::default()
            },
            "show-bottom-band" => SlideStyleOverrides {
                show_bottom_band: Some(value),
                ..Default::default()
            },
            other => {
                show_local_error(&weak, &format!("Unknown Slide Settings flag {other:?}."));
                return;
            }
        };
        send_content(
            &weak,
            &dispatch,
            ContentAction::UpdateSlideSettings { scope, patch },
        );
    });
    bind!(on_reset_slide_settings, |weak, dispatch| {
        let Some(scope) = current_ui(&weak).map(|ui| slide_settings_scope(&ui.global::<Ui>()))
        else {
            return;
        };
        send_content(
            &weak,
            &dispatch,
            ContentAction::ResetSlideSettings { scope },
        );
    });
    bind!(on_select_theme, |weak, dispatch, id| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::SetActiveTheme {
                theme_id: id.to_string(),
            },
        );
    });

    // ---- Confirmation dialog ---------------------------------------------
    bind!(on_confirm_cancel, |weak, _dispatch| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Ui>().set_confirm_open(false);
        }
    });
    bind!(on_confirm_accept, |weak, dispatch| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let state = ui.global::<Ui>();
        let action = state.get_confirm_action().to_string();
        let target = state.get_confirm_target().to_string();
        state.set_confirm_open(false);
        match action.as_str() {
            "delete-song" => {
                send_content(&weak, &dispatch, ContentAction::DeleteSong { id: target })
            }
            "delete-presentation" => {
                send_content(
                    &weak,
                    &dispatch,
                    ContentAction::DeletePresentation { id: target },
                );
            }
            "delete-service" => {
                send_content(
                    &weak,
                    &dispatch,
                    ContentAction::DeleteService { id: target },
                );
            }
            "delete-service-item" => {
                send_content(
                    &weak,
                    &dispatch,
                    ContentAction::RemoveServiceItem { item_id: target },
                );
            }
            "clear-service-items" => {
                send_content(&weak, &dispatch, ContentAction::ClearServiceItems);
            }
            other => show_local_error(&weak, &format!("Unknown confirmation action {other:?}.")),
        }
    });
    bind!(on_request_delete_service_item, |weak, _dispatch, id| {
        set_confirm(
            &weak,
            "Remove service item?",
            "Remove this item from the order of service?",
            "delete-service-item",
            id.as_str(),
            "Remove item",
        );
    });
    bind!(on_request_clear_service_items, |weak, _dispatch| {
        set_confirm(
            &weak,
            "Clear service items?",
            "Remove every item from this service? The service itself, title and notes are kept.",
            "clear-service-items",
            "",
            "Clear items",
        );
    });

    // ---- Sermon outline --------------------------------------------------
    bind!(on_open_sermon, |weak, _dispatch| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let state = ui.global::<Ui>();
        state.set_sermon_title(state.get_service_title());
        state.set_sermon_outline(state.get_service_manager_notes());
        state.set_sermon_open(true);
    });
    bind!(on_close_sermon, |weak, _dispatch| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Ui>().set_sermon_open(false);
        }
    });
    bind!(on_save_sermon, |weak, dispatch| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let outline = ui.global::<Ui>().get_sermon_outline().to_string();
        send_content(
            &weak,
            &dispatch,
            ContentAction::SetServiceNotes { notes: outline },
        );
        ui.global::<Ui>().set_sermon_open(false);
    });

    // ---- File import / export -------------------------------------------
    bind!(on_open_file_dialog, |weak, _dispatch, mode, target| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let state = ui.global::<Ui>();
        let data_directory = state.get_data_directory().to_string();
        let (title, message, accept_label, default_path) = match mode.as_str() {
            "import-project" => (
                "Import project",
                "Choose a Live Psalm project JSON file to import.",
                "Import project",
                String::new(),
            ),
            "export-project" => (
                "Export project",
                "Write the current content workspace as a portable JSON project.",
                "Export project",
                format!("{data_directory}/live-psalm-project.json"),
            ),
            "import-presentation" => (
                "Import presentation",
                "Import a native Live Psalm presentation JSON document.",
                "Import presentation",
                String::new(),
            ),
            "export-presentation" => (
                "Export presentation",
                "Write this presentation as a native JSON document.",
                "Export presentation",
                format!("{data_directory}/presentation.live-psalm.json"),
            ),
            "import-songs" => (
                "Import songs",
                "Import a Live Psalm song collection JSON file.",
                "Import songs",
                String::new(),
            ),
            "export-songs" => (
                "Export songs",
                "Write the song collection as a JSON file.",
                "Export songs",
                format!("{data_directory}/live-psalm-songs.json"),
            ),
            "song-text" => (
                "Load song lyrics",
                "Read a plain-text lyrics file into the open song editor.",
                "Load lyrics",
                String::new(),
            ),
            "import-bible" => (
                "Import Bible translation",
                "Import a licensed Bible translation package JSON file.",
                "Import translation",
                String::new(),
            ),
            "export-bible" => (
                "Export active Bible translation",
                "Write the active translation when its licence permits redistribution.",
                "Export translation",
                format!("{data_directory}/bible-translation.json"),
            ),
            other => {
                show_local_error(&weak, &format!("Unknown file operation {other:?}."));
                return;
            }
        };
        state.set_file_dialog_mode(mode);
        state.set_file_dialog_target(target);
        state.set_file_dialog_title(title.into());
        state.set_file_dialog_message(message.into());
        state.set_file_dialog_accept_label(accept_label.into());
        state.set_file_dialog_path(default_path.into());
        state.set_file_dialog_status("".into());
        state.set_file_dialog_open(true);
    });
    bind!(on_close_file_dialog, |weak, _dispatch| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Ui>().set_file_dialog_open(false);
        }
    });
    bind!(on_submit_file_dialog, |weak, dispatch| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let state = ui.global::<Ui>();
        let path_text = state.get_file_dialog_path().to_string();
        if path_text.trim().is_empty() {
            show_local_error(&weak, "Enter a file path.");
            return;
        }
        let path = expand_path(&path_text);
        let Some(path_text) = path.to_str().map(str::to_owned) else {
            show_local_error(&weak, "The file path is not valid UTF-8.");
            return;
        };
        let mode = state.get_file_dialog_mode().to_string();
        let target = state.get_file_dialog_target().to_string();
        if mode == "song-text" {
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    state.set_song_editor_lyrics(text.into());
                    state.set_file_dialog_open(false);
                }
                Err(error) => {
                    show_local_error(&weak, &format!("Could not read the lyrics file: {error}"));
                }
            }
            return;
        }
        let action = match mode.as_str() {
            "import-project" => Some(ContentAction::ImportProjectFromPath {
                path: path_text,
                policy: ImportPolicy::SkipExisting,
            }),
            "export-project" => Some(ContentAction::ExportProjectToPath { path: path_text }),
            "import-presentation" => {
                Some(ContentAction::ImportPresentationFromPath { path: path_text })
            }
            "export-presentation" => Some(ContentAction::ExportPresentationToPath {
                id: target,
                path: path_text,
            }),
            "import-songs" => Some(ContentAction::ImportSongsFromPath {
                path: path_text,
                policy: ImportPolicy::SkipExisting,
            }),
            "export-songs" => Some(ContentAction::ExportSongsToPath { path: path_text }),
            "import-bible" => {
                Some(ContentAction::ImportBibleTranslationFromPath { path: path_text })
            }
            "export-bible" => {
                Some(ContentAction::ExportActiveBibleTranslationToPath { path: path_text })
            }
            other => {
                show_local_error(&weak, &format!("Unknown file operation {other:?}."));
                None
            }
        };
        if let Some(action) = action {
            state.set_file_dialog_open(false);
            send_content(&weak, &dispatch, action);
        }
    });

    // ---- Phase 3 content and production actions --------------------------
    bind!(on_create_presentation, |weak, dispatch| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::CreatePresentation {
                title: "Untitled presentation".to_owned(),
            },
        );
    });
    bind!(on_add_slide, |weak, dispatch| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::AddSlide,
            },
        );
    });
    bind!(on_duplicate_slide, |weak, dispatch| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::DuplicateSelectedSlides,
            },
        );
    });
    bind!(on_delete_slide, |weak, dispatch| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::DeleteSelectedSlides,
            },
        );
    });
    bind!(on_edit_undo, |weak, dispatch| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::Undo,
            },
        );
    });
    bind!(on_edit_redo, |weak, dispatch| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::Redo,
            },
        );
    });
    bind!(on_add_text_element, |weak, dispatch| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::AddText {
                    content: "New text".to_owned(),
                    bounds: ContentBounds::new(360.0, 360.0, 1200.0, 320.0),
                    style: ContentTextStyle {
                        font_family: "Inter".to_owned(),
                        font_size: 88.0,
                        color: ContentColor::WHITE,
                        bold: true,
                        align: ContentAlign::Center,
                        ..ContentTextStyle::default()
                    },
                    name: Some("New text".to_owned()),
                },
            },
        );
    });
    bind!(on_insert_image, |weak, dispatch, path| {
        let source = path.trim().to_owned();
        if source.is_empty() {
            show_local_error(&weak, "Enter an image file path before inserting an image.");
            return;
        }
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::AddImage {
                    source,
                    bounds: ContentBounds::new(360.0, 180.0, 1200.0, 720.0),
                    fit: ImageFit::Contain,
                    alt_text: String::new(),
                },
            },
        );
    });
    bind!(on_insert_video, |weak, dispatch, path| {
        let source = path.trim().to_owned();
        if source.is_empty() {
            show_local_error(
                &weak,
                "Enter a video file path before inserting a video reference.",
            );
            return;
        }
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::AddVideo {
                    source,
                    bounds: ContentBounds::new(360.0, 180.0, 1200.0, 675.0),
                    poster: None,
                },
            },
        );
    });
    bind!(on_set_image_background, |weak, dispatch, path| {
        let source = path.trim().to_owned();
        if source.is_empty() {
            show_local_error(
                &weak,
                "Enter an image file path before setting a background.",
            );
            return;
        }
        let slide_id = current_slide_id(&weak);
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::SetSlideBackground {
                    slide_id,
                    background: ContentBackground::Image {
                        source,
                        fit: ImageFit::Cover,
                        overlay: Some(ContentColor::rgba(0, 0, 0, 90)),
                    },
                },
            },
        );
    });
    bind!(on_clear_slide_background, |weak, dispatch| {
        let slide_id = current_slide_id(&weak);
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::SetSlideBackground {
                    slide_id,
                    background: ContentBackground::Theme,
                },
            },
        );
    });
    bind!(on_delete_selected_element, |weak, dispatch| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::DeleteSelectedElements,
            },
        );
    });
    bind!(on_copy_selection, |weak, dispatch| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::CopySelection,
            },
        );
    });
    bind!(on_paste_selection, |weak, dispatch| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::Paste,
            },
        );
    });
    bind!(on_select_all_elements, |weak, dispatch| {
        send_content(
            &weak,
            &dispatch,
            ContentAction::EditPresentation {
                edit: PresentationEdit::SelectAllElements,
            },
        );
    });
    bind!(on_take_preview_live, |weak, dispatch| {
        send_content(&weak, &dispatch, ContentAction::SendPreviewToProgram);
    });
    bind!(on_program_next, |weak, dispatch| {
        send_content(&weak, &dispatch, ContentAction::ProgramNext);
    });
    bind!(on_program_previous, |weak, dispatch| {
        send_content(&weak, &dispatch, ContentAction::ProgramPrevious);
    });
    bind!(on_toggle_program_black, |weak, dispatch| {
        let black = current_ui(&weak).is_some_and(|ui| ui.global::<Ui>().get_program_black());
        send_content(
            &weak,
            &dispatch,
            ContentAction::ProgramBlack { black: !black },
        );
    });
    bind!(on_toggle_program_clear, |weak, dispatch| {
        let cleared = current_ui(&weak).is_some_and(|ui| ui.global::<Ui>().get_program_cleared());
        send_content(
            &weak,
            &dispatch,
            ContentAction::ProgramClear { cleared: !cleared },
        );
    });
    bind!(on_restore_program_output, |weak, dispatch| {
        send_content(&weak, &dispatch, ContentAction::ProgramRestore);
    });
    bind!(on_set_program_transition, |weak, dispatch, value| {
        let transition = match value.as_str() {
            "default" => None,
            "fade" => Some(ContentTransition {
                kind: TransitionKind::Fade,
                duration_ms: 400,
            }),
            "none" => Some(ContentTransition {
                kind: TransitionKind::None,
                duration_ms: 0,
            }),
            "slide_left" => Some(ContentTransition {
                kind: TransitionKind::SlideLeft,
                duration_ms: 400,
            }),
            other => {
                show_local_error(&weak, &format!("Unknown transition {other:?}."));
                return;
            }
        };
        send_content(
            &weak,
            &dispatch,
            ContentAction::SetTransitionOverride { transition },
        );
    });

    bind!(on_toggle_audience_output, |weak, dispatch| {
        let Some(ui) = current_ui(&weak) else {
            return;
        };
        if let Some(assignment_id) =
            Some(ui.global::<Ui>().get_audience_assignment_id().to_string())
                .filter(|id| !id.is_empty())
        {
            send_content(
                &weak,
                &dispatch,
                ContentAction::UnassignOutput { assignment_id },
            );
            return;
        }
        let display_id = ui
            .global::<Ui>()
            .get_primary_output_display_id()
            .to_string();
        if display_id.is_empty() {
            show_local_error(
                &weak,
                "No connected display is available for the audience output.",
            );
            return;
        }
        send_content(
            &weak,
            &dispatch,
            ContentAction::AssignOutput {
                display_id,
                role: OutputRole::Audience,
                resolution: None,
                aspect_ratio: AspectRatio::Ratio16x9,
                fullscreen: true,
            },
        );
    });
    bind!(on_toggle_stage_output, |weak, dispatch| {
        let Some(ui) = current_ui(&weak) else {
            return;
        };
        if let Some(assignment_id) = Some(ui.global::<Ui>().get_stage_assignment_id().to_string())
            .filter(|id| !id.is_empty())
        {
            send_content(
                &weak,
                &dispatch,
                ContentAction::UnassignOutput { assignment_id },
            );
            return;
        }
        let display_id = ui
            .global::<Ui>()
            .get_secondary_output_display_id()
            .to_string();
        if display_id.is_empty() {
            show_local_error(
                &weak,
                "A second connected display is required for the stage output.",
            );
            return;
        }
        send_content(
            &weak,
            &dispatch,
            ContentAction::AssignOutput {
                display_id,
                role: OutputRole::Stage,
                resolution: None,
                aspect_ratio: AspectRatio::Native,
                fullscreen: false,
            },
        );
    });

    // ---- Actions ----------------------------------------------------------
    bind!(on_reset_preview_workspace, |weak, dispatch| {
        send_command(&weak, &dispatch, AppCommand::ResetPreviewWorkspace);
    });
    bind!(on_request_snapshot, |weak, dispatch| {
        send_command(&weak, &dispatch, AppCommand::RequestSnapshot);
    });
    bind!(on_quit_requested, |weak, dispatch| {
        let _ = slint::quit_event_loop();
    });

    // ---- Drag-and-drop DataTransfer bridge -------------------------------
    bind!(on_string_to_transfer, |weak, dispatch, text| {
        slint::DataTransfer::from(text)
    });
    bind!(on_transfer_to_string, |weak, dispatch, data| {
        data.plain_text().unwrap_or_default()
    });
    bind!(on_can_drop_media, |weak, dispatch, data| {
        data.plain_text()
            .is_ok_and(|text| text.starts_with("media:"))
    });
}

fn send_content<F>(window: &Weak<MainWindow>, dispatch: &Arc<F>, action: ContentAction)
where
    F: Fn(AppCommand) -> Result<(), String> + Send + Sync + 'static,
{
    send_command(
        window,
        dispatch,
        AppCommand::Content {
            action: Box::new(action),
        },
    );
}

fn send_command<F>(window: &Weak<MainWindow>, dispatch: &Arc<F>, command: AppCommand)
where
    F: Fn(AppCommand) -> Result<(), String> + Send + Sync + 'static,
{
    if let Err(error) = dispatch(command) {
        show_transport_error(window, &error);
    }
}

fn current_ui(window: &Weak<MainWindow>) -> Option<MainWindow> {
    window.upgrade()
}

fn current_presentation_id(window: &Weak<MainWindow>) -> String {
    current_ui(window)
        .map(|ui| ui.global::<Ui>().get_presentation_id().to_string())
        .unwrap_or_default()
}

fn current_slide_id(window: &Weak<MainWindow>) -> String {
    current_ui(window)
        .map(|ui| ui.global::<Ui>().get_slide_id().to_string())
        .unwrap_or_default()
}

fn current_scene_id(window: &Weak<MainWindow>) -> String {
    current_ui(window)
        .map(|ui| ui.global::<Ui>().get_scene_id().to_string())
        .unwrap_or_default()
}

fn current_selected_layer_id(window: &Weak<MainWindow>) -> String {
    current_ui(window)
        .map(|ui| ui.global::<Ui>().get_selected_layer_id().to_string())
        .unwrap_or_default()
}

fn show_transport_error(window: &Weak<MainWindow>, error: &str) {
    show_local_error(
        window,
        &format!("The interface could not send that request: {error}"),
    );
}

fn show_local_error(window: &Weak<MainWindow>, message: &str) {
    if let Some(ui) = window.upgrade() {
        ui.global::<Ui>().set_has_notice(true);
        ui.global::<Ui>().set_notice_tone("error".into());
        ui.global::<Ui>().set_notice_text(message.to_owned().into());
    }
}

fn parse_list(value: &str) -> Vec<String> {
    value
        .split([',', ';'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_duration_minutes(value: &str) -> Result<u16, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "—" {
        return Ok(0);
    }
    trimmed
        .trim_end_matches("min")
        .trim()
        .parse::<u16>()
        .map_err(|_| "Duration must be a whole number of minutes.".to_owned())
}

fn service_item_row(window: &Weak<MainWindow>, id: &str) -> Option<ServiceItemRow> {
    let ui = window.upgrade()?;
    let rows = ui.global::<Ui>().get_service_rows();
    (0..rows.row_count()).find_map(|index| rows.row_data(index).filter(|row| row.id == id))
}

fn service_item_index(window: &Weak<MainWindow>, id: &str) -> Option<i32> {
    let ui = window.upgrade()?;
    let rows = ui.global::<Ui>().get_service_rows();
    (0..rows.row_count()).find_map(|index| {
        rows.row_data(index)
            .filter(|row| row.id == id)
            .map(|_| i32::try_from(index).unwrap_or(i32::MAX))
    })
}

fn expand_path(value: &str) -> std::path::PathBuf {
    let trimmed = value.trim();
    if trimmed == "~" {
        return std::path::PathBuf::from(
            std::env::var_os("HOME").unwrap_or_else(|| std::ffi::OsString::from(".")),
        );
    }
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return std::path::PathBuf::from(home).join(rest);
    }
    std::path::PathBuf::from(trimmed)
}

fn set_confirm(
    window: &Weak<MainWindow>,
    title: &str,
    message: &str,
    action: &str,
    target: &str,
    accept_label: &str,
) {
    if let Some(ui) = window.upgrade() {
        let state = ui.global::<Ui>();
        state.set_confirm_title(title.to_owned().into());
        state.set_confirm_message(message.to_owned().into());
        state.set_confirm_action(action.to_owned().into());
        state.set_confirm_target(target.to_owned().into());
        state.set_confirm_accept_label(accept_label.to_owned().into());
        state.set_confirm_open(true);
    }
}

fn slide_settings_scope(ui: &Ui) -> SlideSettingsScope {
    SlideSettingsScope::parse(ui.get_slide_settings_scope().as_str())
        .unwrap_or(SlideSettingsScope::Global)
}

fn text_align_override(value: &str) -> Result<Option<ContentAlign>, String> {
    match value {
        "left" => Ok(Some(ContentAlign::Left)),
        "center" => Ok(Some(ContentAlign::Center)),
        "right" => Ok(Some(ContentAlign::Right)),
        _ => Err("Unknown text alignment.".to_owned()),
    }
}

fn vertical_align_override(value: &str) -> Result<Option<ContentVerticalAlign>, String> {
    match value {
        "top" => Ok(Some(ContentVerticalAlign::Top)),
        "middle" => Ok(Some(ContentVerticalAlign::Middle)),
        "bottom" => Ok(Some(ContentVerticalAlign::Bottom)),
        _ => Err("Unknown vertical alignment.".to_owned()),
    }
}

fn platform_name(snapshot: &AppSnapshot) -> String {
    let platform = &snapshot.platform;
    match platform.version.as_deref() {
        Some(version) if !version.is_empty() && version != "Unknown" => format!(
            "{} {version} · {}",
            platform.operating_system, platform.architecture
        ),
        _ => format!("{} · {}", platform.operating_system, platform.architecture),
    }
}

fn core_status(snapshot: &AppSnapshot) -> String {
    format!("Core {}", snapshot.lifecycle.label().to_lowercase())
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn activity_rows(items: &[ActivityItem]) -> Vec<ActivityRow> {
    items
        .iter()
        .map(|item| {
            let meta = match &item.correlation_id {
                Some(id) => format!("{} · {}", item.event_name, short_id(id)),
                None => item.event_name.clone(),
            };
            ActivityRow {
                time: item.time.clone().into(),
                title: item.title.clone().into(),
                detail: item.detail.clone().into(),
                meta: meta.into(),
                tone: tone_name(item.tone).into(),
            }
        })
        .collect()
}

fn subsystem_row(subsystem: &SubsystemState) -> SubsystemRow {
    SubsystemRow {
        name: subsystem.name.clone().into(),
        summary: subsystem.description.clone().into(),
        status: subsystem.status.label().into(),
        tone: match subsystem.status {
            SubsystemStatus::Initialized => "success",
            SubsystemStatus::Failed => "error",
            SubsystemStatus::Pending => "warning",
            SubsystemStatus::Stopped => "neutral",
        }
        .into(),
    }
}

fn connection_rows(snapshot: &AppSnapshot) -> Vec<ConnectionRow> {
    let platform = &snapshot.platform;
    let device_state = |available: bool| {
        if available {
            (
                "Available",
                "Device enumeration is available; no engine is connected",
            )
        } else {
            ("Unavailable", "Platform adapter cannot enumerate devices")
        }
    };
    let display_state = if platform.display_enumeration {
        (
            "Available",
            "Display enumeration is available; no output engine is connected",
        )
    } else {
        ("Unavailable", "Platform adapter cannot enumerate displays")
    };
    let audio_state = device_state(platform.device_enumeration);
    let video_state = device_state(platform.device_enumeration);
    vec![
        ConnectionRow {
            label: "Displays".into(),
            value: display_state.0.into(),
            detail: display_state.1.into(),
            tone: "warning".into(),
        },
        ConnectionRow {
            label: "Audio devices".into(),
            value: audio_state.0.into(),
            detail: audio_state.1.into(),
            tone: "warning".into(),
        },
        ConnectionRow {
            label: "Video capture".into(),
            value: video_state.0.into(),
            detail: video_state.1.into(),
            tone: "warning".into(),
        },
        ConnectionRow {
            label: "Streaming".into(),
            value: "Offline".into(),
            detail: "No streaming engine is connected".into(),
            tone: "neutral".into(),
        },
        ConnectionRow {
            label: "OBS Studio".into(),
            value: "Disconnected".into(),
            detail: "Integration is not implemented".into(),
            tone: "neutral".into(),
        },
        ConnectionRow {
            label: "NDI".into(),
            value: "Not linked".into(),
            detail: "NDI runtime is not available".into(),
            tone: "neutral".into(),
        },
    ]
}

fn short_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

fn tone_name(tone: Tone) -> &'static str {
    tone.as_str()
}

fn snippet(body: &str) -> String {
    body.lines().next().unwrap_or("").chars().take(64).collect()
}

fn preview_snippet(body: &str) -> String {
    body.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(64)
        .collect()
}

fn layer_count_label(count: usize) -> String {
    format!("{count} {}", if count == 1 { "layer" } else { "layers" })
}

fn media_card(item: &MediaItem, selected: bool) -> MediaCardRow {
    let meta = if item.duration_label == "—" {
        item.size_label.clone()
    } else {
        format!("{} · {}", item.size_label, item.duration_label)
    };
    MediaCardRow {
        id: item.id.clone().into(),
        name: item.name.clone().into(),
        kind_label: item.kind.label().into(),
        folder_label: item.folder.label().into(),
        meta: meta.into(),
        duration: item.duration_label.clone().into(),
        color_a: hex_color(&item.color_a, (126, 166, 201)),
        color_b: hex_color(&item.color_b, (28, 38, 48)),
        selected,
    }
}

fn media_detail_rows(item: &MediaItem) -> Vec<KeyValueRow> {
    vec![
        KeyValueRow {
            label: "Folder".into(),
            value: item.folder.label().into(),
        },
        KeyValueRow {
            label: "Type".into(),
            value: item.kind.label().into(),
        },
        KeyValueRow {
            label: "Size".into(),
            value: item.size_label.clone().into(),
        },
        KeyValueRow {
            label: "Duration".into(),
            value: item.duration_label.clone().into(),
        },
        KeyValueRow {
            label: "Technical".into(),
            value: item.detail.clone().into(),
        },
        KeyValueRow {
            label: "Added".into(),
            value: item.added_label.clone().into(),
        },
    ]
}

#[cfg(test)]
fn parse_duration_seconds(label: &str) -> Option<u64> {
    let (minutes, seconds) = label.split_once(':')?;
    let minutes: u64 = minutes.parse().ok()?;
    let seconds: u64 = seconds.parse().ok()?;
    Some(minutes * 60 + seconds)
}

fn format_duration(seconds: u64) -> String {
    let minutes = seconds / 60;
    if minutes >= 60 {
        format!("{}h {}m", minutes / 60, minutes % 60)
    } else {
        format!("{minutes}m")
    }
}

fn hex_color(value: &str, fallback: (u8, u8, u8)) -> Color {
    let raw = value.trim_start_matches('#');
    if raw.len() >= 6 {
        let parsed = (
            u8::from_str_radix(&raw[0..2], 16),
            u8::from_str_radix(&raw[2..4], 16),
            u8::from_str_radix(&raw[4..6], 16),
        );
        if let (Ok(red), Ok(green), Ok(blue)) = parsed {
            return Color::from_rgb_u8(red, green, blue);
        }
    }
    Color::from_rgb_u8(fallback.0, fallback.1, fallback.2)
}

fn slide_colors(background: SlideBackground) -> (Color, Color) {
    match background {
        SlideBackground::Midnight => (
            Color::from_rgb_u8(18, 22, 28),
            Color::from_rgb_u8(242, 243, 244),
        ),
        SlideBackground::Slate => (
            Color::from_rgb_u8(34, 48, 61),
            Color::from_rgb_u8(242, 243, 244),
        ),
        SlideBackground::Paper => (
            Color::from_rgb_u8(236, 229, 215),
            Color::from_rgb_u8(32, 37, 44),
        ),
        SlideBackground::Forest => (
            Color::from_rgb_u8(20, 49, 39),
            Color::from_rgb_u8(242, 243, 244),
        ),
    }
}

fn slide_background_index(background: SlideBackground) -> i32 {
    match background {
        SlideBackground::Midnight => 0,
        SlideBackground::Slate => 1,
        SlideBackground::Paper => 2,
        SlideBackground::Forest => 3,
    }
}

fn project_accent(index: usize) -> Color {
    match index % 3 {
        0 => Color::from_rgb_u8(126, 170, 217),
        1 => Color::from_rgb_u8(204, 170, 110),
        _ => Color::from_rgb_u8(124, 172, 148),
    }
}

fn service_kind_color(kind: ServiceItemKind) -> Color {
    match kind {
        ServiceItemKind::Countdown => Color::from_rgb_u8(92, 106, 128),
        ServiceItemKind::Header => Color::from_rgb_u8(83, 95, 112),
        ServiceItemKind::Announcement => Color::from_rgb_u8(78, 118, 138),
        ServiceItemKind::Song => Color::from_rgb_u8(95, 112, 158),
        ServiceItemKind::Scripture => Color::from_rgb_u8(118, 100, 70),
        ServiceItemKind::Sermon => Color::from_rgb_u8(124, 91, 104),
        ServiceItemKind::Prayer => Color::from_rgb_u8(72, 116, 104),
        ServiceItemKind::Benediction => Color::from_rgb_u8(98, 103, 88),
    }
}

fn scene_accent(scene: &Scene) -> Color {
    scene
        .layers
        .iter()
        .find(|layer| layer.kind == SceneLayerKind::Text)
        .or_else(|| scene.layers.get(1))
        .or_else(|| scene.layers.first())
        .map(|layer| hex_color(&layer.fill, (126, 166, 201)))
        .unwrap_or_else(|| Color::from_rgb_u8(126, 166, 201))
}

fn layer_patch_from_field(field: &str, value: &str) -> Result<LayerPatch, String> {
    let value = value.trim();
    let parse_i32 = |label: &str| -> Result<i32, String> {
        value
            .parse::<i32>()
            .map_err(|_| format!("{label} must be a whole number."))
    };
    let parse_u8 = |label: &str| -> Result<u8, String> {
        let parsed = parse_i32(label)?;
        u8::try_from(parsed).map_err(|_| format!("{label} must be between 0 and 255."))
    };
    let mut patch = LayerPatch::default();
    match field {
        "x" => patch.x = Some(parse_i32("X")?),
        "y" => patch.y = Some(parse_i32("Y")?),
        "width" => patch.width = Some(parse_i32("Width")?),
        "height" => patch.height = Some(parse_i32("Height")?),
        "rotation" => patch.rotation_deg = Some(parse_i32("Rotation")?),
        "opacity" => patch.opacity = Some(parse_u8("Opacity")?),
        "crop_top" => patch.crop_top = Some(parse_u8("Crop top")?),
        "crop_right" => patch.crop_right = Some(parse_u8("Crop right")?),
        "crop_bottom" => patch.crop_bottom = Some(parse_u8("Crop bottom")?),
        "crop_left" => patch.crop_left = Some(parse_u8("Crop left")?),
        _ => return Err(format!("Unknown layer property {field:?}.")),
    }
    Ok(patch)
}

/// Convert a core navigation section to the Slint module enum.
pub fn module_to_slint(section: NavigationSection) -> Module {
    match section {
        NavigationSection::Dashboard => Module::Dashboard,
        NavigationSection::LiveStudio => Module::LiveStudio,
        NavigationSection::Presentations => Module::Presentations,
        NavigationSection::SceneEditor => Module::SceneEditor,
        NavigationSection::Media => Module::Media,
        NavigationSection::Songs => Module::Songs,
        NavigationSection::Bible => Module::Bible,
        NavigationSection::Service => Module::Service,
        NavigationSection::Displays => Module::Displays,
        NavigationSection::Streaming => Module::Streaming,
        NavigationSection::Obs => Module::Obs,
        NavigationSection::Ndi => Module::Ndi,
        NavigationSection::Audio => Module::Audio,
        NavigationSection::Video => Module::Video,
        NavigationSection::Activity => Module::Activity,
        NavigationSection::Preferences => Module::Preferences,
    }
}

/// Convert a Slint module value back into the core's section enum.
pub fn section_from_slint(module: Module) -> NavigationSection {
    match module {
        Module::Dashboard => NavigationSection::Dashboard,
        Module::LiveStudio => NavigationSection::LiveStudio,
        Module::Presentations => NavigationSection::Presentations,
        Module::SceneEditor => NavigationSection::SceneEditor,
        Module::Media => NavigationSection::Media,
        Module::Songs => NavigationSection::Songs,
        Module::Bible => NavigationSection::Bible,
        Module::Service => NavigationSection::Service,
        Module::Displays => NavigationSection::Displays,
        Module::Streaming => NavigationSection::Streaming,
        Module::Obs => NavigationSection::Obs,
        Module::Ndi => NavigationSection::Ndi,
        Module::Audio => NavigationSection::Audio,
        Module::Video => NavigationSection::Video,
        Module::Activity => NavigationSection::Activity,
        Module::Preferences => NavigationSection::Preferences,
    }
}

/// Convert a theme choice from a Slint callback into the core's preference.
pub fn theme_from_slint(choice: ThemeChoice) -> ThemePreference {
    match choice {
        ThemeChoice::Dark => ThemePreference::Dark,
        ThemeChoice::Light => ThemePreference::Light,
    }
}

fn media_folder_from_slint(value: &str) -> Option<MediaFolder> {
    MediaFolder::ALL
        .iter()
        .copied()
        .find(|folder| folder.as_str() == value)
}

fn slide_align_from_slint(value: &str) -> Option<SlideTextAlign> {
    SlideTextAlign::ALL
        .iter()
        .copied()
        .find(|align| align.as_str() == value)
}

fn slide_background_from_slint(value: &str) -> Option<SlideBackground> {
    SlideBackground::ALL
        .iter()
        .copied()
        .find(|background| background.as_str() == value)
}

fn align_mode_from_slint(value: &str) -> Option<AlignMode> {
    AlignMode::ALL
        .iter()
        .copied()
        .find(|mode| mode.as_str() == value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_round_trips_through_the_command_boundary() {
        for section in NavigationSection::ALL {
            assert_eq!(section_from_slint(module_to_slint(section)), section);
        }
    }

    #[test]
    fn theme_choices_map_to_core_preferences() {
        assert_eq!(theme_from_slint(ThemeChoice::Dark), ThemePreference::Dark);
        assert_eq!(theme_from_slint(ThemeChoice::Light), ThemePreference::Light);
    }

    #[test]
    fn correlation_identifiers_are_shortened_safely() {
        assert_eq!(short_id("12345678-90ab-cdef"), "12345678");
        assert_eq!(short_id("short"), "short");
    }

    #[test]
    fn colours_and_durations_are_parsed_defensively() {
        assert_eq!(
            hex_color("#ff8040", (0, 0, 0)),
            Color::from_rgb_u8(255, 128, 64)
        );
        assert_eq!(hex_color("bad", (1, 2, 3)), Color::from_rgb_u8(1, 2, 3));
        assert_eq!(parse_duration_seconds("02:30"), Some(150));
        assert_eq!(parse_duration_seconds("—"), None);
        assert_eq!(format_duration(150), "2m");
        assert_eq!(format_duration(4_140), "1h 9m");
    }

    #[test]
    fn layer_field_parsing_builds_typed_patches() {
        assert_eq!(
            layer_patch_from_field("width", " 640 ").expect("width"),
            LayerPatch {
                width: Some(640),
                ..LayerPatch::default()
            }
        );
        assert_eq!(
            layer_patch_from_field("crop_top", "12").expect("crop"),
            LayerPatch {
                crop_top: Some(12),
                ..LayerPatch::default()
            }
        );
        assert!(layer_patch_from_field("x", "abc").is_err());
        assert!(layer_patch_from_field("opacity", "-1").is_err());
        assert!(layer_patch_from_field("unknown", "1").is_err());
    }

    fn test_ui_state() -> UiState {
        let directory = tempfile::tempdir().expect("temp directory");
        let directories = platform::AppDirectories {
            config_dir: directory.path().join("config"),
            data_dir: directory.path().join("data"),
            cache_dir: directory.path().join("cache"),
            log_dir: directory.path().join("logs"),
        };
        let platform = platform::with_directories(directories);
        let host =
            app_core::CoreHost::bootstrap(app_core::CoreOptions::new(platform)).expect("bootstrap");
        let snapshot = host.handle().snapshot().expect("snapshot");
        host.shutdown().expect("shutdown");
        UiState::new(snapshot, &[])
    }

    fn test_window(state: &UiState) -> MainWindow {
        let window = MainWindow::new().expect("main window");
        present(&window, state);
        window.show().expect("show window");
        window
    }

    #[test]
    fn projection_reflects_core_snapshot_and_navigation_is_accessible() {
        i_slint_backend_testing::init_no_event_loop();
        let state = test_ui_state();
        let window = test_window(&state);
        let ui = window.global::<Ui>();
        assert_eq!(ui.get_module(), Module::Dashboard);
        assert_eq!(ui.get_slide_title_editor().as_str(), "Slide 1");
        assert_eq!(ui.get_scene_name().as_str(), "Main Camera");
        assert_eq!(ui.get_bible_reference().as_str(), "Genesis 1:1 · ASV");
        assert!(ui.get_media_count_label().as_str().contains("12"));
        assert!(ui.get_service_has_selection());

        let captured = Arc::new(std::sync::Mutex::new(Vec::<AppCommand>::new()));
        let sink = Arc::clone(&captured);
        install_callbacks(&window, move |command| {
            sink.lock().expect("commands").push(command);
            Ok(())
        });

        // The music library row is an accessible button whose action crosses
        // the same typed callback boundary as a pointer click.
        let song_row = i_slint_backend_testing::ElementHandle::find_by_accessible_label(
            &window,
            "Choose song Amazing Grace",
        )
        .next()
        .expect("song row accessible button");
        song_row.invoke_accessible_default_action();
        let commands = captured.lock().expect("commands");
        assert_eq!(commands.len(), 1);
        assert!(matches!(
            &commands[0],
            AppCommand::SelectSong { id } if id == "song-amazing-grace"
        ));
    }

    #[test]
    fn theme_selection_dispatches_and_disabled_editor_actions_do_not() {
        i_slint_backend_testing::init_no_event_loop();
        let state = test_ui_state();
        let window = test_window(&state);
        let ui = window.global::<Ui>();

        let captured = Arc::new(std::sync::Mutex::new(Vec::<AppCommand>::new()));
        let sink = Arc::clone(&captured);
        install_callbacks(&window, move |command| {
            sink.lock().expect("commands").push(command);
            Ok(())
        });

        ui.set_settings_tab("projection".into());
        ui.set_settings_open(true);
        present(&window, &state);
        for element in
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&window, "Light")
        {
            element.invoke_accessible_default_action();
        }
        let commands = captured.lock().expect("commands");
        assert!(matches!(
            commands.as_slice(),
            [AppCommand::SetTheme {
                theme: ThemePreference::Light
            }]
        ));
        drop(commands);

        // A disabled editor action must not emit a command.
        captured.lock().expect("commands").clear();
        ui.set_settings_open(false);
        ui.set_presentation_editor_open(true);
        present(&window, &state);
        let disabled = i_slint_backend_testing::ElementHandle::find_by_accessible_label(
            &window,
            "Undo (0 available)",
        )
        .find(|element| element.accessible_enabled() == Some(false))
        .expect("disabled undo button in the presentation editor");
        disabled.invoke_accessible_default_action();
        assert!(captured.lock().expect("commands").is_empty());
    }

    #[test]
    fn command_field_opens_search_through_the_typed_ui_boundary() {
        i_slint_backend_testing::init_no_event_loop();
        let state = test_ui_state();
        let window = test_window(&state);
        let ui = window.global::<Ui>();

        let captured = Arc::new(std::sync::Mutex::new(Vec::<AppCommand>::new()));
        let sink = Arc::clone(&captured);
        install_callbacks(&window, move |command| {
            sink.lock().expect("commands").push(command);
            Ok(())
        });

        let field = i_slint_backend_testing::ElementHandle::find_by_accessible_label(
            &window,
            "Search songs, scripture, media",
        )
        .next()
        .expect("header command field");
        field.invoke_accessible_default_action();

        assert!(
            ui.get_search_open(),
            "search-open must be raised by the command field"
        );
        assert!(ui.get_search_query().is_empty());
        let commands = captured.lock().expect("commands");
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, AppCommand::SetSongQuery { .. }))
        );
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, AppCommand::SetMediaQuery { .. }))
        );
        drop(commands);

        // A fresh projection must not discard the local modal state.
        present(&window, &state);
        assert!(ui.get_search_open());

        // Model-backed results are visible to assistive technology.
        assert!(
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(
                &window,
                "Songs, scripture, media and the running service.",
            )
            .next()
            .is_some(),
            "search dialog description must be present"
        );
    }

    #[test]
    fn restored_library_tabs_are_accessible() {
        i_slint_backend_testing::init_no_event_loop();
        let state = test_ui_state();
        let window = test_window(&state);
        for label in ["Songs", "Bible", "Slides", "Ticker", "Media", "Themes"] {
            assert!(
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(&window, label)
                    .next()
                    .is_some(),
                "missing accessible library tab {label}"
            );
        }
    }

    #[test]
    fn new_song_button_opens_the_song_editor_without_a_command() {
        i_slint_backend_testing::init_no_event_loop();
        let state = test_ui_state();
        let window = test_window(&state);
        let captured = Arc::new(std::sync::Mutex::new(Vec::<AppCommand>::new()));
        let sink = Arc::clone(&captured);
        install_callbacks(&window, move |command| {
            sink.lock().expect("commands").push(command);
            Ok(())
        });
        let button =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&window, "New song")
                .next()
                .expect("New song button");
        button.invoke_accessible_default_action();
        let ui = window.global::<Ui>();
        assert!(ui.get_song_editor_open());
        assert!(ui.get_song_editor_id().is_empty());
        assert!(ui.get_song_editor_title().is_empty());
        assert_eq!(ui.get_song_editor_language().as_str(), "en");
        assert!(captured.lock().expect("commands").is_empty());
    }

    #[test]
    fn slide_settings_opens_a_style_sheet_not_the_presentation_editor() {
        i_slint_backend_testing::init_no_event_loop();
        let state = test_ui_state();
        let window = test_window(&state);
        let captured = Arc::new(std::sync::Mutex::new(Vec::<AppCommand>::new()));
        let sink = Arc::clone(&captured);
        install_callbacks(&window, move |command| {
            sink.lock().expect("commands").push(command);
            Ok(())
        });
        let button = i_slint_backend_testing::ElementHandle::find_by_accessible_label(
            &window,
            "Slide settings",
        )
        .next()
        .expect("Slide settings button");
        button.invoke_accessible_default_action();
        let ui = window.global::<Ui>();
        assert!(ui.get_slide_settings_open());
        assert!(!ui.get_presentation_editor_open());
        assert!(
            captured
                .lock()
                .expect("commands")
                .iter()
                .any(|command| matches!(
                    command,
                    AppCommand::Content { action }
                        if matches!(action.as_ref(), ContentAction::Refresh)
                )),
            "opening Slide Settings refreshes the scoped style projection"
        );
    }

    #[test]
    fn message_container_is_not_named_slide_settings_for_the_editor() {
        i_slint_backend_testing::init_no_event_loop();
        let state = test_ui_state();
        let window = test_window(&state);
        let ui = window.global::<Ui>();
        assert!(ui.get_slide_settings_scope_label().as_str() == "All content");
        assert!(ui.get_theme_rows().row_count() > 0);
        // The editor's "Slide" tab text remains distinct from Slide Settings.
        assert_ne!(ui.get_slide_id().as_str(), "");
    }

    #[test]
    fn media_folder_and_alignment_names_round_trip() {
        for folder in MediaFolder::ALL {
            assert_eq!(media_folder_from_slint(folder.as_str()), Some(folder));
        }
        for mode in AlignMode::ALL {
            assert_eq!(align_mode_from_slint(mode.as_str()), Some(mode));
        }
        for background in SlideBackground::ALL {
            assert_eq!(
                slide_background_from_slint(background.as_str()),
                Some(background)
            );
        }
    }
}
