//! Typed Phase 3 content actions.
//!
//! The actions form the complete operator/API surface for presentations,
//! songs, Bible passages, service planning, Preview/Program, outputs and
//! project import/export. They are serializable so hosts, tests and the UI can
//! exercise the same command path.

use content::{
    BibleFormatOptions, BibleSearchScope, Bounds, Color, Display, ElementAlignment,
    ImageEffectsPatch, ImageFit, ImportPolicy, MediaAsset, MediaBackground, OutputResolution,
    OutputRole, PresentationMetadata, ServiceItem, ServiceTemplate, ShapeKind, ShapePatch,
    SlideSettingsScope, SlideStyleOverrides, Song, SongFilter, SongUsageAction, TextStyle,
    TextStylePatch, Theme, Transition, VideoEffectsPatch,
};
use serde::{Deserialize, Serialize};

/// Presentation editor operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PresentationEdit {
    /// Add an empty slide after the active slide.
    AddSlide,
    /// Duplicate selected slides.
    DuplicateSelectedSlides,
    /// Delete selected slides, keeping at least one.
    DeleteSelectedSlides,
    /// Move a slide to a new index.
    MoveSlide {
        /// Slide to move.
        slide_id: String,
        /// Destination index.
        new_index: usize,
    },
    /// Replace the complete slide order.
    ReorderSlides {
        /// Full permutation of slide ids.
        order: Vec<String>,
    },
    /// Select a slide.
    SelectSlide {
        /// Slide identifier.
        slide_id: String,
        /// Add to the multi-selection instead of replacing it.
        additive: bool,
    },
    /// Select exactly these slides.
    SelectSlides {
        /// Slide identifiers.
        slide_ids: Vec<String>,
    },
    /// Select an element on the active slide.
    SelectElement {
        /// Element identifier.
        element_id: String,
        /// Add to the multi-selection instead of replacing it.
        additive: bool,
    },
    /// Select every element on the active slide.
    SelectAllElements,
    /// Clear element selection.
    ClearElementSelection,
    /// Move the active slide forward or backward.
    StepSlide {
        /// Relative movement.
        delta: i32,
    },
    /// Add a formatted text element.
    AddText {
        /// Text content.
        content: String,
        /// Element bounds.
        bounds: Bounds,
        /// Formatting.
        style: TextStyle,
        /// Optional layer name.
        name: Option<String>,
    },
    /// Add an image element.
    AddImage {
        /// Media path.
        source: String,
        /// Element bounds.
        bounds: Bounds,
        /// Scaling mode.
        fit: ImageFit,
        /// Alternative text.
        alt_text: String,
    },
    /// Add a video reference.
    AddVideo {
        /// Media path.
        source: String,
        /// Element bounds.
        bounds: Bounds,
        /// Optional poster image path.
        poster: Option<String>,
    },
    /// Add a shape element.
    AddShape {
        /// Shape primitive.
        shape: ShapeKind,
        /// Element bounds.
        bounds: Bounds,
        /// Fill colour.
        fill: Color,
        /// Optional layer name.
        name: Option<String>,
    },
    /// Replace text content of a text element.
    SetTextContent {
        /// Element identifier.
        element_id: String,
        /// New text.
        content: String,
    },
    /// Apply a partial style update.
    UpdateTextStyle {
        /// Element identifier.
        element_id: String,
        /// Style patch.
        patch: TextStylePatch,
    },
    /// Replace element geometry.
    SetElementBounds {
        /// Element identifier.
        element_id: String,
        /// New bounds.
        bounds: Bounds,
    },
    /// Update image source, fit or alternative text.
    UpdateImage {
        /// Element identifier.
        element_id: String,
        /// New source.
        source: Option<String>,
        /// New fit.
        fit: Option<ImageFit>,
        /// New alternative text.
        alt_text: Option<String>,
    },
    /// Update video metadata.
    UpdateVideo {
        /// Element identifier.
        element_id: String,
        /// New source.
        source: Option<String>,
        /// Replace or clear the poster.
        poster: Option<Option<String>>,
        /// Autoplay hint.
        autoplay: Option<bool>,
        /// Loop hint.
        loop_playback: Option<bool>,
        /// Muted hint.
        muted: Option<bool>,
    },
    /// Apply a partial update to a shape element.
    UpdateShape {
        /// Element identifier.
        element_id: String,
        /// Shape property patch.
        patch: ShapePatch,
    },
    /// Apply image crop, border, radius, shadow and aspect-lock properties.
    UpdateImageEffects {
        /// Element identifier.
        element_id: String,
        /// Image effects patch.
        patch: ImageEffectsPatch,
    },
    /// Apply video framing, effects and playback properties.
    UpdateVideoEffects {
        /// Element identifier.
        element_id: String,
        /// Video effects patch.
        patch: VideoEffectsPatch,
    },
    /// Rename an element layer.
    SetElementName {
        /// Element identifier.
        element_id: String,
        /// New layer name.
        name: String,
    },
    /// Update element geometry, rotation and opacity.
    SetElementTransform {
        /// Element identifier.
        element_id: String,
        /// New bounds, when changing geometry.
        bounds: Option<Bounds>,
        /// New clockwise rotation in degrees.
        rotation_degrees: Option<f32>,
        /// New opacity 0..=1.
        opacity: Option<f32>,
    },
    /// Move an element to a new paint-order index.
    ReorderElement {
        /// Element identifier.
        element_id: String,
        /// Destination index (0 = bottom/back).
        new_index: usize,
    },
    /// Group selected elements.
    GroupSelectedElements,
    /// Ungroup selected elements.
    UngroupSelectedElements,
    /// Duplicate selected elements in place.
    DuplicateSelectedElements,
    /// Align selected elements.
    AlignSelectedElements {
        /// Alignment operation.
        alignment: ElementAlignment,
    },
    /// Apply a built-in layout to the active slide.
    ApplyLayout {
        /// Layout preset identifier.
        layout_id: String,
        /// Replace existing elements instead of appending.
        replace: bool,
    },
    /// Show or hide an element.
    SetElementVisible {
        /// Element identifier.
        element_id: String,
        /// Visibility.
        visible: bool,
    },
    /// Lock or unlock an element.
    SetElementLocked {
        /// Element identifier.
        element_id: String,
        /// Lock state.
        locked: bool,
    },
    /// Delete selected elements.
    DeleteSelectedElements,
    /// Move selected elements by a delta.
    NudgeSelectedElements {
        /// Horizontal delta.
        dx: f32,
        /// Vertical delta.
        dy: f32,
    },
    /// Copy selected elements, or selected slides when no element is selected.
    CopySelection,
    /// Paste clipboard contents.
    Paste,
    /// Undo the most recent edit.
    Undo,
    /// Redo the most recently undone edit.
    Redo,
    /// Rename a slide.
    SetSlideName {
        /// Slide identifier.
        slide_id: String,
        /// New name.
        name: String,
    },
    /// Set presenter notes.
    SetSlideNotes {
        /// Slide identifier.
        slide_id: String,
        /// Notes.
        notes: String,
    },
    /// Hide or unhide a slide.
    SetSlideHidden {
        /// Slide identifier.
        slide_id: String,
        /// Hidden state.
        hidden: bool,
    },
    /// Set a slide's auto-advance interval in seconds (zero means manual).
    SetSlideAutoAdvance {
        /// Slide identifier.
        slide_id: String,
        /// Interval in seconds.
        seconds: u16,
    },
    /// Replace presentation-level settings.
    SetPresentationSettings {
        /// Settings document.
        settings: content::PresentationSettings,
    },
    /// Replace a slide background.
    SetSlideBackground {
        /// Slide identifier.
        slide_id: String,
        /// New background.
        background: content::Background,
    },
    /// Replace a slide transition.
    SetSlideTransition {
        /// Slide identifier.
        slide_id: String,
        /// Transition.
        transition: Transition,
    },
    /// Apply one transition to every slide.
    SetAllTransitions {
        /// Transition.
        transition: Transition,
    },
    /// Change the presentation theme reference.
    SetTheme {
        /// Theme identifier.
        theme_id: String,
    },
    /// Replace presentation metadata.
    SetMetadata {
        /// Metadata.
        metadata: PresentationMetadata,
    },
}

/// Complete typed content action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentAction {
    // ---- Presentations ---------------------------------------------------
    /// Create and open a presentation.
    CreatePresentation {
        /// Title.
        title: String,
    },
    /// Open a presentation in the editor and Preview.
    OpenPresentation {
        /// Presentation identifier.
        id: String,
    },
    /// Duplicate and open a presentation.
    DuplicatePresentation {
        /// Source presentation identifier.
        id: String,
    },
    /// Delete a presentation not referenced by a service.
    DeletePresentation {
        /// Presentation identifier.
        id: String,
    },
    /// Re-emit the current content read model. Used after local UI selection
    /// changes (for example switching Slide Settings scope) that do not alter
    /// domain state.
    Refresh,
    /// Filter the presentation library.
    SetPresentationQuery {
        /// Search query.
        query: String,
    },
    /// Import a native presentation JSON payload.
    ImportPresentationJson {
        /// Presentation JSON document.
        json: String,
    },
    /// Import a native presentation JSON file.
    ImportPresentationFromPath {
        /// Absolute or app-relative path.
        path: String,
    },
    /// Export a presentation to a native JSON file.
    ExportPresentationToPath {
        /// Presentation identifier.
        id: String,
        /// Destination path.
        path: String,
    },
    /// Export presentation slides as PNG files at full HD.
    ExportPresentationPngToPath {
        /// Presentation identifier.
        id: String,
        /// Destination file (single slide) or directory/base name (multi-slide).
        path: String,
    },
    /// Export a presentation as a PDF document.
    ExportPresentationPdfToPath {
        /// Presentation identifier.
        id: String,
        /// Destination PDF path.
        path: String,
    },
    /// Edit the open presentation.
    EditPresentation {
        /// Editor operation.
        edit: PresentationEdit,
    },
    /// Create a theme derived from an existing theme.
    CreateTheme {
        /// Theme name.
        name: String,
        /// Base theme identifier.
        base_theme_id: String,
    },
    /// Replace a custom theme.
    UpdateTheme {
        /// Theme document.
        theme: Theme,
    },
    /// Delete an unused custom theme.
    DeleteTheme {
        /// Theme identifier.
        id: String,
    },
    /// Choose the active base theme for projected service content.
    SetActiveTheme {
        /// Theme identifier.
        theme_id: String,
    },
    /// Update Slide Settings for one scope. This edits a scoped style sheet,
    /// not a presentation slide and not the theme library.
    UpdateSlideSettings {
        /// Scope to edit.
        scope: SlideSettingsScope,
        /// Partial style update.
        patch: SlideStyleOverrides,
    },
    /// Reset one Slide Settings scope to follow the active base theme.
    ResetSlideSettings {
        /// Scope to reset.
        scope: SlideSettingsScope,
    },
    /// Update the main/top/bottom text of the Preview slide from Slide settings.
    UpdatePreviewSlideContent {
        /// New main lyric/verse text.
        content: Option<String>,
        /// New top band line.
        top_line: Option<String>,
        /// New bottom band line.
        bottom_line: Option<String>,
        /// New speaker notes for the slide.
        notes: Option<String>,
    },

    // ---- Media library and service backgrounds ---------------------------
    /// Add or update one operator media-library asset.
    InstallMediaAsset {
        /// Asset metadata and local source path.
        asset: MediaAsset,
    },
    /// Delete one media-library asset.
    DeleteMediaAsset {
        /// Asset identifier.
        id: String,
    },
    /// Apply or clear the service-wide background layer.
    SetGlobalBackground {
        /// Background layer, or `None` to clear.
        background: Option<MediaBackground>,
    },
    /// Apply or clear an item-level background layer.
    SetServiceItemBackground {
        /// Item identifier, or `None` for the selected item.
        item_id: Option<String>,
        /// Background layer, or `None` to clear.
        background: Option<MediaBackground>,
    },
    /// Apply or clear a slide-level media background.
    SetSlideMediaBackground {
        /// Slide identifier, or `None` for the selected Preview slide.
        slide_id: Option<String>,
        /// Background layer, or `None` to clear.
        background: Option<MediaBackground>,
    },
    /// Clear global, item and decorative slide backgrounds.
    ClearAllBackgrounds,
    /// Preview a media asset without taking it on air, or clear the preview.
    PreviewMediaAsset {
        /// Asset identifier, or `None` to clear.
        asset_id: Option<String>,
    },
    /// Add a media asset to the service as a foreground slide and optionally
    /// take it live immediately.
    AddMediaAssetToService {
        /// Asset identifier.
        asset_id: String,
        /// Insert after this item, or append.
        after_item_id: Option<String>,
        /// Send directly to Program when true.
        go_live: bool,
    },

    // ---- Songs -----------------------------------------------------------
    /// Create a song.
    CreateSong {
        /// Song document.
        song: Song,
    },
    /// Replace a song.
    UpdateSong {
        /// Song document.
        song: Song,
    },
    /// Delete a song not referenced by a service.
    DeleteSong {
        /// Song identifier.
        id: String,
    },
    /// Select a song in the library.
    SelectSong {
        /// Song identifier.
        id: String,
    },
    /// Set the song search text.
    SetSongQuery {
        /// Search text.
        query: String,
    },
    /// Replace the full song filter.
    SetSongFilter {
        /// Filter.
        filter: SongFilter,
    },
    /// Convert a song to a presentation and open it.
    ConvertSong {
        /// Song identifier.
        song_id: String,
        /// Arrangement identifier, or the song default.
        arrangement_id: Option<String>,
    },
    /// Save a new or edited song and optionally add it to the current service
    /// or take it live. Mirrors the original editor's three save actions.
    SaveSong {
        /// Song document.
        song: Song,
        /// Post-save action.
        usage: SongUsageAction,
    },
    /// Add an existing song to the current service and optionally take it live.
    UseSong {
        /// Song identifier.
        song_id: String,
        /// Post-save action.
        usage: SongUsageAction,
    },
    /// Import a song collection JSON document.
    ImportSongs {
        /// JSON payload.
        json: String,
        /// Conflict policy.
        policy: ImportPolicy,
    },
    /// Import a song collection JSON file.
    ImportSongsFromPath {
        /// Source path.
        path: String,
        /// Conflict policy.
        policy: ImportPolicy,
    },
    /// Export all songs as a JSON collection to a file.
    ExportSongsToPath {
        /// Destination path.
        path: String,
    },
    /// Export all songs as a JSON collection.
    ExportSongs,

    // ---- Bible -----------------------------------------------------------
    /// Install a translation package.
    InstallBibleTranslation {
        /// JSON package.
        json: String,
    },
    /// Install a translation package from a file.
    ImportBibleTranslationFromPath {
        /// Source path.
        path: String,
    },
    /// Import a JSON or XML Bible translation file using the legacy importer
    /// rules, optionally overriding its name and abbreviation.
    ImportBibleTranslationFile {
        /// Source path.
        path: String,
        /// Optional display-name override.
        name: String,
        /// Optional abbreviation override.
        abbreviation: String,
    },
    /// Restore/install a bundled translation by identifier.
    InstallBundledBibleTranslation {
        /// Bundled translation identifier.
        id: String,
    },
    /// Export the active translation to a file.
    ExportActiveBibleTranslationToPath {
        /// Destination path.
        path: String,
    },
    /// Export a specific translation to a file when its licence permits it.
    ExportBibleTranslationToPath {
        /// Translation identifier.
        id: String,
        /// Destination path.
        path: String,
    },
    /// Uninstall a translation.
    UninstallBibleTranslation {
        /// Translation identifier.
        id: String,
    },
    /// Switch active translation.
    SelectBibleTranslation {
        /// Translation identifier.
        id: String,
    },
    /// Set or change the selected passage.
    SelectBiblePassage {
        /// Translation identifier.
        translation_id: Option<String>,
        /// Book.
        book: Option<String>,
        /// Chapter.
        chapter: Option<u16>,
        /// First verse.
        verse: Option<u16>,
        /// Last verse.
        end_verse: Option<u16>,
    },
    /// Set whole-chapter mode for passage selection.
    SetBibleWholeChapter {
        /// Whole-chapter enabled.
        enabled: bool,
    },
    /// Enable or disable a parallel translation.
    SetBibleParallel {
        /// Whether parallel display is enabled.
        enabled: bool,
        /// Parallel translation identifier, or `None` to choose the first other
        /// installed translation.
        translation_id: Option<String>,
    },
    /// Clear the chosen parallel translation and leave dual display mode.
    ClearBibleParallel,
    /// Toggle the displayed reading between the active and chosen parallel
    /// translation when dual display is off.
    TranslateBibleToParallel,
    /// Update and execute the Bible keyword search in the active translation.
    SetBibleSearch {
        /// Query string; empty clears results.
        query: String,
    },
    /// Use the selected passage: generate slides, optionally add the Scripture
    /// item to the service, and optionally take the slides live.
    UseBiblePassage {
        /// Format options.
        options: BibleFormatOptions,
        /// Add a Scripture item to the current service.
        add_to_service: bool,
        /// Send the generated presentation to Program.
        go_live: bool,
    },
    /// Search installed translations.
    SearchBible {
        /// Query.
        query: String,
        /// Scope.
        scope: BibleSearchScope,
        /// Maximum hits.
        limit: usize,
    },
    /// Export a translation package if its licence permits it.
    ExportBibleTranslation {
        /// Translation identifier.
        id: String,
    },
    /// Create a presentation from the selected passage.
    CreateBiblePresentation {
        /// Formatting options.
        options: BibleFormatOptions,
    },
    /// Add a whole chapter from the inline Bible browser to the service.
    AddBibleChapterToService {
        /// Book name.
        book: String,
        /// Chapter number.
        chapter: u16,
    },
    /// Add a single verse from the inline Bible browser to the service.
    AddBibleVerseToService {
        /// Book name.
        book: String,
        /// Chapter number.
        chapter: u16,
        /// Verse number.
        verse: u16,
    },
    /// Create and open an editable presentation from an explicit Bible
    /// passage. `end_verse` of `None` selects the whole chapter.
    CreateBiblePresentationForPassage {
        /// Book name.
        book: String,
        /// Chapter number.
        chapter: u16,
        /// First verse.
        start_verse: u16,
        /// Last verse, or `None` for the whole chapter.
        end_verse: Option<u16>,
    },
    /// Preview a single Bible search hit without saving a presentation.
    PreviewBibleVerse {
        /// Book name.
        book: String,
        /// Chapter number.
        chapter: u16,
        /// Verse number.
        verse: u16,
    },
    /// Preview and take a single Bible search hit live.
    TakeBibleVerseLive {
        /// Book name.
        book: String,
        /// Chapter number.
        chapter: u16,
        /// Verse number.
        verse: u16,
    },
    /// Append a Bible search hit to the active service item.
    AppendBibleVerseToActiveItem {
        /// Book name.
        book: String,
        /// Chapter number.
        chapter: u16,
        /// Verse number.
        verse: u16,
    },

    // ---- Services --------------------------------------------------------
    /// Create and select a service.
    CreateService {
        /// Service title.
        title: String,
        /// Optional template identifier.
        template_id: Option<String>,
    },
    /// Duplicate a service and select the copy.
    DuplicateService {
        /// Source service identifier.
        id: String,
    },
    /// Delete a service.
    DeleteService {
        /// Service identifier.
        id: String,
    },
    /// Replace the selected service's items with a template.
    ApplyServiceTemplate {
        /// Template identifier.
        template_id: String,
    },
    /// Remove all items from the selected service.
    ClearServiceItems,
    /// Select a service.
    SelectService {
        /// Service identifier.
        id: String,
    },
    /// Select an item in the selected service.
    SelectServiceItem {
        /// Item identifier.
        id: String,
    },
    /// Add a service item.
    AddServiceItem {
        /// Item.
        item: ServiceItem,
        /// Insert after this item, or append.
        after_item_id: Option<String>,
    },
    /// Update operator-editable fields of a service item.
    UpdateServiceItemFields {
        /// Item identifier.
        item_id: String,
        /// Title.
        title: String,
        /// Supporting detail.
        detail: String,
        /// Planned duration in minutes.
        duration_minutes: u16,
        /// Cue owner / team.
        cue: String,
        /// Operator notes.
        notes: String,
    },
    /// Duplicate one service item in place and select the copy.
    DuplicateServiceItem {
        /// Item identifier.
        item_id: String,
    },
    /// Remove a service item.
    RemoveServiceItem {
        /// Item identifier.
        item_id: String,
    },
    /// Move a service item.
    MoveServiceItem {
        /// Item identifier.
        item_id: String,
        /// Destination index.
        new_index: usize,
    },
    /// Reorder all items in the selected service.
    ReorderServiceItems {
        /// Full order.
        order: Vec<String>,
    },
    /// Replace a service item.
    UpdateServiceItem {
        /// Updated item.
        item: ServiceItem,
    },
    /// Set notes for the selected service.
    SetServiceNotes {
        /// Notes.
        notes: String,
    },
    /// Rename and reschedule the selected service.
    UpdateServiceMeta {
        /// Title.
        title: String,
        /// Schedule label.
        scheduled_for: Option<String>,
    },
    /// Add a song reference to the selected service.
    AddSongToService {
        /// Song identifier.
        song_id: String,
        /// Arrangement identifier.
        arrangement_id: Option<String>,
        /// Insert after this item, or append.
        after_item_id: Option<String>,
    },
    /// Add the selected Bible passage to the selected service.
    AddSelectedBibleToService {
        /// Insert after this item, or append.
        after_item_id: Option<String>,
    },
    /// Add a presentation reference to the selected service.
    AddPresentationToService {
        /// Presentation identifier.
        presentation_id: String,
        /// Insert after this item, or append.
        after_item_id: Option<String>,
    },
    /// Add a custom service template.
    AddServiceTemplate {
        /// Template.
        template: ServiceTemplate,
    },
    /// Launch a service item into Preview and the editor.
    LaunchServiceItem {
        /// Specific item, or the selected item.
        item_id: Option<String>,
    },

    // ---- Preview / Program ----------------------------------------------
    /// Select a Preview slide.
    SelectPreviewSlide {
        /// Slide identifier.
        slide_id: String,
    },
    /// Step Preview selection.
    StepPreview {
        /// Relative movement.
        delta: i32,
    },
    /// Send Preview to Program.
    SendPreviewToProgram,
    /// Advance Program.
    ProgramNext,
    /// Move Program backwards.
    ProgramPrevious,
    /// Switch Program directly to an index.
    ProgramGoto {
        /// Slide index.
        index: usize,
    },
    /// Black out or restore the audience output.
    ProgramBlack {
        /// Blackout state.
        black: bool,
    },
    /// Clear or restore the audience output.
    ProgramClear {
        /// Clear state.
        cleared: bool,
    },
    /// Show or clear the church logo standby screen.
    ProgramLogo {
        /// Logo screen active.
        logo: bool,
    },
    /// Restore normal audience output.
    ProgramRestore,
    /// Set or clear the Program transition override.
    SetTransitionOverride {
        /// Transition, or `None` to use slide transitions.
        transition: Option<Transition>,
    },

    // ---- Outputs ---------------------------------------------------------
    /// Refresh detected displays.
    RefreshDisplays {
        /// Detected displays.
        displays: Vec<Display>,
    },
    /// Assign a display to a role.
    AssignOutput {
        /// Display identifier.
        display_id: String,
        /// Output role.
        role: OutputRole,
        /// Resolution override.
        resolution: Option<OutputResolution>,
        /// Aspect ratio.
        aspect_ratio: content::AspectRatio,
        /// Fullscreen policy.
        fullscreen: bool,
    },
    /// Remove an output assignment.
    UnassignOutput {
        /// Assignment identifier.
        assignment_id: String,
    },
    /// Enable or disable an output.
    SetOutputEnabled {
        /// Assignment identifier.
        assignment_id: String,
        /// Enabled state.
        enabled: bool,
    },
    /// Set an output resolution override.
    SetOutputResolution {
        /// Assignment identifier.
        assignment_id: String,
        /// Resolution, or `None` for native.
        resolution: Option<OutputResolution>,
    },
    /// Set an output aspect-ratio policy.
    SetOutputAspect {
        /// Assignment identifier.
        assignment_id: String,
        /// Aspect ratio.
        aspect_ratio: content::AspectRatio,
    },
    /// Set fullscreen policy.
    SetOutputFullscreen {
        /// Assignment identifier.
        assignment_id: String,
        /// Fullscreen state.
        fullscreen: bool,
    },

    // ---- Projects --------------------------------------------------------
    /// Export the whole project as JSON.
    ExportProject,
    /// Export the project to a file.
    ExportProjectToPath {
        /// Destination path.
        path: String,
    },
    /// Import a project JSON document.
    ImportProject {
        /// JSON payload.
        json: String,
        /// Conflict policy.
        policy: ImportPolicy,
    },
    /// Import a project from a file.
    ImportProjectFromPath {
        /// Source path.
        path: String,
        /// Conflict policy.
        policy: ImportPolicy,
    },
}
