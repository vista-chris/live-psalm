import type { PresentationSlidePayload } from '../presentation/types';

export type ItemType = 'song' | 'bible' | 'media' | 'announcement' | 'countdown' | 'sermon' | 'header' | 'pdf' | 'presentation';

export type SectionTag = 
  | 'Verse 1' 
  | 'Verse 2' 
  | 'Verse 3' 
  | 'Verse 4' 
  | 'Chorus' 
  | 'Chorus 2'
  | 'Bridge' 
  | 'Pre-Chorus' 
  | 'Intro' 
  | 'Outro' 
  | 'Tag' 
  | 'Ending'
  | 'Scripture'
  | 'Slide'
  | 'Title';

export interface SlideElement {
  id: string;
  type: 'text' | 'image' | 'shape';
  content: string;
  x: number;
  y: number;
  width: number;
  height: number;
  fontSize?: number;
  color?: string;
  fontWeight?: string;
}

export interface Slide {
  id: string;
  title?: string;
  content: string;
  subtitle?: string;
  sectionLabel?: SectionTag;
  backgroundUrl?: string;
  /**
   * MediaVault asset id backing `backgroundUrl`. Blob URLs are session-scoped,
   * so this id lets the app recover the file after a restart.
   */
  backgroundAssetId?: string;
  backgroundType?: 'video' | 'image' | 'color';
  backgroundColor?: string;
  themeId?: string;
  speakerNotes?: string;
  customElements?: SlideElement[];
  /**
   * A self-contained snapshot of a Presentation Editor slide. When present,
   * every slide surface renders the designed slide (objects, background and
   * all) instead of the banded lyric renderer. The snapshot is immutable on
   * purpose: editing the presentation never changes what is already live.
   */
  presentation?: PresentationSlidePayload;
  /** Metadata for Scripture slides to support instant translation switching, parallel translations, and verse stepping */
  bibleMeta?: {
    book: string;
    /** Localised book name for display (book stays canonical for lookups). */
    displayBook?: string;
    chapter: number;
    verse: number;
    translationId: string;
    parallelTranslationId?: string | null;
  };
}

export interface PlaylistItem {
  id: string;
  title: string;
  type: ItemType;
  category?: string;
  slides: Slide[];
  songId?: string;
  passageRef?: string;
  /** Presentation Editor document backing this service item (type === 'presentation'). */
  presentationId?: string;
  mediaUrl?: string;
  mediaType?: 'video' | 'image' | 'audio' | 'pdf';
  speakerNotes?: string;
  isCollapsed?: boolean;
  nestedItems?: PlaylistItem[];
  metadata?: Record<string, any>;
  /** Video URL that loops silently behind ALL slides of this item (item-level BG) */
  videoBackgroundUrl?: string;
  /** Whether the item-level service background is a still image or motion loop. */
  videoBackgroundType?: 'image' | 'video';
  /** MediaVault asset backing the item-level background (survives a restart). */
  videoBackgroundAssetId?: string;
  /** Original reference this item was created from (kept across translation). */
  sourceRef?: string;
  /** ProPresenter auto-advance slide loop interval in seconds (0 or undefined = disabled) */
  autoAdvanceSeconds?: number;
  /** Remembered last viewed slide ID for this item */
  lastViewedSlideId?: string;
  /** Bible metadata if this item is a Scripture chapter/passage */
  bibleMeta?: {
    book: string;
    /** Localised book name for display (book stays canonical for lookups). */
    displayBook?: string;
    chapter: number;
    startVerse: number;
    endVerse: number;
    translationId: string;
    parallelTranslationId?: string | null;
  };
}

export interface SongSection {
  id: string;
  label: SectionTag;
  lyrics: string;
}

export interface Song {
  id: string;
  title: string;
  artist?: string;
  author?: string;
  copyright?: string;
  ccli?: string;
  key?: string;
  tempo?: string;
  sections: SongSection[];
  defaultBackgroundUrl?: string;
  tags?: string[];
}

export interface BibleVerse {
  number: number;
  text: string;
}

export interface BiblePassage {
  translation: string;
  book: string;
  /** Localised book name for display (book stays canonical for lookups). */
  displayBook?: string;
  chapter: number;
  startVerse: number;
  endVerse: number;
  verses: BibleVerse[];
  formattedRef: string;
  /** Localised reference string for display. */
  displayRef?: string;
}

/** Vertical anchor for the main lyric/verse band. */
export type MainVerticalAlign = 'top' | 'middle' | 'bottom';

/** Screens that may show the live ticker crawl. */
export type TickerTarget = 'audience' | 'stage' | 'led' | 'stream';

export type ProjectorLayout =
  | 'centered'
  | 'lower_third'
  | 'top_banner'
  | 'split_left'
  | 'split_right'
  | 'boxed_card'
  | 'minimal';

/** Entrance animation for lyric and scripture text. */
export type LyricMotionEffect =
  | 'none'
  | 'off'
  | 'fade'
  | 'rise'
  | 'lines'
  | 'words'
  | 'characters'
  | 'focus-characters'
  | 'focus-words'
  | 'pop-words'
  | 'wave-characters'
  | 'slide-lines'
  | 'zoom-lines'
  | 'light-sweep'
  | 'unveil-lines'
  | 'curtain-lines'
  | 'gather-lines'
  | 'cascade-letters'
  | 'swing-words'
  | 'bounce-words'
  | 'fold-words'
  | 'scatter-letters'
  | 'elastic-lines'
  | 'carousel';

export type LyricRevealDirection = 'start' | 'center' | 'end';

export type LyricAfterMotion = 'none' | 'grow' | 'shrink' | 'up' | 'down';

export type LyricMotionAmount = 'subtle' | 'standard' | 'dramatic';

/** Persisted lyric-motion settings. Missing fields use the reference defaults. */
export interface LyricMotionSettings {
  effect: LyricMotionEffect;
  /** Entrance length in milliseconds (100–10000). Undefined uses the effect preset. */
  durationMs?: number;
  direction?: LyricRevealDirection;
  /** Slow movement after the entrance settles. Ignored for Carousel. */
  afterMotion?: LyricAfterMotion;
  amount?: LyricMotionAmount;
  /** Shorten long entrances on dense text, keeping durationMs as the upper bound. */
  adaptive?: boolean;
  /** Dimmed surrounding-line opacity for Carousel, 0–100. */
  aroundOpacity?: number;
}

/** Broadcast-safe margins as percentages (0–45) of each frame edge. */
export interface SafeAreaMargins {
  top: number;
  right: number;
  bottom: number;
  left: number;
}

export interface Theme {
  id: string;
  name: string;
  fontFamily: string;
  /** Main (centre) lyric/verse size in 1920×1080 design pixels. Max 200. */
  fontSize: number; // in px or rem equivalent
  /** Line height multiplier for the main lyric/verse text. Undefined keeps automatic fitting. */
  lineHeight?: number;
  fontWeight: string;
  textColor: string;
  align: 'left' | 'center' | 'right';
  scrimOpacity: number; // 0 to 1
  blurAmount: number; // in px
  shadowColor: string;
  lowerThirdStyle: boolean;
  /** Layout used on the Audience Screen and Program monitor */
  projectorLayout?: ProjectorLayout;
  /** Layout used in Broadcast Scenes when not linked to the Audience Screen */
  broadcastLayout?: ProjectorLayout;
  /** When true, the Audience Screen layout also drives Broadcast Scenes; when false, they are independent */
  linkLayoutToBroadcast?: boolean;
  /** When true, displays the live camera on the Audience Screen paired with the Audience layout */
  audienceCameraEnabled?: boolean;
  /** 'camera_only' = pure full-frame camera (Blackmagic PGM: CAM); 'overlay' = camera + DSK slide/lower-third */
  audienceCameraMode?: 'overlay' | 'camera_only';
  /** Camera deviceId for the Audience Screen (empty/undefined = system default) */
  audienceCameraDeviceId?: string;
  /** Mirror the Audience Screen camera horizontally (default true) */
  audienceCameraMirror?: boolean;
  accentColor: string;
  backgroundUrl?: string;
  /** Explicit media kind for theme backgrounds (blob URLs have no extension). */
  backgroundType?: 'image' | 'video';
  /** MediaVault asset id backing `backgroundUrl` (survives a restart). */
  backgroundAssetId?: string;
  /** Italicise the main lyric/Scripture band. */
  italic?: boolean;
  textTransform?: 'none' | 'uppercase' | 'capitalize';
  letterSpacing?: string;
  /** Legacy single-block anchor; the three bands now drive vertical layout. */
  textPlacement?: 'top' | 'center' | 'bottom';
  /**
   * VideoPsalm-style slide zones. The top and bottom bands hug the screen
   * edges and stay small (max 70 design px) so the main band keeps almost the
   * whole frame for long lines.
   */
  topFontSize?: number; // max 70
  bottomFontSize?: number; // max 70
  showTopZone?: boolean;
  showBottomZone?: boolean;
  /**
   * Where the top/bottom bands sit relative to the main text.
   * `edges` is the historical layout; `grouped` keeps them close to the main
   * section as one compact stack.
   */
  bandPlacement?: 'edges' | 'grouped';
  /**
   * Where the main band text sits inside the band it is given.
   * `middle` is the historical behaviour and the default.
   */
  mainVerticalAlign?: MainVerticalAlign;
  /**
   * Song/lyric entrance motion. Absent or `none` keeps the historical static
   * text. Persisted with the theme and inherited through section overrides.
   */
  lyricMotion?: LyricMotionSettings;
  /**
   * Safe-area margins as percentages of the frame (0–45). Missing values use
   * the standard 5% margin, matching myPresenter's safe area model.
   */
  safeMargins?: Partial<SafeAreaMargins>;
}

export interface MediaAsset {
  id: string;
  name: string;
  type: 'image' | 'video' | 'audio' | 'pdf' | 'logo';
  url: string;
  duration?: number;
  category: 'Worship' | 'Backgrounds' | 'Sermons' | 'Announcements' | 'Videos' | 'Images' | 'Logos' | 'Audio';
  thumbnailUrl?: string;
  favorite?: boolean;
  tags?: string[];
}

export interface EmergencyState {
  isBlack: boolean;
  isClear: boolean;
  isLogo: boolean;
  isFreeze: boolean;
  isStopMedia: boolean;
}

export type TransitionType = 'cut' | 'fade' | 'dissolve' | 'wipe' | 'slide' | 'zoom';

export interface TransitionSettings {
  type: TransitionType;
  durationMs: number;
}

export interface AudienceAlert {
  code: string;
  message?: string;
  position?: 'top-right' | 'top-left' | 'bottom-right';
  urgent?: boolean;
}

export interface StageDisplayState {
  currentSlide?: Slide;
  nextSlide?: Slide;
  currentItemTitle?: string;
  clockTime: string;
  countdownRemaining: number;
  countdownRunning?: boolean;
  speakerNotes?: string;
  activeSection?: SectionTag;
  stageMessage?: string | null;
  stageMessageFlash?: boolean;
}

export interface UserRole {
  name: 'Admin' | 'Media Operator' | 'Editor' | 'Viewer';
  canGoLive: boolean;
  canEditService: boolean;
  canManageSettings: boolean;
}

export interface ServicePackage {
  version: string;
  serviceTitle: string;
  dateCreated: string;
  playlist: PlaylistItem[];
  songs: Song[];
  themes: Theme[];
  media: MediaAsset[];
}

/** Per-theme partial slide settings for the Bible and song scopes. */
export interface ThemeScopeOverrides {
  bible?: Partial<Theme> | null;
  songs?: Partial<Theme> | null;
}

/** Persisted operator library. Per-scope theme overrides are optional. */
export interface SavedData {
  playlist: PlaylistItem[];
  songs: Song[];
  themes: Theme[];
  media: MediaAsset[];
  activeThemeId: string;
  /** Per-theme slide-setting overrides, keyed by the theme id. */
  themeSlideOverrides?: Record<string, ThemeScopeOverrides>;
  /** @deprecated Pre-1.2.1 global overrides, migrated into themeSlideOverrides. */
  bibleOverrides?: Partial<Theme> | null;
  /** @deprecated Pre-1.2.1 global overrides, migrated into themeSlideOverrides. */
  songOverrides?: Partial<Theme> | null;
}

export interface AnnouncementItem {
  id: string;
  title: string;
  subtitle?: string;
  content: string;
  category?: string;
}

export interface ChurchProfile {
  name: string;
  tagline?: string;
  logoUrl?: string;
  logoSize?: number; // percentage height on projection screen (20-90)
}

export type AudienceViewMode = 'near' | 'far';

export interface AppSettings {
  apiBibleEnabled: boolean;
  networkServerPort: number;
  churchProfile: ChurchProfile;
  audienceViewMode?: AudienceViewMode;
  stageViewMode?: AudienceViewMode;
  defaultTransition?: TransitionType;
  transitionDurationMs?: number;
  showVerseNumbers?: boolean;
  autoLaunchAudience?: boolean;
  broadcastMultiviewEnabled?: boolean;
  /** When true, routes the live Broadcast Scene (livestream feed) to the Audience screen. */
  audienceShowBroadcast?: boolean;
  audienceMinFontSize?: number;
  uiTheme?: 'system' | 'light' | 'dark';
  slideTranslationBehavior?: 'single_slide_revert' | 'single_slide_keep' | 'entire_chapter';
  /** When true, Bible additions show the primary and parallel versions together. */
  parallelBibleEnabled?: boolean;
  defaultProjectorLayout?: ProjectorLayout;
  outputDisplayMap?: {
    audience?: string;
    stage?: string;
    led?: string;
    multiview?: string;
  };
  /**
   * Screens that show the live ticker crawl. Missing means the historical
   * behaviour (audience + stream overlay); an empty list hides it everywhere.
   */
  tickerTargets?: TickerTarget[];
  /** NDI receiver JPEG quality (1–100). Defaults to 80. */
  ndiQuality?: number;
  /** NDI receiver output frame-rate cap (1–60). Defaults to 30. */
  ndiFps?: number;
  /** NDI receiver maximum output width in pixels; 0 keeps the source width. */
  ndiMaxWidth?: number;
  /** What an NDI receiver does while no scene/window is viewing it. */
  ndiBehavior?: 'pause' | 'keepalive' | 'reset';
  /** Last-frame retention when the NDI source stalls or disconnects. */
  ndiTimeout?: 'frame' | 'clear3s';
  /** NDI SDK receive bandwidth mode. Audio Only disables video for that source. */
  ndiBandwidth?: 'highest' | 'lowest' | 'audio_only';
  /** NDI source timestamp vs network arrival timing preference. */
  ndiAvSync?: 'source_timing' | 'network';
  /** Ask the NDI runtime for its hardware-accelerated receive path when available. */
  ndiHardwareAcceleration?: boolean;
  /** Experimental NDI framesync request. */
  ndiFramesync?: boolean;
  /** Correct alpha blending for NDI sources with an alpha channel. */
  ndiFixAlphaBlending?: boolean;
  /** Receiver latency/buffering preference. */
  ndiLatencyMode?: 'normal' | 'low' | 'lowest';
  /** Keep audio enabled on the NDI receiver (NDI audio routing is still pending). */
  ndiEnableAudio?: boolean;
}

export interface LedWallDisplayState {
  currentSlide?: Slide;
  activeTheme?: Theme;
  motionBackgroundUrl?: string;
}
