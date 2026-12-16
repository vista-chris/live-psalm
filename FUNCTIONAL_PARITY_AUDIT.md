# Live Psalm 2.0 — Functional Parity Audit (Phase 3.5)

**Audit date:** 2026-12-15  
**Reference:** legacy Electron/React application in `live-psalm/` (git HEAD
`ed036af`, "fix: restore backgrounds after restart and preserve numbered Bible
books")  
**Target:** Rust/Slint implementation in `crates/` and `apps/live-psalm/`

This is the Phase 3.5 entry audit. It records the behaviour of the original
application as actually implemented in its React/TypeScript source, what the
Rust/Slint rewrite did at the start of Phase 3.5, and the correction required.
"Original limitation" notes are not automatically reproduced as bugs.

Status terms: **Complete**, **Partial**, **Missing**, **Incorrect**.

---

## 1. Presentation management

| Field | Audit finding |
| --- | --- |
| Original feature | `PresentationLibraryStore` keeps independent design documents separate from service slides. The Presentations tab creates, selects, searches, opens in the editor and deletes documents. `PresentationEditor` supports New, Open, Save, Save As copy, Delete, import JSON and export JSON, PNG and PDF. Selecting a Presentation adds/refreshes a service item, and editor autosave keeps that item current. |
| Current implementation | `ContentWorkspace` owns persistent `Presentation` documents with stable ids, create/open/duplicate/delete and SQLite persistence. The Slint Presentations tab only selects a document; New and Import were notices; search is disabled; delete is not exposed in the tab. Presentation command variants exist but there is no import/export presentation-JSON UI path. |
| Status | **Partial** |
| Behavioural difference | Core library operations are durable, but the library UI lacks create/import/delete/search/export. Adding a presentation to the service is not exposed from the tab. The original "Save As" copy workflow is only available through the core duplicate command, not the UI. |
| Required correction | Wire real New, filter, open/editor, edit/delete, duplicate and add-to-service actions in the Presentations tab. Provide save-as-copy and JSON export/import at the command/API layer; expose file pickers or truthful path-based dialogs. Keep documents independent from service snapshots. |
| Verification | UI unit tests for each callback, core tests for create/duplicate/delete/import/export, and an end-to-end test: create deck → add to service → edit/autosave → restart → service still resolves the updated document. |

## 2. Presentation Slides

| Field | Audit finding |
| --- | --- |
| Original feature | A design document has ordered slides with stable ids. `SlideNavigator` adds, duplicates, deletes, reorders, selects and multi-selects slides. Slides carry backgrounds, transitions, notes and ordered objects. The editor has undo/redo, clipboard, z-order, multi-selection, slide preview and send-to-Preview/Live. |
| Current implementation | `Presentation` owns `Vec<Slide>`; `PresentationEditor` supports add/duplicate/delete/move/reorder/select slides, multi-selection, copy/paste, undo/redo, send to Program (not Preview), hidden slides and notes. The Slint editor navigator has add/duplicate/delete buttons and object actions. Native type names still use ambiguous `Slide`; no per-presentation settings object exists. |
| Status | **Partial** |
| Behavioural difference | Core slide operations are reliable and tested. Missing original authoring depth (layouts, z-order/grouping, shape objects and some inspector controls). There is no explicit "send slide to Preview" (the editor mutates Preview through the same workspace). Internal naming does not distinguish presentation slides from service/legacy slide rows. |
| Required correction | Rename the domain type to `PresentationSlide` and keep service/legacy projections explicitly named. Keep slide operations through `PresentationEditor`. Add missing slide actions where supported by the original (for example explicit preview selection, notes editing and copy/duplicate/paste). |
| Verification | Editor unit tests and UI callback tests for every slide operation; round-trip persistence; Preview/Program selection tests. |

## 3. Slide Settings

| Field | Audit finding |
| --- | --- |
| Original feature | **Slide Settings is not Presentation Slides.** It is a separate inspector sheet for slide styling. It supports scopes **All content / Bible slides / Song slides**, edits a `Theme`-based style (main text size, top/bottom band sizes and visibility, main vertical alignment, font family/weight/case, colour, alignment, scrim/blur/shadow, background and slide text/notes), stores Bible and song scopes as independent partial overrides, resets a scoped override to the base theme, and resolves the appropriate theme per slide. Song/Bible scopes default main size to 100/120 unless customised. |
| Current implementation | No Slide Settings model or sheet existed. The centre workspace button labelled "Slide settings" opens the Presentation Editor. Only per-element typography and per-slide background/transition commands exist; there is no global/Bible/song scoped style state. |
| Status | **Incorrect / Missing** |
| Behavioural difference | The current UI conflates the two concepts, directly violating the original workflow. Song and Bible slide styling cannot be customised independently and the theme does not apply consistently to generated slides. |
| Required correction | Add an explicit `SlideSettings` model to the content workspace with an active base theme plus independent `global_overrides`, `bible_overrides` and `song_overrides`; resolve styles for scope/slide kind. Add a dedicated Slide Settings sheet accessible from the Centre toolbar and Header menu, never by opening the Presentation Editor. Apply resolved settings when generating/rendering song and Bible slides. |
| Verification | Core tests for scope resolution, override persistence and reset; UI test that the Slide Settings button does not open the editor; integration test that changing Bible settings changes Bible slides but not song slides. |

## 4. Slide editing

| Field | Audit finding |
| --- | --- |
| Original feature | The design editor supports text, image, video and shape objects; text content, font, weight, size, colour, alignment, vertical alignment, line height, tracking, case, outline, shadow, padding, fill, autofit/wrap; image fit/crop/radius/border/shadow; video properties; drag/resize/rotate; z-order, grouping, locking, visibility, alignment; layouts; copy/paste/duplicate/delete; undo/redo with keyboard shortcuts; presentation preview; export. |
| Current implementation | Elements: text, image, video-reference. Text supports family,size,colour,bold,italic,underline,alignment,line-height,tracking,outline,shadow. Images support fit, bounds, rotation, opacity, visibility, lock. Video is a reference placeholder. Core supports select/multi-select, nudge, bounds, copy/paste, delete, undo/redo, backgrounds and transitions. UI exposes basic insertion/formatting/background, not shape objects, crop/border/shadow/radius controls, layout presets, grouping, z-order, alignment or full inspector fields. |
| Status | **Partial** |
| Behavioural difference | The "closest to original" editor is functional for basic slides, but not feature-complete against the original object model and inspector. Some original objects would be lost if imported from original JSON. |
| Required correction | Expand the document model and renderer with shape objects, image crop/border/radius, text transformation/background/padding/autofit, z-order and grouping; implement corresponding editor commands, UI inspector controls and layout presets. Provide a JSON import path and version migration for original documents. |
| Verification | Model validation/serialization tests for every object type; renderer tests for shape and styled text/image output; editor tests for transforms/z-order/group/crop; parity checks against original JSON fixtures. |

## 5. Song Library

| Field | Audit finding |
| --- | --- |
| Original feature | Songs tab searches by title/artist, lists song title/artist/section count, row click adds the song to the service, New song opens the editor, per-song menu renames/edits, adds to service, pins or deletes. Songs are saved in local storage; service packages include songs. Search is simple title/artist matching; sorting/categories/collections are not present. |
| Current implementation | Core has persistent songs with title, authors, copyright, language, categories, tags, key/tempo, typed sections and arrangements; search matches title/authors/lyrics/tags/categories/language/key; JSON collection import/export exists. Slint Songs tab only filters and selects a row. New song, edit, delete, add-to-service and go-live are absent/notices. Song output in the restored UI is read-only. |
| Status | **Partial / Incorrect for the shell UI** |
| Behavioural difference | Core capabilities exceed original, but the active UI does not perform the original song workflows. Row click only selects; no editor, no add/go-live/delete. `SongRow` uses the combined author label and does not expose edit/delete affordances. |
| Required correction | Wire New song, Edit/Rename, Delete (with confirmation), Add to service, Go live and selection preview to the content commands. Add a Slint Song Editor dialog reproducing the original raw-lyrics editor, section shortcut insertion, preview, save to library, save-and-add-to-service and save-and-go-live. Keep rich metadata fields where they support original data. Ensure conversion uses resolved song slide settings. |
| Verification | UI callback tests, song CRUD tests, conversion tests, service add/go-live tests, restart persistence tests and search/filter tests. |

## 6. Song Editor

| Field | Audit finding |
| --- | --- |
| Original feature | A modal with title, artist and raw lyrics textarea; section shortcut buttons insert headings at the caret; the text is parsed into sections (Verse 1/2/3, Chorus, Pre-Chorus, Bridge, Tag, Outro/Ending, blank-line breaks); live slide preview; import a `.txt` lyrics file; actions Save to library, Save and add to playlist, Save and go live; existing edit preserves song id. |
| Current implementation | No song editor UI. Core has `Song`, section kinds and an arrangement model, but no parser from the original raw-lyrics text format. UI has no import-from-text-file path and no modal. |
| Status | **Missing** |
| Behavioural difference | Users cannot create or modify songs in the application. Core model is richer than the original two-field artist/author model but lacks an `artist` field for exact parity. |
| Required correction | Add `ImporterService::parse_lyrics_to_song`-equivalent in Rust (`Song::from_plain_lyrics`) and a Slint Song Editor modal with title, artist, author, language/key/categories/copyright fields, raw lyrics, section shortcut buttons and live preview. Preserve original parsing semantics and add arrangement handling without discarding original sections. |
| Verification | Parser tests against original examples; modal callback tests for save actions; editing-round-trip test; go-live test verifying Preview/Program content. |

## 7. Bible Library

| Field | Audit finding |
| --- | --- |
| Original feature | Primary and parallel translation selectors, translation browser/import, keyword search, whole-chapter/verse modes, book/chapter/verse browser, preview, translation-in-place, add chapter/verse to service, add-and-go-live, Scripture background and slide settings, per-verse slides with reference title and translation subtitle. Bundled translations include public-domain and proprietary texts; custom XML and online API translations are separate features. |
| Current implementation | Core supports multiple translations (bundled public-domain ASV and BSB), books/chapters/verses, translation switching, passage ranges, search, JSON translation import/export with licence metadata, and passage-to-presentation generation (currently reference title slide plus multi-verse chunks). Legacy Slint tab has book/chapter/verse browsing and primary translation selection; keyword search, import, parallel translation and whole-chapter mode are disabled/notices. No add-to-service or go-live buttons. |
| Status | **Partial** |
| Behavioural difference | Core data architecture is robust and licence-aware, but the active UI offers only browsing. Slide grouping differs from original (one slide per verse, reference band, translation subtitle). Whole-chapter toggle is local and not connected. Parallel translation is absent. |
| Required correction | Enable keyword search UI and store search results in core; enable Bible package import UI/file path; wire whole-chapter mode; add Add to service and Go live actions; align slide creation with original per-verse generation and reference/translation bands; implement parallel translation display if supported by the resolved model; do not bundle restricted translations. |
| Verification | Core test for search/import/licence; UI callback tests; generation shape tests; service/persistence round trips; Preview/Program tests. |

## 8. Bible passage selection

| Field | Audit finding |
| --- | --- |
| Original feature | Inline browser with Old/New Testament grouping, book grid, chapter grid, verse grid, whole-chapter toggle, selection preview, add selected chapter/verse to service or go live, translation switching, range selection from verse mode. |
| Current implementation | Core passage selection validates book/chapter/range and supports `select_passage`. Slint browser has books/chapters/verses grids, primary translation switching and local whole-chapter toggle; it stores a single verse/range in selection state but lacks add/go-live buttons, verse range interaction, and search results. |
| Status | **Partial** |
| Behavioural difference | Selection exists but the operator cannot complete the add-to-service/go-live workflow from the Bible tab. Whole-chapter button does not change the core passage. No result preview list from search. |
| Required correction | Connect whole-chapter state to content selection, expose passage preview, add-to-service and go-live commands, replace local disabled search with core search results, and support Testament grouping and chapter navigation consistent with original. |
| Verification | UI callbacks; core selection tests; whole-chapter and range tests; add/service/go-live integration tests. |

## 9. Service Manager

| Field | Audit finding |
| --- | --- |
| Original feature | The right-side Service panel shows the playlist with header, ordered items and expansion. Add menu creates section headings, songs, scripture, media, sermon, announcements, countdowns. Item menu supports preview, rename, duplicate, move up/down/remove. More menu loads six templates, expands slides, clears items and deletes the service. Item slide expansion and selection are supported. |
| Current implementation | Core `ServiceLibrary` supports multiple named services, templates, item CRUD, ordering, notes and persistence. Slint Service panel shows item rows and selection only. Add/More menu entries were notices; row context menu options are disabled; no service selector, rename/duplicate/delete/clear, template loading or notes editing in the shell. Service title is hardcoded "Sunday Morning Gathering" in the projection. |
| Status | **Partial** |
| Behavioural difference | Backend exists but UI is mostly read-only and does not reproduce original service planning workflows. The projection hides selected service variants and new items cannot be authored. |
| Required correction | Wire Service Add menu to real typed actions, Service More/templates to core templates, item context actions rename/duplicate/move/remove/preview, expandable slide rows, and service CRUD/selection. Project actual selected service title/meta. Preserve original list-of-slides presentation within the current model. |
| Verification | UI callback tests and core service CRUD/template/order tests; persistence across restart; item action tests. |

## 10. Service planning and execution

| Field | Audit finding |
| --- | --- |
| Original feature | Selecting an item previews its first slide; double-click/Take live sends it; selecting a slide previews it; Enter takes preview live; Space/arrows advance slides; Alt+Up/Down switches items; item/slide preview does not go live until explicit action. Songs/Bible generate slides and reuse content references. Editing a presentation updates its service item. Service package import/export. |
| Current implementation | Core `launch_service_item` loads/generates presentations and marks Preview; Program send is explicit. UI item click only selects the item in the content workspace; service item selection does not load its presentation into Preview. Program controls in the bottom bar were still notices at audit time (despite content commands). Preview/Program projection is partly legacy. |
| Status | **Partial / Incorrect** |
| Behavioural difference | The operator cannot run a service end-to-end from the service panel; selecting a service item does not retrieve its content. Some original keyboard and navigation behaviours are missing. |
| Required correction | Wire item selection/preview to `LaunchServiceItem`/preview load without sending live, item/slide navigation to Preview selection, Program next/previous/black/clear/take to real actions, and source-update propagation for presentations. Implement service-item to slides display in the centre workspace. |
| Verification | End-to-end test with a service containing song, Bible, presentation and announcement: launch each, Preview shows expected slides, Take live sends, Program next advances, restart retains order and references. |

## 11. Preview and Program

| Field | Audit finding |
| --- | --- |
| Original feature | Preview and live/program are independent. Preview is selected with clicks; Enter sends Preview live; Program advances independently; slide selection and navigation; black, clear, logo, freeze, stop-media emergency states are mutually exclusive; transition settings. |
| Current implementation | Core Preview/Program are independent snapshots with revisions, send, next/previous/goto, black/clear/restore and transition override. Slint Center still visualises the legacy `WorkspaceState` single slide; centre Take live works, but BottomBar Black/Clear/Logo/Freeze remained notices at audit time. Preview monitor selection uses legacy workspace; no Program monitor card distinct from Preview? Center has multiple monitors including program? Needs verification. |
| Status | **Partial** |
| Behavioural difference | Program state is real in core, but UI controls for black/clear and Program navigation were not all connected; emergency states are not mutually exclusive. Preview/Program monitors depend on legacy projection and may not show real Program state. |
| Required correction | Bind Black/Clear/Restore/Next/Prev to content commands, project real Program/Preview state and slide content into the monitors, make emergency modes mutually exclusive where original semantics require, and ensure all connected output plans use the Program revision. |
| Verification | UI callback tests; Preview/Program independence tests; black/clear toggle tests; output plan revision consistency tests; visual/monitor projection tests. |

## 12. Audience and Stage outputs

| Field | Audit finding |
| --- | --- |
| Original feature | Electron main process opens separate audience/stage/LED windows on selected displays. Output window content mirrors Program, including black/clear/logo/freeze, stage displays current/next/notes/clock, and display hotplug recovery. |
| Current implementation | Native X11 RandR / Windows display enumeration exists; output manager assigns Audience/Stage with resolution/aspect/fullscreen, handles disconnect/recovery; native Slint output windows render real frames; header menu toggles audience/stage on first/second displays. No per-display chooser or explicit resolution/aspect controls in UI; LED output role absent. |
| Status | **Partial** |
| Behavioural difference | Core and native window management are functional and tested at plan level, but UI only auto-assigns primary/secondary displays and cannot choose a specific display, set resolution/aspect, or manage outputs beyond the two toggles. LED wall special role is not implemented. |
| Required correction | Add an output manager dialog listing detected displays, assignments, roles, resolution/aspect/fullscreen controls and recovery state; keep header toggles as shortcuts; document LED-specific out-of-scope where appropriate. |
| Verification | UI tests for assignment callbacks; core multi-display/disconnect tests; native window smoke under Xvfb; manual physical two-display verification note. |

## 13. Persistence and project management

| Field | Audit finding |
| --- | --- |
| Original feature | Songs, themes, settings, playlist, Bible translation metadata, presentations in IndexedDB and service packages exported/imported as `.worshipflow` JSON. Presentation documents have own JSON import/export. Original has no SQLite; service package includes playlist/songs/themes/media references but not media blobs. |
| Current implementation | SQLite schema v2 `content_documents` holds presentations, songs, services, templates, themes, Bible translations and metadata; incremental transactions; portable `live-psalm-project` v1 with validation and licence-aware Bible omission; song and Bible collection formats; project JSON command/file APIs. UI lacks file pickers and project import/export forms; only notices. Editor menu has Project import/export notices. |
| Status | **Partial** |
| Behavioural difference | Persistence is significantly stronger than original, but the UI still cannot import/export project files, per-presentation JSON, or service packages. No legacy import of `.worshipflow`/Electron storage. |
| Required correction | Add truthful path-based or native file-dialog project/package import/export flows; provide original `.worshipflow` import compatibility where feasible; document legacy Electron IndexedDB import as unsupported/limitation if not implemented. Keep atomic writes and validation. |
| Verification | Persistence/restart tests (already present), project portability and validation tests, UI path flow tests. |

## 14. Navigation and general UI

| Field | Audit finding |
| --- | --- |
| Original feature | Studio shell: 48px header, library tabs (Songs, Bible, Ticker, Media, Themes, Presentations), Preview/Program center, Service panel, bottom production bar, dialogs/menus, status feedback. Presentation editor is a separate full-screen mode opened from the library or toolbar. |
| Current implementation | Shell restored visually close. Audit found remaining Phase 2 placeholders: bottom black/clear/logo/freeze notices, disabled search/import controls, hardcoded service title, "Session preview" label, Phase 2 notices in editor/menus, "Slide settings" opening the presentation editor, song/Bible read-only actions, missing add-to-service affordances, alignment drift in several components. |
| Status | **Partial** |
| Behavioural difference | The interface visually resembles the original but several controls are decorative or mislabeled; the Phase 3UI wiring was incomplete. Icon/text alignment inconsistencies exist across list rows, buttons, tabs and inspector controls. |
| Required correction | Remove Phase 2 placeholder language; connect every active control; add missing original controls; fix alignment using layout primitives and consistent sizing; preserve the visual system. |
| Verification | Slint UI tests with accessible actions; visual/manual checks at default and resized window sizes; textual audit of placeholder notices; grep for "Phase 2". |

## 15. Settings and configuration

| Field | Audit finding |
| --- | --- |
| Original feature | Settings dialog covers profile, themes, fonts, transitions, projector layout, Bible API/translations, parallel Bible toggle, ticker targets, OBS/network, audio/video devices, countdown, default backgrounds, and more. Settings persist in localStorage. |
| Current implementation | TOML configuration persists theme, navigation section, window size and app settings such as theme preference. UI settings modal mostly presentational for Phase 1/2 preferences. Slide Settings styles are missing; transitions are partially wired; Bible parallel toggle not present; font upload not implemented; Ticker/OBS/NDI/audio remain explicitly out of scope. |
| Status | **Partial** |
| Behavioural difference | Native core config handles foundation settings; content-related settings (slide settings, transitions, parallel Bible, output config) are split across content workspace and UI and not unified. Many original advanced settings belong to later phases. |
| Required correction | Persist Slide Settings and relevant content settings in the content workspace; connect native Settings controls that are in scope (theme, slide settings, transitions, outputs). Keep Phase 4 settings explicitly diagnostic/unavailable rather than decorative. |
| Verification | Settings persistence tests, UI callback tests, restart tests, and a documented list of deferred Phase 4 settings. |

---

## Original implementation limitations observed

These are recorded as reference limitations, not automatically reproduced as
bugs:

- Service slides and presentation editor documents were separate models; the
  service kept self-contained slide snapshots, while editor documents were
  stored in a presentation library. Phase 3 unified them under durable
  presentations, so the rewrite must deliberately retain the service semantics
  (item launch references source content and updates when source changes).
- Song import/export at the library level did not exist; only the editor
  accepted a text file, and service packages carried songs. The scope in this
  audit treats per-song text import and service-package export as the original
  workflows. The Phase 3 collection import/export is an additional capability.
- Song parsing was heuristic: blank lines could split verses, headings were
  matched by prefix, and the default section was always "Verse 1". This should
  be reproduced deliberately with tests, not treated as a general-purpose
  format parser.
- Slide settings were independent partial overrides per scope, not separate
  theme presets. Applying a new base theme retained section overrides in the
  current code path, even though older documentation implied a reset.
- Bible parallel translations and per-verse translation override were present
  in the original; some online/API and proprietary translation data cannot be
  bundled in the native rewrite for licensing reasons.
- Original state was largely in browser storage with asynchronous localStorage
  writes and IndexedDB for media/fonts; there is no automated migration from
  that store. The native rewrite uses SQLite and portable project files.
- Several original controls were also incomplete or depended on Electron media
  components (broadcast, OBS, NDI, streaming, audio/video devices, LED wall).
  These belong to later phases and are not Phase 3.5 parity targets.

## Audit conclusions and correction order

1. The Rust content core is substantially ahead of the active Slint UI. The
   highest-priority gap is **UI wiring**, not new core domain work.
2. The most serious architectural/naming defect is the conflation of
   **Presentation Slides** with **Slide Settings** and the generic `Slide`
   domain type. Phase 3.5 must introduce `PresentationSlide` and `SlideSettings`
   explicitly, with a separate settings sheet.
3. Song, Bible and Service modules need complete authoring/execution workflows
   in the shell UI, not just backend APIs.
4. Preview/Program controls and monitors need to bind to the real Phase 3
   content runtime, and the remaining Phase 2 placeholder notices must be
   removed or converted to real actions.
5. After functionality is wired, run a visual alignment pass across shell,
   library, service, editor, dialog and menu components.
6. Tests and reports must be updated only after each workflow is connected
   through the core and persisted.

The detailed post-audit corrections are tracked in
`UI_FIDELITY_AUDIT.md`, `UI_FIDELITY_CORRECTIONS.md`,
`PHASE_3_5_TEST_REPORT.md` and `PROJECT_STATUS.md`.
