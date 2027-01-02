//! Restored Bible tab aligned with the original Live Psalms library workflow.
//!
//! The tab owns scripture search, the `Import` modal, Primary/Parallel version
//! rows, the manifest-driven version picker and the inline three-level
//! book/chapter/verse browser. All durable mutations still flow through typed
//! [`ContentAction`] commands; only transient browse/view state lives here.

use std::collections::BTreeMap;

use app_commands::{AppCommand, ContentAction};
use app_state::AppSnapshot;
use content::bible::{
    BibleVerse, CANONICAL_BOOKS, NEW_TESTAMENT_BOOKS, OLD_TESTAMENT_BOOKS, chapter_count,
    is_new_testament_book,
};
use content::bible_language::{
    BibleLanguageGroup, bible_language_group, localized_book_name,
};
use content::{
    BibleCatalogStatus, ContentBibleReadModel, ContentReadModel,
};
use gpui::{
    Anchor, AnyElement, Context, PathPromptOptions, SharedString, anchored, deferred, div, point,
    prelude::*, px, rgb, rgba,
};

use crate::app::BroadcastApp;
use crate::ui::components::{self, BtnKind};
use crate::ui::forms;
use crate::ui::phase3::{self, Phase3State};
use crate::ui::shell::LibraryTab;
use crate::ui::theme as t;

pub const BIBLE_RECENT_KEY: &str = "live_psalms_recent_bibles_v1";
pub const BIBLE_FAVORITE_KEY: &str = "live_psalms_favorite_bibles_v1";
const DEFAULT_FAVORITES: [&str; 3] = [
    "bible-eng-nkjv",
    "bible-eng-kjv",
    "bible-swahili-suv",
];

/// Target of the version picker modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BibleVersionMode {
    Primary,
    Parallel,
}

impl BibleVersionMode {
    pub const fn title(self) -> &'static str {
        match self {
            Self::Primary => "Select Bible version",
            Self::Parallel => "Select parallel version",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Primary => "Sets the version used for readings and search.",
            Self::Parallel => "Choose the version shown alongside the primary reading.",
        }
    }
}

/// Inline Bible browser navigation level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BibleBrowserView {
    Books,
    Chapters,
    Verses,
}

/// Testament filter shown in the book grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BibleTestament {
    Old,
    New,
    All,
}

impl BibleTestament {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Old => "Old Testament",
            Self::New => "New Testament",
            Self::All => "All books",
        }
    }

    pub fn books(self) -> &'static [&'static str] {
        match self {
            Self::Old => &OLD_TESTAMENT_BOOKS,
            Self::New => &NEW_TESTAMENT_BOOKS,
            Self::All => &CANONICAL_BOOKS,
        }
    }
}

/// Transient state of the inline book/chapter/verse browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BibleBrowserState {
    pub testament: BibleTestament,
    pub view: BibleBrowserView,
    pub book: String,
    pub chapter: u16,
    pub selected_verse: Option<u16>,
    pub loading_chapter: Option<u16>,
    pub loading_until_ms: u64,
    pub notice: Option<String>,
    pub notice_until_ms: u64,
    pub initialized: bool,
}

impl Default for BibleBrowserState {
    fn default() -> Self {
        Self {
            testament: BibleTestament::Old,
            view: BibleBrowserView::Books,
            book: "Genesis".to_owned(),
            chapter: 1,
            selected_verse: None,
            loading_chapter: None,
            loading_until_ms: 0,
            notice: None,
            notice_until_ms: 0,
            initialized: false,
        }
    }
}

impl BibleBrowserState {
    pub fn initialize_from_bible(&mut self, bible: &ContentBibleReadModel) {
        if self.initialized {
            return;
        }
        if let Some(book) = bible.books.first() {
            // Prefer the currently selected passage when it exists in the
            // active translation; otherwise start at Genesis 1 like the
            // original browser default.
            let selected = bible
                .selected_book
                .clone()
                .filter(|name| bible.books.iter().any(|book| book.eq_ignore_ascii_case(name)));
            self.book = selected.unwrap_or_else(|| book.clone());
            self.chapter = bible.selected_chapter.unwrap_or(1).max(1);
        } else {
            self.book = "Genesis".to_owned();
            self.chapter = 1;
        }
        self.testament = if is_new_testament_book(&self.book) {
            BibleTestament::New
        } else {
            BibleTestament::Old
        };
        self.view = BibleBrowserView::Books;
        self.initialized = true;
    }

    pub fn reset_to_book(&mut self, book: &str, chapter: u16) {
        let normalized = CANONICAL_BOOKS
            .iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(book.trim()))
            .map_or(book, |candidate| *candidate);
        self.book = normalized.to_owned();
        self.chapter = chapter.max(1);
        self.selected_verse = None;
        self.testament = if is_new_testament_book(&self.book) {
            BibleTestament::New
        } else {
            BibleTestament::Old
        };
        self.view = BibleBrowserView::Chapters;
        self.loading_chapter = None;
        self.notice = None;
        self.initialized = true;
    }
}

/// Load persisted recent/favourite version ids from application metadata.
pub fn load_bible_preferences(state: &mut Phase3State, metadata: &BTreeMap<String, String>) {
    let parse_list = |key: &str, fallback: Vec<String>| -> Vec<String> {
        metadata
            .get(key)
            .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
            .filter(|values| !values.is_empty())
            .unwrap_or(fallback)
    };
    state.bible_favorite_ids = parse_list(
        BIBLE_FAVORITE_KEY,
        DEFAULT_FAVORITES.iter().map(|id| (*id).to_owned()).collect(),
    );
    state.bible_recent_ids = parse_list(BIBLE_RECENT_KEY, Vec::new());
}

fn persist_bible_preferences(app: &mut BroadcastApp) {
    let favorites = serde_json::to_string(&app.phase3.bible_favorite_ids).unwrap_or_default();
    let recent = serde_json::to_string(&app.phase3.bible_recent_ids).unwrap_or_default();
    app.dispatch_command(AppCommand::SetMetadata {
        key: BIBLE_FAVORITE_KEY.to_owned(),
        value: favorites,
    });
    app.dispatch_command(AppCommand::SetMetadata {
        key: BIBLE_RECENT_KEY.to_owned(),
        value: recent,
    });
}

/// Clear expired transient browser and notice state. Called from the app tick.
pub fn tick_bible_ui(state: &mut Phase3State, now_ms: u64) -> bool {
    let mut dirty = false;
    let browser = &mut state.bible_browser;
    if browser.notice.is_some() && now_ms >= browser.notice_until_ms {
        browser.notice = None;
        browser.notice_until_ms = 0;
        dirty = true;
    }
    if browser.loading_chapter.is_some() && now_ms >= browser.loading_until_ms {
        browser.loading_chapter = None;
        browser.loading_until_ms = 0;
        dirty = true;
    }
    dirty
}

fn meta_text(text: impl Into<SharedString>) -> AnyElement {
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

fn body_text(text: impl Into<SharedString>) -> AnyElement {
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

fn mini_btn(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    kind: BtnKind,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    let base = div()
        .id(id.into())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(24.))
        .px(px(7.))
        .rounded(px(4.))
        .text_size(px(t::TEXT_XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .cursor_pointer()
        .child(label);
    let styled = match kind {
        BtnKind::Primary => base
            .bg(rgb(t::primary()))
            .text_color(rgb(t::primary_fg()))
            .hover(|s| s.bg(rgb(t::primary_hover()))),
        BtnKind::Secondary => base
            .bg(rgb(t::card_raised()))
            .text_color(rgb(t::fg()))
            .border_1()
            .border_color(rgb(t::border_strong()))
            .hover(|s| s.bg(rgb(t::accent()))),
        BtnKind::Ghost => base
            .bg(rgba(0x00000000))
            .text_color(rgb(t::muted_fg()))
            .hover(|s| s.bg(rgb(t::accent())).text_color(rgb(t::fg()))),
        BtnKind::Live => base
            .bg(rgb(t::live()))
            .text_color(rgb(0xffffff))
            .hover(|s| s.bg(rgb(t::live_hover()))),
    };
    styled.on_click(on_click).into_any_element()
}

fn compact_choice(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    selected: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    let base = div()
        .id(id.into())
        .flex()
        .flex_1()
        .min_w(px(0.))
        .items_center()
        .justify_center()
        .h(px(24.))
        .px(px(6.))
        .rounded(px(4.))
        .text_size(px(9.))
        .font_weight(t::WEIGHT_MEDIUM)
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .cursor_pointer()
        .child(label);
    let styled = if selected {
        base.bg(rgb(t::accent())).text_color(rgb(t::fg()))
    } else {
        base.text_color(rgb(t::muted_fg()))
            .hover(|s| s.bg(rgb(t::accent_hover())).text_color(rgb(t::fg())))
    };
    styled.on_click(on_click).into_any_element()
}

fn compact_toggle_row(children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .w_full()
        .p(px(2.))
        .rounded(px(4.))
        .bg(rgb(t::card_raised()))
        .border_1()
        .border_color(rgb(t::border()))
        .children(children)
        .into_any_element()
}

/// One resolved version entry for the picker and compact selectors.
#[derive(Clone, Debug)]
struct VersionEntry {
    id: String,
    name: String,
    abbreviation: String,
    category: BibleLanguageGroup,
    source_type: &'static str,
    installed: bool,
    bundled_available: bool,
    catalog_status: Option<BibleCatalogStatus>,
    license_name: String,
    attribution: String,
    redistributable: Option<bool>,
    complete: bool,
}

impl VersionEntry {
    fn selectable(&self) -> bool {
        self.installed || self.bundled_available
    }

    fn status_label(&self) -> String {
        match (self.installed, self.catalog_status) {
            (true, Some(BibleCatalogStatus::LocalOnly)) => "Offline · Licensed".to_owned(),
            (true, _) => self.source_type.to_owned(),
            (false, Some(BibleCatalogStatus::Bundled)) => "Offline · Bundled".to_owned(),
            (false, Some(BibleCatalogStatus::LocalOnly)) => "Offline · Local-only".to_owned(),
            (false, None) => self.source_type.to_owned(),
        }
    }

    fn license_hint(&self) -> String {
        let canon = if self.installed && !self.complete {
            " · partial canon"
        } else {
            ""
        };
        if !self.installed && !self.bundled_available {
            format!(
                "Local-only catalogue entry · {} · import a licensed copy to use this version.",
                self.license_name
            )
        } else if self.bundled_available && !self.installed {
            format!("Bundled verified text · {} · will install when selected.", self.license_name)
        } else if self.redistributable == Some(false) {
            format!("{} · export blocked by licence metadata{canon}.", self.license_name)
        } else if self.redistributable == Some(true) {
            format!("{} · export allowed{canon}.", self.license_name)
        } else {
            format!("{}{canon}", self.license_name)
        }
    }
}

fn build_version_entries(bible: &ContentBibleReadModel) -> Vec<VersionEntry> {
    let mut entries: Vec<VersionEntry> = Vec::new();
    let installed: std::collections::BTreeMap<&str, &content::BibleTranslationSummary> = bible
        .translations
        .iter()
        .map(|translation| (translation.id.as_str(), translation))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    for catalog in &bible.catalog {
        let summary = installed.get(catalog.id.as_str());
        let category =
            bible_language_group(&catalog.name, &catalog.abbreviation, &catalog.id);
        entries.push(VersionEntry {
            id: catalog.id.clone(),
            name: catalog.name.clone(),
            abbreviation: catalog.abbreviation.clone(),
            category,
            source_type: "Offline",
            installed: summary.is_some(),
            bundled_available: catalog.bundled(),
            catalog_status: Some(catalog.status),
            license_name: summary
                .map(|value| value.license_name.clone())
                .unwrap_or_else(|| catalog.license.name.clone()),
            attribution: summary
                .map(|value| value.attribution.clone())
                .unwrap_or_else(|| catalog.license.attribution.clone()),
            redistributable: Some(
                summary
                    .map(|value| value.redistributable)
                    .unwrap_or_else(|| catalog.redistributable()),
            ),
            complete: summary
                .map(|value| value.complete)
                .unwrap_or(false),
        });
        seen.insert(catalog.id.clone());
    }
    // Installed translations not in the 14-entry manifest: extra bundled
    // public-domain texts are Offline; anything else is a local Custom import.
    for summary in &bible.translations {
        if !seen.insert(summary.id.clone()) {
            continue;
        }
        let category =
            bible_language_group(&summary.name, &summary.abbreviation, &summary.id);
        let bundled = summary.bundled;
        entries.push(VersionEntry {
            id: summary.id.clone(),
            name: summary.name.clone(),
            abbreviation: summary.abbreviation.clone(),
            category,
            source_type: if bundled { "Offline" } else { "Custom" },
            installed: true,
            bundled_available: bundled,
            catalog_status: None,
            license_name: summary.license_name.clone(),
            attribution: summary.attribution.clone(),
            redistributable: Some(summary.redistributable),
            complete: summary.complete,
        });
    }
    entries
}

fn open_version_modal(
    app: &mut BroadcastApp,
    mode: BibleVersionMode,
    bible: &ContentBibleReadModel,
) {
    app.phase3.close_all();
    app.edit = None;
    app.open_select = None;
    let pending = match mode {
        BibleVersionMode::Primary => bible
            .active_translation_id
            .clone()
            .unwrap_or_default(),
        BibleVersionMode::Parallel => bible
            .parallel_translation_id
            .clone()
            .unwrap_or_default(),
    };
    app.phase3.bible_version_query.clear();
    app.phase3.bible_version_filter = "ALL".to_owned();
    app.phase3.bible_version_pending = pending;
    app.phase3.bible_version_modal = Some(mode);
}

fn record_recent_bible(app: &mut BroadcastApp, id: &str) {
    app.phase3.bible_recent_ids.retain(|existing| existing != id);
    app.phase3.bible_recent_ids.insert(0, id.to_owned());
    app.phase3.bible_recent_ids.truncate(6);
    persist_bible_preferences(app);
}

/// Apply a chosen version to the primary or parallel slot, installing bundled
/// texts when needed and refusing uninstalled local-only catalogue entries.
fn apply_version_pick(
    app: &mut BroadcastApp,
    mode: BibleVersionMode,
    id: &str,
    entry: &VersionEntry,
    bible: &ContentBibleReadModel,
) {
    if !entry.selectable() {
        app.set_warning(format!(
            "{} is a local-only catalogue entry. Import a licensed copy before selecting it.",
            entry.name
        ));
        return;
    }
    if !entry.installed {
        app.dispatch_content(ContentAction::InstallBundledBibleTranslation {
            id: id.to_owned(),
        });
    }
    match mode {
        BibleVersionMode::Primary => {
            app.dispatch_content(ContentAction::SelectBibleTranslation {
                id: id.to_owned(),
            });
        }
        BibleVersionMode::Parallel => {
            let is_active = bible.active_translation_id.as_deref() == Some(id);
            if is_active {
                app.dispatch_content(ContentAction::ClearBibleParallel);
            } else if bible.parallel_enabled {
                app.dispatch_content(ContentAction::SetBibleParallel {
                    enabled: true,
                    translation_id: Some(id.to_owned()),
                });
            } else {
                app.dispatch_content(ContentAction::SetBibleParallel {
                    enabled: false,
                    translation_id: Some(id.to_owned()),
                });
            }
        }
    }
    record_recent_bible(app, id);
    app.phase3.close_all();
    app.edit = None;
    app.open_select = None;
}

fn pick_primary_version(
    app: &mut BroadcastApp,
    id: &str,
    bible: &ContentBibleReadModel,
) {
    let entries = build_version_entries(bible);
    let Some(entry) = entries.iter().find(|entry| entry.id == id) else {
        return;
    };
    apply_version_pick(app, BibleVersionMode::Primary, id, entry, bible);
}

fn select_parallel_version(
    app: &mut BroadcastApp,
    id: Option<&str>,
    bible: &ContentBibleReadModel,
) {
    let Some(id) = id else {
        app.dispatch_content(ContentAction::ClearBibleParallel);
        return;
    };
    if bible.active_translation_id.as_deref() == Some(id) {
        app.dispatch_content(ContentAction::ClearBibleParallel);
        return;
    }
    if bible.parallel_enabled {
        app.dispatch_content(ContentAction::SetBibleParallel {
            enabled: true,
            translation_id: Some(id.to_owned()),
        });
    } else {
        app.dispatch_content(ContentAction::SetBibleParallel {
            enabled: false,
            translation_id: Some(id.to_owned()),
        });
    }
}

fn localized_book(bible: &ContentBibleReadModel, book: &str) -> String {
    localized_book_name(
        book,
        bible.active_translation_id.as_deref().unwrap_or(""),
        &bible.active_name,
        &bible.active_abbreviation,
    )
}

fn format_hit_reference(bible: &ContentBibleReadModel, hit: &content::BibleSearchHit) -> String {
    format!(
        "{} {}:{}",
        localized_book(bible, &hit.book),
        hit.chapter,
        hit.verse
    )
}

fn open_import_modal(app: &mut BroadcastApp) {
    app.phase3.close_all();
    app.edit = None;
    app.open_select = None;
    app.phase3.bible_import_name.clear();
    app.phase3.bible_import_abbr.clear();
    app.phase3.bible_import_path.clear();
    app.phase3.bible_import_open = true;
}

/// Render the Bible library tab.
pub fn render_bible_library(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    content: &ContentReadModel,
) -> AnyElement {
    let bible = &content.bible;
    app.phase3
        .bible_browser
        .initialize_from_bible(bible);
    // Clear the verse-loading indicator once the requested chapter arrives.
    if let Some(loading) = app.phase3.bible_browser.loading_chapter
        && app.phase3.bible_browser.book.eq_ignore_ascii_case(
            bible.selected_book.as_deref().unwrap_or(""),
        )
        && bible.selected_chapter == Some(loading)
    {
        app.phase3.bible_browser.loading_chapter = None;
        app.phase3.bible_browser.loading_until_ms = 0;
    }

    let query = bible.search_query.clone();
    let import_button = div()
        .id("bible-import-open")
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(32.))
        .px(px(12.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .bg(rgb(t::card_raised()))
        .text_size(px(t::TEXT_XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .text_color(rgb(t::fg()))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(t::accent())))
        .on_click(cx.listener(|this, _, _, cx| {
            open_import_modal(this);
            cx.notify();
        }))
        .child("Import");
    let top_row = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .px(px(10.))
        .py(px(8.))
        .border_b_1()
        .border_color(rgb(t::border()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(forms::bare_text_field(
                    app,
                    cx,
                    "bible-search",
                    &query,
                    "Search scripture",
                    |this, value| {
                        this.dispatch_content(ContentAction::SetBibleSearch {
                            query: value.to_owned(),
                        });
                    },
                    |_, _, _| Ok(()),
                )),
        )
        .when(!query.trim().is_empty(), |row| {
            row.child(mini_btn(
                "bible-search-clear",
                "✕",
                BtnKind::Ghost,
                cx.listener(|this, _, _, cx| {
                    if this
                        .edit
                        .as_ref()
                        .is_some_and(|edit| edit.id == "bible-search")
                    {
                        this.edit = None;
                    }
                    this.dispatch_content(ContentAction::SetBibleSearch {
                        query: String::new(),
                    });
                    cx.notify();
                }),
            ))
        })
        .child(import_button);

    let body = if !query.trim().is_empty() {
        render_search_results(app, cx, bible)
    } else {
        render_browse_controls(app, cx, bible)
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(top_row)
        .child(body)
        .into_any_element()
}

fn render_search_results(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    bible: &ContentBibleReadModel,
) -> AnyElement {
    let count = bible.search_hits.len();
    let mut list = div()
        .id("bible-search-results")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_none()
                .px(px(10.))
                .py(px(5.))
                .text_size(px(t::TEXT_2XS))
                .font_weight(t::WEIGHT_SEMIBOLD)
                .text_color(rgb(t::muted_fg()))
                .child(format!(
                    "{count} match{}",
                    if count == 1 { "" } else { "es" }
                )),
        );
    if bible.search_hits.is_empty() {
        list = list.child(
            div()
                .px(px(8.))
                .py(px(10.))
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::muted_fg()))
                .child("No verses match this search."),
        );
        return list.into_any_element();
    }
    for hit in &bible.search_hits {
        let book = hit.book.clone();
        let chapter = hit.chapter;
        let verse = hit.verse;
        let reference = format_hit_reference(bible, hit);
        let menu_key = format!("bible-hit:{}:{}:{}", book, chapter, verse);
        let menu_open = app.phase3.bible_hit_menu.as_deref() == Some(menu_key.as_str());
        let preview_book = book.clone();
        let live_book = book.clone();
        let append_book = book.clone();
        let row = div()
            .id(format!("bible-hit-row-{book}-{chapter}-{verse}"))
            .flex()
            .flex_row()
            .items_start()
            .gap(px(4.))
            .w_full()
            .px(px(8.))
            .py(px(6.))
            .border_t_1()
            .border_color(rgb(t::border()))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(t::accent_hover())))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.phase3.bible_hit_menu = None;
                this.dispatch_content(ContentAction::PreviewBibleVerse {
                    book: preview_book.clone(),
                    chapter,
                    verse,
                });
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .flex_1()
                    .min_w_0()
                    .child(body_text(reference.clone()))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .line_clamp(2)
                            .text_size(px(t::TEXT_2XS))
                            .text_color(rgb(t::muted_fg()))
                            .child(hit.text.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(1.))
                    .child(mini_btn(
                        format!("bible-hit-live-{book}-{chapter}-{verse}"),
                        "Take live",
                        BtnKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.dispatch_content(ContentAction::TakeBibleVerseLive {
                                book: live_book.clone(),
                                chapter,
                                verse,
                            });
                            cx.notify();
                        }),
                    ))
                    .child(mini_btn(
                        format!("bible-hit-menu-{book}-{chapter}-{verse}"),
                        "⋯",
                        BtnKind::Ghost,
                        cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                            cx.stop_propagation();
                            if this.phase3.bible_hit_menu.as_deref()
                                == Some(menu_key.as_str())
                            {
                                this.phase3.bible_hit_menu = None;
                                this.phase3.row_menu_position = None;
                            } else {
                                let position = event.position();
                                this.phase3.bible_hit_menu = Some(menu_key.clone());
                                this.phase3.row_menu_position =
                                    Some((f32::from(position.x), f32::from(position.y)));
                            }
                            cx.notify();
                        }),
                    )),
            );
        if menu_open {
            let (x, y) = app.phase3.row_menu_position.unwrap_or((320.0, 180.0));
            list = list.child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .position(point(px((x - 150.0).max(8.0)), px(y + 6.0)))
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .w(px(170.))
                                .p(px(4.))
                                .rounded(px(4.))
                                .bg(rgb(t::card_raised()))
                                .border_1()
                                .border_color(rgb(t::border_strong()))
                                .occlude()
                                .child(mini_btn(
                                    format!("bible-hit-append-{book}-{chapter}-{verse}"),
                                    "Append to current item",
                                    BtnKind::Ghost,
                                    cx.listener(move |this, _, _, cx| {
                                        this.phase3.bible_hit_menu = None;
                                        this.phase3.row_menu_position = None;
                                        this.dispatch_content(ContentAction::AppendBibleVerseToActiveItem {
                                            book: append_book.clone(),
                                            chapter,
                                            verse,
                                        });
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
                .priority(130),
            );
        }
        list = list.child(row);
    }
    list.into_any_element()
}

fn render_browse_controls(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    bible: &ContentBibleReadModel,
) -> AnyElement {
    let entries = build_version_entries(bible);
    let selectable_entries: Vec<&VersionEntry> = entries
        .iter()
        .filter(|entry| entry.selectable())
        .collect();
    let active_id = bible.active_translation_id.clone().unwrap_or_default();
    let primary_options: Vec<(String, String)> = selectable_entries
        .iter()
        .map(|entry| {
            (
                format!("{} — {}", entry.abbreviation, entry.name),
                entry.id.clone(),
            )
        })
        .collect();
    let primary_display = if bible.active_abbreviation.is_empty() {
        "Select version".to_owned()
    } else {
        bible.active_abbreviation.clone()
    };
    let primary_select = forms::compact_select_field(
        app,
        cx,
        "bible-primary-select",
        primary_display,
        primary_options,
        active_id.clone(),
        |this, id| {
            let bible = this
                .services
                .as_ref()
                .map(|services| services.snapshot().content.bible.clone());
            if let Some(bible) = bible {
                pick_primary_version(this, &id, &bible);
            }
        },
    );
    let primary_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .w_full()
        .child(
            div()
                .flex_none()
                .w(px(48.))
                .text_size(px(t::TEXT_XS))
                .font_weight(t::WEIGHT_MEDIUM)
                .text_color(rgb(t::muted_fg()))
                .child("Primary"),
        )
        .child(div().flex_1().min_w_0().child(primary_select))
        .child(mini_btn(
            "bible-primary-browse",
            "Browse",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                let bible = this
                    .services
                    .as_ref()
                    .map(|services| services.snapshot().content.bible.clone());
                if let Some(bible) = bible {
                    open_version_modal(this, BibleVersionMode::Primary, &bible);
                }
                cx.notify();
            }),
        ));

    let parallel_id = bible.parallel_translation_id.clone();
    let mut parallel_options = vec![("None".to_owned(), "none".to_owned())];
    for entry in &selectable_entries {
        if entry.id == active_id {
            continue;
        }
        parallel_options.push((
            format!("{} — {}", entry.abbreviation, entry.name),
            entry.id.clone(),
        ));
    }
    let parallel_selected = parallel_id.clone().unwrap_or_else(|| "none".to_owned());
    let parallel_display = bible
        .parallel_abbreviation
        .clone()
        .unwrap_or_else(|| "None".to_owned());
    let parallel_select = forms::compact_select_field(
        app,
        cx,
        "bible-parallel-select",
        parallel_display,
        parallel_options,
        parallel_selected,
        |this, value| {
            let bible = this
                .services
                .as_ref()
                .map(|services| services.snapshot().content.bible.clone());
            if let Some(bible) = bible {
                let target = (value != "none").then_some(value.as_str());
                select_parallel_version(this, target, &bible);
            }
        },
    );
    let parallel_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .w_full()
        .child(
            div()
                .flex_none()
                .w(px(48.))
                .text_size(px(t::TEXT_XS))
                .font_weight(t::WEIGHT_MEDIUM)
                .text_color(rgb(t::muted_fg()))
                .child("Parallel"),
        )
        .child(div().flex_1().min_w_0().child(parallel_select))
        .child(if parallel_id.is_some() {
            mini_btn(
                "bible-parallel-clear",
                "Clear",
                BtnKind::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.dispatch_content(ContentAction::ClearBibleParallel);
                    cx.notify();
                }),
            )
        } else {
            mini_btn(
                "bible-parallel-browse",
                "Browse",
                BtnKind::Ghost,
                cx.listener(|this, _, _, cx| {
                    let bible = this
                        .services
                        .as_ref()
                        .map(|services| services.snapshot().content.bible.clone());
                    if let Some(bible) = bible {
                        open_version_modal(this, BibleVersionMode::Parallel, &bible);
                    }
                    cx.notify();
                }),
            )
        });

    let parallel_chosen = parallel_id.clone();
    let both_enabled = bible.parallel_enabled;
    let both_disabled = parallel_id.is_none();
    let both_label_color = if both_enabled {
        t::fg()
    } else {
        t::muted_fg()
    };
    let both_next = !both_enabled;
    let both_id = parallel_id.clone();
    let both_switch = components::switch(
        "bible-both-versions",
        both_enabled,
        both_disabled,
        cx.listener(move |this, _, _, cx| {
            if both_next && both_id.is_none() {
                return;
            }
            this.dispatch_content(ContentAction::SetBibleParallel {
                enabled: both_next,
                translation_id: both_next.then(|| both_id.clone()).flatten(),
            });
            cx.notify();
        }),
    );
    let translate_button = if let Some(_parallel) = parallel_chosen
        && !both_enabled
    {
        let label = format!(
            "Translate to {}",
            bible.parallel_abbreviation.as_deref().unwrap_or("parallel")
        );
        Some(components::btn(
            "bible-translate-toggle",
            label,
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.dispatch_content(ContentAction::TranslateBibleToParallel);
                cx.notify();
            }),
        ))
    } else {
        None
    };
    let both_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .w_full()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .flex_none()
                .when(both_disabled, |row| row.opacity(0.55))
                .child(both_switch)
                .child(
                    div()
                        .text_size(px(t::TEXT_2XS))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .text_color(rgb(both_label_color))
                        .child("Both versions"),
                ),
        )
        .when_some(translate_button, |row, button| {
            row.child(div().flex_1().min_w_0().child(button))
        });

    let controls = div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(5.))
        .p(px(10.))
        .border_b_1()
        .border_color(rgb(t::border()))
        .child(primary_row)
        .child(parallel_row)
        .child(both_row);

    let browser = render_browser(app, cx, bible);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(controls)
        .child(browser)
        .into_any_element()
}

fn render_browser(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    bible: &ContentBibleReadModel,
) -> AnyElement {
    let test = app.phase3.bible_browser.testament;
    let view = app.phase3.bible_browser.view;
    let book = app.phase3.bible_browser.book.clone();
    let chapter = app.phase3.bible_browser.chapter;
    let whole = bible.whole_chapter;
    let display_book = localized_book(bible, &book);
    let notice = app.phase3.bible_browser.notice.clone();
    let loading = app.phase3.bible_browser.loading_chapter;
    let selected_verse = app.phase3.bible_browser.selected_verse;

    let header = if view == BibleBrowserView::Books {
        let mut items = Vec::new();
        for testament in [BibleTestament::Old, BibleTestament::New, BibleTestament::All] {
            let label = format!("{} {}", testament.label(), testament.books().len());
            let selected = test == testament;
            let id = format!(
                "bible-testament-{}",
                match testament {
                    BibleTestament::Old => "old",
                    BibleTestament::New => "new",
                    BibleTestament::All => "all",
                }
            );
            items.push(compact_choice(
                id,
                label,
                selected,
                cx.listener(move |this, _, _, cx| {
                    this.phase3.bible_browser.testament = testament;
                    this.phase3.bible_browser.view = BibleBrowserView::Books;
                    this.phase3.bible_browser.selected_verse = None;
                    this.phase3.bible_browser.notice = None;
                    cx.notify();
                }),
            ));
        }
        div()
            .flex()
            .flex_none()
            .w_full()
            .child(compact_toggle_row(items))
            .into_any_element()
    } else {
        let is_verses = view == BibleBrowserView::Verses;
        let back_label = if is_verses { "Chapters" } else { "Books" };
        let right_label = if is_verses {
            format!("{display_book} {chapter}")
        } else {
            display_book.clone()
        };
        div()
            .id("bible-browser-back")
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .w_full()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(t::border()))
            .bg(rgb(t::bg()))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(t::accent_hover())))
            .on_click(cx.listener(move |this, _, _, cx| {
                let browser = &mut this.phase3.bible_browser;
                browser.notice = None;
                browser.selected_verse = None;
                if browser.view == BibleBrowserView::Verses {
                    browser.view = BibleBrowserView::Chapters;
                    browser.loading_chapter = None;
                } else {
                    browser.view = BibleBrowserView::Books;
                }
                cx.notify();
            }))
            .child(
                div()
                    .flex_none()
                    .text_size(px(t::TEXT_XS))
                    .text_color(rgb(t::muted_fg()))
                    .child("‹"),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(t::TEXT_XS))
                    .font_weight(t::WEIGHT_MEDIUM)
                    .text_color(rgb(t::fg()))
                    .child(back_label),
            )
            .child(div().flex_1().min_w_0().text_right().child(meta_text(right_label)))
            .into_any_element()
    };

    let mode_items = vec![
        components::choice(
            "bible-mode-whole",
            "Whole chapter",
            whole,
            cx.listener(|this, _, _, cx| {
                let browser = &mut this.phase3.bible_browser;
                browser.selected_verse = None;
                browser.notice = None;
                if browser.view == BibleBrowserView::Verses {
                    browser.view = BibleBrowserView::Chapters;
                    browser.loading_chapter = None;
                }
                this.dispatch_content(ContentAction::SetBibleWholeChapter { enabled: true });
                cx.notify();
            }),
        ),
        components::choice(
            "bible-mode-verses",
            "Verses",
            !whole,
            cx.listener(|this, _, _, cx| {
                let browser = &mut this.phase3.bible_browser;
                browser.selected_verse = None;
                browser.notice = None;
                this.dispatch_content(ContentAction::SetBibleWholeChapter { enabled: false });
                cx.notify();
            }),
        ),
    ];
    let status_text = if notice.is_some() {
        notice.clone().unwrap_or_default()
    } else {
        match view {
            BibleBrowserView::Books => "Tap a book".to_owned(),
            BibleBrowserView::Chapters => {
                if whole {
                    "Tap a chapter to add".to_owned()
                } else {
                    "Tap a chapter for verses".to_owned()
                }
            }
            BibleBrowserView::Verses => "Tap a verse to add".to_owned(),
        }
    };
    let status_color = if notice.is_some() { t::success() } else { t::muted_fg() };
    let mode_row = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(6.))
        .w_full()
        .child(components::toggle_group(mode_items))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_right()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(t::TEXT_2XS))
                .text_color(rgb(status_color))
                .child(status_text),
        );

    let grid = match view {
        BibleBrowserView::Books => render_books_grid(app, cx, bible, test),
        BibleBrowserView::Chapters => {
            render_chapters_grid(app, cx, &book, &display_book, chapter, whole)
        }
        BibleBrowserView::Verses => {
            if loading.is_some() {
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .text_size(px(t::TEXT_2XS))
                    .text_color(rgb(t::muted_fg()))
                    .child("Loading verses…")
                    .into_any_element()
            } else {
                let matches_selection = bible
                    .selected_book
                    .as_deref()
                    .is_some_and(|selected| selected.eq_ignore_ascii_case(&book))
                    && bible.selected_chapter == Some(chapter);
                let verses: &[BibleVerse] = if matches_selection {
                    &bible.chapter_verses
                } else {
                    &[]
                };
                render_verses_grid(app, cx, bible, &book, chapter, verses, selected_verse)
            }
        }
    };

    let can_create = view != BibleBrowserView::Books
        && (whole || (view == BibleBrowserView::Verses && selected_verse.is_some()));
    let presentation_hint = if view == BibleBrowserView::Books {
        "Choose a book and chapter first.".to_owned()
    } else if whole {
        "One presentation slide per verse in this chapter.".to_owned()
    } else if let Some(verse) = selected_verse {
        format!("One slide from verse {verse}.")
    } else {
        "Choose a verse first (in Verses mode).".to_owned()
    };
    let make_book = book.clone();
    let make_end = if whole { None } else { selected_verse };
    let make_button = div()
        .id("bible-make-presentation")
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(26.))
        .px(px(8.))
        .rounded(px(4.))
        .text_size(px(t::TEXT_2XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .bg(rgb(t::card_raised()))
        .text_color(rgb(t::fg()))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .when(can_create, |button| {
            button
                .cursor_pointer()
                .hover(|s| s.bg(rgb(t::accent())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !can_create {
                        return;
                    }
                    this.dispatch_content(ContentAction::CreateBiblePresentationForPassage {
                        book: make_book.clone(),
                        chapter,
                        start_verse: if whole {
                            1
                        } else {
                            selected_verse.unwrap_or(1)
                        },
                        end_verse: make_end,
                    });
                    this.library_tab = LibraryTab::Slides;
                    this.phase3.close_all();
                    this.phase3.presentation_editor_open = true;
                    this.edit = None;
                    cx.notify();
                }))
        })
        .when(!can_create, |button| button.opacity(0.45))
        .child("Make presentation");
    let make_row = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .w_full()
        .border_t_1()
        .border_color(rgb(t::border()))
        .pt(px(5.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .line_clamp(2)
                .text_size(px(t::TEXT_2XS))
                .text_color(rgb(t::muted_fg()))
                .child(presentation_hint),
        )
        .child(make_button);

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(px(5.))
        .p(px(10.))
        .child(header)
        .child(mode_row)
        .child(grid)
        .child(make_row)
        .into_any_element()
}

fn render_books_grid(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    bible: &ContentBibleReadModel,
    testament: BibleTestament,
) -> AnyElement {
    let selected_book = app.phase3.bible_browser.book.clone();
    let mut grid = div()
        .id("bible-books-grid")
        .flex()
        .flex_row()
        .flex_wrap()
        .content_start()
        .gap(px(4.))
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll();
    for (index, book) in testament.books().iter().enumerate() {
        let label = localized_book(bible, book);
        let selected = selected_book.eq_ignore_ascii_case(book);
        let book_name = (*book).to_owned();
        let exists = bible
            .books
            .iter()
            .any(|available| available.eq_ignore_ascii_case(book));
        grid = grid.child(
            div()
                .id(format!("bible-book-{index}"))
                .flex()
                .items_center()
                .justify_center()
                .w(px(88.))
                .h(px(22.))
                .px(px(4.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(if selected {
                    t::preview_line()
                } else {
                    t::border()
                }))
                .bg(rgb(if selected { t::accent() } else { t::card_raised() }))
                .when(!exists, |el| el.opacity(0.45))
                .text_size(px(t::TEXT_2XS))
                .font_weight(t::WEIGHT_MEDIUM)
                .text_color(rgb(if selected { t::fg() } else { t::muted_fg() }))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(t::accent_hover())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let browser = &mut this.phase3.bible_browser;
                    browser.book = book_name.clone();
                    browser.chapter = 1;
                    browser.selected_verse = None;
                    browser.view = BibleBrowserView::Chapters;
                    browser.loading_chapter = None;
                    browser.notice = None;
                    this.dispatch_content(ContentAction::SelectBiblePassage {
                        translation_id: None,
                        book: Some(book_name.clone()),
                        chapter: Some(1),
                        verse: None,
                        end_verse: None,
                    });
                    cx.notify();
                }))
                .child(label),
        );
    }
    grid.into_any_element()
}

fn grid_columns<T: Clone>(
    items: &[T],
    rows: usize,
    mut render_item: impl FnMut(&T) -> AnyElement,
) -> AnyElement {
    let rows = rows.max(1);
    let mut container = div()
        .id("bible-number-grid")
        .flex()
        .flex_row()
        .items_start()
        .gap(px(2.))
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll();
    for chunk in items.chunks(rows) {
        let mut column = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.));
        for item in chunk {
            column = column.child(render_item(item));
        }
        container = container.child(column);
    }
    container.into_any_element()
}

fn render_chapters_grid(
    _app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    book: &str,
    display_book: &str,
    selected_chapter: u16,
    whole_chapter: bool,
) -> AnyElement {
    let total = chapter_count(book);
    let chapters: Vec<u16> = (1..=total).collect();
    let rows = total.clamp(1, 18) as usize;
    let book_name = book.to_owned();
    let display = display_book.to_owned();
    grid_columns(&chapters, rows, |chapter| {
        let chapter = *chapter;
        let selected = chapter == selected_chapter;
        let book_for_click = book_name.clone();
        let display_for_click = display.clone();
        div()
            .id(format!("bible-chapter-{chapter}"))
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .w_full()
            .h(px(24.))
            .rounded(px(4.))
            .border_1()
            .border_color(if selected {
                rgba(t::preview_line())
            } else {
                rgb(t::border())
            })
            .bg(rgb(if selected {
                t::accent()
            } else {
                t::card_raised()
            }))
            .text_size(px(t::TEXT_XS))
            .text_color(rgb(if selected { t::fg() } else { t::muted_fg() }))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(t::accent_hover())))
            .on_click(cx.listener(move |this, _, _, cx| {
                let book_for_click = book_for_click.clone();
                let display_for_click = display_for_click.clone();
                let browser = &mut this.phase3.bible_browser;
                if browser.loading_chapter.is_some() {
                    return;
                }
                browser.chapter = chapter;
                browser.selected_verse = None;
                browser.notice = None;
                this.dispatch_content(ContentAction::SelectBiblePassage {
                    translation_id: None,
                    book: None,
                    chapter: Some(chapter),
                    verse: None,
                    end_verse: None,
                });
                let now = this.now();
                if whole_chapter {
                    this.dispatch_content(ContentAction::AddBibleChapterToService {
                        book: book_for_click.clone(),
                        chapter,
                    });
                    let notice = format!("Added {display_for_click} {chapter}");
                    let browser = &mut this.phase3.bible_browser;
                    browser.notice = Some(notice);
                    browser.notice_until_ms = now + 1800;
                } else {
                    let browser = &mut this.phase3.bible_browser;
                    browser.view = BibleBrowserView::Verses;
                    browser.loading_chapter = Some(chapter);
                    browser.loading_until_ms = now + 4000;
                }
                cx.notify();
            }))
            .child(chapter.to_string())
            .into_any_element()
    })
}

fn render_verses_grid(
    _app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    bible: &ContentBibleReadModel,
    book: &str,
    chapter: u16,
    verses: &[BibleVerse],
    selected_verse: Option<u16>,
) -> AnyElement {
    if verses.is_empty() {
        return div()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .px(px(8.))
            .text_size(px(t::TEXT_2XS))
            .text_color(rgb(t::muted_fg()))
            .child(format!(
                "No verses found for {} {}.",
                localized_book(bible, book),
                chapter
            ))
            .into_any_element();
    }
    let mut numbers: Vec<u16> = verses.iter().map(|verse| verse.number).collect();
    numbers.sort_unstable();
    numbers.dedup();
    let rows = numbers.len().clamp(1, 18);
    let book_name = book.to_owned();
    let display = localized_book(bible, book);
    grid_columns(&numbers, rows, move |verse| {
        let verse = *verse;
        let selected = selected_verse == Some(verse);
        let book_for_click = book_name.clone();
        let display_for_click = display.clone();
        div()
            .id(format!("bible-verse-{verse}"))
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .w_full()
            .h(px(24.))
            .rounded(px(4.))
            .border_1()
            .border_color(if selected {
                rgba(t::live_line())
            } else {
                rgb(t::border())
            })
            .bg(rgb(if selected {
                t::accent()
            } else {
                t::card_raised()
            }))
            .text_size(px(t::TEXT_XS))
            .text_color(rgb(if selected { t::fg() } else { t::muted_fg() }))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(t::accent_hover())))
            .on_click(cx.listener(move |this, _, _, cx| {
                let now = this.now();
                let browser = &mut this.phase3.bible_browser;
                browser.selected_verse = Some(verse);
                let notice = format!("Added {} {}:{}", display_for_click, chapter, verse);
                browser.notice = Some(notice);
                browser.notice_until_ms = now + 1800;
                this.dispatch_content(ContentAction::AddBibleVerseToService {
                    book: book_for_click.clone(),
                    chapter,
                    verse,
                });
                cx.notify();
            }))
            .child(verse.to_string())
            .into_any_element()
    })
}

// ---------------------------------------------------------------------------
// Version picker modal
// ---------------------------------------------------------------------------

/// Render the Select Bible version / Select parallel version modal.
pub fn render_bible_version_modal(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let Some(mode) = app.phase3.bible_version_modal else {
        return div().into_any_element();
    };
    let bible = &snapshot.content.bible;
    let entries = build_version_entries(bible);
    let query = app.phase3.bible_version_query.clone();
    let filter = app.phase3.bible_version_filter.clone();
    let pending = app.phase3.bible_version_pending.clone();
    let favorites = app.phase3.bible_favorite_ids.clone();
    let recent = app.phase3.bible_recent_ids.clone();

    let q = query.trim().to_lowercase();
    let filtered: Vec<VersionEntry> = entries
        .iter()
        .filter(|entry| {
            let matches_query = q.is_empty()
                || entry.name.to_lowercase().contains(&q)
                || entry.abbreviation.to_lowercase().contains(&q)
                || entry.category.label().to_lowercase().contains(&q);
            let matches_category =
                filter == "ALL" || entry.category.label() == filter;
            matches_query && matches_category
        })
        .cloned()
        .collect();

    let search_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .w_full()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(forms::bare_text_field(
                    app,
                    cx,
                    "bible-version-search",
                    &query,
                    "Search by name, abbreviation or language",
                    |this, value| this.phase3.bible_version_query = value.to_owned(),
                    |this, _, _| {
                        // Enter picks the first selectable filtered result.
                        let bible = this
                            .services
                            .as_ref()
                            .map(|services| services.snapshot().content.bible.clone());
                        if let Some(bible) = bible {
                            let entries = build_version_entries(&bible);
                            let query = this.phase3.bible_version_query.trim().to_lowercase();
                            let filter = this.phase3.bible_version_filter.clone();
                            let first = entries
                                .into_iter()
                                .find(|entry| {
                                    let matches_query = query.is_empty()
                                        || entry.name.to_lowercase().contains(&query)
                                        || entry.abbreviation.to_lowercase().contains(&query)
                                        || entry
                                            .category
                                            .label()
                                            .to_lowercase()
                                            .contains(&query);
                                    let matches_category = filter == "ALL"
                                        || entry.category.label() == filter;
                                    matches_query && matches_category && entry.selectable()
                                });
                            if let Some(entry) = first
                                && let Some(modal_mode) = this.phase3.bible_version_modal
                            {
                                apply_version_pick(this, modal_mode, &entry.id, &entry, &bible);
                            }
                        }
                        Ok(())
                    },
                )),
        )
        .when(!query.is_empty(), |row| {
            row.child(mini_btn(
                "bible-version-search-clear",
                "✕",
                BtnKind::Ghost,
                cx.listener(|this, _, _, cx| {
                    if this
                        .edit
                        .as_ref()
                        .is_some_and(|edit| edit.id == "bible-version-search")
                    {
                        this.edit = None;
                    }
                    this.phase3.bible_version_query.clear();
                    cx.notify();
                }),
            ))
        });

    let mut filter_options = vec![(format!("All languages ({})", entries.len()), "ALL".to_owned())];
    for language in BibleLanguageGroup::ALL {
        if language == BibleLanguageGroup::ApiOnline {
            continue;
        }
        let count = entries
            .iter()
            .filter(|entry| entry.category == language)
            .count();
        if count > 0 {
            filter_options.push((
                format!("{} ({count})", language.label()),
                language.label().to_owned(),
            ));
        }
    }
    let filter_select = forms::compact_select_field(
        app,
        cx,
        "bible-version-language-filter",
        if filter == "ALL" {
            format!("All languages ({})", entries.len())
        } else {
            format!(
                "{} ({})",
                filter,
                entries
                    .iter()
                    .filter(|entry| entry.category.label() == filter)
                    .count()
            )
        },
        filter_options,
        filter.clone(),
        |this, value| {
            this.phase3.bible_version_filter = value;
        },
    );
    let filter_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .w_full()
        .child(meta_text("Language"))
        .child(div().w(px(220.)).child(filter_select))
        .child(
            div()
                .flex_1()
                .text_right()
                .text_size(px(t::TEXT_2XS))
                .text_color(rgb(t::muted_fg()))
                .child(format!(
                    "{} version{}",
                    filtered.len(),
                    if filtered.len() == 1 { "" } else { "s" }
                )),
        );

    let render_row = |_app: &mut BroadcastApp,
                      cx: &mut Context<BroadcastApp>,
                      entry: &VersionEntry,
                      prefix: &str|
     -> AnyElement {
        let id = entry.id.clone();
        let selected = pending == id;
        let is_favorite = favorites.iter().any(|favorite| favorite == &id);
        let row_id = if prefix.is_empty() {
            format!("bible-version-row-{}", entry.id)
        } else {
            format!("bible-version-row-{prefix}-{}", entry.id)
        };
        let click_id = id.clone();
        let selectable = entry.selectable();
        div()
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .border_t_1()
            .border_color(rgb(t::border()))
            .pr(px(4.))
            .when(selected, |row| row.bg(rgb(t::accent())))
            .when(!selected, |row| row.hover(|s| s.bg(rgb(t::accent_hover()))))
            .child(
                div()
                    .id(row_id)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .flex_1()
                    .min_w_0()
                    .py(px(5.))
                    .pl(px(10.))
                    .pr(px(6.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.phase3.bible_version_pending = click_id.clone();
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_none()
                            .w(px(52.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(t::TEXT_2XS))
                            .text_color(rgb(t::muted_fg()))
                            .child(entry.abbreviation.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(t::TEXT_XS))
                            .text_color(rgb(if selectable { t::fg() } else { t::muted_fg() }))
                            .child(entry.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(t::TEXT_2XS))
                            .text_color(rgb(t::muted_fg()))
                            .child(entry.status_label()),
                    )
                    .when(selected, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .text_size(px(t::TEXT_XS))
                                .text_color(rgb(t::fg()))
                                .child("✓"),
                        )
                    }),
            )
            .child(mini_btn(
                format!("bible-version-favorite-{prefix}-{}", entry.id),
                if is_favorite { "★" } else { "☆" },
                BtnKind::Ghost,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(index) = this
                        .phase3
                        .bible_favorite_ids
                        .iter()
                        .position(|favorite| favorite == &id)
                    {
                        this.phase3.bible_favorite_ids.remove(index);
                    } else {
                        this.phase3.bible_favorite_ids.insert(0, id.clone());
                    }
                    persist_bible_preferences(this);
                    cx.notify();
                }),
            ))
            .into_any_element()
    };

    let mut sections = div()
        .id("bible-version-list")
        .flex()
        .flex_col()
        .gap(px(2.))
        .w_full();
    if q.is_empty() && filter == "ALL" {
        let pinned: Vec<VersionEntry> = entries
            .iter()
            .filter(|entry| {
                favorites.iter().any(|id| id == &entry.id)
                    || recent.iter().any(|id| id == &entry.id)
            })
            .cloned()
            .collect();
        if !pinned.is_empty() {
            let mut rows = div().flex().flex_col().w_full();
            for entry in &pinned {
                rows = rows.child(render_row(app, cx, entry, "quick"));
            }
            sections = sections.child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .pt(px(6.))
                    .child(section_header("Favorites and recent", pinned.len()))
                    .child(rows),
            );
        }
    }
    for language in BibleLanguageGroup::ALL {
        if filter != "ALL" && filter != language.label() {
            continue;
        }
        let items: Vec<&VersionEntry> = filtered
            .iter()
            .filter(|entry| entry.category == language)
            .collect();
        if items.is_empty() {
            continue;
        }
        let title = match language {
            BibleLanguageGroup::ApiOnline => "API online",
            other => other.label(),
        };
        let mut rows = div().flex().flex_col().w_full();
        for entry in items {
            rows = rows.child(render_row(app, cx, entry, ""));
        }
        sections = sections.child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .pt(px(6.))
                .child(section_header(title, filtered.iter().filter(|entry| entry.category == language).count()))
                .child(rows),
        );
    }
    if filtered.is_empty() {
        sections = sections.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .w_full()
                .py(px(24.))
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .font_weight(t::WEIGHT_MEDIUM)
                        .child("No versions found"),
                )
                .child(
                    div()
                        .text_size(px(t::TEXT_XS))
                        .text_color(rgb(t::muted_fg()))
                        .text_center()
                        .child(if query.trim().is_empty() {
                            "No versions are available for this language.".to_owned()
                        } else {
                            format!(
                                "No version matches \"{}\". Try a different name or abbreviation.",
                                query.trim()
                            )
                        }),
                ),
        );
    }

    let pending_entry = entries.iter().find(|entry| entry.id == pending);
    let license_notice = pending_entry.map(|entry| {
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .w_full()
            .px(px(4.))
            .py(px(6.))
            .border_t_1()
            .border_color(rgb(t::border()))
            .child(
                div()
                    .text_size(px(t::TEXT_2XS))
                    .font_weight(t::WEIGHT_MEDIUM)
                    .text_color(rgb(t::fg()))
                    .child(format!(
                        "{} · {}",
                        entry.name, entry.status_label()
                    )),
            )
            .child(
                div()
                    .text_size(px(t::TEXT_2XS))
                    .text_color(rgb(t::muted_fg()))
                    .child(entry.license_hint()),
            )
            .child(
                div()
                    .text_size(px(t::TEXT_2XS))
                    .text_color(rgb(t::muted_fg()))
                    .child(entry.attribution.clone()),
            )
            .into_any_element()
    });

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .w_full()
        .child(search_row)
        .child(filter_row)
        .child(sections);
    if let Some(notice) = license_notice {
        body = body.child(notice);
    }

    let use_enabled = pending_entry.is_some_and(VersionEntry::selectable);
    let pending_id = pending.clone();
    let pending_clone = pending.clone();
    let can_pick = use_enabled;
    let use_button = div()
        .id("bible-version-use")
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(30.))
        .px(px(12.))
        .rounded(px(4.))
        .text_size(px(t::TEXT_SM))
        .font_weight(t::WEIGHT_MEDIUM)
        .bg(rgb(t::primary()))
        .text_color(rgb(t::primary_fg()))
        .when(can_pick, |button| {
            button
                .cursor_pointer()
                .hover(|s| s.bg(rgb(t::primary_hover())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let bible = this
                        .services
                        .as_ref()
                        .map(|services| services.snapshot().content.bible.clone());
                    let Some(bible) = bible else {
                        return;
                    };
                    let entries = build_version_entries(&bible);
                    let Some(entry) = entries.iter().find(|entry| entry.id == pending_id) else {
                        return;
                    };
                    if let Some(mode) = this.phase3.bible_version_modal {
                        apply_version_pick(this, mode, &entry.id, entry, &bible);
                    }
                    cx.notify();
                }))
        })
        .when(!can_pick, |button| button.opacity(0.45))
        .child("Use version");
    let footer_buttons = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .child(mini_btn(
            "bible-version-catalogue",
            "Catalogue & licenses",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.phase3.close_all();
                this.edit = None;
                this.open_select = None;
                this.phase3.bible_manager_open = true;
                cx.notify();
            }),
        ))
        .child(components::btn(
            "bible-version-cancel",
            "Cancel",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.phase3.close_all();
                this.edit = None;
                this.open_select = None;
                cx.notify();
            }),
        ))
        .child(use_button)
        .into_any_element();
    let _ = pending_clone;

    phase3::modal_overlay(
        app,
        cx,
        "bible-version",
        mode.title(),
        mode.description(),
        720.0,
        |app| app.phase3.close_all(),
        body,
        Some(footer_buttons),
    )
}

fn section_header(title: &str, count: usize) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .justify_between()
        .w_full()
        .px(px(10.))
        .child(meta_text(title.to_owned()))
        .child(meta_text(count.to_string()))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Import a translation modal
// ---------------------------------------------------------------------------

/// Render the original-style Import a translation modal.
pub fn render_bible_import_modal(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    _snapshot: &AppSnapshot,
) -> AnyElement {
    let name = app.phase3.bible_import_name.clone();
    let abbreviation = app.phase3.bible_import_abbr.clone();
    let path = app.phase3.bible_import_path.clone();

    let name_field = forms::text_field(
        app,
        cx,
        "bible-import-name",
        "Name",
        &name,
        "",
        |this, value| this.phase3.bible_import_name = value.to_owned(),
        |_, _, _| Ok(()),
    );
    let abbr_field = forms::text_field(
        app,
        cx,
        "bible-import-abbr",
        "Abbreviation",
        &abbreviation,
        "",
        |this, value| this.phase3.bible_import_abbr = value.to_owned(),
        |_, _, _| Ok(()),
    );
    let path_field = forms::text_field(
        app,
        cx,
        "bible-import-path",
        "File",
        &path,
        ".json or .xml path",
        |this, value| this.phase3.bible_import_path = value.to_owned(),
        |_, _, _| Ok(()),
    );
    let choose_button = components::btn(
        "bible-import-choose",
        "Choose file",
        BtnKind::Secondary,
        cx.listener(|this, _, window, cx| {
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Choose a Bible translation (.json or .xml)".into()),
            });
            this.bible_file_prompt_task = Some(cx.spawn_in(window, async move |this, cx| {
                match receiver.await {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            let path_text = path.to_string_lossy().to_string();
                            let _ = this.update(cx, |app, cx| {
                                app.phase3.bible_import_path = path_text.clone();
                                let name = app.phase3.bible_import_name.trim().to_owned();
                                let abbreviation = app.phase3.bible_import_abbr.trim().to_owned();
                                app.phase3.bible_import_open = false;
                                app.edit = None;
                                app.open_select = None;
                                app.dispatch_content(ContentAction::ImportBibleTranslationFile {
                                    path: path_text,
                                    name,
                                    abbreviation,
                                });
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
    );
    let import_button = components::btn(
        "bible-import-submit",
        "Import file",
        BtnKind::Primary,
        cx.listener(|this, _, _, cx| {
            let path = this.phase3.bible_import_path.trim().to_owned();
            if path.is_empty() {
                this.set_error("Choose a JSON or XML Bible file before importing.");
                cx.notify();
                return;
            }
            let name = this.phase3.bible_import_name.trim().to_owned();
            let abbreviation = this.phase3.bible_import_abbr.trim().to_owned();
            this.phase3.bible_import_open = false;
            this.edit = None;
            this.open_select = None;
            this.dispatch_content(ContentAction::ImportBibleTranslationFile {
                path,
                name,
                abbreviation,
            });
            cx.notify();
        }),
    );

    let body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .w_full()
                .child(name_field)
                .child(meta_text("Defaults to the file name.")),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .w_full()
                .child(abbr_field)
                .child(meta_text("Short label shown in the version list.")),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(t::GAP_2))
                .w_full()
                .child(path_field)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(t::GAP_2))
                        .child(choose_button)
                        .child(import_button),
                )
                .child(meta_text(
                    "Accepts JSON (legacy book maps or live-psalm-bible packages) and XML (Zefania, OpenSong). Custom imports stay local-only and export is blocked unless licence metadata permits redistribution.",
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(t::GAP_2))
                .child(mini_btn(
                    "bible-import-catalogue",
                    "Catalogue & licenses",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.phase3.close_all();
                        this.phase3.bible_manager_open = true;
                        cx.notify();
                    }),
                )),
        );

    let footer = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(t::GAP_2))
        .child(components::btn(
            "bible-import-cancel",
            "Cancel",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.phase3.close_all();
                this.edit = None;
                this.open_select = None;
                cx.notify();
            }),
        ))
        .into_any_element();

    phase3::modal_overlay(
        app,
        cx,
        "bible-import",
        "Import a translation",
        "JSON or XML (Zefania, OpenSong).",
        440.0,
        |app| app.phase3.close_all(),
        body,
        Some(footer),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use content::ContentWorkspace;

    #[test]
    fn browser_state_initializes_and_resets_from_selection() {
        let workspace = ContentWorkspace::seed();
        let bible = workspace.read_model().bible;
        let mut browser = BibleBrowserState::default();
        browser.initialize_from_bible(&bible);
        assert_eq!(browser.book, "Genesis");
        assert_eq!(browser.chapter, 1);
        assert_eq!(browser.view, BibleBrowserView::Books);
        assert_eq!(browser.testament, BibleTestament::Old);
        assert!(browser.initialized);
        browser.reset_to_book("John", 3);
        assert_eq!(browser.book, "John");
        assert_eq!(browser.chapter, 3);
        assert_eq!(browser.view, BibleBrowserView::Chapters);
        assert_eq!(browser.testament, BibleTestament::New);
        browser.reset_to_book("Song of Solomon", 4);
        assert_eq!(browser.testament, BibleTestament::Old);
    }

    #[test]
    fn version_entries_expose_catalog_license_status_and_custom_entries() {
        let workspace = ContentWorkspace::seed();
        let bible = workspace.read_model().bible;
        let entries = build_version_entries(&bible);
        assert_eq!(entries.len(), 14, "14 manifest entries installed offline by default");
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.catalog_status == Some(BibleCatalogStatus::Bundled))
                .count(),
            14
        );
        let asv = entries
            .iter()
            .find(|entry| entry.id == "bible-eng-asv")
            .expect("ASV entry");
        assert!(asv.installed);
        assert!(asv.selectable());
        assert_eq!(asv.source_type, "Offline");
        assert_eq!(asv.status_label(), "Offline");
        assert_eq!(asv.redistributable, Some(true));
        let niv = entries
            .iter()
            .find(|entry| entry.id == "bible-eng-niv")
            .expect("NIV catalog entry");
        assert!(niv.installed);
        assert!(niv.selectable());
        assert_eq!(niv.catalog_status, Some(BibleCatalogStatus::Bundled));
        assert_eq!(niv.status_label(), "Offline");
        assert_eq!(niv.redistributable, Some(false));
        let suv = entries
            .iter()
            .find(|entry| entry.id == "bible-swahili-suv")
            .expect("Swahili SUV entry");
        assert!(suv.installed);
        assert_eq!(suv.category.label(), "Swahili");

        // Uninstalling a bundled translation keeps it listed and installable
        // from the version picker instead of making it disappear.
        let mut workspace = ContentWorkspace::seed();
        workspace
            .uninstall_bible_translation("bible-eng-esv")
            .expect("uninstall bundled translation");
        let bible = workspace.read_model().bible;
        let entries = build_version_entries(&bible);
        let esv = entries
            .iter()
            .find(|entry| entry.id == "bible-eng-esv")
            .expect("uninstalled bundled translation stays in picker");
        assert!(!esv.installed);
        assert!(esv.bundled_available);
        assert!(esv.selectable());
        assert_eq!(esv.source_type, "Offline");
        assert!(esv.status_label().contains("Bundled"));
    }

    #[test]
    fn preferences_load_defaults_and_persisted_values() {
        let mut state = Phase3State::default();
        let mut metadata = BTreeMap::new();
        metadata.insert(
            BIBLE_FAVORITE_KEY.to_owned(),
            "[\"bible-eng-asv\"]".to_owned(),
        );
        metadata.insert(
            BIBLE_RECENT_KEY.to_owned(),
            "[\"bible-eng-esv\",\"bible-eng-asv\"]".to_owned(),
        );
        load_bible_preferences(&mut state, &metadata);
        assert_eq!(state.bible_favorite_ids, vec!["bible-eng-asv"]);
        assert_eq!(
            state.bible_recent_ids,
            vec!["bible-eng-esv", "bible-eng-asv"]
        );
        let mut empty_state = Phase3State::default();
        load_bible_preferences(&mut empty_state, &BTreeMap::new());
        assert_eq!(
            empty_state.bible_favorite_ids,
            vec![
                "bible-eng-nkjv".to_owned(),
                "bible-eng-kjv".to_owned(),
                "bible-swahili-suv".to_owned()
            ]
        );
    }

    #[test]
    fn transient_notice_and_loading_expire() {
        let mut state = Phase3State::default();
        state.bible_browser.notice = Some("Added John 3".to_owned());
        state.bible_browser.notice_until_ms = 2_000;
        state.bible_browser.loading_chapter = Some(3);
        state.bible_browser.loading_until_ms = 3_000;
        assert!(!tick_bible_ui(&mut state, 1_000));
        assert!(tick_bible_ui(&mut state, 2_500));
        assert!(state.bible_browser.notice.is_none());
        assert_eq!(state.bible_browser.loading_chapter, Some(3));
        assert!(tick_bible_ui(&mut state, 3_500));
        assert!(state.bible_browser.loading_chapter.is_none());
    }
}
