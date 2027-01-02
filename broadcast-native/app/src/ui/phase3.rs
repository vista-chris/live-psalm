//! Phase 3 worship-management dialogs and editors.
//!
//! Every durable mutation flows through typed commands (`AppCommand::Content`
//! or `AppCommand::SetMetadata`) and is stored in SQLite/TOML. Dialogs are
//! local view state in [`Phase3State`]; domain state remains authoritative in
//! `app-core`.

use std::rc::Rc;
use std::sync::Arc;

use app_commands::{AppCommand, ContentAction};
use app_state::AppSnapshot;
use content::{
    Background, BandPlacement, Bounds, Color, Element, HorizontalAlign, ImageFit,
    LYRIC_MOTION_MOODS, LyricAfterMotion, LyricMotionAmount, LyricMotionEffect,
    LyricRevealDirection, Presentation, PresentationSlide,
    SAFE_AREA_MAX_PERCENT, SAFE_AREA_MIN_PERCENT, SafeAreaMargins, SlideSettingsScope,
    SlideStyleOverrides, Song, SongUsageAction, TextStyle, Theme, VerticalAlign,
};
use gpui::{AnyElement, Context, ObjectFit, PathPromptOptions, div, img, prelude::*, px, rgb, rgba};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::app::BroadcastApp;
use crate::ui::components::{self, BtnKind, Tone};
use crate::ui::forms;
use crate::ui::shell::LibraryTab;
use crate::ui::theme as t;

pub const ANNOUNCEMENTS_KEY: &str = "announcements";
pub const LEGACY_ANNOUNCEMENTS_KEY: &str = "legacy.announcements";
pub const CHURCH_PROFILE_KEY: &str = "church.profile";
pub const LEGACY_CHURCH_PROFILE_KEY: &str = "legacy.church_profile";
pub const STAGE_MESSAGE_KEY: &str = "stage.message";
pub const PAGER_KEY: &str = "pager.last_sent";
pub const PADS_KEY: &str = "pads.active";
pub const ACTIVE_TICKER_KEY: &str = "ticker.active";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AnnouncementRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub category: String,
}

pub struct SongDraft {
    pub editing_id: Option<String>,
    pub title: String,
    pub artist: String,
    pub author: String,
    pub key: String,
    pub tags: String,
    pub copyright: String,
    pub ccli: String,
    pub lyrics: String,
}

impl SongDraft {
    pub fn new() -> Self {
        Self {
            editing_id: None,
            title: String::new(),
            artist: String::new(),
            author: String::new(),
            key: String::new(),
            tags: String::new(),
            copyright: String::new(),
            ccli: String::new(),
            lyrics: String::new(),
        }
    }

    pub fn from_song(song: &Song) -> Self {
        Self {
            editing_id: Some(song.id.clone()),
            title: song.title.clone(),
            artist: song.artist.clone(),
            author: song.authors.join(", "),
            key: song.key.clone(),
            tags: song.tags.join(", "),
            copyright: song.copyright.notice.clone(),
            ccli: song.copyright.ccli_number.clone().unwrap_or_default(),
            lyrics: song.to_plain_lyrics(),
        }
    }

    pub fn into_song(&self, existing: Option<&Song>) -> Result<Song, String> {
        if self.title.trim().is_empty() {
            return Err("Enter a song title.".to_owned());
        }
        if self.lyrics.trim().is_empty() {
            return Err("Enter lyrics before saving the song.".to_owned());
        }
        let authors = self
            .author
            .split([',', ';'])
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .collect::<Vec<_>>();
        let authors = if authors.is_empty() {
            vec!["Traditional".to_owned()]
        } else {
            authors
        };
        let mut song = if let Some(existing) = existing {
            let mut song = existing.clone();
            song.title = self.title.trim().to_owned();
            song.artist = self.artist.trim().to_owned();
            song.authors = authors;
            song.key = self.key.trim().to_owned();
            song.tags = parse_csv(&self.tags);
            song.copyright.notice = self.copyright.trim().to_owned();
            song.copyright.ccli_number =
                (!self.ccli.trim().is_empty()).then(|| self.ccli.trim().to_owned());
            song.set_plain_lyrics(&self.lyrics)
                .map_err(|error| error.to_string())?;
            song
        } else {
            let mut song = Song::from_plain_lyrics(
                self.title.trim(),
                self.artist.trim(),
                &authors.join(", "),
                &self.lyrics,
            );
            song.id = content::presentation::new_id("song");
            song.key = self.key.trim().to_owned();
            song.tags = parse_csv(&self.tags);
            song.copyright.notice = self.copyright.trim().to_owned();
            song.copyright.ccli_number =
                (!self.ccli.trim().is_empty()).then(|| self.ccli.trim().to_owned());
            song
        };
        song.ensure_arrangements();
        song.updated_at = content::presentation::now_utc();
        song.validate().map_err(|error| error.to_string())?;
        Ok(song)
    }
}

#[derive(Clone)]
pub struct ThemeDraft {
    pub editing_id: String,
    pub name: String,
    pub font_family: String,
    pub heading_font_family: String,
    pub foreground: String,
    pub accent: String,
    pub body_size: f32,
    pub title_size: f32,
    pub background_kind: usize,
    pub color_start: String,
    pub color_end: String,
    pub gradient_angle: f32,
    pub image_source: String,
}

impl ThemeDraft {
    pub fn from_theme(theme: &Theme) -> Self {
        let (background_kind, color_start, color_end, gradient_angle, image_source) =
            match &theme.background {
                Background::Theme => (
                    0,
                    theme.foreground.to_hex(),
                    theme.foreground.to_hex(),
                    135.0,
                    String::new(),
                ),
                Background::Solid { color } => (1, color.to_hex(), color.to_hex(), 135.0, String::new()),
                Background::Gradient {
                    start,
                    end,
                    angle_degrees,
                } => (2, start.to_hex(), end.to_hex(), *angle_degrees, String::new()),
                Background::Image { source, .. } => (
                    3,
                    theme.foreground.to_hex(),
                    theme.foreground.to_hex(),
                    135.0,
                    source.clone(),
                ),
            };
        Self {
            editing_id: theme.id.clone(),
            name: theme.name.clone(),
            font_family: theme.font_family.clone(),
            heading_font_family: theme.heading_font_family.clone(),
            foreground: theme.foreground.to_hex(),
            accent: theme.accent.to_hex(),
            body_size: theme.body_size,
            title_size: theme.title_size,
            background_kind,
            color_start,
            color_end,
            gradient_angle,
            image_source,
        }
    }

    pub fn into_theme(&self, existing: &Theme) -> Result<Theme, String> {
        if self.name.trim().is_empty() {
            return Err("Enter a theme name.".to_owned());
        }
        let foreground = Color::from_hex(&self.foreground).map_err(|error| error.to_string())?;
        let accent = Color::from_hex(&self.accent).map_err(|error| error.to_string())?;
        let background = match self.background_kind {
            1 => Background::Solid {
                color: Color::from_hex(&self.color_start).map_err(|error| error.to_string())?,
            },
            2 => Background::Gradient {
                start: Color::from_hex(&self.color_start).map_err(|error| error.to_string())?,
                end: Color::from_hex(&self.color_end).map_err(|error| error.to_string())?,
                angle_degrees: self.gradient_angle,
            },
            3 => {
                if self.image_source.trim().is_empty() {
                    return Err("Enter an image path for the theme background.".to_owned());
                }
                Background::Image {
                    source: self.image_source.trim().to_owned(),
                    fit: ImageFit::Cover,
                    overlay: None,
                }
            }
            _ => Background::Theme,
        };
        let theme = Theme {
            id: existing.id.clone(),
            name: self.name.trim().to_owned(),
            background,
            foreground,
            accent,
            font_family: self.font_family.trim().to_owned(),
            heading_font_family: self.heading_font_family.trim().to_owned(),
            body_size: self.body_size.clamp(8.0, 200.0),
            title_size: self.title_size.clamp(8.0, 200.0),
            builtin: false,
            ..existing.clone()
        };
        theme.validate().map_err(|error| error.to_string())?;
        Ok(theme)
    }
}

#[derive(Clone)]
pub struct TickerDraft {
    pub editing_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub content: String,
    pub category: String,
}

impl TickerDraft {
    pub fn new() -> Self {
        Self {
            editing_id: None,
            title: String::new(),
            subtitle: String::new(),
            content: String::new(),
            category: "General".to_owned(),
        }
    }

    pub fn from_record(record: &AnnouncementRecord) -> Self {
        Self {
            editing_id: Some(record.id.clone()),
            title: record.title.clone(),
            subtitle: record.subtitle.clone(),
            content: record.content.clone(),
            category: record.category.clone(),
        }
    }
}

pub struct Phase3State {
    pub song_editor: Option<SongDraft>,
    pub theme_editor: Option<ThemeDraft>,
    pub ticker_editor: Option<TickerDraft>,
    pub row_menu: Option<String>,
    pub row_menu_position: Option<(f32, f32)>,
    pub service_manager_open: bool,
    pub service_draft_id: Option<String>,
    pub service_title_draft: String,
    pub service_date_draft: String,
    pub service_notes_draft: String,
    pub service_new_title: String,
    pub slide_settings_open: bool,
    pub slide_settings_scope: SlideSettingsScope,
    pub slide_settings_scope_explicit: bool,
    pub show_safe_area_guide: bool,
    pub motion_preview_token: u64,
    pub motion_preview_key: String,
    pub motion_preview_started_ms: u64,
    pub motion_preview_elapsed_ms: u64,
    pub motion_preview_total_ms: u64,
    pub presentation_editor_open: bool,
    pub presentation_export_path: String,
    pub presentation_layout_id: String,
    pub presentation_layout_replace: bool,
    pub presentation_transfer_open: bool,
    pub presentation_import_path: String,
    pub presentation_export_id: String,
    pub sermon_open: bool,
    pub sermon_title: String,
    pub sermon_speaker: String,
    pub sermon_outline: String,
    pub sermon_add_to_service: bool,
    pub stage_message_open: bool,
    pub stage_message: String,
    pub pager_open: bool,
    pub pager_code: String,
    pub pager_message: String,
    pub pads_open: bool,
    pub active_pad: usize,
    pub search_open: bool,
    pub search_query: String,
    pub profile_open: bool,
    pub profile_name: String,
    pub profile_tagline: String,
    pub profile_logo: String,
    pub bible_manager_open: bool,
    pub bible_import_path: String,
    pub bible_export_path: String,
    pub bible_export_translation_id: String,
    pub bible_import_open: bool,
    pub bible_import_name: String,
    pub bible_import_abbr: String,
    pub bible_version_modal: Option<crate::ui::bible::BibleVersionMode>,
    pub bible_version_query: String,
    pub bible_version_filter: String,
    pub bible_version_pending: String,
    pub bible_favorite_ids: Vec<String>,
    pub bible_recent_ids: Vec<String>,
    pub bible_browser: crate::ui::bible::BibleBrowserState,
    pub bible_hit_menu: Option<String>,
}

impl Default for Phase3State {
    fn default() -> Self {
        Self {
            song_editor: None,
            theme_editor: None,
            ticker_editor: None,
            row_menu: None,
            row_menu_position: None,
            service_manager_open: false,
            service_draft_id: None,
            service_title_draft: String::new(),
            service_date_draft: String::new(),
            service_notes_draft: String::new(),
            service_new_title: String::new(),
            slide_settings_open: false,
            slide_settings_scope: SlideSettingsScope::Global,
            slide_settings_scope_explicit: false,
            show_safe_area_guide: true,
            motion_preview_token: 0,
            motion_preview_key: String::new(),
            motion_preview_started_ms: 0,
            motion_preview_elapsed_ms: 0,
            motion_preview_total_ms: 0,
            presentation_editor_open: false,
            presentation_export_path: String::new(),
            presentation_layout_id: "title-content".to_owned(),
            presentation_layout_replace: true,
            presentation_transfer_open: false,
            presentation_import_path: String::new(),
            presentation_export_id: String::new(),
            sermon_open: false,
            sermon_title: String::new(),
            sermon_speaker: String::new(),
            sermon_outline: String::new(),
            sermon_add_to_service: true,
            stage_message_open: false,
            stage_message: String::new(),
            pager_open: false,
            pager_code: String::new(),
            pager_message: String::new(),
            pads_open: false,
            active_pad: 0,
            search_open: false,
            search_query: String::new(),
            profile_open: false,
            profile_name: String::new(),
            profile_tagline: String::new(),
            profile_logo: String::new(),
            bible_manager_open: false,
            bible_import_path: String::new(),
            bible_export_path: String::new(),
            bible_export_translation_id: String::new(),
            bible_import_open: false,
            bible_import_name: String::new(),
            bible_import_abbr: String::new(),
            bible_version_modal: None,
            bible_version_query: String::new(),
            bible_version_filter: "ALL".to_owned(),
            bible_version_pending: String::new(),
            bible_favorite_ids: vec![
                "bible-eng-nkjv".to_owned(),
                "bible-eng-kjv".to_owned(),
                "bible-swahili-suv".to_owned(),
            ],
            bible_recent_ids: Vec::new(),
            bible_browser: crate::ui::bible::BibleBrowserState::default(),
            bible_hit_menu: None,
        }
    }
}

impl Phase3State {
    /// Advance the Slide settings preview motion clock. Returns true when the
    /// animation frame has changed and the UI should repaint.
    pub fn tick_motion_preview(&mut self, now: u64) -> bool {
        if !self.slide_settings_open
            || self.motion_preview_total_ms == 0
            || self.motion_preview_started_ms == 0
            || self.motion_preview_elapsed_ms >= self.motion_preview_total_ms
        {
            return false;
        }
        let elapsed = now
            .saturating_sub(self.motion_preview_started_ms)
            .min(self.motion_preview_total_ms);
        if elapsed == self.motion_preview_elapsed_ms {
            return false;
        }
        self.motion_preview_elapsed_ms = elapsed;
        true
    }

    pub fn close_all(&mut self) {
        self.song_editor = None;
        self.theme_editor = None;
        self.ticker_editor = None;
        self.row_menu = None;
        self.row_menu_position = None;
        self.service_manager_open = false;
        self.service_draft_id = None;
        self.slide_settings_open = false;
        self.slide_settings_scope_explicit = false;
        self.presentation_editor_open = false;
        self.presentation_transfer_open = false;
        self.sermon_open = false;
        self.stage_message_open = false;
        self.pager_open = false;
        self.pads_open = false;
        self.search_open = false;
        self.profile_open = false;
        self.bible_manager_open = false;
        self.bible_import_open = false;
        self.bible_version_modal = None;
        self.bible_hit_menu = None;
    }

    pub fn any_overlay_open(&self) -> bool {
        self.song_editor.is_some()
            || self.theme_editor.is_some()
            || self.ticker_editor.is_some()
            || self.service_manager_open
            || self.slide_settings_open
            || self.presentation_editor_open
            || self.presentation_transfer_open
            || self.sermon_open
            || self.stage_message_open
            || self.pager_open
            || self.pads_open
            || self.search_open
            || self.profile_open
            || self.bible_manager_open
            || self.bible_import_open
            || self.bible_version_modal.is_some()
    }
}

pub fn parse_csv(text: &str) -> Vec<String> {
    text.split([',', ';'])
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

pub fn read_announcements(metadata: &std::collections::BTreeMap<String, String>) -> Vec<AnnouncementRecord> {
    let raw = metadata
        .get(ANNOUNCEMENTS_KEY)
        .or_else(|| metadata.get(LEGACY_ANNOUNCEMENTS_KEY));
    raw.and_then(|text| serde_json::from_str::<Vec<AnnouncementRecord>>(text).ok())
        .unwrap_or_default()
}

pub fn read_church_profile(
    metadata: &std::collections::BTreeMap<String, String>,
) -> (String, String, String) {
    let raw = metadata
        .get(CHURCH_PROFILE_KEY)
        .or_else(|| metadata.get(LEGACY_CHURCH_PROFILE_KEY));
    if let Some(value) = raw.and_then(|text| serde_json::from_str::<Value>(text).ok()) {
        return (
            value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Live Psalms Church")
                .to_owned(),
            value
                .get("tagline")
                .and_then(Value::as_str)
                .unwrap_or("Welcome to worship")
                .to_owned(),
            value
                .get("logoUrl")
                .or_else(|| value.get("logo"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        );
    }
    (
        "Live Psalms Church".to_owned(),
        "Welcome to worship".to_owned(),
        String::new(),
    )
}

pub fn read_legacy_media_index(
    metadata: &std::collections::BTreeMap<String, String>,
) -> Vec<Value> {
    metadata
        .get("legacy.media_index")
        .and_then(|text| serde_json::from_str::<Vec<Value>>(text).ok())
        .unwrap_or_default()
}

pub fn read_legacy_font_index(
    metadata: &std::collections::BTreeMap<String, String>,
) -> Vec<Value> {
    metadata
        .get("legacy.font_index")
        .and_then(|text| serde_json::from_str::<Vec<Value>>(text).ok())
        .unwrap_or_default()
}

fn meta_text(text: impl Into<gpui::SharedString>) -> AnyElement {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(t::TEXT_XS))
        .text_color(rgb(t::muted_fg()))
        .child(text.into())
        .into_any_element()
}

fn body_text(text: impl Into<gpui::SharedString>) -> AnyElement {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(t::TEXT_SM))
        .font_weight(t::WEIGHT_MEDIUM)
        .text_color(rgb(t::fg()))
        .child(text.into())
        .into_any_element()
}

fn button(
    id: impl Into<String>,
    label: impl Into<gpui::SharedString>,
    kind: BtnKind,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    components::btn(id, label, kind, on_click)
}

pub(crate) fn modal_overlay(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    title: &str,
    subtitle: &str,
    width: f32,
    close: impl Fn(&mut BroadcastApp) + 'static,
    body: impl gpui::IntoElement,
    footer: Option<AnyElement>,
) -> AnyElement {
    let close = Arc::new(close);
    let close_click = Arc::clone(&close);
    let close_escape = Arc::clone(&close);
    let _ = close_escape;
    let card = div()
        .id(format!("phase3-card-{id}"))
        .flex()
        .flex_col()
        .w(px(width))
        .max_h(px(760.))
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
                .items_center()
                .justify_between()
                .gap(px(t::GAP_3))
                .min_h(px(52.))
                .px(px(t::GAP_4))
                .py(px(t::GAP_2))
                .border_b_1()
                .border_color(rgb(t::border()))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(t::WEIGHT_SEMIBOLD)
                                .text_color(rgb(t::fg()))
                                .child(title.to_owned()),
                        )
                        .when(!subtitle.is_empty(), |el| el.child(meta_text(subtitle.to_owned()))),
                )
                .child(button(
                    "phase3-close",
                    "Close",
                    BtnKind::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        close_click(this);
                        this.phase3.close_all();
                        this.edit = None;
                        this.open_select = None;
                        cx.notify();
                    }),
                )),
        )
        .child(
            div()
                .id(format!("phase3-body-{id}"))
                .flex()
                .flex_col()
                .gap(px(t::GAP_3))
                .p(px(t::GAP_4))
                .min_h_0()
                .overflow_y_scroll()
                .child(body),
        );
    let card = if let Some(footer) = footer {
        card.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .gap(px(t::GAP_2))
                .px(px(t::GAP_4))
                .py(px(t::GAP_3))
                .border_t_1()
                .border_color(rgb(t::border()))
                .child(footer),
        )
    } else {
        card
    };
    let _ = app;
    div()
        .id(format!("phase3-overlay-{id}"))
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
        .child(card)
        .into_any_element()
}

fn field_row(left: AnyElement, right: AnyElement) -> AnyElement {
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

#[derive(Clone)]
enum SearchAction {
    Song(String),
    Presentation(String),
    ServiceItem(String, String),
    BibleBook(String),
    MediaPath(String),
    Ticker(String),
}

pub fn render_overlay(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> Option<AnyElement> {
    if app.phase3.song_editor.is_some() {
        return Some(render_song_editor(app, cx, snapshot));
    }
    if app.phase3.theme_editor.is_some() {
        return Some(render_theme_editor(app, cx, snapshot));
    }
    if app.phase3.ticker_editor.is_some() {
        return Some(render_ticker_editor(app, cx, snapshot));
    }
    if app.phase3.service_manager_open {
        return Some(render_service_manager(app, cx, snapshot));
    }
    if app.phase3.slide_settings_open {
        return Some(render_slide_settings(app, cx, snapshot));
    }
    if app.phase3.presentation_editor_open {
        return Some(render_presentation_editor(app, cx, snapshot));
    }
    if app.phase3.presentation_transfer_open {
        return Some(render_presentation_transfer(app, cx, snapshot));
    }
    if app.phase3.sermon_open {
        return Some(render_sermon(app, cx, snapshot));
    }
    if app.phase3.stage_message_open {
        return Some(render_stage_message(app, cx, snapshot));
    }
    if app.phase3.pager_open {
        return Some(render_pager(app, cx, snapshot));
    }
    if app.phase3.pads_open {
        return Some(render_pads(app, cx, snapshot));
    }
    if app.phase3.profile_open {
        return Some(render_profile(app, cx, snapshot));
    }
    if app.phase3.bible_version_modal.is_some() {
        return Some(crate::ui::bible::render_bible_version_modal(app, cx, snapshot));
    }
    if app.phase3.bible_import_open {
        return Some(crate::ui::bible::render_bible_import_modal(app, cx, snapshot));
    }
    if app.phase3.bible_manager_open {
        return Some(render_bible_manager(app, cx, snapshot));
    }
    if app.phase3.search_open {
        return Some(render_search(app, cx, snapshot));
    }
    None
}

// ---------------------------------------------------------------------------
// Song editor
// ---------------------------------------------------------------------------

fn render_song_editor(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let Some(draft) = app.phase3.song_editor.as_ref() else {
        return div().into_any_element();
    };
    let editing_id = draft.editing_id.clone();
    let title = draft.title.clone();
    let artist = draft.artist.clone();
    let author = draft.author.clone();
    let key = draft.key.clone();
    let tags = draft.tags.clone();
    let copyright = draft.copyright.clone();
    let ccli = draft.ccli.clone();
    let lyrics = draft.lyrics.clone();
    let existing = editing_id
        .as_deref()
        .and_then(|id| snapshot.content.songs.iter().find(|song| song.id == id))
        .cloned();
    let heading = if existing.is_some() {
        "Edit song"
    } else {
        "New song"
    };
    let subtitle = "Lyrics use blank lines or section headings (Verse 1, Chorus, Bridge, Tag, Ending).";

    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(field_row(
            forms::text_field(
                app,
                cx,
                "song-title",
                "Title",
                &title,
                "Song title",
                |this, value| {
                    if let Some(draft) = this.phase3.song_editor.as_mut() {
                        draft.title = value.to_owned();
                    }
                },
                |_, _, _| Ok(()),
            ),
            forms::text_field(
                app,
                cx,
                "song-artist",
                "Artist",
                &artist,
                "Artist or band",
                |this, value| {
                    if let Some(draft) = this.phase3.song_editor.as_mut() {
                        draft.artist = value.to_owned();
                    }
                },
                |_, _, _| Ok(()),
            ),
        ))
        .child(field_row(
            forms::text_field(
                app,
                cx,
                "song-author",
                "Author / translator",
                &author,
                "Author",
                |this, value| {
                    if let Some(draft) = this.phase3.song_editor.as_mut() {
                        draft.author = value.to_owned();
                    }
                },
                |_, _, _| Ok(()),
            ),
            forms::text_field(
                app,
                cx,
                "song-key",
                "Key",
                &key,
                "G",
                |this, value| {
                    if let Some(draft) = this.phase3.song_editor.as_mut() {
                        draft.key = value.to_owned();
                    }
                },
                |_, _, _| Ok(()),
            ),
        ))
        .child(field_row(
            forms::text_field(
                app,
                cx,
                "song-tags",
                "Tags",
                &tags,
                "grace, worship",
                |this, value| {
                    if let Some(draft) = this.phase3.song_editor.as_mut() {
                        draft.tags = value.to_owned();
                    }
                },
                |_, _, _| Ok(()),
            ),
            forms::text_field(
                app,
                cx,
                "song-ccli",
                "CCLI number",
                &ccli,
                "Optional",
                |this, value| {
                    if let Some(draft) = this.phase3.song_editor.as_mut() {
                        draft.ccli = value.to_owned();
                    }
                },
                |_, _, _| Ok(()),
            ),
        ))
        .child(forms::text_field(
            app,
            cx,
            "song-copyright",
            "Copyright / licence",
            &copyright,
            "Public domain or permission note",
            |this, value| {
                if let Some(draft) = this.phase3.song_editor.as_mut() {
                    draft.copyright = value.to_owned();
                }
            },
            |_, _, _| Ok(()),
        ))
        .child(forms::textarea_field(
            app,
            cx,
            "song-lyrics",
            "Lyrics",
            &lyrics,
            "Verse 1\nAmazing grace how sweet the sound\n\nChorus\n...",
            |this, value| {
                if let Some(draft) = this.phase3.song_editor.as_mut() {
                    draft.lyrics = value.to_owned();
                }
            },
            |_, _, _| Ok(()),
        ));

    let existing_for_save = existing.clone();
    let save: Rc<dyn Fn(SongUsageAction, &mut BroadcastApp)> = Rc::new(move |usage, app| {
        let Some(draft) = app.phase3.song_editor.as_ref() else {
            return;
        };
        match draft.into_song(existing_for_save.as_ref()) {
            Ok(song) => {
                app.dispatch_content(ContentAction::SaveSong { song, usage });
                app.phase3.song_editor = None;
                app.library_tab = LibraryTab::Songs;
                app.set_ok("Song saved.");
            }
            Err(error) => app.set_error(error),
        }
    });
    let save_library = Rc::clone(&save);
    let save_service = Rc::clone(&save);
    let save_live = Rc::clone(&save);
    let footer = div()
        .flex()
        .items_center()
        .gap(px(t::GAP_2))
        .child(button("song-save-library", "Save to library", BtnKind::Secondary, cx.listener(move |this, _, _, cx| {
            save_library(SongUsageAction::Library, this);
            cx.notify();
        })))
        .child(button("song-save-service", "Add to service", BtnKind::Secondary, cx.listener(move |this, _, _, cx| {
            save_service(SongUsageAction::Service, this);
            cx.notify();
        })))
        .child(button("song-save-live", "Go live", BtnKind::Primary, cx.listener(move |this, _, _, cx| {
            save_live(SongUsageAction::GoLive, this);
            cx.notify();
        })))
        .into_any_element();

    modal_overlay(
        app,
        cx,
        "song",
        heading,
        subtitle,
        720.0,
        |app| app.phase3.song_editor = None,
        body,
        Some(footer),
    )
}

// ---------------------------------------------------------------------------
// Theme editor
// ---------------------------------------------------------------------------

fn render_theme_editor(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let Some(draft) = app.phase3.theme_editor.as_ref() else {
        return div().into_any_element();
    };
    let editing_id = draft.editing_id.clone();
    let existing = snapshot
        .content
        .themes
        .iter()
        .find(|theme| theme.id == editing_id)
        .cloned();
    let name = draft.name.clone();
    let font_family = draft.font_family.clone();
    let heading_font_family = draft.heading_font_family.clone();
    let foreground = draft.foreground.clone();
    let accent = draft.accent.clone();
    let body_size = draft.body_size;
    let title_size = draft.title_size;
    let background_kind = draft.background_kind;
    let color_start = draft.color_start.clone();
    let color_end = draft.color_end.clone();
    let gradient_angle = draft.gradient_angle;
    let image_source = draft.image_source.clone();
    let custom_fonts = read_legacy_font_index(&snapshot.metadata)
        .iter()
        .filter_map(|entry| entry.get("family").and_then(Value::as_str).map(ToOwned::to_owned))
        .collect::<Vec<_>>();
    let mut font_options = vec![
        ("Inter".to_owned(), "Inter".to_owned()),
        ("Georgia".to_owned(), "Georgia".to_owned()),
        ("Playfair Display".to_owned(), "Playfair Display".to_owned()),
    ];
    for family in custom_fonts {
        if !font_options.iter().any(|(_, value)| value == &family) {
            font_options.push((format!("{family} (custom)"), family));
        }
    }

    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(field_row(
            forms::text_field(
                app,
                cx,
                "theme-name",
                "Name",
                &name,
                "Theme name",
                |this, value| {
                    if let Some(draft) = this.phase3.theme_editor.as_mut() {
                        draft.name = value.to_owned();
                    }
                },
                |_, _, _| Ok(()),
            ),
            forms::select_field(
                app,
                cx,
                "theme-background-kind",
                "Background",
                match background_kind {
                    1 => "Solid colour",
                    2 => "Gradient",
                    3 => "Image path",
                    _ => "Follow theme",
                }
                .to_owned(),
                vec![
                    ("Follow theme".to_owned(), 0usize),
                    ("Solid colour".to_owned(), 1),
                    ("Gradient".to_owned(), 2),
                    ("Image path".to_owned(), 3),
                ],
                background_kind,
                |this, value| {
                    if let Some(draft) = this.phase3.theme_editor.as_mut() {
                        draft.background_kind = value;
                    }
                },
            ),
        ))
        .child(field_row(
            forms::select_field(
                app,
                cx,
                "theme-font",
                "Body font",
                font_family.clone(),
                font_options.clone(),
                font_family.clone(),
                |this, value| {
                    if let Some(draft) = this.phase3.theme_editor.as_mut() {
                        draft.font_family = value;
                    }
                },
            ),
            forms::select_field(
                app,
                cx,
                "theme-heading-font",
                "Heading font",
                heading_font_family.clone(),
                font_options,
                heading_font_family.clone(),
                |this, value| {
                    if let Some(draft) = this.phase3.theme_editor.as_mut() {
                        draft.heading_font_family = value;
                    }
                },
            ),
        ))
        .child(field_row(
            forms::text_field(
                app,
                cx,
                "theme-foreground",
                "Text colour (#RRGGBB)",
                &foreground,
                "#FFFFFF",
                |this, value| {
                    if let Some(draft) = this.phase3.theme_editor.as_mut() {
                        draft.foreground = value.to_owned();
                    }
                },
                |_, value, _| {
                    Color::from_hex(value).map(|_| ()).map_err(|error| error.to_string())
                },
            ),
            forms::text_field(
                app,
                cx,
                "theme-accent",
                "Accent colour (#RRGGBB)",
                &accent,
                "#6366F1",
                |this, value| {
                    if let Some(draft) = this.phase3.theme_editor.as_mut() {
                        draft.accent = value.to_owned();
                    }
                },
                |_, value, _| {
                    Color::from_hex(value).map(|_| ()).map_err(|error| error.to_string())
                },
            ),
        ))
        .child(field_row(
            forms::slider_field(
                cx,
                "theme-body-size",
                "Body size",
                body_size,
                16.0,
                200.0,
                1.0,
                format!("{:.0} px", body_size),
                300.0,
                |this, value| {
                    if let Some(draft) = this.phase3.theme_editor.as_mut() {
                        draft.body_size = value;
                    }
                },
            ),
            forms::slider_field(
                cx,
                "theme-title-size",
                "Title size",
                title_size,
                16.0,
                200.0,
                1.0,
                format!("{:.0} px", title_size),
                300.0,
                |this, value| {
                    if let Some(draft) = this.phase3.theme_editor.as_mut() {
                        draft.title_size = value;
                    }
                },
            ),
        ))
        .child(field_row(
            forms::text_field(
                app,
                cx,
                "theme-color-start",
                "Primary/start colour",
                &color_start,
                "#0B1120",
                |this, value| {
                    if let Some(draft) = this.phase3.theme_editor.as_mut() {
                        draft.color_start = value.to_owned();
                    }
                },
                |_, value, _| {
                    Color::from_hex(value).map(|_| ()).map_err(|error| error.to_string())
                },
            ),
            forms::text_field(
                app,
                cx,
                "theme-color-end",
                "Gradient end colour",
                &color_end,
                "#020617",
                |this, value| {
                    if let Some(draft) = this.phase3.theme_editor.as_mut() {
                        draft.color_end = value.to_owned();
                    }
                },
                |_, value, _| {
                    Color::from_hex(value).map(|_| ()).map_err(|error| error.to_string())
                },
            ),
        ))
        .child(field_row(
            forms::slider_field(
                cx,
                "theme-angle",
                "Gradient angle",
                gradient_angle,
                0.0,
                360.0,
                1.0,
                format!("{:.0}°", gradient_angle),
                300.0,
                |this, value| {
                    if let Some(draft) = this.phase3.theme_editor.as_mut() {
                        draft.gradient_angle = value;
                    }
                },
            ),
            forms::text_field(
                app,
                cx,
                "theme-image",
                "Image path",
                &image_source,
                "/path/to/background.jpg",
                |this, value| {
                    if let Some(draft) = this.phase3.theme_editor.as_mut() {
                        draft.image_source = value.to_owned();
                    }
                },
                |_, _, _| Ok(()),
            ),
        ));

    let existing_fallback = existing.clone();
    let footer = div()
        .flex()
        .items_center()
        .gap(px(t::GAP_2))
        .when(existing.as_ref().is_some_and(|theme| theme.builtin), |el| {
            el.child(meta_text("Built-in themes are read-only. Duplicate it from Themes to customise."))
        })
        .when(!existing.as_ref().is_some_and(|theme| theme.builtin), |el| {
            el.child(button(
                "theme-save",
                "Save theme",
                BtnKind::Primary,
                cx.listener(move |this, _, _, cx| {
                    let Some(base) = existing_fallback.as_ref() else {
                        return;
                    };
                    let Some(draft) = this.phase3.theme_editor.clone() else {
                        return;
                    };
                    match draft.into_theme(base) {
                        Ok(theme) => {
                            this.dispatch_content(ContentAction::UpdateTheme { theme });
                            this.phase3.theme_editor = None;
                            this.set_ok("Theme saved.");
                        }
                        Err(error) => this.set_error(error),
                    }
                    cx.notify();
                }),
            ))
        })
        .into_any_element();
    let close_id = editing_id.clone();
    modal_overlay(
        app,
        cx,
        "theme",
        "Theme editor",
        &format!("Theme {close_id}"),
        720.0,
        |app| app.phase3.theme_editor = None,
        body,
        Some(footer),
    )
}

// ---------------------------------------------------------------------------
// Ticker editor
// ---------------------------------------------------------------------------

pub fn save_announcements(app: &mut BroadcastApp, records: Vec<AnnouncementRecord>) {
    match serde_json::to_string(&records) {
        Ok(value) => app.dispatch_command(AppCommand::SetMetadata {
            key: ANNOUNCEMENTS_KEY.to_owned(),
            value,
        }),
        Err(error) => app.set_error(error.to_string()),
    }
}

fn render_ticker_editor(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    _snapshot: &AppSnapshot,
) -> AnyElement {
    let Some(draft) = app.phase3.ticker_editor.as_ref() else {
        return div().into_any_element();
    };
    let title = draft.title.clone();
    let subtitle = draft.subtitle.clone();
    let content = draft.content.clone();
    let category = draft.category.clone();
    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(field_row(
            forms::text_field(
                app,
                cx,
                "ticker-title",
                "Title",
                &title,
                "Sunday Worship",
                |this, value| {
                    if let Some(draft) = this.phase3.ticker_editor.as_mut() {
                        draft.title = value.to_owned();
                    }
                },
                |_, _, _| Ok(()),
            ),
            forms::text_field(
                app,
                cx,
                "ticker-category",
                "Category",
                &category,
                "General",
                |this, value| {
                    if let Some(draft) = this.phase3.ticker_editor.as_mut() {
                        draft.category = value.to_owned();
                    }
                },
                |_, _, _| Ok(()),
            ),
        ))
        .child(forms::text_field(
            app,
            cx,
            "ticker-subtitle",
            "Subtitle",
            &subtitle,
            "Short secondary line",
            |this, value| {
                if let Some(draft) = this.phase3.ticker_editor.as_mut() {
                    draft.subtitle = value.to_owned();
                }
            },
            |_, _, _| Ok(()),
        ))
        .child(forms::textarea_field(
            app,
            cx,
            "ticker-content",
            "Announcement text",
            &content,
            "Announcement content",
            |this, value| {
                if let Some(draft) = this.phase3.ticker_editor.as_mut() {
                    draft.content = value.to_owned();
                }
            },
            |_, _, _| Ok(()),
        ));
    let footer = div()
        .flex()
        .items_center()
        .gap(px(t::GAP_2))
        .child(button(
            "ticker-save",
            "Save announcement",
            BtnKind::Primary,
            cx.listener(|this, _, _, cx| {
                let Some(draft) = this.phase3.ticker_editor.as_ref() else {
                    return;
                };
                let editing_id = draft.editing_id.clone();
                let title = draft.title.trim().to_owned();
                let subtitle = draft.subtitle.trim().to_owned();
                let content_text = draft.content.clone();
                let category = draft.category.trim().to_owned();
                if title.is_empty() {
                    this.set_error("Enter an announcement title.");
                    cx.notify();
                    return;
                }
                let mut records = read_announcements(&this.metadata_snapshot());
                if let Some(id) = editing_id {
                    if let Some(record) = records.iter_mut().find(|record| record.id == id) {
                        record.title = title;
                        record.subtitle = subtitle;
                        record.content = content_text;
                        record.category = category;
                    }
                } else {
                    records.push(AnnouncementRecord {
                        id: content::presentation::new_id("ann"),
                        title,
                        subtitle,
                        content: content_text,
                        category,
                    });
                }
                save_announcements(this, records);
                this.phase3.ticker_editor = None;
                this.set_ok("Announcement saved.");
                cx.notify();
            }),
        ))
        .into_any_element();
    modal_overlay(
        app,
        cx,
        "ticker",
        "Ticker announcement",
        "Announcements persist locally and can be added to the service or marked active for output routing.",
        640.0,
        |app| app.phase3.ticker_editor = None,
        body,
        Some(footer),
    )
}

// ---------------------------------------------------------------------------
// Bible translation manager (catalogue, license, import/export/uninstall)
// ---------------------------------------------------------------------------

fn render_bible_manager(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let bible = &snapshot.content.bible;
    let installed = bible.translations.clone();
    let catalog = bible.catalog.clone();
    let active_id = bible.active_translation_id.clone().unwrap_or_default();
    let active_label = format!("{} · {}", bible.active_abbreviation, bible.active_name);

    let mut installed_rows = Vec::new();
    for translation in &installed {
        let id = translation.id.clone();
        let is_active = id == active_id;
        let use_id = id.clone();
        let uninstall_id = id.clone();
        let can_uninstall = installed.len() > 1;
        let mut actions = div().flex().flex_row().items_center().gap(px(4.));
        if !is_active {
            actions = actions.child(button(
                format!("bible-use-{id}"),
                "Use",
                BtnKind::Secondary,
                cx.listener(move |this, _, _, cx| {
                    this.dispatch_content(ContentAction::SelectBibleTranslation {
                        id: use_id.clone(),
                    });
                    cx.notify();
                }),
            ));
        }
        if can_uninstall {
            actions = actions.child(button(
                format!("bible-uninstall-{id}"),
                "Uninstall",
                BtnKind::Ghost,
                cx.listener(move |this, _, _, cx| {
                    this.dispatch_content(ContentAction::UninstallBibleTranslation {
                        id: uninstall_id.clone(),
                    });
                    cx.notify();
                }),
            ));
        }
        let license_badge = if translation.redistributable {
            components::badge("Export allowed", Tone::Success)
        } else {
            components::badge("Export blocked", Tone::Warning)
        };
        installed_rows.push(
            div()
                .id(format!("bible-installed-{}", translation.id))
                .flex()
                .flex_col()
                .gap(px(3.))
                .w_full()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(4.))
                .border_1()
                .border_color(if is_active {
                    rgba(t::preview_line())
                } else {
                    rgb(t::border())
                })
                .bg(if is_active {
                    rgba(t::preview_bg())
                } else {
                    rgb(t::card_raised())
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(t::GAP_2))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .min_w_0()
                                .child(body_text(format!(
                                    "{} · {}",
                                    translation.abbreviation, translation.name
                                )))
                                .when(is_active, |el| el.child(components::badge("Active", Tone::Success)))
                                .when(translation.bundled, |el| {
                                    el.child(components::badge("Bundled", Tone::Preview))
                                }),
                        )
                        .child(actions),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .child(meta_text(format!("License: {}", translation.license_name)))
                        .child(license_badge),
                )
                .child(meta_text(translation.attribution.clone()))
                .into_any_element(),
        );
    }

    let mut catalog_rows = Vec::new();
    for entry in &catalog {
        let entry_id = entry.id.clone();
        let installed_summary = installed.iter().find(|translation| translation.id == entry.id);
        let is_active = active_id == entry.id;
        let use_id = entry_id.clone();
        let install_id = entry_id.clone();
        let status_badge = if installed_summary.is_some() {
            components::badge("Installed", Tone::Success)
        } else if entry.bundled() {
            components::badge("Bundled available", Tone::Preview)
        } else {
            components::badge("Local-only", Tone::Neutral)
        };
        let mut actions = div().flex().flex_row().items_center().gap(px(4.));
        if installed_summary.is_some() {
            if is_active {
                actions = actions.child(components::badge("Active", Tone::Preview));
            } else {
                actions = actions.child(button(
                    format!("bible-catalog-use-{}", entry.id),
                    "Use",
                    BtnKind::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        this.dispatch_content(ContentAction::SelectBibleTranslation {
                            id: use_id.clone(),
                        });
                        cx.notify();
                    }),
                ));
            }
        } else if entry.bundled() {
            actions = actions.child(button(
                format!("bible-install-{}", entry.id),
                "Install bundled",
                BtnKind::Secondary,
                cx.listener(move |this, _, _, cx| {
                    this.dispatch_content(ContentAction::InstallBundledBibleTranslation {
                        id: install_id.clone(),
                    });
                    cx.notify();
                }),
            ));
        }
        catalog_rows.push(
            div()
                .id(format!("bible-catalog-{}", entry.id))
                .flex()
                .flex_col()
                .gap(px(3.))
                .w_full()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(t::border()))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(t::GAP_2))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .min_w_0()
                                .child(body_text(format!(
                                    "{} · {}",
                                    entry.abbreviation, entry.name
                                )))
                                .child(status_badge)
                                .when(!entry.bundled(), |el| {
                                    el.child(components::badge("Not bundled", Tone::Warning))
                                }),
                        )
                        .child(actions),
                )
                .child(meta_text(format!(
                    "{} · {} · {} · {}",
                    entry.language, entry.file_name, entry.license.name, entry.id
                )))
                .child(meta_text(entry.license.attribution.clone()))
                .when(!entry.license.notes.is_empty(), |el| {
                    el.child(meta_text(entry.license.notes.clone()))
                })
                .into_any_element(),
        );
    }

    let import_path = app.phase3.bible_import_path.clone();
    let import_field = forms::text_field(
        app,
        cx,
        "bible-import-path",
        "Import translation package path",
        &import_path,
        "/path/to/translation.json",
        |this, value| this.phase3.bible_import_path = value.to_owned(),
        |_, _, _| Ok(()),
    );

    let export_options = installed
        .iter()
        .map(|translation| {
            (
                format!("{} · {}", translation.abbreviation, translation.name),
                translation.id.clone(),
            )
        })
        .collect::<Vec<_>>();
    let stored_export_id = app.phase3.bible_export_translation_id.clone();
    let export_id = if installed
        .iter()
        .any(|translation| translation.id == stored_export_id)
    {
        stored_export_id
    } else {
        active_id.clone()
    };
    let export_display = installed
        .iter()
        .find(|translation| translation.id == export_id)
        .map(|translation| format!("{} · {}", translation.abbreviation, translation.name))
        .unwrap_or_else(|| "No translation".to_owned());
    let export_field = forms::select_field(
        app,
        cx,
        "bible-export-translation",
        "Translation to export",
        export_display,
        export_options,
        export_id.clone(),
        |this, id| {
            this.phase3.bible_export_translation_id = id;
        },
    );
    let export_path = app.phase3.bible_export_path.clone();
    let export_path_field = forms::text_field(
        app,
        cx,
        "bible-export-path",
        "Export destination path",
        &export_path,
        "/path/to/translation.json",
        |this, value| this.phase3.bible_export_path = value.to_owned(),
        |_, _, _| Ok(()),
    );
    let export_summary = installed
        .iter()
        .find(|translation| translation.id == export_id)
        .cloned();
    let export_controls = if let Some(summary) = export_summary {
        let can_export = summary.redistributable;
        div()
            .flex()
            .flex_row()
            .items_end()
            .gap(px(t::GAP_2))
            .w_full()
            .child(div().flex_1().min_w_0().child(export_path_field))
            .when(can_export, |el| {
                el.child(button(
                    "bible-export",
                    "Export file",
                    BtnKind::Secondary,
                    cx.listener(|this, _, _, cx| {
                        let path = this.phase3.bible_export_path.trim().to_owned();
                        if path.is_empty() {
                            this.set_warning("Enter an export destination path.");
                            cx.notify();
                            return;
                        }
                        let selected = this.phase3.bible_export_translation_id.clone();
                        let id = if selected.is_empty() {
                            this.services
                                .as_ref()
                                .and_then(|services| {
                                    services
                                        .snapshot()
                                        .content
                                        .bible
                                        .active_translation_id
                                        .clone()
                                })
                                .unwrap_or_default()
                        } else {
                            selected
                        };
                        if id.is_empty() {
                            this.set_error("No Bible translation is selected.");
                            cx.notify();
                            return;
                        }
                        this.dispatch_content(ContentAction::ExportBibleTranslationToPath {
                            id,
                            path,
                        });
                        cx.notify();
                    }),
                ))
            })
            .when(!can_export, |el| {
                el.child(meta_text(
                    "Export blocked by the selected translation's licence.",
                ))
            })
            .into_any_element()
    } else {
        meta_text("Install a translation before exporting.").into_any_element()
    };

    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_4))
        .w_full()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(t::GAP_2))
                .w_full()
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .child(format!(
                            "Installed translations · {} {}",
                            installed.len(),
                            if active_label.is_empty() { "" } else { "· active" }
                        )),
                )
                .when(!active_label.is_empty(), |el| el.child(meta_text(active_label.clone())))
                .child(div().flex().flex_col().gap(px(6.)).children(installed_rows)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(t::GAP_2))
                .w_full()
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .child(format!(
                            "Verified catalogue · {} manifest entries",
                            catalog.len()
                        )),
                )
                .child(meta_text(
                    "Only verified public-domain texts are bundled. Local-only entries require importing a licensed copy you already have; the app never downloads Bible text.",
                ))
                .child(div().flex().flex_col().gap(px(6.)).children(catalog_rows)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(t::GAP_2))
                .w_full()
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .child("Import local translation package"),
                )
                .child(import_field)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(t::GAP_2))
                        .child(button(
                            "bible-import",
                            "Import package",
                            BtnKind::Secondary,
                            cx.listener(|this, _, _, cx| {
                                let path = this.phase3.bible_import_path.trim().to_owned();
                                if path.is_empty() {
                                    this.set_warning("Enter a translation package path.");
                                    cx.notify();
                                    return;
                                }
                                this.dispatch_content(
                                    ContentAction::ImportBibleTranslationFromPath { path },
                                );
                                cx.notify();
                            }),
                        ))
                        .child(meta_text(
                            "Accepts live-psalm-bible v1 JSON packages with licence metadata.",
                        )),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(t::GAP_2))
                .w_full()
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .child("Export translation package"),
                )
                .child(export_field)
                .child(export_controls)
                .child(meta_text(
                    "Exports are permitted only when the translation's licence metadata allows redistribution.",
                )),
        );
    modal_overlay(
        app,
        cx,
        "bible-manager",
        "Bible translations",
        "Manage the manifest catalogue, licence status, local packages and bundled translations.",
        820.0,
        |app| app.phase3.bible_manager_open = false,
        body,
        None,
    )
}

// ---------------------------------------------------------------------------
// Global search
// ---------------------------------------------------------------------------

fn render_search(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let query = app.phase3.search_query.clone();
    let field = forms::text_field(
        app,
        cx,
        "global-search",
        "Search",
        &query,
        "Songs, scripture, slides, service, media, announcements",
        |this, value| this.phase3.search_query = value.to_owned(),
        |_, _, _| Ok(()),
    );
    let needle = query.trim().to_lowercase();
    let mut results: Vec<(String, String, SearchAction)> = Vec::new();
    if !needle.is_empty() {
        for song in &snapshot.content.songs {
            let haystack = format!(
                "{} {} {} {}",
                song.title,
                song.artist,
                song.authors.join(" "),
                song.to_plain_lyrics()
            )
            .to_lowercase();
            if haystack.contains(&needle) {
                results.push((
                    song.title.clone(),
                    format!("Song · {} · {} sections", song.artist, song.sections.len()),
                    SearchAction::Song(song.id.clone()),
                ));
            }
        }
        for presentation in &snapshot.content.presentations {
            let haystack = format!(
                "{} {} {}",
                presentation.metadata.title,
                presentation.metadata.subtitle,
                presentation.metadata.tags.join(" ")
            )
            .to_lowercase();
            if haystack.contains(&needle) {
                results.push((
                    presentation.metadata.title.clone(),
                    format!("Slides · {} slides", presentation.slides.len()),
                    SearchAction::Presentation(presentation.id.clone()),
                ));
            }
        }
        for service in &snapshot.content.services {
            for item in &service.items {
                if item.title.to_lowercase().contains(&needle)
                    || item.detail.to_lowercase().contains(&needle)
                {
                    results.push((
                        item.title.clone(),
                        format!("{} · {}", service.title, item.kind.label()),
                        SearchAction::ServiceItem(service.id.clone(), item.id.clone()),
                    ));
                }
            }
        }
        if let Some(book) = snapshot
            .content
            .bible
            .books
            .iter()
            .find(|book| book.to_lowercase().contains(&needle))
        {
            results.push((
                book.clone(),
                format!("Bible book · {}", snapshot.content.bible.active_abbreviation),
                SearchAction::BibleBook(book.clone()),
            ));
        }
        for media in &snapshot.content.media {
            if media.label.to_lowercase().contains(&needle)
                || media.path.to_lowercase().contains(&needle)
            {
                results.push((
                    media.label.clone(),
                    format!("Media · {}", media.path),
                    SearchAction::MediaPath(media.path.clone()),
                ));
            }
        }
        for entry in read_legacy_media_index(&snapshot.metadata) {
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Legacy media");
            let path = entry
                .get("native_path")
                .and_then(Value::as_str)
                .unwrap_or("");
            if name.to_lowercase().contains(&needle) || path.to_lowercase().contains(&needle) {
                results.push((
                    name.to_owned(),
                    format!("Imported media · {path}"),
                    SearchAction::MediaPath(path.to_owned()),
                ));
            }
        }
        for announcement in read_announcements(&snapshot.metadata) {
            let haystack = format!(
                "{} {} {} {}",
                announcement.title,
                announcement.subtitle,
                announcement.content,
                announcement.category
            )
            .to_lowercase();
            if haystack.contains(&needle) {
                results.push((
                    announcement.title.clone(),
                    format!("Ticker · {}", announcement.category),
                    SearchAction::Ticker(announcement.id.clone()),
                ));
            }
        }
        results.truncate(24);
    }
    let mut rows = Vec::new();
    for (index, (title, subtitle, action)) in results.into_iter().enumerate() {
        rows.push(
            div()
                .id(format!("search-result-{index}"))
                .flex()
                .flex_col()
                .gap(px(2.))
                .w_full()
                .px(px(t::GAP_3))
                .py(px(7.))
                .rounded(px(4.))
                .border_b_1()
                .border_color(rgb(t::border()))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(t::accent_hover())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    match &action {
                        SearchAction::Song(id) => {
                            this.dispatch_content(ContentAction::SelectSong { id: id.clone() });
                            this.library_tab = LibraryTab::Songs;
                        }
                        SearchAction::Presentation(id) => {
                            this.dispatch_content(ContentAction::OpenPresentation {
                                id: id.clone(),
                            });
                            this.library_tab = LibraryTab::Slides;
                        }
                        SearchAction::ServiceItem(service_id, item_id) => {
                            this.dispatch_content(ContentAction::SelectService {
                                id: service_id.clone(),
                            });
                            this.dispatch_content(ContentAction::SelectServiceItem {
                                id: item_id.clone(),
                            });
                            this.dispatch_content(ContentAction::LaunchServiceItem {
                                item_id: Some(item_id.clone()),
                            });
                        }
                        SearchAction::BibleBook(book) => {
                            this.phase3.bible_browser.reset_to_book(book, 1);
                            this.dispatch_content(ContentAction::SelectBiblePassage {
                                translation_id: None,
                                book: Some(book.clone()),
                                chapter: Some(1),
                                verse: None,
                                end_verse: None,
                            });
                            this.library_tab = LibraryTab::Bible;
                        }
                        SearchAction::MediaPath(path) => {
                            this.library_tab = LibraryTab::Media;
                            this.shell_filter = path.clone();
                        }
                        SearchAction::Ticker(id) => {
                            this.library_tab = LibraryTab::Ticker;
                            let metadata = this.metadata_snapshot();
                            if let Some(record) = read_announcements(&metadata)
                                .into_iter()
                                .find(|record| &record.id == id)
                            {
                                this.phase3.ticker_editor =
                                    Some(TickerDraft::from_record(&record));
                            }
                        }
                    }
                    this.phase3.search_open = false;
                    this.edit = None;
                    cx.notify();
                }))
                .child(body_text(title))
                .child(meta_text(subtitle))
                .into_any_element(),
        );
    }
    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_2))
        .w_full()
        .child(field)
        .when(needle.is_empty(), |el| {
            el.child(meta_text(
                "Type a song title, lyric, scripture book, slide title, service item, media name or announcement.",
            ))
        })
        .when(!needle.is_empty() && rows.is_empty(), |el| {
            el.child(meta_text("No matching results."))
        })
        .children(rows);
    modal_overlay(
        app,
        cx,
        "search",
        "Search",
        "Search the local library and service plan.",
        620.0,
        |app| {
            app.phase3.search_open = false;
            app.phase3.search_query.clear();
        },
        body,
        None,
    )
}

// ---------------------------------------------------------------------------
// Stage message, pager, pads and profile
// ---------------------------------------------------------------------------

fn render_metadata_modal(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    value: &str,
    key: &'static str,
    placeholder: &'static str,
) -> AnyElement {
    let id_owned = id.to_owned();
    let modal_id = id_owned.clone();
    let field = forms::text_field(
        app,
        cx,
        &format!("meta-{id}"),
        "Value",
        value,
        placeholder,
        move |this, input| match id_owned.as_str() {
            "stage-message" => this.phase3.stage_message = input.to_owned(),
            "pager-code" => this.phase3.pager_code = input.to_owned(),
            "pager-message" => this.phase3.pager_message = input.to_owned(),
            _ => {}
        },
        |_, _, _| Ok(()),
    );
    let footer = div()
        .flex()
        .items_center()
        .gap(px(t::GAP_2))
        .child(button(
            "meta-clear",
            "Clear",
            BtnKind::Ghost,
            cx.listener(move |this, _, _, cx| {
                this.dispatch_command(AppCommand::SetMetadata {
                    key: key.to_owned(),
                    value: String::new(),
                });
                match id {
                    "stage-message" => this.phase3.stage_message.clear(),
                    "pager-code" => this.phase3.pager_code.clear(),
                    "pager-message" => this.phase3.pager_message.clear(),
                    _ => {}
                }
                this.phase3.stage_message_open = false;
                cx.notify();
            }),
        ))
        .child(button(
            "meta-save",
            "Save",
            BtnKind::Primary,
            cx.listener(move |this, _, _, cx| {
                let value = match modal_id.as_str() {
                    "stage-message" => this.phase3.stage_message.clone(),
                    "pager-code" => this.phase3.pager_code.clone(),
                    "pager-message" => this.phase3.pager_message.clone(),
                    _ => String::new(),
                };
                this.dispatch_command(AppCommand::SetMetadata {
                    key: key.to_owned(),
                    value,
                });
                this.phase3.stage_message_open = false;
                cx.notify();
            }),
        ))
        .into_any_element();
    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(field)
        .child(meta_text(
            "Saved in durable application metadata for stage/output rendering.",
        ));
    modal_overlay(app, cx, id, title, subtitle, 520.0, |app| {
        app.phase3.stage_message_open = false;
    }, body, Some(footer))
}

fn render_stage_message(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    _snapshot: &AppSnapshot,
) -> AnyElement {
    let value = app
        .phase3
        .stage_message
        .clone();
    render_metadata_modal(
        app,
        cx,
        "stage-message",
        "Stage message",
        "Message shown on the stage confidence display.",
        &value,
        STAGE_MESSAGE_KEY,
        "Please silence phones",
    )
}

fn render_pager(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let code = app.phase3.pager_code.clone();
    let message = app.phase3.pager_message.clone();
    let last = snapshot
        .metadata
        .get(PAGER_KEY)
        .cloned()
        .unwrap_or_else(|| "No pager message sent yet.".to_owned());
    let code_field = forms::text_field(
        app,
        cx,
        "pager-code",
        "Pager code",
        &code,
        "A12 or 143",
        |this, value| this.phase3.pager_code = value.to_owned(),
        |_, _, _| Ok(()),
    );
    let message_field = forms::text_field(
        app,
        cx,
        "pager-message",
        "Message",
        &message,
        "Optional note for stage",
        |this, value| this.phase3.pager_message = value.to_owned(),
        |_, _, _| Ok(()),
    );
    let footer = div()
        .child(button(
            "pager-send",
            "Send to stage",
            BtnKind::Primary,
            cx.listener(|this, _, _, cx| {
                let code = this.phase3.pager_code.trim().to_owned();
                let message = this.phase3.pager_message.trim().to_owned();
                if code.is_empty() && message.is_empty() {
                    this.set_warning("Enter a pager code or message first.");
                    cx.notify();
                    return;
                }
                let payload = serde_json::json!({
                    "code": code,
                    "message": message,
                    "sent_at": content::presentation::now_utc(),
                });
                this.dispatch_command(AppCommand::SetMetadata {
                    key: PAGER_KEY.to_owned(),
                    value: payload.to_string(),
                });
                let stage_text = if code.is_empty() { message } else { format!("PAGER {code}") };
                this.dispatch_command(AppCommand::SetMetadata {
                    key: STAGE_MESSAGE_KEY.to_owned(),
                    value: stage_text,
                });
                this.phase3.pager_open = false;
                this.set_ok("Pager sent to the stage display queue.");
                cx.notify();
            }),
        ))
        .into_any_element();
    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(code_field)
        .child(message_field)
        .child(meta_text(format!("Last sent: {last}")));
    modal_overlay(
        app,
        cx,
        "pager",
        "Pager",
        "Send a short code to the stage confidence display.",
        480.0,
        |app| app.phase3.pager_open = false,
        body,
        Some(footer),
    )
}

fn render_pads(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let chords = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let active = snapshot
        .metadata
        .get(PADS_KEY)
        .and_then(|value| serde_json::from_str::<Value>(value).ok())
        .and_then(|value| value.get("chord").and_then(Value::as_str).map(ToOwned::to_owned))
        .unwrap_or_default();
    let mut grid = div().flex().flex_row().flex_wrap().gap(px(t::GAP_2)).w_full();
    for (index, chord) in chords.iter().enumerate() {
        let is_active = active == *chord || (active.is_empty() && app.phase3.active_pad == index);
        let chord_owned = chord.to_string();
        grid = grid.child(
            div()
                .id(format!("pad-{chord}"))
                .flex()
                .items_center()
                .justify_center()
                .w(px(64.))
                .h(px(44.))
                .rounded(px(4.))
                .border_1()
                .border_color(if is_active {
                    rgb(t::preview())
                } else {
                    rgb(t::border())
                })
                .bg(if is_active {
                    rgba(t::preview_bg())
                } else {
                    rgb(t::card_raised())
                })
                .cursor_pointer()
                .text_size(px(t::TEXT_SM))
                .font_weight(t::WEIGHT_MEDIUM)
                .text_color(rgb(t::fg()))
                .hover(|s| s.bg(rgb(t::accent())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.phase3.active_pad = index;
                    let payload = serde_json::json!({
                        "chord": chord_owned,
                        "selected_at": content::presentation::now_utc(),
                    });
                    this.dispatch_command(AppCommand::SetMetadata {
                        key: PADS_KEY.to_owned(),
                        value: payload.to_string(),
                    });
                    cx.notify();
                }))
                .child(*chord),
        );
    }
    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(grid)
        .child(meta_text(
            "Chord pad selection is persisted for stage/audio monitoring. Tone synthesis and live monitoring connect with the audio engine phase.",
        ));
    modal_overlay(
        app,
        cx,
        "pads",
        "Pads",
        "Choose the current pad chord.",
        480.0,
        |app| app.phase3.pads_open = false,
        body,
        None,
    )
}

fn render_profile(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let name = app.phase3.profile_name.clone();
    let tagline = app.phase3.profile_tagline.clone();
    let logo = app.phase3.profile_logo.clone();
    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(forms::text_field(
            app,
            cx,
            "profile-name",
            "Church name",
            &name,
            "Grace Community Church",
            |this, value| this.phase3.profile_name = value.to_owned(),
            |_, _, _| Ok(()),
        ))
        .child(forms::text_field(
            app,
            cx,
            "profile-tagline",
            "Tagline",
            &tagline,
            "Welcome to worship",
            |this, value| this.phase3.profile_tagline = value.to_owned(),
            |_, _, _| Ok(()),
        ))
        .child(forms::text_field(
            app,
            cx,
            "profile-logo",
            "Logo path or data URL",
            &logo,
            "/path/to/logo.png",
            |this, value| this.phase3.profile_logo = value.to_owned(),
            |_, _, _| Ok(()),
        ));
    let footer = div()
        .child(button(
            "profile-save",
            "Save profile",
            BtnKind::Primary,
            cx.listener(|this, _, _, cx| {
                let name = this.phase3.profile_name.trim().to_owned();
                let tagline = this.phase3.profile_tagline.trim().to_owned();
                let logo = this.phase3.profile_logo.trim().to_owned();
                if name.is_empty() {
                    this.set_error("Enter the church name.");
                    cx.notify();
                    return;
                }
                let value = serde_json::json!({
                    "name": name,
                    "tagline": tagline,
                    "logoUrl": logo,
                });
                this.dispatch_command(AppCommand::SetMetadata {
                    key: CHURCH_PROFILE_KEY.to_owned(),
                    value: value.to_string(),
                });
                this.phase3.profile_open = false;
                this.set_ok("Church profile saved.");
                cx.notify();
            }),
        ))
        .into_any_element();
    let _ = snapshot;
    modal_overlay(
        app,
        cx,
        "profile",
        "Church profile",
        "Used by projected logo, ticker and stage output surfaces.",
        560.0,
        |app| app.phase3.profile_open = false,
        body,
        Some(footer),
    )
}

// ---------------------------------------------------------------------------
// Service manager
// ---------------------------------------------------------------------------

fn render_service_manager(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let content = &snapshot.content;
    let new_title = app.phase3.service_new_title.clone();
    let mut left = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_2))
        .w(px(220.))
        .flex_none();
    left = left
        .child(
            div()
                .text_size(px(t::TEXT_XS))
                .font_weight(t::WEIGHT_MEDIUM)
                .text_color(rgb(t::muted_fg()))
                .child("Services"),
        )
        .child(
            div()
                .id("service-manager-list")
                .flex()
                .flex_col()
                .gap(px(2.))
                .max_h(px(360.))
                .overflow_y_scroll()
                .children(content.services.iter().map(|service| {
                    let selected = content.selected_service_id.as_deref() == Some(service.id.as_str());
                    let id = service.id.clone();
                    div()
                        .id(format!("manager-service-{}", service.id))
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .when(selected, |el| el.bg(rgb(t::accent())))
                        .hover(|s| s.bg(rgb(t::accent_hover())))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch_content(ContentAction::SelectService { id: id.clone() });
                            cx.notify();
                        }))
                        .child(body_text(service.title.clone()))
                        .child(meta_text(format!(
                            "{} item{}",
                            service.items.len(),
                            if service.items.len() == 1 { "" } else { "s" }
                        )))
                        .into_any_element()
                })),
        );
    left = left
        .child(forms::text_field(
            app,
            cx,
            "service-new-title",
            "New service title",
            &new_title,
            "Sunday Service",
            |this, value| this.phase3.service_new_title = value.to_owned(),
            |_, _, _| Ok(()),
        ))
        .child(button(
            "service-create",
            "Create service",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                let title = this.phase3.service_new_title.trim().to_owned();
                if title.is_empty() {
                    this.set_warning("Enter a title for the new service.");
                    cx.notify();
                    return;
                }
                this.dispatch_content(ContentAction::CreateService {
                    title,
                    template_id: None,
                });
                this.phase3.service_new_title.clear();
                cx.notify();
            }),
        ));

    let selected = content
        .services
        .iter()
        .find(|service| content.selected_service_id.as_deref() == Some(service.id.as_str()))
        .cloned();
    if let Some(service) = selected.as_ref() {
        if app.phase3.service_draft_id.as_deref() != Some(service.id.as_str()) {
            app.phase3.service_draft_id = Some(service.id.clone());
            app.phase3.service_title_draft = service.title.clone();
            app.phase3.service_date_draft = service.scheduled_for.clone().unwrap_or_default();
            app.phase3.service_notes_draft = service.notes.clone();
        }
    }
    let mut right = div().flex().flex_col().gap(px(t::GAP_2)).flex_1().min_w_0();
    if let Some(service) = selected {
        let service_id_dup = service.id.clone();
        let service_id_delete = service.id.clone();
        let title = app.phase3.service_title_draft.clone();
        let date = app.phase3.service_date_draft.clone();
        let notes = app.phase3.service_notes_draft.clone();
        right = right
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(t::GAP_2))
                    .child(
                        div()
                            .text_size(px(t::TEXT_SM))
                            .font_weight(t::WEIGHT_MEDIUM)
                            .child(service.title.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(t::GAP_1))
                            .child(button(
                                "service-duplicate",
                                "Duplicate",
                                BtnKind::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    this.dispatch_content(ContentAction::DuplicateService {
                                        id: service_id_dup.clone(),
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(button(
                                "service-delete",
                                "Delete",
                                BtnKind::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    this.dispatch_content(ContentAction::DeleteService {
                                        id: service_id_delete.clone(),
                                    });
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(forms::text_field(
                app,
                cx,
                "service-meta-title",
                "Service title",
                &title,
                "Sunday Service",
                |this, value| this.phase3.service_title_draft = value.to_owned(),
                |this, value, _| {
                    let title = value.trim().to_owned();
                    if title.is_empty() {
                        return Err("Service title cannot be empty.".to_owned());
                    }
                    let scheduled = this.phase3.service_date_draft.trim().to_owned();
                    this.phase3.service_title_draft = title.clone();
                    this.phase3.service_date_draft = scheduled.clone();
                    this.dispatch_content(ContentAction::UpdateServiceMeta {
                        title,
                        scheduled_for: (!scheduled.is_empty()).then_some(scheduled),
                    });
                    Ok(())
                },
            ))
            .child(forms::text_field(
                app,
                cx,
                "service-meta-date",
                "Schedule / date label",
                &date,
                "2026-12-27 10:00",
                |this, value| this.phase3.service_date_draft = value.to_owned(),
                |this, value, _| {
                    let title = this.phase3.service_title_draft.trim().to_owned();
                    if title.is_empty() {
                        return Err("Service title cannot be empty.".to_owned());
                    }
                    let scheduled = value.trim().to_owned();
                    this.phase3.service_title_draft = title.clone();
                    this.phase3.service_date_draft = scheduled.clone();
                    this.dispatch_content(ContentAction::UpdateServiceMeta {
                        title,
                        scheduled_for: (!scheduled.is_empty()).then_some(scheduled),
                    });
                    Ok(())
                },
            ))
            .child(forms::textarea_field(
                app,
                cx,
                "service-notes",
                "Service notes",
                &notes,
                "Notes for the service team",
                |this, value| this.phase3.service_notes_draft = value.to_owned(),
                |this, value, _| {
                    this.phase3.service_notes_draft = value.to_owned();
                    this.dispatch_content(ContentAction::SetServiceNotes {
                        notes: value.to_owned(),
                    });
                    Ok(())
                },
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(t::TEXT_XS))
                            .font_weight(t::WEIGHT_MEDIUM)
                            .text_color(rgb(t::muted_fg()))
                            .child("Service templates"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(4.))
                            .children(content.service_templates.iter().map(|template| {
                                let id = template.id.clone();
                                components::choice(
                                    format!("service-template-{}", template.id),
                                    template.name.clone(),
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        this.dispatch_content(ContentAction::ApplyServiceTemplate {
                                            template_id: id.clone(),
                                        });
                                        cx.notify();
                                    }),
                                )
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(meta_text(format!(
                        "{} planned item{}",
                        service.items.len(),
                        if service.items.len() == 1 { "" } else { "s" }
                    )))
                    .child(button(
                        "service-clear",
                        "Clear items",
                        BtnKind::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.dispatch_content(ContentAction::ClearServiceItems);
                            cx.notify();
                        }),
                    )),
            );
    } else {
        right = right.child(meta_text("Select a service on the left to manage it."));
    }

    let body = div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(t::GAP_4))
        .w_full()
        .child(left)
        .child(div().w(px(1.)).h(px(420.)).bg(rgb(t::border())))
        .child(right);
    modal_overlay(
        app,
        cx,
        "service-manager",
        "Service manager",
        "Create, switch, duplicate, template and edit services and schedules.",
        780.0,
        |app| {
            app.phase3.service_manager_open = false;
            app.phase3.service_draft_id = None;
        },
        body,
        None,
    )
}

// ---------------------------------------------------------------------------
// Slide Settings sheet
// ---------------------------------------------------------------------------

fn short_hex(color: Color) -> String {
    let hex = color.to_hex().to_ascii_uppercase();
    if hex.len() == 9 && hex.ends_with("FF") {
        hex[..7].to_owned()
    } else {
        hex
    }
}

fn setting_section(title: &str, description: Option<&str>, children: Vec<AnyElement>) -> AnyElement {
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .w_full()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .w_full()
                .child(
                    div()
                        .text_size(px(t::TEXT_XS))
                        .font_weight(t::WEIGHT_SEMIBOLD)
                        .text_color(rgb(t::fg()))
                        .child(title.to_owned()),
                )
                .when_some(description, |el, text| {
                    el.child(
                        div()
                            .text_size(px(t::TEXT_2XS))
                            .line_height(px(15.))
                            .text_color(rgb(t::muted_fg()))
                            .child(text.to_owned()),
                    )
                }),
        )
        .children(children);
    body.into_any_element()
}

fn slide_setting_separator() -> AnyElement {
    div().w_full().h(px(1.)).bg(rgb(t::border())).into_any_element()
}

fn scope_for_presentation_settings(presentation: Option<&Presentation>) -> SlideSettingsScope {
    let Some(presentation) = presentation else {
        return SlideSettingsScope::Global;
    };
    if presentation.metadata.author.eq_ignore_ascii_case("Scripture")
        || presentation
            .metadata
            .tags
            .iter()
            .any(|tag| tag == "generated:bible" || tag == "bible")
    {
        SlideSettingsScope::Bible
    } else if presentation
        .metadata
        .tags
        .iter()
        .any(|tag| tag == "generated:song" || tag == "song")
    {
        SlideSettingsScope::Songs
    } else {
        SlideSettingsScope::Global
    }
}

#[derive(Clone, Default)]
struct PreviewSlideFields {
    main: String,
    top: String,
    bottom: String,
    notes: String,
    is_scripture: bool,
}

fn preview_slide_fields(
    presentation: Option<&Presentation>,
    slide: Option<&PresentationSlide>,
    item_notes: Option<&str>,
) -> PreviewSlideFields {
    let is_scripture = scope_for_presentation_settings(presentation) == SlideSettingsScope::Bible;
    let Some(slide) = slide else {
        return PreviewSlideFields { is_scripture, ..Default::default() };
    };
    let text_of = |element: &Element| -> Option<String> {
        if let content::ElementKind::Text(text) = &element.kind {
            Some(text.content.clone())
        } else {
            None
        }
    };
    let top = slide
        .elements
        .iter()
        .find(|element| matches!(element.name.to_ascii_lowercase().as_str(), "song title" | "scripture reference"))
        .and_then(text_of)
        .unwrap_or_default();
    let bottom = slide
        .elements
        .iter()
        .find(|element| matches!(element.name.to_ascii_lowercase().as_str(), "song footer" | "translation"))
        .and_then(text_of)
        .unwrap_or_default();
    let main = slide
        .elements
        .iter()
        .find(|element| {
            element.is_text()
                && !matches!(
                    element.name.to_ascii_lowercase().as_str(),
                    "song title" | "scripture reference" | "song footer" | "translation"
                )
        })
        .and_then(text_of)
        .unwrap_or_else(|| slide.name.clone());
    PreviewSlideFields {
        main,
        top,
        bottom,
        notes: item_notes
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| slide.notes.clone()),
        is_scripture,
    }
}

fn update_preview_slide_content(
    app: &mut BroadcastApp,
    main: Option<String>,
    top: Option<String>,
    bottom: Option<String>,
    notes: Option<String>,
) {
    app.dispatch_content(ContentAction::UpdatePreviewSlideContent {
        content: main,
        top_line: top,
        bottom_line: bottom,
        notes,
    });
}

fn merge_slide_patch(
    app: &mut BroadcastApp,
    scope: SlideSettingsScope,
    patch: SlideStyleOverrides,
) {
    app.dispatch_content(ContentAction::UpdateSlideSettings { scope, patch });
}

fn slide_margin_field(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: f32,
    side: usize,
    margins: SafeAreaMargins,
    scope: SlideSettingsScope,
) -> AnyElement {
    forms::text_field(
        app,
        cx,
        id,
        label,
        &format!("{value:.1}").trim_end_matches(".0").to_owned(),
        "5",
        |_, _| {},
        move |this, input, _| {
            let parsed: f32 = input
                .trim()
                .parse()
                .map_err(|_| "Enter a percentage from 0 to 45.".to_owned())?;
            if !parsed.is_finite()
                || !(SAFE_AREA_MIN_PERCENT..=SAFE_AREA_MAX_PERCENT).contains(&parsed)
            {
                return Err("Safe-area margins must be between 0 and 45%.".to_owned());
            }
            let mut next = margins;
            match side {
                0 => next.top = parsed,
                1 => next.right = parsed,
                2 => next.bottom = parsed,
                _ => next.left = parsed,
            }
            merge_slide_patch(
                this,
                scope,
                SlideStyleOverrides {
                    safe_margins: Some(next.normalized()),
                    ..SlideStyleOverrides::default()
                },
            );
            Ok(())
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn zone_size_row(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: f32,
    min: f32,
    max: f32,
    enabled: Option<bool>,
    on_toggle: Option<Box<dyn Fn(&mut BroadcastApp, bool) + 'static>>,
    scope: SlideSettingsScope,
    field: ZoneSizeField,
) -> AnyElement {
    let mut header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .w_full()
        .child(
            div()
                .text_size(px(t::TEXT_XS))
                .font_weight(t::WEIGHT_MEDIUM)
                .text_color(rgb(t::fg()))
                .child(label.to_owned()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(meta_text(format!("{value:.0} px · max {max:.0}")))
                .when_some(enabled, |row, active| {
                    let toggle = on_toggle.expect("toggle callback");
                    row.child(components::switch(
                        format!("{id}-toggle"),
                        active,
                        false,
                        cx.listener(move |this, _, _, cx| {
                            toggle(this, !active);
                            cx.notify();
                        }),
                    ))
                }),
        );
    let _ = &mut header;
    let move_cb = move |this: &mut BroadcastApp, next: f32| match field {
        ZoneSizeField::Top => merge_slide_patch(
            this,
            scope,
            SlideStyleOverrides {
                top_band_size: Some(next),
                ..SlideStyleOverrides::default()
            },
        ),
        ZoneSizeField::Main => merge_slide_patch(
            this,
            scope,
            SlideStyleOverrides {
                main_size: Some(next),
                ..SlideStyleOverrides::default()
            },
        ),
        ZoneSizeField::Bottom => merge_slide_patch(
            this,
            scope,
            SlideStyleOverrides {
                bottom_band_size: Some(next),
                ..SlideStyleOverrides::default()
            },
        ),
    };
    let track = forms::slider_track(cx, id, value, min, max, 1.0, 244.0, move_cb);
    let initial = format!("{value:.0}");
    let commit_cb = move |this: &mut BroadcastApp, input: &str, _: u64| -> Result<(), String> {
        let parsed: f32 = input
            .trim()
            .parse()
            .map_err(|_| "Enter a whole number of pixels.".to_owned())?;
        let next = parsed.round().clamp(min, max);
        match field {
            ZoneSizeField::Top => merge_slide_patch(
                this,
                scope,
                SlideStyleOverrides {
                    top_band_size: Some(next),
                    ..SlideStyleOverrides::default()
                },
            ),
            ZoneSizeField::Main => merge_slide_patch(
                this,
                scope,
                SlideStyleOverrides {
                    main_size: Some(next),
                    ..SlideStyleOverrides::default()
                },
            ),
            ZoneSizeField::Bottom => merge_slide_patch(
                this,
                scope,
                SlideStyleOverrides {
                    bottom_band_size: Some(next),
                    ..SlideStyleOverrides::default()
                },
            ),
        }
        Ok(())
    };
    let number = forms::compact_text_field(
        app,
        cx,
        &format!("{id}-number"),
        "",
        &initial,
        "",
        |_, _| {},
        commit_cb,
    );
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .w_full()
        .p(px(9.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(t::border()))
        .child(header)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .w_full()
                .when(enabled == Some(false), |el| el.opacity(0.5))
                .child(track)
                .child(div().w(px(52.)).flex_none().child(number)),
        )
        .into_any_element()
}

#[derive(Clone, Copy)]
enum ZoneSizeField {
    Top,
    Main,
    Bottom,
}

fn render_slide_settings(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let preview_presentation = snapshot.content.runtime.preview_presentation().cloned();
    let preview_slide = snapshot.content.runtime.preview_slide().cloned();
    let auto_scope = scope_for_presentation_settings(preview_presentation.as_ref());
    if !app.phase3.slide_settings_scope_explicit {
        app.phase3.slide_settings_scope = auto_scope;
    }
    let scope = app.phase3.slide_settings_scope;
    let active_theme_id = snapshot.content.active_theme_id.clone();
    let base_theme = snapshot
        .content
        .themes
        .iter()
        .find(|theme| theme.id == active_theme_id)
        .cloned()
        .unwrap_or_default();
    let effective_theme = snapshot
        .content
        .slide_settings
        .resolve_theme(&base_theme, scope);
    let style = content::slide_settings::SlideStyle::from_resolved_theme(&effective_theme);
    let active_item_notes = snapshot
        .content
        .selected_service_id
        .as_deref()
        .and_then(|service_id| {
            snapshot
                .content
                .services
                .iter()
                .find(|service| service.id == service_id)
        })
        .and_then(|service| {
            snapshot
                .content
                .selected_item_id
                .as_deref()
                .and_then(|item_id| service.items.iter().find(|item| item.id == item_id))
        })
        .map(|item| item.notes.clone());
    let fields = preview_slide_fields(
        preview_presentation.as_ref(),
        preview_slide.as_ref(),
        active_item_notes.as_deref(),
    );
    let has_override = snapshot
        .content
        .slide_settings
        .has_override(&active_theme_id, scope);
    let preview_label = preview_slide
        .as_ref()
        .map(|slide| slide.name.clone())
        .unwrap_or_else(|| "select a slide to adjust its text, type and background".to_owned());
    let motion = style.lyric_motion.clone().normalized();
    let motion_enabled = motion.enabled();
    let now = app.now();
    let motion_identity = format!(
        "{}:{}:{}:{}:{}:{}",
        preview_slide.as_ref().map(|slide| slide.id.as_str()).unwrap_or(""),
        effective_theme.id,
        scope.as_str(),
        app.phase3.motion_preview_token,
        motion.timing_key(&fields.main),
        fields.main
    );
    let motion_total = if preview_slide.is_some() && motion_enabled {
        u64::from(motion.total_duration_ms(&fields.main))
    } else {
        0
    };
    if app.phase3.motion_preview_key != motion_identity
        || app.phase3.motion_preview_total_ms != motion_total
    {
        app.phase3.motion_preview_key = motion_identity.clone();
        app.phase3.motion_preview_started_ms = now;
        app.phase3.motion_preview_elapsed_ms = 0;
        app.phase3.motion_preview_total_ms = motion_total;
    }
    let motion_elapsed = if motion_total == 0 {
        0
    } else {
        app.phase3
            .motion_preview_elapsed_ms
            .min(now.saturating_sub(app.phase3.motion_preview_started_ms))
            .min(motion_total)
    };
    let preview_effective_background = content::resolve_effective_background(
        preview_slide.as_ref(),
        &effective_theme,
        snapshot.content.runtime.preview_item_background(),
        snapshot.content.runtime.global_background(),
    );
    let preview_video_frame = if preview_effective_background
        .as_ref()
        .is_some_and(|background| background.is_video())
    {
        app.core
            .studio_background_frame(broadcast_core::broadcast::Surface::Preview)
    } else {
        None
    };
    let preview_key = format!(
        "slide-settings:{motion_identity}:{motion_elapsed}:{:x}:{}x{}:{}:{}:{}",
        snapshot.revision,
        480,
        270,
        preview_effective_background
            .as_ref()
            .map(|background| format!("{}:{}", background.source, background.is_pure_media))
            .unwrap_or_default(),
        preview_video_frame
            .as_ref()
            .map(|frame| frame.sequence)
            .unwrap_or(0),
        snapshot.content.runtime.preview_item_background().map(|layer| layer.source.as_str()).unwrap_or("")
    );
    let preview_context = render::RenderContext {
        item_background: snapshot.content.runtime.preview_item_background(),
        global_background: snapshot.content.runtime.global_background(),
        video_frame: preview_video_frame.as_ref().map(|frame| render::VideoFrameView {
            width: frame.width,
            height: frame.height,
            rgba: &frame.rgba,
        }),
    };
    let preview_image = preview_slide.as_ref().and_then(|slide| {
        if motion_total > 0 && motion_elapsed < motion_total {
            app.shell_slide_image_motion(
                preview_key,
                &effective_theme,
                slide,
                480,
                270,
                Some(motion_elapsed),
                preview_context,
            )
            .ok()
        } else {
            app.shell_slide_image(
                preview_key,
                &effective_theme,
                slide,
                480,
                270,
                preview_context,
            )
            .ok()
        }
    });
    let custom_fonts = read_legacy_font_index(&snapshot.metadata)
        .iter()
        .filter_map(|entry| entry.get("family").and_then(Value::as_str).map(ToOwned::to_owned))
        .collect::<Vec<_>>();
    let mut font_options = vec![
        ("Inter".to_owned(), "Inter".to_owned()),
        ("Cinzel".to_owned(), "Cinzel".to_owned()),
        ("Outfit".to_owned(), "Outfit".to_owned()),
        ("Montserrat".to_owned(), "Montserrat".to_owned()),
        ("Playfair Display".to_owned(), "Playfair Display".to_owned()),
    ];
    for family in &custom_fonts {
        if !font_options.iter().any(|(_, value)| value == family) {
            font_options.push((format!("{family} (uploaded)"), family.clone()));
        }
    }
    if !font_options.iter().any(|(_, value)| value == &style.font_family) {
        font_options.push((style.font_family.clone(), style.font_family.clone()));
    }

    let scope_buttons = components::toggle_group(
        SlideSettingsScope::ALL
            .iter()
            .map(|item| {
                components::choice(
                    format!("slide-settings-scope-{}", item.as_str()),
                    item.short_label(),
                    scope == *item,
                    cx.listener(move |this, _, _, cx| {
                        this.phase3.slide_settings_scope = *item;
                        this.phase3.slide_settings_scope_explicit = true;
                        cx.notify();
                    }),
                )
            })
            .collect(),
    );
    let section_default = match scope {
        SlideSettingsScope::Global => None,
        SlideSettingsScope::Bible => Some(108.0),
        SlideSettingsScope::Songs => Some(100.0),
    };
    let scope_description = match scope {
        SlideSettingsScope::Global => {
            "Applies to every slide that does not have its own Bible or song settings.".to_owned()
        }
        _ if has_override => format!(
            "{} keep custom settings on top of \"{}\". Changes here stay off the other sections.",
            scope.label(),
            base_theme.name
        ),
        _ => format!(
            "{} follow the applied theme. Main text defaults to {}px; your first change creates custom settings for them.",
            scope.label(),
            section_default.unwrap_or(100.0) as i32
        ),
    };

    let scope_box = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .w_full()
        .p(px(10.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(t::border()))
        .bg(rgb(t::card_raised()))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .text_color(rgb(t::fg()))
                        .child("Settings for"),
                )
                .when(scope != SlideSettingsScope::Global, |row| {
                    let enabled = has_override;
                    row.child(
                        div()
                            .id("slide-settings-reset")
                            .flex()
                            .items_center()
                            .justify_center()
                            .h(px(24.))
                            .px(px(8.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(t::border()))
                            .text_size(px(t::TEXT_2XS))
                            .font_weight(t::WEIGHT_MEDIUM)
                            .text_color(rgb(if enabled { t::fg() } else { t::muted_fg() }))
                            .when(enabled, |el| {
                                el.cursor_pointer()
                                    .hover(|s| s.bg(rgb(t::accent())))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dispatch_content(ContentAction::ResetSlideSettings { scope });
                                        this.set_ok("Slide settings reset to the active theme.");
                                        cx.notify();
                                    }))
                            })
                            .child("Reset"),
                    )
                }),
        )
        .child(scope_buttons)
        .child(
            div()
                .text_size(px(t::TEXT_2XS))
                .line_height(px(15.))
                .text_color(rgb(t::muted_fg()))
                .child(scope_description),
        );

    // Live preview canvas with safe-area guide overlay.
    let preview_w = 332.0_f32;
    let preview_h = 187.0_f32;
    let mut preview_canvas = div()
        .relative()
        .w_full()
        .h(px(preview_h))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(t::border()))
        .bg(rgb(0x000000))
        .overflow_hidden();
    if let Some(image) = preview_image {
        preview_canvas = preview_canvas.child(
            img(image).absolute().inset_0().w_full().h_full().object_fit(ObjectFit::Contain),
        );
    } else if preview_slide.is_none() {
        preview_canvas = preview_canvas.child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size_full()
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::muted_fg()))
                .child("Select a slide to preview"),
        );
    }
    if app.phase3.show_safe_area_guide && preview_slide.is_some() {
        let margins = style.safe_margins.normalized();
        let left = preview_w * margins.left / 100.0;
        let top = preview_h * margins.top / 100.0;
        let width = (preview_w - left - preview_w * margins.right / 100.0).max(4.0);
        let height = (preview_h - top - preview_h * margins.bottom / 100.0).max(4.0);
        preview_canvas = preview_canvas.child(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .h(px(height))
                .border_1()
                .border_color(rgb(0xd8d8de))
                .child(
                    div()
                        .absolute()
                        .left(px(2.))
                        .top(px(2.))
                        .rounded(px(2.))
                        .bg(rgba(0x000000a6))
                        .px(px(3.))
                        .py(px(1.))
                        .text_size(px(8.))
                        .text_color(rgb(0xffffff))
                        .child("Safe area"),
                ),
        );
    }

    // Sections placement and zone sizes.
    let placement_card = |cx: &mut Context<BroadcastApp>,
                          id: &str,
                          placement: BandPlacement,
                          title: &str,
                          description: &str| {
        let selected = style.band_placement == placement;
        let grouped = placement == BandPlacement::Grouped;
        let skeleton = div()
            .flex()
            .flex_col()
            .w_full()
            .h(px(54.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(0x333844))
            .bg(rgb(0x030406))
            .px(px(8.))
            .py(px(7.))
            .when(grouped, |el| el.justify_center().gap(px(2.)))
            .when(!grouped, |el| el.justify_between().gap(px(3.)))
            .child(
                div()
                    .flex()
                    .justify_center()
                    .w_full()
                    .child(div().w(px(28.)).h(px(3.)).rounded(px(2.)).bg(rgb(0xfcd34d))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(3.))
                    .w_full()
                    .child(div().w(px(62.)).h(px(4.)).rounded(px(2.)).bg(rgb(0xd4d4d8)))
                    .child(div().w(px(84.)).h(px(4.)).rounded(px(2.)).bg(rgb(0xd4d4d8)))
                    .child(div().w(px(70.)).h(px(4.)).rounded(px(2.)).bg(rgb(0xd4d4d8))),
            )
            .child(
                div()
                    .flex()
                    .justify_center()
                    .w_full()
                    .child(div().w(px(22.)).h(px(3.)).rounded(px(2.)).bg(rgb(0xfcd34d))),
            );
        div()
            .id(id.to_owned())
            .flex()
            .flex_col()
            .gap(px(3.))
            .flex_1()
            .min_w_0()
            .p(px(6.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(if selected { t::preview() } else { t::border() }))
            .bg(rgb(if selected { t::accent() } else { t::bg() }))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                merge_slide_patch(
                    this,
                    scope,
                    SlideStyleOverrides {
                        band_placement: Some(placement),
                        ..SlideStyleOverrides::default()
                    },
                );
                cx.notify();
            }))
            .child(skeleton)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(4.))
                    .w_full()
                    .child(
                        div()
                            .text_size(px(t::TEXT_2XS))
                            .font_weight(t::WEIGHT_MEDIUM)
                            .text_color(rgb(t::fg()))
                            .child(title.to_owned()),
                    )
                    .when(selected, |row| {
                        row.child(
                            div()
                                .text_size(px(t::TEXT_2XS))
                                .text_color(rgb(t::preview()))
                                .child("✓"),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(9.))
                    .line_height(px(12.))
                    .text_color(rgb(t::muted_fg()))
                    .child(description.to_owned()),
            )
            .into_any_element()
    };
    let mut sections_children = vec![
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .w_full()
            .child(components::field_label("Section placement"))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .w_full()
                    .child(placement_card(
                        cx,
                        "slide-settings-placement-grouped",
                        BandPlacement::Grouped,
                        "Close to main",
                        "Top & bottom follow the main text.",
                    ))
                    .child(placement_card(
                        cx,
                        "slide-settings-placement-edges",
                        BandPlacement::Edges,
                        "Screen edges",
                        "Current layout: bands stay at the edges.",
                    )),
            )
            .into_any_element(),
    ];
    // Top / Main / Bottom zone rows match Electron's ZoneSizeRow.
    let show_top = style.show_top_band;
    sections_children.push(zone_size_row(
        app,
        cx,
        "slide-settings-top-size",
        "Top",
        style.top_band_size,
        8.0,
        70.0,
        Some(show_top),
        Some(Box::new(move |this, value| {
            merge_slide_patch(
                this,
                scope,
                SlideStyleOverrides {
                    show_top_band: Some(value),
                    ..SlideStyleOverrides::default()
                },
            );
        })),
        scope,
        ZoneSizeField::Top,
    ));
    sections_children.push(zone_size_row(
        app,
        cx,
        "slide-settings-main-size",
        "Main",
        style.main_size,
        24.0,
        200.0,
        None,
        None,
        scope,
        ZoneSizeField::Main,
    ));
    let vertical_align = style.vertical_align;
    sections_children.push(forms::toggle_group_field(
        cx,
        "slide-settings-vertical",
        "Main vertical alignment",
        vec![
            ("Top".to_owned(), VerticalAlign::Top),
            ("Middle".to_owned(), VerticalAlign::Middle),
            ("Bottom".to_owned(), VerticalAlign::Bottom),
        ],
        vertical_align,
        move |this, value| {
            merge_slide_patch(
                this,
                scope,
                SlideStyleOverrides {
                    vertical_align: Some(value),
                    ..SlideStyleOverrides::default()
                },
            );
        },
    ));
    sections_children.push(
        div()
            .text_size(px(t::TEXT_2XS))
            .text_color(rgb(t::muted_fg()))
            .child("Anchor the main text to the top, middle or bottom of its band.")
            .into_any_element(),
    );
    let show_bottom = style.show_bottom_band;
    sections_children.push(zone_size_row(
        app,
        cx,
        "slide-settings-bottom-size",
        "Bottom",
        style.bottom_band_size,
        8.0,
        70.0,
        Some(show_bottom),
        Some(Box::new(move |this, value| {
            merge_slide_patch(
                this,
                scope,
                SlideStyleOverrides {
                    show_bottom_band: Some(value),
                    ..SlideStyleOverrides::default()
                },
            );
        })),
        scope,
        ZoneSizeField::Bottom,
    ));
    let sections_section = setting_section(
        "Sections",
        Some("Choose whether the top and bottom bands hug the screen edges or sit close to the main section."),
        sections_children,
    );

    // Safe area section.
    let margins = style.safe_margins.normalized();
    let default_margins = margins.is_default();
    let safe_section = setting_section(
        "Safe area",
        Some("Keep lyrics and scripture inside the broadcast-safe area. Each margin is a percentage of the frame edge (0–45%)."),
        vec![
            field_row(
                slide_margin_field(app, cx, "slide-settings-safe-left", "Left", margins.left, 3, margins, scope),
                slide_margin_field(app, cx, "slide-settings-safe-right", "Right", margins.right, 1, margins, scope),
            ),
            field_row(
                slide_margin_field(app, cx, "slide-settings-safe-top", "Top", margins.top, 0, margins, scope),
                slide_margin_field(app, cx, "slide-settings-safe-bottom", "Bottom", margins.bottom, 2, margins, scope),
            ),
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .w_full()
                .child(
                    div()
                        .id("slide-settings-safe-reset")
                        .flex()
                        .items_center()
                        .h(px(24.))
                        .px(px(4.))
                        .rounded(px(4.))
                        .text_size(px(t::TEXT_2XS))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .text_color(rgb(if default_margins { t::muted_fg() } else { t::fg() }))
                        .when(!default_margins, |el| {
                            el.cursor_pointer()
                                .hover(|s| s.bg(rgb(t::accent())))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    merge_slide_patch(
                                        this,
                                        scope,
                                        SlideStyleOverrides {
                                            reset_safe_margins: true,
                                            ..SlideStyleOverrides::default()
                                        },
                                    );
                                    cx.notify();
                                }))
                        })
                        .child("Reset margins"),
                )
                .child(meta_text("Default 5% · vertical/horizontal scale"))
                .into_any_element(),
            div()
                .flex()
                .flex_col()
                .w_full()
                .p(px(9.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(t::border()))
                .child(forms::switch_field(
                    cx,
                    "slide-settings-safe-guide",
                    "Show safe area guide",
                    app.phase3.show_safe_area_guide,
                    Some("Preview only. The guide is never drawn on audience outputs."),
                    |this, value| this.phase3.show_safe_area_guide = value,
                ))
                .into_any_element(),
        ],
    );

    // Lyric motion section.
    let effect_options: Vec<(String, LyricMotionEffect)> = LyricMotionEffect::ALL
        .iter()
        .map(|effect| (effect.label().to_owned(), *effect))
        .collect();
    let effect_select = forms::select_field(
        app,
        cx,
        "slide-settings-motion-effect",
        "Effect",
        motion.effect.label().to_owned(),
        effect_options,
        motion.effect,
        move |this, value| {
            let mut next = motion.clone();
            let leaves_carousel = next.effect == LyricMotionEffect::Carousel;
            let enters_carousel = value == LyricMotionEffect::Carousel;
            next.effect = value;
            if enters_carousel || leaves_carousel {
                next.duration_ms = None;
                next.direction = LyricRevealDirection::Start;
                next.after_motion = LyricAfterMotion::None;
                next.amount = LyricMotionAmount::Subtle;
                next.around_opacity = 35.0;
            }
            if value == LyricMotionEffect::None {
                next.after_motion = LyricAfterMotion::None;
                next.duration_ms = None;
            }
            merge_slide_patch(
                this,
                scope,
                SlideStyleOverrides {
                    lyric_motion: Some(next.normalized()),
                    ..SlideStyleOverrides::default()
                },
            );
        },
    );
    let matched_mood = LYRIC_MOTION_MOODS.iter().find(|mood| motion.mood_matches(mood));
    let mood_display = matched_mood
        .map(|mood| mood.label.to_owned())
        .unwrap_or_else(|| "Choose a mood…".to_owned());
    let mood_options: Vec<(String, String)> = LYRIC_MOTION_MOODS
        .iter()
        .map(|mood| (mood.label.to_owned(), mood.id.to_owned()))
        .collect();
    let mood_select = forms::select_field(
        app,
        cx,
        "slide-settings-motion-mood",
        "Mood preset",
        mood_display,
        mood_options,
        matched_mood.map(|mood| mood.id.to_owned()).unwrap_or_default(),
        move |this, value| {
            let Some(mood) = LYRIC_MOTION_MOODS.iter().find(|mood| mood.id == value) else {
                return;
            };
            let mut next = motion.clone();
            next.effect = mood.effect;
            next.duration_ms = Some(mood.duration_ms);
            next.direction = mood.direction;
            next.after_motion = LyricAfterMotion::None;
            next.amount = LyricMotionAmount::Subtle;
            merge_slide_patch(
                this,
                scope,
                SlideStyleOverrides {
                    lyric_motion: Some(next.normalized()),
                    ..SlideStyleOverrides::default()
                },
            );
        },
    );
    let mut motion_children = vec![
        effect_select,
        mood_select,
        div()
            .text_size(px(t::TEXT_2XS))
            .text_color(rgb(t::muted_fg()))
            .child("Quick timing and direction from the motion library.")
            .into_any_element(),
    ];
    if motion.enabled() {
        let base_duration = motion.duration_ms.unwrap_or_else(|| motion.default_duration_ms());
        let effective_duration = motion.duration_ms(&fields.main);
        motion_children.push(forms::slider_field(
            cx,
            "slide-settings-motion-duration",
            "Duration",
            base_duration as f32,
            100.0,
            10_000.0,
            50.0,
            if motion.adaptive && effective_duration != base_duration {
                format!("{:.2}s → {:.2}s", base_duration as f32 / 1000.0, effective_duration as f32 / 1000.0)
            } else {
                format!("{:.2}s", base_duration as f32 / 1000.0)
            },
            290.0,
            move |this, value| {
                let mut next = motion.clone();
                next.duration_ms = Some(value.round() as u32);
                merge_slide_patch(
                    this,
                    scope,
                    SlideStyleOverrides {
                        lyric_motion: Some(next.normalized()),
                        ..SlideStyleOverrides::default()
                    },
                );
            },
        ));
        motion_children.push(
            div()
                .text_size(px(t::TEXT_2XS))
                .line_height(px(15.))
                .text_color(rgb(t::muted_fg()))
                .child("Keep under a second for quick lyric changes; longer reads soften the entrance.")
                .into_any_element(),
        );
        if motion.splits() {
            let direction = motion.direction;
            motion_children.push(forms::toggle_group_field(
                cx,
                "slide-settings-motion-direction",
                "Reveal direction",
                LyricRevealDirection::ALL
                    .iter()
                    .map(|direction| (direction.label().to_owned(), *direction))
                    .collect(),
                direction,
                move |this, value| {
                    let mut next = motion.clone();
                    next.direction = value;
                    merge_slide_patch(
                        this,
                        scope,
                        SlideStyleOverrides {
                            lyric_motion: Some(next.normalized()),
                            ..SlideStyleOverrides::default()
                        },
                    );
                },
            ));
        }
        if motion.supports_after_motion() {
            let after_options: Vec<(String, LyricAfterMotion)> = LyricAfterMotion::ALL
                .iter()
                .map(|after| (after.label().to_owned(), *after))
                .collect();
            let after = motion.after_motion;
            motion_children.push(forms::select_field(
                app,
                cx,
                "slide-settings-motion-after",
                "After motion",
                after.label().to_owned(),
                after_options,
                after,
                move |this, value| {
                    let mut next = motion.clone();
                    next.after_motion = value;
                    merge_slide_patch(
                        this,
                        scope,
                        SlideStyleOverrides {
                            lyric_motion: Some(next.normalized()),
                            ..SlideStyleOverrides::default()
                        },
                    );
                },
            ));
            motion_children.push(
                div()
                    .text_size(px(t::TEXT_2XS))
                    .line_height(px(15.))
                    .text_color(rgb(t::muted_fg()))
                    .child("Slow 8-second drift once the entrance settles.")
                    .into_any_element(),
            );
            if after != LyricAfterMotion::None {
                motion_children.push(forms::toggle_group_field(
                    cx,
                    "slide-settings-motion-amount",
                    "Amount",
                    LyricMotionAmount::ALL
                        .iter()
                        .map(|amount| (amount.label().to_owned(), *amount))
                        .collect(),
                    motion.amount,
                    move |this, value| {
                        let mut next = motion.clone();
                        next.amount = value;
                        merge_slide_patch(
                            this,
                            scope,
                            SlideStyleOverrides {
                                lyric_motion: Some(next.normalized()),
                                ..SlideStyleOverrides::default()
                            },
                        );
                    },
                ));
            }
        }
        if motion.effect == LyricMotionEffect::Carousel {
            motion_children.push(forms::slider_field(
                cx,
                "slide-settings-motion-around",
                "Around opacity",
                motion.around_opacity,
                0.0,
                100.0,
                1.0,
                format!("{:.0}%", motion.around_opacity),
                290.0,
                move |this, value| {
                    let mut next = motion.clone();
                    next.around_opacity = value;
                    merge_slide_patch(
                        this,
                        scope,
                        SlideStyleOverrides {
                            lyric_motion: Some(next.normalized()),
                            ..SlideStyleOverrides::default()
                        },
                    );
                },
            ));
            motion_children.push(
                div()
                    .text_size(px(t::TEXT_2XS))
                    .line_height(px(15.))
                    .text_color(rgb(t::muted_fg()))
                    .child("How strongly the verses above and below show around the live lyric. Carousel rolls the lyric in as one piece and skips after-motion.")
                    .into_any_element(),
            );
        } else {
            let adaptive = motion.adaptive;
            motion_children.push(
                div()
                    .w_full()
                    .child(forms::switch_field(
                        cx,
                        "slide-settings-motion-adaptive",
                        "Shorten dense text",
                        adaptive,
                        Some("Keeps longer lyrics legible by fitting the entrance to the text length."),
                        move |this, value| {
                            let mut next = motion.clone();
                            next.adaptive = value;
                            merge_slide_patch(
                                this,
                                scope,
                                SlideStyleOverrides {
                                    lyric_motion: Some(next.normalized()),
                                    ..SlideStyleOverrides::default()
                                },
                            );
                        },
                    ))
                    .into_any_element(),
            );
        }
        motion_children.push(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .w_full()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(t::TEXT_2XS))
                        .line_height(px(15.))
                        .text_color(rgb(t::muted_fg()))
                        .child("Preview replays above. Motion follows the system reduced-motion setting."),
                )
                .child(
                    div()
                        .flex_none()
                        .child(components::btn(
                            "slide-settings-motion-replay",
                            "▶ Replay",
                            BtnKind::Secondary,
                            cx.listener(|this, _, _, cx| {
                                this.phase3.motion_preview_token = this.phase3.motion_preview_token.wrapping_add(1);
                                cx.notify();
                            }),
                        )),
                )
                .into_any_element(),
        );
    }
    let motion_section = setting_section(
        "Lyric motion",
        Some("Entrance animation when a lyric or scripture slide goes live. Settles to the static slide, with optional slow after-motion."),
        motion_children,
    );

    // Type section.
    let font_family = style.font_family.clone();
    let font_select = forms::select_field(
        app,
        cx,
        "slide-settings-font",
        "Font",
        font_family.clone(),
        font_options,
        font_family,
        move |this, value| {
            merge_slide_patch(
                this,
                scope,
                SlideStyleOverrides {
                    font_family: Some(value),
                    ..SlideStyleOverrides::default()
                },
            );
        },
    );
    let weight_options = vec![
        ("Regular".to_owned(), 400u16),
        ("Semibold".to_owned(), 600u16),
        ("Bold".to_owned(), 700u16),
        ("Extrabold".to_owned(), 800u16),
        ("Black".to_owned(), 900u16),
    ];
    let weight_label = match style.font_weight {
        100..=499 => "Regular",
        500..=599 => "Medium",
        600..=699 => "Semibold",
        700..=799 => "Bold",
        800..=899 => "Extrabold",
        _ => "Black",
    };
    let weight_select = forms::select_field(
        app,
        cx,
        "slide-settings-weight",
        "Weight",
        weight_label.to_owned(),
        weight_options,
        if style.font_weight < 400 { 400 } else { style.font_weight },
        move |this, value| {
            merge_slide_patch(
                this,
                scope,
                SlideStyleOverrides {
                    font_weight: Some(value),
                    bold: Some(value >= 600),
                    ..SlideStyleOverrides::default()
                },
            );
        },
    );
    let transform_options = vec![
        ("As typed".to_owned(), content::slide_settings::TextTransform::None),
        ("UPPERCASE".to_owned(), content::slide_settings::TextTransform::Uppercase),
        ("Capitalise".to_owned(), content::slide_settings::TextTransform::Capitalize),
    ];
    let transform_select = forms::select_field(
        app,
        cx,
        "slide-settings-transform",
        "Case",
        style.text_transform.label().to_owned(),
        transform_options,
        style.text_transform,
        move |this, value| {
            merge_slide_patch(
                this,
                scope,
                SlideStyleOverrides {
                    text_transform: Some(value),
                    ..SlideStyleOverrides::default()
                },
            );
        },
    );
    let align = style.align;
    let align_group = forms::toggle_group_field(
        cx,
        "slide-settings-align",
        "Alignment",
        vec![
            ("Left".to_owned(), HorizontalAlign::Left),
            ("Center".to_owned(), HorizontalAlign::Center),
            ("Right".to_owned(), HorizontalAlign::Right),
        ],
        match align {
            HorizontalAlign::Left | HorizontalAlign::Justify => HorizontalAlign::Left,
            HorizontalAlign::Center => HorizontalAlign::Center,
            HorizontalAlign::Right => HorizontalAlign::Right,
        },
        move |this, value| {
            merge_slide_patch(
                this,
                scope,
                SlideStyleOverrides {
                    align: Some(value),
                    ..SlideStyleOverrides::default()
                },
            );
        },
    );
    let bold_checked = style.bold || style.font_weight >= 600;
    let italic_checked = style.italic;
    let type_section = setting_section(
        "Type",
        None,
        vec![
            div()
                .flex()
                .items_end()
                .gap(px(t::GAP_2))
                .w_full()
                .child(div().flex_1().min_w_0().child(font_select))
                .child(components::btn(
                    "slide-settings-font-upload",
                    "Upload",
                    BtnKind::Secondary,
                    cx.listener(move |this, _, window, cx| {
                        let receiver = cx.prompt_for_paths(PathPromptOptions {
                            files: true,
                            directories: false,
                            multiple: false,
                            prompt: Some("Choose a font (.ttf, .otf, .woff)".into()),
                        });
                        this.font_prompt_task = Some(cx.spawn_in(window, async move |this, cx| {
                            match receiver.await {
                                Ok(Ok(Some(paths))) => {
                                    if let Some(path) = paths.into_iter().next() {
                                        let path_for_gpui = path.clone();
                                        let _ = this.update(cx, |app, cx| {
                                            match app.import_user_font(path) {
                                                Ok(family) => {
                                                    if let Ok(bytes) = std::fs::read(&path_for_gpui) {
                                                        let _ = cx.text_system().add_fonts(vec![
                                                            std::borrow::Cow::Owned(bytes),
                                                        ]);
                                                    }
                                                    merge_slide_patch(
                                                        app,
                                                        scope,
                                                        SlideStyleOverrides {
                                                            font_family: Some(family.clone()),
                                                            ..SlideStyleOverrides::default()
                                                        },
                                                    );
                                                    app.set_ok(format!(
                                                        "Font '{family}' uploaded and applied."
                                                    ));
                                                }
                                                Err(error) => app.set_error(error),
                                            }
                                            cx.notify();
                                        });
                                    }
                                }
                                Ok(Ok(None)) => {}
                                Ok(Err(error)) => {
                                    let _ = this.update(cx, |app, cx| {
                                        app.set_error(format!("Could not open the file picker: {error}"));
                                        cx.notify();
                                    });
                                }
                                Err(error) => {
                                    let _ = this.update(cx, |app, cx| {
                                        app.set_error(format!("Could not open the file picker: {error}"));
                                        cx.notify();
                                    });
                                }
                            }
                        }));
                        cx.notify();
                    }),
                ))
                .into_any_element(),
            field_row(weight_select, transform_select),
            forms::slider_field(
                cx,
                "slide-settings-line-height",
                "Line height",
                style.line_height,
                0.8,
                2.0,
                0.05,
                format!("{:.2}", style.line_height),
                290.0,
                move |this, value| {
                    merge_slide_patch(
                        this,
                        scope,
                        SlideStyleOverrides {
                            line_height: Some((value * 100.0).round() / 100.0),
                            ..SlideStyleOverrides::default()
                        },
                    );
                },
            ),
            div()
                .text_size(px(t::TEXT_2XS))
                .line_height(px(15.))
                .text_color(rgb(t::muted_fg()))
                .child("Vertical spacing between lines of the main text.")
                .into_any_element(),
            align_group,
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .w_full()
                .child(forms::switch_field(
                    cx,
                    "slide-settings-bold",
                    "Bold output font",
                    bold_checked,
                    Some("Renders projected lyrics and scripture in bold weight."),
                    move |this, value| {
                        merge_slide_patch(
                            this,
                            scope,
                            SlideStyleOverrides {
                                font_weight: Some(if value { 800 } else { 400 }),
                                bold: Some(value),
                                ..SlideStyleOverrides::default()
                            },
                        );
                    },
                ))
                .child(forms::switch_field(
                    cx,
                    "slide-settings-italic",
                    "Italic main text",
                    italic_checked,
                    Some("Renders projected lyrics and scripture in italics."),
                    move |this, value| {
                        merge_slide_patch(
                            this,
                            scope,
                            SlideStyleOverrides {
                                italic: Some(value),
                                ..SlideStyleOverrides::default()
                            },
                        );
                    },
                ))
                .into_any_element(),
            field_row(
                forms::color_field(
                    app,
                    cx,
                    "slide-settings-text-color",
                    "Text colour",
                    style.text_color,
                    move |this, color| {
                        merge_slide_patch(
                            this,
                            scope,
                            SlideStyleOverrides {
                                text_color: Some(color),
                                ..SlideStyleOverrides::default()
                            },
                        );
                    },
                ),
                forms::color_field(
                    app,
                    cx,
                    "slide-settings-accent",
                    "Accent colour",
                    style.accent_color,
                    move |this, color| {
                        merge_slide_patch(
                            this,
                            scope,
                            SlideStyleOverrides {
                                accent_color: Some(color),
                                ..SlideStyleOverrides::default()
                            },
                        );
                    },
                ),
            ),
        ],
    );

    // Background section. Mirrors Electron's slide settings selector: the
    // active theme/media-library assets grouped into images and motion loops,
    // plus the theme/empty default. Unsplash URLs inside built-in themes are
    // not listed because they are not part of the operator's media library.
    let mut image_options: Vec<(String, String)> = Vec::new();
    let mut video_options: Vec<(String, String)> = Vec::new();
    for asset in &snapshot.content.media_assets {
        let value = asset.source.clone();
        match asset.kind {
            content::MediaAssetKind::Image => {
                if !image_options.iter().any(|(_, existing)| existing == &value) {
                    image_options.push((asset.name.clone(), value));
                }
            }
            content::MediaAssetKind::Video => {
                if !video_options.iter().any(|(_, existing)| existing == &value) {
                    video_options.push((asset.name.clone(), value));
                }
            }
        }
    }
    for media in &snapshot.content.media {
        let label = media.label.clone();
        let value = media.path.clone();
        match media.kind {
            content::project::MediaKind::Image => {
                if !image_options.iter().any(|(_, existing)| existing == &value) {
                    image_options.push((label, value));
                }
            }
            content::project::MediaKind::Video => {
                if !video_options.iter().any(|(_, existing)| existing == &value) {
                    video_options.push((label, value));
                }
            }
        }
    }
    for entry in read_legacy_media_index(&snapshot.metadata) {
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Media asset")
            .to_owned();
        let path = entry.get("native_path").and_then(Value::as_str).unwrap_or("");
        if path.trim().is_empty() {
            continue;
        }
        let kind = entry.get("kind").and_then(Value::as_str).unwrap_or("image");
        if kind == "video" {
            if !video_options.iter().any(|(_, existing)| existing == path) {
                video_options.push((name, path.to_owned()));
            }
        } else if !image_options.iter().any(|(_, existing)| existing == path) {
            image_options.push((name, path.to_owned()));
        }
    }
    let current_background = match &style.background {
        Some(Background::Image { source, .. }) => source.clone(),
        _ => String::new(),
    };
    let lookup_label = |value: &str| -> Option<String> {
        image_options
            .iter()
            .chain(video_options.iter())
            .find(|(_, path)| path == value)
            .map(|(label, _)| label.clone())
    };
    let mut background_options = vec![(
        if scope == SlideSettingsScope::Global {
            "No background".to_owned()
        } else {
            "Theme default".to_owned()
        },
        "__default__".to_owned(),
    )];
    for (name, path) in &image_options {
        background_options.push((format!("Image · {name}"), path.clone()));
    }
    for (name, path) in &video_options {
        background_options.push((format!("Motion loop · {name}"), path.clone()));
    }
    let (current_bg_value, current_bg_label) = match lookup_label(&current_background) {
        Some(label) => (current_background.clone(), label),
        None => (
            "__default__".to_owned(),
            background_options[0].0.clone(),
        ),
    };
    let background_select = if background_options.len() == 1 {
        forms::select_field(
            app,
            cx,
            "slide-settings-background",
            "Image or video",
            current_bg_label,
            background_options,
            current_bg_value,
            |_, _| {},
        )
    } else {
        forms::select_field(
            app,
            cx,
            "slide-settings-background",
            "Image or video",
            current_bg_label,
            background_options,
            current_bg_value,
            move |this, value| {
                let patch = if value == "__default__" {
                    if scope == SlideSettingsScope::Global {
                        SlideStyleOverrides {
                            background: Some(Background::Solid {
                                color: Color::rgb(10, 10, 10),
                            }),
                            ..SlideStyleOverrides::default()
                        }
                    } else {
                        SlideStyleOverrides {
                            clear_background: true,
                            ..SlideStyleOverrides::default()
                        }
                    }
                } else {
                    SlideStyleOverrides {
                        background: Some(Background::Image {
                            source: value,
                            fit: ImageFit::Cover,
                            overlay: None,
                        }),
                        ..SlideStyleOverrides::default()
                    }
                };
                merge_slide_patch(this, scope, patch);
            },
        )
    };
    let selected_item_title = snapshot
        .content
        .selected_service_id
        .as_deref()
        .and_then(|service_id| {
            snapshot
                .content
                .services
                .iter()
                .find(|service| service.id == service_id)
        })
        .and_then(|service| {
            snapshot
                .content
                .selected_item_id
                .as_deref()
                .and_then(|item_id| service.items.iter().find(|item| item.id == item_id))
        })
        .map(|item| item.title.clone())
        .unwrap_or_else(|| "This item".to_owned());
    let selected_item_background = snapshot
        .content
        .selected_service_id
        .as_deref()
        .and_then(|service_id| {
            snapshot
                .content
                .services
                .iter()
                .find(|service| service.id == service_id)
        })
        .and_then(|service| {
            snapshot
                .content
                .selected_item_id
                .as_deref()
                .and_then(|item_id| service.items.iter().find(|item| item.id == item_id))
        })
        .and_then(|item| item.background.clone());
    let global_background = snapshot.content.runtime.global_background().cloned();
    let mut background_children = vec![background_select];
    // Keep the overlay/blur controls in one list; append active service rows below.
    let mut background_rest: Vec<AnyElement> = vec![
        forms::slider_field(
            cx,
            "slide-settings-scrim",
            "Dark overlay",
            style.scrim_opacity,
            0.0,
            1.0,
            0.05,
            format!("{:.0}%", style.scrim_opacity * 100.0),
            290.0,
            move |this, value| {
                merge_slide_patch(
                    this,
                    scope,
                    SlideStyleOverrides {
                        scrim_opacity: Some(value),
                        ..SlideStyleOverrides::default()
                    },
                );
            },
        ),
        div()
            .text_size(px(t::TEXT_2XS))
            .text_color(rgb(t::muted_fg()))
            .child("Darkens the background so text stays readable.")
            .into_any_element(),
        forms::slider_field(
            cx,
            "slide-settings-blur",
            "Background blur",
            style.blur_amount,
            0.0,
            40.0,
            1.0,
            format!("{:.0}px", style.blur_amount),
            290.0,
            move |this, value| {
                merge_slide_patch(
                    this,
                    scope,
                    SlideStyleOverrides {
                        blur_amount: Some(value),
                        ..SlideStyleOverrides::default()
                    },
                );
            },
        ),
        div()
            .text_size(px(t::TEXT_2XS))
            .text_color(rgb(t::muted_fg()))
            .child("Softens the image or video background behind the text.")
            .into_any_element(),
    ];
    if global_background.is_some() || selected_item_background.is_some() {
        background_rest.push(slide_setting_separator());
        background_rest.push(
            div()
                .text_size(px(t::TEXT_XS))
                .font_weight(t::WEIGHT_MEDIUM)
                .text_color(rgb(t::fg()))
                .child("Active service backgrounds")
                .into_any_element(),
        );
        if let Some(layer) = &global_background {
            let _ = layer;
            background_rest.push(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .w_full()
                    .p(px(8.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(t::border()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(t::TEXT_XS))
                                    .text_color(rgb(t::fg()))
                                    .child("Whole service"),
                            )
                            .child(
                                div()
                                    .text_size(px(t::TEXT_2XS))
                                    .text_color(rgb(t::muted_fg()))
                                    .child("Behind every slide"),
                            ),
                    )
                    .child(components::btn(
                        "slide-settings-clear-global-bg",
                        "Clear",
                        BtnKind::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.dispatch_content(ContentAction::SetGlobalBackground {
                                background: None,
                            });
                            cx.notify();
                        }),
                    ))
                    .into_any_element(),
            );
        }
        if selected_item_background.is_some() {
            background_rest.push(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .w_full()
                    .p(px(8.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(t::border()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .min_w(px(0.))
                            .child(
                                div()
                                    .text_size(px(t::TEXT_XS))
                                    .text_color(rgb(t::fg()))
                                    .child(selected_item_title),
                            )
                            .child(
                                div()
                                    .text_size(px(t::TEXT_2XS))
                                    .text_color(rgb(t::muted_fg()))
                                    .child("Behind this item's slides"),
                            ),
                    )
                    .child(components::btn(
                        "slide-settings-clear-item-bg",
                        "Clear",
                        BtnKind::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.dispatch_content(ContentAction::SetServiceItemBackground {
                                item_id: None,
                                background: None,
                            });
                            cx.notify();
                        }),
                    ))
                    .into_any_element(),
            );
        }
    }
    background_children.extend(background_rest);
    let background_section = setting_section("Background", None, background_children);

    let body = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .w_full()
        .child(scope_box)
        .child(preview_canvas)
        .when(preview_slide.is_some(), |el| {
            el.child(slide_setting_separator())
                .child(sections_section)
                .child(slide_setting_separator())
                .child(safe_section)
                .child(slide_setting_separator())
                .child(motion_section)
                .child(slide_setting_separator())
                .child(type_section)
                .child(slide_setting_separator())
                .child(background_section)
        });

    let header = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_3))
        .px(px(14.))
        .py(px(12.))
        .border_b_1()
        .border_color(rgb(t::border()))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(t::WEIGHT_SEMIBOLD)
                        .text_color(rgb(t::fg()))
                        .child("Slide settings"),
                )
                .child(meta_text(format!("{} · {}", scope.label(), preview_label))),
        )
        .child(button(
            "slide-settings-close",
            "✕",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.phase3.slide_settings_open = false;
                this.phase3.slide_settings_scope_explicit = false;
                cx.notify();
            }),
        ));
    let sheet = div()
        .id("slide-settings-sheet")
        .flex()
        .flex_col()
        .w(px(360.))
        .h_full()
        .bg(rgb(t::card()))
        .border_l_1()
        .border_color(rgb(t::border_strong()))
        .overflow_hidden()
        .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .child(header)
        .child(
            div()
                .id("slide-settings-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(12.))
                .py(px(12.))
                .child(body),
        );
    div()
        .id("slide-settings-overlay")
        .absolute()
        .left(px(0.))
        .top(px(0.))
        .size_full()
        .flex()
        .flex_row()
        .justify_end()
        .bg(rgba(0x000000a6))
        .occlude()
        .on_click(cx.listener(|this, _, _, cx| {
            this.phase3.slide_settings_open = false;
            this.phase3.slide_settings_scope_explicit = false;
            cx.notify();
        }))
        .child(sheet)
        .into_any_element()
}

fn preview_image_is_none(label: &str) -> bool {
    label == "select a slide to adjust its text, type and background"
}

// ---------------------------------------------------------------------------
// Presentation import/export
// ---------------------------------------------------------------------------

fn render_presentation_transfer(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let presentations = snapshot.content.presentations.clone();
    let active_preview = snapshot
        .content
        .runtime
        .preview_state()
        .presentation_id
        .clone()
        .unwrap_or_default();
    let import_path = app.phase3.presentation_import_path.clone();
    let import_field = forms::text_field(
        app,
        cx,
        "presentation-import-path",
        "Import native presentation JSON path",
        &import_path,
        "/path/to/presentation.json",
        |this, value| this.phase3.presentation_import_path = value.to_owned(),
        |_, _, _| Ok(()),
    );

    let export_options = presentations
        .iter()
        .map(|presentation| {
            (
                format!(
                    "{} · {} slide{}",
                    presentation.metadata.title,
                    presentation.slides.len(),
                    if presentation.slides.len() == 1 { "" } else { "s" }
                ),
                presentation.id.clone(),
            )
        })
        .collect::<Vec<_>>();
    let stored_export_id = app.phase3.presentation_export_id.clone();
    let export_id = if presentations
        .iter()
        .any(|presentation| presentation.id == stored_export_id)
    {
        stored_export_id
    } else if presentations
        .iter()
        .any(|presentation| presentation.id == active_preview)
    {
        active_preview
    } else {
        presentations
            .first()
            .map(|presentation| presentation.id.clone())
            .unwrap_or_default()
    };
    let export_display = presentations
        .iter()
        .find(|presentation| presentation.id == export_id)
        .map(|presentation| {
            format!(
                "{} · {} slide{}",
                presentation.metadata.title,
                presentation.slides.len(),
                if presentation.slides.len() == 1 { "" } else { "s" }
            )
        })
        .unwrap_or_else(|| "No presentation".to_owned());
    let export_field = forms::select_field(
        app,
        cx,
        "presentation-export-id",
        "Presentation to export",
        export_display,
        export_options,
        export_id.clone(),
        |this, id| this.phase3.presentation_export_id = id,
    );
    let export_path = app.phase3.presentation_export_path.clone();
    let export_path_field = forms::text_field(
        app,
        cx,
        "presentation-export-path",
        "Export destination path",
        &export_path,
        "/path/to/presentation.json",
        |this, value| this.phase3.presentation_export_path = value.to_owned(),
        |_, _, _| Ok(()),
    );

    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_4))
        .w_full()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(t::GAP_2))
                .w_full()
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .child("Import presentation"),
                )
                .child(import_field)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(t::GAP_2))
                        .child(button(
                            "presentation-import",
                            "Import JSON",
                            BtnKind::Secondary,
                            cx.listener(|this, _, _, cx| {
                                let path = this.phase3.presentation_import_path.trim().to_owned();
                                if path.is_empty() {
                                    this.set_warning("Enter a presentation JSON path.");
                                    cx.notify();
                                    return;
                                }
                                this.dispatch_content(ContentAction::ImportPresentationFromPath {
                                    path,
                                });
                                this.set_ok("Presentation import requested.");
                                cx.notify();
                            }),
                        ))
                        .child(meta_text(
                            "Imports a live-psalm presentation JSON document into the library and opens it in Preview.",
                        )),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(t::GAP_2))
                .w_full()
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .child("Export presentation"),
                )
                .child(export_field)
                .child(export_path_field)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(t::GAP_2))
                        .child(button(
                            "presentation-export",
                            "Export JSON",
                            BtnKind::Secondary,
                            cx.listener(|this, _, _, cx| {
                                let path = this.phase3.presentation_export_path.trim().to_owned();
                                if path.is_empty() {
                                    this.set_warning("Enter an export destination path.");
                                    cx.notify();
                                    return;
                                }
                                let selected = this.phase3.presentation_export_id.clone();
                                let id = if selected.is_empty() {
                                    this.services
                                        .as_ref()
                                        .and_then(|services| {
                                            services
                                                .snapshot()
                                                .content
                                                .runtime
                                                .preview_state()
                                                .presentation_id
                                                .clone()
                                        })
                                        .or_else(|| {
                                            this.services.as_ref().and_then(|services| {
                                                services
                                                    .snapshot()
                                                    .content
                                                    .presentations
                                                    .first()
                                                    .map(|presentation| {
                                                        presentation.id.clone()
                                                    })
                                            })
                                        })
                                        .unwrap_or_default()
                                } else {
                                    selected
                                };
                                if id.is_empty() {
                                    this.set_warning("There is no presentation to export.");
                                    cx.notify();
                                    return;
                                }
                                this.dispatch_content(ContentAction::ExportPresentationToPath {
                                    id,
                                    path,
                                });
                                this.set_ok("Presentation export requested.");
                                cx.notify();
                            }),
                        ))
                        .child(meta_text(
                            "Writes a portable native presentation JSON file including slides and elements.",
                        )),
                ),
        );

    modal_overlay(
        app,
        cx,
        "presentation-transfer",
        "Presentation import / export",
        "Move native presentation documents between libraries and machines.",
        640.0,
        |app| app.phase3.presentation_transfer_open = false,
        body,
        None,
    )
}

// ---------------------------------------------------------------------------
// Presentation editor (basic Phase 3 object/slide workflow)
// ---------------------------------------------------------------------------

fn render_presentation_editor(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    crate::ui::presentation_editor::render(app, cx, snapshot)
}

fn build_outline_presentation(title: &str, speaker: &str, outline: &str) -> Result<Presentation, String> {
    if title.trim().is_empty() {
        return Err("Enter a sermon title.".to_owned());
    }
    let mut presentation = Presentation::new(title.trim());
    presentation.id = content::presentation::new_id("pres");
    presentation.metadata.author = speaker.trim().to_owned();
    presentation.theme_id = "theme-modern-worship".to_owned();
    let mut slides = Vec::new();
    let mut slide_index = 0usize;
    for raw_line in outline.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let (heading, body) = raw_line
            .split_once('|')
            .or_else(|| raw_line.split_once(':'))
            .map(|(heading, body)| (heading.trim(), body.trim()))
            .unwrap_or((raw_line, ""));
        let mut slide = PresentationSlide::new(if heading.is_empty() {
            format!("Point {}", slide_index + 1)
        } else {
            heading.to_owned()
        });
        slide.id = content::presentation::new_id("slide");
        slide.background = Background::Solid {
            color: Color::rgb(11, 17, 32),
        };
        let mut title_style = TextStyle::for_theme("Inter", 54.0, Color::WHITE);
        title_style.bold = true;
        title_style.align = HorizontalAlign::Center;
        let mut heading_element = Element::text(
            if heading.is_empty() {
                format!("Point {}", slide_index + 1)
            } else {
                heading.to_owned()
            },
            Bounds::new(120.0, 60.0, 1680.0, 130.0),
            title_style,
        );
        heading_element.id = content::presentation::new_id("el");
        slide.elements.push(heading_element);
        let body_text = if body.is_empty() {
            raw_line.to_owned()
        } else {
            body.to_owned()
        };
        let mut body_style = TextStyle::for_theme("Inter", 70.0, Color::WHITE);
        body_style.align = HorizontalAlign::Center;
        body_style.vertical_align = VerticalAlign::Middle;
        let mut body_element = Element::text(
            body_text,
            Bounds::new(140.0, 260.0, 1640.0, 640.0),
            body_style,
        );
        body_element.id = content::presentation::new_id("el");
        slide.elements.push(body_element);
        slides.push(slide);
        slide_index += 1;
    }
    if slides.is_empty() {
        return Err("Enter at least one outline line (one point per line).".to_owned());
    }
    presentation.slides = slides;
    presentation.validate().map_err(|error| error.to_string())?;
    Ok(presentation)
}

fn render_sermon(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let title = app.phase3.sermon_title.clone();
    let speaker = app.phase3.sermon_speaker.clone();
    let outline = app.phase3.sermon_outline.clone();
    let add_to_service = app.phase3.sermon_add_to_service;
    let theme_id_exists = snapshot
        .content
        .themes
        .iter()
        .any(|theme| theme.id == "theme-modern-worship");
    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(field_row(
            forms::text_field(
                app,
                cx,
                "sermon-title",
                "Sermon title",
                &title,
                "Walking in Grace",
                |this, value| this.phase3.sermon_title = value.to_owned(),
                |_, _, _| Ok(()),
            ),
            forms::text_field(
                app,
                cx,
                "sermon-speaker",
                "Speaker",
                &speaker,
                "Pastor",
                |this, value| this.phase3.sermon_speaker = value.to_owned(),
                |_, _, _| Ok(()),
            ),
        ))
        .child(forms::textarea_field(
            app,
            cx,
            "sermon-outline",
            "Outline (one point per line; use Heading | supporting text)",
            &outline,
            "Introduction | Grace welcomes us\nPoint 1 | Grace saves us\nApplication | Live in grace",
            |this, value| this.phase3.sermon_outline = value.to_owned(),
            |_, _, _| Ok(()),
        ))
        .child(forms::switch_field(
            cx,
            "sermon-add-service",
            "Add generated slides to the current service",
            add_to_service,
            None,
            |this, value| this.phase3.sermon_add_to_service = value,
        ))
        .when(!theme_id_exists, |el| {
            el.child(meta_text(
                "The active library has no active theme record; the generated deck will reference the first available theme on next save.",
            ))
        });
    let fallback_theme = snapshot.content.themes.first().map(|theme| theme.id.clone());
    let footer = div()
        .child(button(
            "sermon-generate",
            "Generate slides",
            BtnKind::Primary,
            cx.listener(move |this, _, _, cx| {
                let title = this.phase3.sermon_title.clone();
                let speaker = this.phase3.sermon_speaker.clone();
                let outline = this.phase3.sermon_outline.clone();
                let add_to_service = this.phase3.sermon_add_to_service;
                match build_outline_presentation(&title, &speaker, &outline) {
                    Ok(mut presentation) => {
                        if !presentation_theme_exists(&presentation.theme_id, this) {
                            if let Some(theme_id) = fallback_theme.clone() {
                                presentation.theme_id = theme_id;
                            }
                        }
                        match serde_json::to_string(&presentation) {
                            Ok(json) => {
                                let presentation_id = presentation.id.clone();
                                this.dispatch_content(ContentAction::ImportPresentationJson { json });
                                if add_to_service {
                                    this.dispatch_content(ContentAction::AddPresentationToService {
                                        presentation_id,
                                        after_item_id: None,
                                    });
                                }
                                this.phase3.sermon_open = false;
                                this.phase3.sermon_title.clear();
                                this.phase3.sermon_speaker.clear();
                                this.phase3.sermon_outline.clear();
                                this.set_ok("Sermon slides generated and opened in Preview.");
                            }
                            Err(error) => this.set_error(error.to_string()),
                        }
                    }
                    Err(error) => this.set_error(error),
                }
                cx.notify();
            }),
        ))
        .into_any_element();
    modal_overlay(
        app,
        cx,
        "sermon",
        "Sermon outline",
        "Turn an outline into slide-per-point presentation slides.",
        600.0,
        |app| app.phase3.sermon_open = false,
        body,
        Some(footer),
    )
}

fn presentation_theme_exists(theme_id: &str, app: &BroadcastApp) -> bool {
    app.services
        .as_ref()
        .is_some_and(|services| services.content().themes.iter().any(|theme| theme.id == theme_id))
}
