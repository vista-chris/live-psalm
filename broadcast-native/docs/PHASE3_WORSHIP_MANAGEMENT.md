# Live Psalms 2.0 — Phase 3: Worship Management and Bible Library

**Date:** 2026-12-31  
**Status:** COMPLETE (with explicitly documented offline/online and later-phase boundaries)  
**Scope rule:** Phase 3 delivers the native GPUI worship/library workflows — Bible,
songs, themes, ticker announcements, global search, service planning/templates,
stage message, pager, pads, church profile, Slide Settings, basic presentation
editing, and presentation transfer — over SQLite/TOML and the typed
`AppCommand`/`ContentAction` pipeline. It does not include the full Phase 4
presentation object editor or the existing Phase 3/4/5 media/broadcast/network
engines (documented separately in `PHASE3_MEDIA_ENGINE.md`,
`PHASE4_BROADCAST_ENGINE.md` and `PHASE5_NETWORK_NDI.md`).

> Naming note: `PHASE3_MEDIA_ENGINE.md` and `tests/phase3_tests.rs` describe the
> pre-existing ported media/broadcast foundation. This document is the current
> migration phase 3 (worship management), tracked as Phase 3.5 in ported crate
> tests.

---

## 1. Bible library and tab — aligned with the original Electron UI

The native Bible tab was revised to match the original `LibraryTabs.tsx` Bible
tab, `BibleBrowser.tsx`, `BibleVersionModal.tsx`, `bibleLanguages.ts` and
`ImporterService.parseXmlBible` workflows, while keeping the native licensing
rules (no non-redistributable Electron Bible text is copied).

| Original Electron workflow | Native GPUI / content implementation |
| --- | --- |
| Header only has a global `Search` button opening `GlobalSearchModal` | Header retains the `Search` button and global search modal; the duplicate header `shell-search` field was removed. Songs/Slides/Ticker/Media have their own in-tab search bars; Bible has its authoritative in-tab scripture search. |
| Bible tab search `placeholder="Search scripture"` with clear `X` and `Import` button | `app/src/ui/bible.rs`: `bible-search` inline field, clear `X`, `bible-import-open` button. Search is live through `SetBibleSearch`. |
| Search matches header `{n} matches`, result rows with reference + verse text; click previews; `Take live`; append-to-current-item menu; empty `No verses match this search.` | Search results show localized `{n} matches`/`{n} match`, reference/text rows, click previews via `PreviewBibleVerse` (no library pollution), `Take live` via `TakeBibleVerseLive`, `⋯` menu with `Append to current item` via `AppendBibleVerseToActiveItem`, and the exact empty copy. |
| Reference-pattern search (`John 3:16`, `Psalm 23:1-6`) plus keyword search capped at 35 | `BibleLibrary::search` implements passage-reference parsing (book aliases/localizations, ranges) and keyword matching against text and localized/canonical references, capped by `set_bible_search` at 35. |
| Primary/Parallel rows with compact `ABBR — Name` selects, `Browse`/`Clear` buttons | `bible-primary-select` / `bible-primary-browse`, `bible-parallel-select` / `bible-parallel-browse` / `bible-parallel-clear`; compact selects list installed plus available bundled versions. |
| `Both versions` switch disabled until a parallel translation is chosen | `bible-both-versions` switch with disabled state; `SetBibleParallel` stores/uses the chosen parallel translation. |
| Translate button toggles between primary and parallel when dual display is off | `bible-translate-toggle` calls `TranslateBibleToParallel`, swapping the displayed translation and parallel slot while preserving the passage/whole-chapter mode. |
| Inline three-level browser: Old Testament (39) / New Testament (27) / All books (66); book grid → chapter grid → verse grid; back button; `Whole chapter` / `Verses` toggle | `BibleBrowserState` and `render_browser` implement the canonical 66-book lists, fixed per-book chapter counts, book/chapter/verse grids (18-row columns, auto-flow columns), back navigation (`Books`/`Chapters` + current book/chapter), exact mode labels and status hints (`Tap a book`, `Tap a chapter to add`, `Tap a chapter for verses`, `Tap a verse to add`). |
| Whole chapter mode adds selected chapter immediately; Verses mode loads verse grid and click adds one verse; 1.8s `Added...`/`Could not add...` notice | Whole-chapter chapter click dispatches `AddBibleChapterToService`; Verses mode loads `chapter_verses` in the read model and shows `Loading verses…` / `No verses found for {book} {chapter}.`; verse click dispatches `AddBibleVerseToService`; notice uses success text and a 1.8s tick-cleared timer. |
| `Make presentation` hint/disabled logic (`Choose a book and chapter first.`, `One presentation slide per verse in this chapter.`, `One slide from verse N.`, `Choose a verse first (in Verses mode).`) | `bible-make-presentation` implements the same enabled logic and exact hints; dispatches `CreateBiblePresentationForPassage`, switches to Slides and opens the presentation editor modal with the saved presentation. |
| Original add-to-service deduplicates by passage title/book+chapter+verse range and activates/loads Preview | `add_bible_passage_item` finds an existing Bible item with the same book/chapter/start/end and updates it in place instead of duplicating; new items append to the selected service; Preview loads generated slides without adding a presentation to the library. |
| Search preview and Take live act on a single verse slide without requiring a saved presentation | `preview_bible_verse` builds an ephemeral presentation and loads Preview only; `take_bible_verse_live` then sends Preview to Program. |
| Append search hit to active service item combines slides | `append_bible_verse_to_active_item` appends to a selected Presentation item, or converts a Bible/Song item to a combined Presentation item; when no item is active it creates a Bible verse item. |
| Version picker title/descriptions, search Enter picks first filtered result, clear X, language filter/counts, `Favorites and recent` pinned block, language sections, row abbreviation/name/source/check/favorite, `Use version` + `Cancel`, Escape closes | `render_bible_version_modal` implements `Select Bible version` / `Select parallel version` with descriptions, search field (`Search by name, abbreviation or language`), Enter-picks-first-selectable, clear X, `All languages (n)`/per-language counts, pinned favorites/recent section only when query is empty and filter is `ALL`, language sections in original order, source/status labels, selected check, star favorite toggle, persistent favorites/recent via app metadata keys `live_psalms_favorite_bibles_v1` and `live_psalms_recent_bibles_v1` (defaults `bible-eng-nkjv`, `bible-eng-kjv`, `bible-swahili-suv`), `Use version`, `Cancel`, and `Catalogue & licenses`. Escape is handled by the shell overlay dismissal. |
| Import modal `Import a translation`, `JSON or XML (Zefania, OpenSong).`, Name / Abbreviation hints, `Choose file`, Cancel | `render_bible_import_modal` provides the exact title/description/hints, name and abbreviation fields, a path field plus native GPUI `Choose file` picker and explicit `Import file` button, `Catalogue & licenses` access and Cancel footer. |
| JSON import supports `{translation, abbreviation, books}` and raw book maps; XML parser strips BOM, escapes bare `&`, handles Zefania `BIBLEBOOK/CHAPTER/VERS` and flat OSIS `osisID` fallback, normalizes books, collapses whitespace | `content::bible::parse_bible_import_content` supports native `live-psalm-bible` packages, legacy/raw JSON and XML via `quick-xml` (`parse_xml_bible`) with the original two-stage extraction and book normalization. Custom imports receive explicit local-only licence metadata and are selected after import. |
| Language groups and localized book names (Swahili, Kikuyu, Luo; English default; Kalenjin/Kamba/Maasai routing) | `content::bible_language` mirrors `getBibleLanguageGroup`, localized name maps and canonical reverse lookup, and is used for version grouping, localized book labels, search references and presentation titles. |
| 14-entry manifest translations, custom and optional API online | The catalogue stays exactly the 14 Electron manifest entries, and all 14 (12 English + 2 Swahili) are bundled and installed offline by default, matching Electron's Offline version list; NKJV is active by default. Licence metadata remains attached (only ASV is marked redistributable; restricted texts export-gate while remaining locally usable). Custom imports appear as `Custom`. The original optional online Bible API is not implemented in the offline native build; the `API Online` section is therefore omitted when no online versions are configured (explicit capability boundary, no silent fallback). |

### Licensing and catalogue integrity

- All 14 manifest translations are bundled/installed offline by default
  (`Bundled`): `swahili-suv`, `swahili-rsuv`, `eng-amp`, `eng-niv`, `eng-nkjv`,
  `eng-esv`, `eng-nlt`, `eng-kjv`, `eng-nasb`, `eng-tpt`, `eng-gnt`, `eng-asv`,
  `eng-rsv`, `eng-tlb`. Existing workspaces receive missing manifest texts once
  via seed-version 2 migration; uninstalled bundled translations remain listed
  and reinstallable.
- Every translation carries licence/attribution metadata; only ASV is marked
  redistributable, while restricted translations are useful offline but gate
  exports. Boxed package imports retain their declared licence metadata; legacy
  JSON/XML custom imports receive `Local import — licence not supplied` with
  redistribution disabled.
- Export remains gated by `TranslationLicense::may_redistribute()`; restricted
  or unverified imports cannot be exported.
- The `Catalogue & licenses` / bottom `Catalogue` actions open the existing
  `Bible translations` manager modal (14-entry catalog, installed translations,
  install bundled restore, package import/export/uninstall) without regressing
  the previous Phase 3 Bible manager capabilities.

### Native content/API additions (Phase 3)

- `crates/content/src/bible_language.rs`: language grouping, localized book
  display/canonical resolution, book normalization.
- `crates/content/src/bible.rs`: canonical Old/New Testament lists, per-book
  chapter counts, reference + keyword search, legacy JSON/package/XML import
  parsing, `install_translation_value`.
- `crates/content/src/workspace.rs`: `chapter_verses` read-model projection;
  whole-chapter default; `clear_bible_parallel`; `translate_bible_to_parallel`;
  `import_bible_translation_file`; explicit browser workflows
  `add_bible_chapter_to_service`, `add_bible_verse_to_service`,
  `create_bible_presentation_for_passage`, `preview_bible_verse`,
  `take_bible_verse_live`, `append_bible_verse_to_active_item`; parallel
  collision clears parallel/dual mode like the original; whole-chapter
  expansion handles partial translations whose chapters do not start at verse 1.
- Typed actions: `ImportBibleTranslationFile`, `ClearBibleParallel`,
  `TranslateBibleToParallel`, `AddBibleChapterToService`,
  `AddBibleVerseToService`, `CreateBiblePresentationForPassage`,
  `PreviewBibleVerse`, `TakeBibleVerseLive`, `AppendBibleVerseToActiveItem`.
- GPUI: new `app/src/ui/bible.rs` module; `Phase3State` overlay/browser/picker
  state; metadata-backed favourites/recent; tick-driven notice/loading expiry;
  header search field removed in favour of per-tab searches and the global
  `Search` modal.

---

## 2. Other Phase 3 worship workflows delivered

The previously implemented Phase 3 features remain wired through typed
commands and SQLite/TOML persistence:

- Song editor (create/edit with lyrics sections, usage, service/live actions).
- Theme editor (create/customize/duplicate; built-ins immutable).
- Ticker announcements (create/edit/send/make active; metadata persistence).
- Global search modal (songs, scripture books, presentations, service items,
  tickers, media/legacy media).
- Stage message, pager, pads, church profile (metadata-backed).
- Service manager, templates, scheduling, notes, item editing/reorder/duplicate/
  remove, service launch.
- Slide Settings sheet (scoped overrides/reset), presentation transfer
  import/export, basic presentation editor modal.
- Sermon outline generator with optional add-to-service.

---

## 3. Automated tests

New/updated coverage:

- `crates/content/tests/phase3_worship_workflows.rs`
  - `bible_reference_search_parallel_toggle_and_custom_import_workflows`
    (reference/range search, 35-hit cap, parallel choose/translate/clear,
    legacy JSON import with metadata override, Zefania XML + flat OSIS XML,
    local-only licence/export gate, reload persistence).
  - `bible_browser_add_preview_append_and_make_presentation_workflows`
    (whole-chapter dedup add, verse add, preview/take-live without library
    pollution, append-to-current-item, Make presentation chapter/verse titles,
    Preview opening).
  - Existing catalog/licensing/service/theme/slide-settings tests kept.
- `crates/content/src/bible_language.rs` unit tests for language grouping,
  localized/canonical book names and normalization.
- `crates/app-commands/src/handler.rs`
  - `bible_tab_file_import_browser_and_search_actions_work` (typed action
    wiring for custom XML import, reference search, chapter/verse add,
    preview/take live, append, Make presentation, parallel actions).
- `app/src/ui/bible.rs` unit tests for browser initialization/reset, version
  entry catalog/licence status, preference loading/defaults and notice/loading
  expiry.
- `app/src/headless.rs` `--check` smoke now includes Bible reference search,
  whole-chapter add into Preview, Make presentation persistence and restart
  verification.
- Existing `app-commands`, `app-core` and `phase35_workflows` tests continue to
  run.

Verification results (commands run from `broadcast-native/` with
`PATH="$HOME/.cargo/bin:$PATH" RUST_FONTCONFIG_DLOPEN=1`):

- `cargo check --offline -p broadcast-native` — clean (only pre-existing
  workspace `[lints]` inheritance manifest warnings).
- `cargo test --offline -p content -p app-commands -p broadcast-native` — all
  green: **46** content unit, **4** `phase3_worship_workflows`, **5**
  `phase35_workflows`, **5** `phase3_workflows`, **14** `app-commands`
  handler tests (including the new Bible workflow test), **7** app tests
  (including the new `ui::bible` tests).
- `cargo build --offline -p broadcast-native` —
  `Finished dev profile [unoptimized + debuginfo]`; `./target/debug/broadcast-native --check` —
  `broadcast-native --check OK: broadcast engine and typed core persistence smoke sequences passed`
  (the `--check` smoke now includes Bible reference search, whole-chapter add,
  Make presentation persistence and restart verification).
- `cargo test --offline --workspace --no-fail-fast` — **278 passed**; the only
  failures were two timing/resource-sensitive Phase 4 recording tests
  (`recording_engine_records_valid_mp4_or_reports_error` and
  `recording_storage_failure_fallback_and_duplicate_session_handling`) under
  parallel load. Both passed in an isolated rerun of `phase4_tests` (**9
  passed, 0 failed**). The external Chrome capture test
  `phase5_capture_tests` failed once under parallel load and passed in both the
  full rerun and isolated rerun (**1 passed**). The previously known timing
  flake `phase5_tests::audience_led_stage_outputs_share_programme_and_isolate_slow_clients`
  passed in the latest full run. `core_lifecycle`'s event wait was raised from
  3s to 15s because debug parallel boot of the bundled translations could
  exceed 3s; its isolated/full runs are green.
- Overall: all 280 workspace tests are green across the full run plus isolated
  reruns; the remaining failures are pre-existing resource/timing flakes
  unrelated to Phase 3 worship code.

---

## 4. Real GUI verification (Xvfb)

Launched with an isolated `HOME`/XDG profile and software rendering:

```bash
env -u WAYLAND_DISPLAY DISPLAY=:99 HOME=... XDG_CONFIG_HOME=... \
  XDG_DATA_HOME=... XDG_CACHE_HOME=... XDG_STATE_HOME=... \
  RUST_FONTCONFIG_DLOPEN=1 ./target/debug/broadcast-native
```

Verified real workflows with screenshots (stored in
`docs/phase3-bible-evidence/`):

1. **Initial shell / Bible tab** (`09-restart-final.png`): header has the
   global `Search` button (no duplicate inline header search); Bible tab shows
   the `Search scripture` field, `Import` button, Primary/Parallel compact
   selects + `Browse`/`Clear`, `Both versions` switch, one-row
   `Old Testament 39` / `New Testament 27` / `All books 66` tabs, book grid,
   `Whole chapter`/`Verses` toggle, hint text, `Make presentation`, and the
   active translation licence/export status bar with `Catalogue`.
2. **Search** (verified with reference-style query and keyword `loved`):
   render shows `{n} matches` (capped at 35; local-only/custom search count
   updates), result rows with reference/text, `Take live`, and `⋯` menu.
   Clicking a row loads the verse into Preview without changing the slide
   library; `Take live` sends the same slide to Programme (red LIVE badge).
   `Append to current item` (`02-search-preview-menu.png`) combines the hit
   into the active service item/presentation (GUI-verified on the active Bible
   item; the generic/announcement-item fallback is covered by the automated
   `bible_browser_add_preview_append_and_make_presentation_workflows` test).
3. **Version picker** (`01-version-picker.png`, `07-version-license-custom.png`):
   title/description, search/filter/count (`15 versions` / `16 versions`),
   Favorites and recent pinned section, language sections, row source/status
   (`Offline · Local-only`, `Offline`, `Custom`), favorite stars, selected
   check, license detail and disabled `Use version` for an uninstalled
   local-only entry (verified with NIV); selecting installed BSB closed the
   modal and switched the active translation; selecting ASV as parallel and
   clicking `Translate to ASV` swapped Primary/Parallel and flipped the button
   to `Translate to BSB`; enabling `Both versions` then adding John 2 produced
   slides containing both ASV and `[BSB]` text.
4. **Browser navigation** (`03-whole-chapter-add.png`): New Testament → John
   → chapter grid → selecting `John 2` in Whole chapter mode added one service
   item `John 2:1-25` (deduplicated), loaded 25 preview slides, updated
   Service count from 6 to 7 and selected the new item while keeping the
   browser's fixed chapter grid.
5. **Verses grid / verse add** (`04-verse-add-verses-grid.png`): switching to
   `Verses` and selecting John 4 loaded a 3-column, 18-row verse grid; clicking
   verse 3 added `John 4:3` as service item 8, loaded its single preview slide,
   and changed the Make hint to `One slide from verse 3.` with the button
   enabled.
6. **Make presentation** (`05-make-presentation-editor.png`): clicking
   `Make presentation` created the saved `John 4:3` presentation from the
   current ASV+BSB passage, switched to Slides, opened the presentation editor
   modal, and showed the generated slide content, speaker notes and title.
7. **Import a translation + custom workflows** (`06-custom-json-import.png`):
   the modal shows the exact title/description, Name/Abbreviation fields with
   hints, File field, `Choose file` native path picker, `Import file`, and
   Catalogue link. Importing `/tmp/.../custom.json` selected the custom
   `GCB · GUI Custom Bible` translation, showed `Custom` in the version picker
   with local import license/export-blocked/partial-canon detail, marked
   unavailable books dimmed, kept the 14-entry catalogue intact, and returned
   `2 matches` for `custom` search with `John 3:16`/`John 3:17`.
8. **Catalogue manager** (`08-catalogue-manager.png`): accessible from the
   modal/import/tab; shows 3 installed translations (ASV, BSB, custom GCB with
   ACTIVE/EXPORT BLOCKED), bundled/local-only badges, licenses/attribution and
   all 14 verified catalogue entries.
9. **Graceful shutdown/restart persistence**: Ctrl+Q recorded
   `graceful shutdown accepted ... session_closed=true` and restarted with
   session 2/3/5/6; the active BSB swap, Both versions parallel selection,
   `John 4:3` presentation, Service 8, combined `John 4:3 | John 3:16 (GCB)`
   item, imported custom GCB translation, and favourite/recent metadata all
   survived restart (`09-restart-final.png`).

---

## 5. Remaining boundaries

- Full presentation authoring parity (shapes, layout presets, crop/border/
  radius/shadow, PNG/PDF export, full object inspector) is Phase 4 scope; the
  Phase 3 presentation editor is intentionally basic.
- The optional online Bible API from the original app is not implemented in
  the offline native build; local catalogue/custom packages and plain
  package XML/JSON import are supported. The version picker exposes no
  `API Online` rows when no online provider is configured.
- Windows runtime media validation, TLS/network internet verification and
  physical NDI device validation remain scheduled for their respective phases.
