import React from 'react';
import { Check, Play } from 'lucide-react';
import {
  Theme,
  Slide,
  MediaAsset,
  PlaylistItem,
  ProjectorLayout,
  LyricMotionSettings
} from '../types/presentation';
import { StorageService } from '../services/storage';
import { CustomFont } from '../services/fontVault';
import { cn } from '../lib/utils';
import { Button } from './ui/button';
import { Input } from './ui/input';
import { Textarea } from './ui/textarea';
import { Label } from './ui/label';
import { Field, FieldGroup } from './ui/field';
import { Slider } from './ui/slider';
import { Switch } from './ui/switch';
import { Separator } from './ui/separator';
import { Sheet, SheetContent, SheetHeader, SheetTitle, SheetDescription } from './ui/sheet';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from './ui/select';
import { SlideCanvas } from './CenterWorkspace';
import { CONTENT_SCOPE_OPTIONS, SECTION_DEFAULT_MAIN_SIZE } from '../services/themeScope';
import type { ContentScope } from '../services/themeScope';
import {
  SAFE_AREA_MAX_PERCENT,
  SAFE_AREA_MIN_PERCENT,
  formatSafeMargin,
  isDefaultSafeArea,
  normaliseSafeMargins
} from '../services/safeArea';
import type { SafeAreaMargins } from '../types/presentation';
import {
  LYRIC_MOTION_AFTER,
  LYRIC_MOTION_AMOUNTS,
  LYRIC_MOTION_DIRECTIONS,
  LYRIC_MOTION_EFFECTS,
  LYRIC_MOTION_MOODS,
  isLyricMotionEnabled,
  lyricMotionDefaultDuration,
  lyricMotionDurationMs,
  lyricMotionMoodMatches,
  lyricMotionSplits,
  lyricMotionSupportsAfterMotion,
  normaliseLyricMotionSettings
} from '../services/lyricMotion';

interface InspectorPanelProps {
  theme: Theme;
  onUpdateTheme: (updated: Partial<Theme>) => void;
  /** Which independent slide-settings section is being edited. */
  themeContext: ContentScope;
  onChangeThemeContext: (scope: ContentScope) => void;
  /** True when Bible or songs already have their own independent settings. */
  scopedThemeActive: boolean;
  /** Drop a section's independent settings and follow the applied theme again. */
  onResetTheme: () => void;
  /** Fonts uploaded by the operator and registered as @font-face */
  customFonts?: CustomFont[];
  onUploadFont?: (file: File) => void;
  activeSlide: Slide | null;
  activeItem?: PlaylistItem | null;
  onUpdateSlide: (updated: Partial<Slide>) => void;
  mediaList: MediaAsset[];
  speakerNotes: string;
  onUpdateSpeakerNotes: (notes: string) => void;
  globalVideoBgUrl?: string | null;
  globalVideoBgType?: 'image' | 'video' | null;
  onClearGlobalVideoBg?: () => void;
  onClearItemVideoBg?: () => void;
  open?: boolean;
  onClose?: () => void;
}

const FONT_STACK = ['Inter', 'Cinzel', 'Outfit', 'Montserrat', 'Playfair Display'];

const clampInt = (value: number, min: number, max: number) =>
  Math.min(max, Math.max(min, Math.round(value)));

/** Tiny wireframe preview of where the top, main and bottom bands sit. */
const BandPlacementSkeleton: React.FC<{ placement: 'edges' | 'grouped' }> = ({ placement }) => {
  const grouped = placement === 'grouped';
  return (
    <span
      aria-hidden="true"
      className="relative block h-16 w-full overflow-hidden rounded border border-border/70 bg-black"
    >
      <span
        className={cn(
          'flex h-full w-full flex-col items-center px-2 py-1.5',
          grouped ? 'justify-center gap-[3px]' : 'justify-between gap-1'
        )}
      >
        <span className="block h-[4px] w-[28%] rounded-full bg-amber-300/80" />
        <span className="flex w-full flex-col items-center gap-[3px]">
          <span className="block h-[5px] w-[62%] rounded-sm bg-foreground/80" />
          <span className="block h-[5px] w-[84%] rounded-sm bg-foreground/80" />
          <span className="block h-[5px] w-[70%] rounded-sm bg-foreground/80" />
        </span>
        <span className="block h-[4px] w-[22%] rounded-full bg-amber-300/60" />
      </span>
    </span>
  );
};

export const InspectorPanel: React.FC<InspectorPanelProps> = ({
  theme,
  onUpdateTheme,
  themeContext,
  onChangeThemeContext,
  scopedThemeActive,
  onResetTheme,
  customFonts = [],
  onUploadFont,
  activeSlide,
  activeItem,
  onUpdateSlide,
  mediaList,
  speakerNotes,
  onUpdateSpeakerNotes,
  globalVideoBgUrl,
  globalVideoBgType,
  onClearGlobalVideoBg,
  onClearItemVideoBg,
  open = false,
  onClose
}) => {
  const images = mediaList.filter(m => m.type !== 'video');
  const videos = mediaList.filter(m => m.type === 'video');
  const isScripture = activeSlide?.sectionLabel === 'Scripture';
  const [motionPreviewToken, setMotionPreviewToken] = React.useState(0);
  const [showSafeAreaGuide, setShowSafeAreaGuide] = React.useState(true);
  const safeMargins = normaliseSafeMargins(theme.safeMargins);
  const motionSettings = normaliseLyricMotionSettings(theme.lyricMotion);
  const motionEnabled = isLyricMotionEnabled(motionSettings);
  const motionDuration =
    motionSettings.durationMs ?? lyricMotionDefaultDuration(motionSettings.effect);
  const motionEffectiveDuration = lyricMotionDurationMs(
    motionSettings,
    activeSlide?.content || ''
  );
  const motionSplit = lyricMotionSplits(motionSettings.effect);
  const motionCanDrift = lyricMotionSupportsAfterMotion(motionSettings.effect);
  const matchedMood = LYRIC_MOTION_MOODS.find(mood =>
    lyricMotionMoodMatches(motionSettings, mood)
  );
  const updateMotion = (updated: Partial<LyricMotionSettings>) => {
    onUpdateTheme({ lyricMotion: { ...motionSettings, ...updated } });
  };
  const scopedFonts = customFonts.filter(font => !FONT_STACK.includes(font.family));
  const mainSize = Math.min(200, Math.max(24, Math.round(theme.fontSize || 120)));
  const lineHeight =
    typeof theme.lineHeight === 'number' && Number.isFinite(theme.lineHeight)
      ? Math.min(2, Math.max(0.8, theme.lineHeight))
      : 1.25;
  const topSize = Math.min(70, Math.max(8, Math.round(theme.topFontSize ?? 50)));
  const bottomSize = Math.min(70, Math.max(8, Math.round(theme.bottomFontSize ?? 35)));
  const showTop = theme.showTopZone !== false;
  const showBottom = theme.showBottomZone !== false;
  const mainVerticalAlign = theme.mainVerticalAlign || 'middle';
  const bandPlacement = theme.bandPlacement === 'grouped' ? 'grouped' : 'edges';
  const scopeOption =
    CONTENT_SCOPE_OPTIONS.find(option => option.id === themeContext) || CONTENT_SCOPE_OPTIONS[0];
  const sectionDefaultSize =
    themeContext === 'bible' || themeContext === 'songs'
      ? SECTION_DEFAULT_MAIN_SIZE[themeContext]
      : null;

  const backgroundValue =
    theme.backgroundUrl && mediaList.some(asset => asset.url === theme.backgroundUrl)
      ? theme.backgroundUrl
      : '__default__';

  return (
    <Sheet open={open} onOpenChange={next => !next && onClose?.()}>
      <SheetContent className="w-[352px]">
        <SheetHeader>
          <SheetTitle>Slide settings</SheetTitle>
          <SheetDescription>
            {activeSlide
              ? `${scopeOption.label} · ${activeSlide.sectionLabel || activeSlide.title || 'Slide'}`
              : `${scopeOption.label} · select a slide to adjust its text, type and background.`}
          </SheetDescription>
        </SheetHeader>

        <div className="min-h-0 flex-1 space-y-5 overflow-y-auto px-4 py-4">
          <div className="rounded-md border border-border bg-muted/40 px-2.5 py-2">
            <div className="flex items-center justify-between gap-2">
              <p className="text-xs font-medium text-foreground">Settings for</p>
              {themeContext !== 'global' && (
                <Button
                  type="button"
                  variant="secondary"
                  size="xs"
                  className="h-6 px-2"
                  onClick={onResetTheme}
                  disabled={!scopedThemeActive}
                  title={
                    scopedThemeActive
                      ? `Reset ${scopeOption.label.toLowerCase()} to the applied theme`
                      : `${scopeOption.label} already follow the applied theme`
                  }
                  data-testid="slide-settings-reset"
                >
                  Reset
                </Button>
              )}
            </div>
            <div className="mt-1.5 grid grid-cols-3 gap-1 rounded-md border border-border bg-background/60 p-0.5">
              {CONTENT_SCOPE_OPTIONS.map(option => (
                <button
                  key={option.id}
                  type="button"
                  onClick={() => onChangeThemeContext(option.id)}
                  aria-pressed={themeContext === option.id}
                  title={option.label}
                  data-testid={`slide-settings-scope-${option.id}`}
                  className={cn(
                    'h-6 rounded-sm text-2xs font-medium transition-colors',
                    themeContext === option.id
                      ? 'bg-accent text-accent-foreground'
                      : 'text-muted-foreground hover:text-foreground'
                  )}
                >
                  {option.shortLabel}
                </button>
              ))}
            </div>
            <p className="mt-1.5 text-2xs leading-relaxed text-muted-foreground">
              {themeContext === 'global'
                ? 'Applies to every slide that does not have its own Bible or song settings.'
                : scopedThemeActive
                ? `${scopeOption.label} keep custom settings on top of "${theme.name}". Changes here stay off the other sections.`
                : `${scopeOption.label} follow the applied theme. Main text defaults to ${sectionDefaultSize}px; your first change creates custom settings for them.`}
            </p>
          </div>

          {/* Live designer canvas — every control below updates it immediately */}
          <div
            className="relative overflow-hidden rounded-md border border-border bg-black"
            style={{ aspectRatio: '16/9', containerType: 'size' }}
            title="Live preview of this slide"
          >
            <SlideCanvas
              slide={activeSlide}
              theme={theme}
              label="Slide preview"
              isLive={false}
              itemVideoBgUrl={activeItem?.videoBackgroundUrl}
              itemVideoBgType={activeItem?.videoBackgroundType}
              globalVideoBgUrl={globalVideoBgUrl}
              globalVideoBgType={globalVideoBgType}
              motionReplayKey={motionPreviewToken}
              showSafeAreaGuide={showSafeAreaGuide}
            />
          </div>

          {/* Content */}
          <FieldGroup title="Content">
            {!activeSlide ? (
              <p className="text-xs leading-relaxed text-muted-foreground">
                Nothing is selected. Choose a slide in the service or preview it first.
              </p>
            ) : isScripture ? (
              <div className="rounded-md border border-border bg-muted/40 px-2.5 py-2">
                <p className="text-xs text-foreground">Scripture text is read-only</p>
                <p className="mt-0.5 text-2xs leading-relaxed text-muted-foreground">
                  Verse text comes from {StorageService.getTranslationAbbreviation(activeItem?.bibleMeta?.translationId || '') || 'the selected translation'}.
                  Change the passage from the Bible tab.
                </p>
              </div>
            ) : (
              <Textarea
                value={activeSlide.content}
                onChange={e => onUpdateSlide({ content: e.target.value })}
                placeholder="Main text"
                className="h-32"
                aria-label="Slide text"
              />
            )}

            {activeSlide && (
              <>
                <Field label="Top line" hint="Shown in the top band, above the main text.">
                  <Input
                    value={activeSlide.title || ''}
                    onChange={e => onUpdateSlide({ title: e.target.value })}
                    placeholder={activeSlide.sectionLabel || 'Section or song title'}
                    aria-label="Top band text"
                  />
                </Field>

                <Field label="Bottom line" hint="Shown in the bottom band, below the main text.">
                  <Input
                    value={activeSlide.subtitle || ''}
                    onChange={e => onUpdateSlide({ subtitle: e.target.value })}
                    placeholder={
                      activeSlide.bibleMeta
                        ? `${activeSlide.bibleMeta.displayBook || activeSlide.bibleMeta.book} ${activeSlide.bibleMeta.chapter}:${activeSlide.bibleMeta.verse}`
                        : 'Reference or translation'
                    }
                    aria-label="Bottom band text"
                  />
                </Field>
              </>
            )}
          </FieldGroup>

          {activeSlide && (
            <>
              <Separator />

              {/* Sections — VideoPsalm-style top / main / bottom bands */}
              <FieldGroup
                title="Sections"
                description="Choose whether the top and bottom bands hug the screen edges or sit close to the main section."
              >
                <Field
                  label="Section placement"
                >
                  <div
                    role="group"
                    aria-label="Top and bottom section placement"
                    className="grid grid-cols-2 gap-2"
                  >
                    {(
                      [
                        {
                          id: 'grouped' as const,
                          label: 'Close to main',
                          description: 'Top & bottom follow the main text.'
                        },
                        {
                          id: 'edges' as const,
                          label: 'Screen edges',
                          description: 'Current layout: bands stay at the edges.'
                        }
                      ]
                    ).map(option => {
                      const selected = bandPlacement === option.id;
                      return (
                        <button
                          key={option.id}
                          type="button"
                          onClick={() => onUpdateTheme({ bandPlacement: option.id })}
                          aria-pressed={selected}
                          data-testid={`band-placement-${option.id}`}
                          title={option.description}
                          className={cn(
                            'rounded-md border p-1.5 text-left transition-colors',
                            selected
                              ? 'border-accent bg-accent/10 ring-1 ring-accent/30'
                              : 'border-border bg-background/40 hover:border-ring/60'
                          )}
                        >
                          <BandPlacementSkeleton placement={option.id} />
                          <span className="mt-1.5 flex items-center justify-between gap-1">
                            <span className="text-2xs font-medium text-foreground">{option.label}</span>
                            {selected && <Check className="h-3 w-3 shrink-0 text-accent" aria-hidden="true" />}
                          </span>
                          <span className="mt-0.5 block text-[10px] leading-snug text-muted-foreground">
                            {option.description}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </Field>

                <ZoneSizeRow
                  label="Top"
                  value={topSize}
                  min={8}
                  max={70}
                  enabled={showTop}
                  onToggle={value => onUpdateTheme({ showTopZone: value })}
                  onChange={value => onUpdateTheme({ topFontSize: value })}
                />
                <ZoneSizeRow
                  label="Main"
                  value={mainSize}
                  min={24}
                  max={200}
                  onChange={value => onUpdateTheme({ fontSize: value })}
                />

                <Field
                  label="Main vertical alignment"
                  hint="Anchor the main text to the top, middle or bottom of its band."
                >
                  <div className="grid grid-cols-3 gap-1 rounded-md border border-border bg-background/60 p-0.5">
                    {(['top', 'middle', 'bottom'] as const).map(align => (
                      <button
                        key={align}
                        type="button"
                        onClick={() => onUpdateTheme({ mainVerticalAlign: align })}
                        aria-pressed={mainVerticalAlign === align}
                        title={`Anchor the main text to the ${align}`}
                        data-testid={`main-align-${align}`}
                        className={cn(
                          'h-6 rounded-sm text-2xs font-medium capitalize transition-colors',
                          mainVerticalAlign === align
                            ? 'bg-accent text-accent-foreground'
                            : 'text-muted-foreground hover:text-foreground'
                        )}
                      >
                        {align}
                      </button>
                    ))}
                  </div>
                </Field>

                <ZoneSizeRow
                  label="Bottom"
                  value={bottomSize}
                  min={8}
                  max={70}
                  enabled={showBottom}
                  onToggle={value => onUpdateTheme({ showBottomZone: value })}
                  onChange={value => onUpdateTheme({ bottomFontSize: value })}
                />
              </FieldGroup>

              <Separator />

              {/* Safe area — margins modeled on myPresenter's screen safe area */}
              <FieldGroup
                title="Safe area"
                description="Keep lyrics and scripture inside the broadcast-safe area. Each margin is a percentage of the frame edge (0–45%)."
              >
                <div className="grid grid-cols-2 gap-2">
                  {(['left', 'right', 'top', 'bottom'] as const).map(side => (
                    <SafeMarginField
                      key={side}
                      side={side}
                      value={safeMargins[side]}
                      onChange={value =>
                        onUpdateTheme({
                          safeMargins: { ...safeMargins, [side]: value }
                        })
                      }
                    />
                  ))}
                </div>
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <Button
                    type="button"
                    variant="ghost"
                    size="xs"
                    className="h-6 px-1.5 text-muted-foreground"
                    disabled={isDefaultSafeArea(safeMargins)}
                    onClick={() => onUpdateTheme({ safeMargins: undefined })}
                    title={
                      isDefaultSafeArea(safeMargins)
                        ? 'Margins already use the standard 5% safe area.'
                        : 'Return margins to the standard 5% safe area (or the theme default for a section override).'
                    }
                    data-testid="safe-area-reset"
                  >
                    Reset margins
                  </Button>
                  <span className="text-2xs text-muted-foreground">
                    Default 5% · vertical/horizontal scale
                  </span>
                </div>
                <div className="flex items-center justify-between gap-3 rounded-md border border-border bg-muted/25 px-2.5 py-2">
                  <div className="min-w-0">
                    <Label htmlFor="inspector-safe-area-guide">Show safe area guide</Label>
                    <p className="text-2xs leading-snug text-muted-foreground">
                      Preview only. The guide is never drawn on audience outputs.
                    </p>
                  </div>
                  <Switch
                    id="inspector-safe-area-guide"
                    checked={showSafeAreaGuide}
                    onCheckedChange={setShowSafeAreaGuide}
                    aria-label="Show safe area guide"
                    data-testid="safe-area-guide-toggle"
                  />
                </div>
              </FieldGroup>

              <Separator />

              {/* Lyric motion */}
              <FieldGroup
                title="Lyric motion"
                description="Entrance animation when a lyric or scripture slide goes live. Settles to the static slide, with optional slow after-motion."
              >
                <Field label="Effect">
                  <Select
                    value={motionSettings.effect}
                    onValueChange={value => {
                      const nextEffect = value as LyricMotionSettings['effect'];
                      const leavesCarousel = motionSettings.effect === 'carousel';
                      const entersCarousel = nextEffect === 'carousel';
                      if (entersCarousel || leavesCarousel) {
                        // Reference scrolls clear order, timing and after-motion.
                        updateMotion({
                          effect: nextEffect,
                          durationMs: undefined,
                          direction: 'start',
                          afterMotion: 'none',
                          amount: 'subtle',
                          aroundOpacity: 35
                        });
                        return;
                      }
                      updateMotion({
                        effect: nextEffect,
                        ...(nextEffect === 'none' ? { afterMotion: 'none' as const } : {})
                      });
                    }}
                  >
                    <SelectTrigger aria-label="Lyric motion effect" data-testid="motion-effect-select">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {LYRIC_MOTION_EFFECTS.map(effect => (
                        <SelectItem key={effect.id} value={effect.id}>
                          {effect.label}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </Field>

                <Field label="Mood preset" hint="Quick timing and direction from the motion library.">
                  <Select
                    value={matchedMood?.id ?? ''}
                    onValueChange={value => {
                      const mood = LYRIC_MOTION_MOODS.find(entry => entry.id === value);
                      if (!mood) return;
                      updateMotion({
                        effect: mood.effect,
                        durationMs: mood.durationMs,
                        direction: mood.direction,
                        afterMotion: 'none',
                        amount: 'subtle'
                      });
                    }}
                  >
                    <SelectTrigger aria-label="Lyric motion mood preset" data-testid="motion-mood-select">
                      <SelectValue placeholder="Choose a mood…" />
                    </SelectTrigger>
                    <SelectContent>
                      {LYRIC_MOTION_MOODS.map(mood => (
                        <SelectItem key={mood.id} value={mood.id}>
                          {mood.label}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </Field>

                {motionEnabled && (
                  <>
                    <Field
                      label="Duration"
                      action={
                        <span className="tabular text-2xs text-muted-foreground">
                          {(motionDuration / 1000).toFixed(2)}s
                          {motionSettings.adaptive &&
                          motionEffectiveDuration !== motionDuration
                            ? ` → ${(motionEffectiveDuration / 1000).toFixed(2)}s`
                            : ''}
                        </span>
                      }
                      hint="Keep under a second for quick lyric changes; longer reads soften the entrance."
                    >
                      <Slider
                        value={[Math.min(10000, Math.max(100, motionDuration))]}
                        min={100}
                        max={10000}
                        step={50}
                        onValueChange={([value]) => updateMotion({ durationMs: value })}
                        aria-label="Lyric motion duration"
                      />
                    </Field>

                    {motionSplit && (
                      <Field label="Reveal direction">
                        <div className="grid grid-cols-3 gap-1 rounded-md border border-border bg-background/60 p-0.5">
                          {LYRIC_MOTION_DIRECTIONS.map(direction => (
                            <button
                              key={direction.id}
                              type="button"
                              onClick={() => updateMotion({ direction: direction.id })}
                              aria-pressed={motionSettings.direction === direction.id}
                              className={cn(
                                'h-6 rounded-sm text-2xs font-medium transition-colors',
                                motionSettings.direction === direction.id
                                  ? 'bg-accent text-accent-foreground'
                                  : 'text-muted-foreground hover:text-foreground'
                              )}
                            >
                              {direction.label}
                            </button>
                          ))}
                        </div>
                      </Field>
                    )}

                    {motionCanDrift && (
                      <Field label="After motion" hint="Slow 8-second drift once the entrance settles.">
                        <Select
                          value={motionSettings.afterMotion}
                          onValueChange={value =>
                            updateMotion({
                              afterMotion: value as LyricMotionSettings['afterMotion']
                            })
                          }
                        >
                          <SelectTrigger aria-label="After motion">
                            <SelectValue />
                          </SelectTrigger>
                          <SelectContent>
                            {LYRIC_MOTION_AFTER.map(option => (
                              <SelectItem key={option.id} value={option.id}>
                                {option.label}
                              </SelectItem>
                            ))}
                          </SelectContent>
                        </Select>
                      </Field>
                    )}

                    {motionCanDrift && motionSettings.afterMotion !== 'none' && (
                      <Field label="Amount">
                        <div className="grid grid-cols-3 gap-1 rounded-md border border-border bg-background/60 p-0.5">
                          {LYRIC_MOTION_AMOUNTS.map(amount => (
                            <button
                              key={amount.id}
                              type="button"
                              onClick={() => updateMotion({ amount: amount.id })}
                              aria-pressed={motionSettings.amount === amount.id}
                              className={cn(
                                'h-6 rounded-sm text-2xs font-medium transition-colors',
                                motionSettings.amount === amount.id
                                  ? 'bg-accent text-accent-foreground'
                                  : 'text-muted-foreground hover:text-foreground'
                              )}
                            >
                              {amount.label}
                            </button>
                          ))}
                        </div>
                      </Field>
                    )}

                    {motionSettings.effect === 'carousel' ? (
                      <Field
                        label="Around opacity"
                        action={
                          <span className="tabular text-2xs text-muted-foreground">
                            {Math.round(motionSettings.aroundOpacity)}%
                          </span>
                        }
                        hint="How strongly the verses above and below show around the live lyric. Carousel rolls the lyric in as one piece and skips after-motion."
                      >
                        <Slider
                          value={[Math.round(motionSettings.aroundOpacity)]}
                          min={0}
                          max={100}
                          step={1}
                          onValueChange={([value]) =>
                            updateMotion({ aroundOpacity: value })
                          }
                          aria-label="Carousel surrounding verse opacity"
                        />
                      </Field>
                    ) : (
                      <div className="flex items-center justify-between gap-3 pt-1">
                        <div>
                          <Label htmlFor="inspector-motion-adaptive">Shorten dense text</Label>
                          <p className="text-2xs text-muted-foreground">
                            Keeps longer lyrics legible by fitting the entrance to the text length.
                          </p>
                        </div>
                        <Switch
                          id="inspector-motion-adaptive"
                          checked={motionSettings.adaptive}
                          onCheckedChange={checked => updateMotion({ adaptive: checked })}
                          aria-label="Shorten motion on dense text"
                        />
                      </div>
                    )}

                    <div className="flex items-center justify-between gap-2 pt-1">
                      <p className="text-2xs leading-snug text-muted-foreground">
                        Preview replays above. Motion follows the system reduced-motion setting.
                      </p>
                      <Button
                        type="button"
                        variant="secondary"
                        size="xs"
                        className="shrink-0 gap-1"
                        onClick={() => setMotionPreviewToken(value => value + 1)}
                        data-testid="motion-preview-button"
                      >
                        <Play className="h-3 w-3" aria-hidden="true" />
                        Replay
                      </Button>
                    </div>
                  </>
                )}
              </FieldGroup>

              <Separator />

              {/* Type */}
              <FieldGroup title="Type">
                <Field
                  label="Font"
                  action={
                    onUploadFont && (
                      <label className="cursor-pointer text-2xs font-medium text-muted-foreground underline-offset-2 hover:text-foreground hover:underline">
                        Upload
                        <input
                          type="file"
                          accept=".ttf,.otf,.woff,.woff2,font/*"
                          className="hidden"
                          onChange={e => {
                            const file = e.target.files?.[0];
                            if (file) onUploadFont(file);
                            e.target.value = '';
                          }}
                        />
                      </label>
                    )
                  }
                >
                  <Select value={theme.fontFamily} onValueChange={value => onUpdateTheme({ fontFamily: value })}>
                    <SelectTrigger aria-label="Font family">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {FONT_STACK.map(font => (
                        <SelectItem key={font} value={font}>
                          <span style={{ fontFamily: font }}>{font}</span>
                        </SelectItem>
                      ))}
                      {scopedFonts.length > 0 && (
                        <>
                          <GroupLabel>Uploaded</GroupLabel>
                          {scopedFonts.map(font => (
                            <SelectItem key={font.id} value={font.family}>
                              <span style={{ fontFamily: font.family }}>{font.family}</span>
                            </SelectItem>
                          ))}
                        </>
                      )}
                    </SelectContent>
                  </Select>
                </Field>

                <div className="grid grid-cols-2 gap-2">
                  <Field label="Weight">
                    <Select
                      value={theme.fontWeight}
                      onValueChange={value => onUpdateTheme({ fontWeight: value })}
                    >
                      <SelectTrigger aria-label="Font weight">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="400">Regular</SelectItem>
                        <SelectItem value="600">Semibold</SelectItem>
                        <SelectItem value="700">Bold</SelectItem>
                        <SelectItem value="800">Extrabold</SelectItem>
                        <SelectItem value="900">Black</SelectItem>
                      </SelectContent>
                    </Select>
                  </Field>

                  <Field label="Case">
                    <Select
                      value={theme.textTransform || 'none'}
                      onValueChange={value =>
                        onUpdateTheme({ textTransform: value as Theme['textTransform'] })
                      }
                    >
                      <SelectTrigger aria-label="Text case">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="none">As typed</SelectItem>
                        <SelectItem value="uppercase">UPPERCASE</SelectItem>
                        <SelectItem value="capitalize">Capitalise</SelectItem>
                      </SelectContent>
                    </Select>
                  </Field>
                </div>

                <Field
                  label="Line height"
                  action={<span className="tabular text-2xs text-muted-foreground">{lineHeight.toFixed(2)}</span>}
                  hint="Vertical spacing between lines of the main text."
                >
                  <Slider
                    value={[lineHeight]}
                    min={0.8}
                    max={2}
                    step={0.05}
                    onValueChange={([value]) =>
                      onUpdateTheme({ lineHeight: Math.round(value * 100) / 100 })
                    }
                    aria-label="Main text line height"
                  />
                </Field>

                <Field label="Alignment">
                  <div className="grid grid-cols-3 gap-1 rounded-md border border-border bg-background/60 p-0.5">
                    {(['left', 'center', 'right'] as const).map(align => (
                      <button
                        key={align}
                        type="button"
                        onClick={() => onUpdateTheme({ align })}
                        aria-pressed={theme.align === align}
                        className={cn(
                          'h-6 rounded-sm text-2xs font-medium capitalize transition-colors',
                          theme.align === align
                            ? 'bg-accent text-accent-foreground'
                            : 'text-muted-foreground hover:text-foreground'
                        )}
                      >
                        {align}
                      </button>
                    ))}
                  </div>
                </Field>

                <div className="flex items-center justify-between gap-3 pt-1">
                  <div>
                    <Label htmlFor="inspector-bold-font">Bold output font</Label>
                    <p className="text-2xs text-muted-foreground">
                      Renders projected lyrics and scripture in bold weight.
                    </p>
                  </div>
                  <Switch
                    id="inspector-bold-font"
                    checked={
                      theme.fontWeight === 'bold' ||
                      theme.fontWeight === '' ||
                      !theme.fontWeight ||
                      Number(theme.fontWeight) >= 600
                    }
                    onCheckedChange={(checked) =>
                      onUpdateTheme({ fontWeight: checked ? '800' : '400' })
                    }
                    aria-label="Bold output font"
                  />
                </div>

                <div className="flex items-center justify-between gap-3 pt-1">
                  <div>
                    <Label htmlFor="inspector-italic-font">Italic main text</Label>
                    <p className="text-2xs text-muted-foreground">
                      Renders projected lyrics and scripture in italics.
                    </p>
                  </div>
                  <Switch
                    id="inspector-italic-font"
                    checked={theme.italic === true}
                    onCheckedChange={(checked) => onUpdateTheme({ italic: checked })}
                    aria-label="Italic main text"
                  />
                </div>

                <div className="grid grid-cols-2 gap-2">
                  <Field label="Text colour">
                    <ColorField
                      value={theme.textColor}
                      onChange={value => onUpdateTheme({ textColor: value })}
                      label="Text colour"
                    />
                  </Field>
                  <Field label="Accent colour" hint="Used by the top band text.">
                    <ColorField
                      value={theme.accentColor}
                      onChange={value => onUpdateTheme({ accentColor: value })}
                      label="Accent colour"
                    />
                  </Field>
                </div>
              </FieldGroup>

              <Separator />

              {/* Background */}
              <FieldGroup title="Background">
                <Field label="Image or video">
                  <Select
                    value={backgroundValue}
                    onValueChange={value => {
                      if (value === '__default__') {
                        onUpdateTheme({
                          backgroundUrl: undefined,
                          backgroundType: undefined,
                          backgroundAssetId: undefined
                        });
                        return;
                      }
                      const asset = mediaList.find(m => m.url === value);
                      const isVideo =
                        asset?.type === 'video' ||
                        /\.(mp4|webm|mov)$/i.test(value) ||
                        value.startsWith('data:video');
                      onUpdateTheme({
                        backgroundUrl: value,
                        backgroundAssetId: asset?.id,
                        backgroundType: isVideo ? 'video' : 'image'
                      });
                    }}
                  >
                    <SelectTrigger aria-label="Slide background">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="__default__">
                        {themeContext === 'global' ? 'No background' : 'Theme default'}
                      </SelectItem>
                      {images.length > 0 && (
                        <>
                          <GroupLabel>Images</GroupLabel>
                          {images.map(asset => (
                            <SelectItem key={asset.id} value={asset.url}>
                              {asset.id === 'media-logo-main' || asset.type === 'logo'
                                ? StorageService.getLogoDisplayName()
                                : asset.name}
                            </SelectItem>
                          ))}
                        </>
                      )}
                      {videos.length > 0 && (
                        <>
                          <GroupLabel>Motion loops</GroupLabel>
                          {videos.map(asset => (
                            <SelectItem key={asset.id} value={asset.url}>
                              {asset.name}
                            </SelectItem>
                          ))}
                        </>
                      )}
                    </SelectContent>
                  </Select>
                </Field>

                <Field
                  label="Dark overlay"
                  action={<span className="tabular text-2xs text-muted-foreground">{Math.round(theme.scrimOpacity * 100)}%</span>}
                  hint="Darkens the background so text stays readable."
                >
                  <Slider
                    value={[theme.scrimOpacity]}
                    min={0}
                    max={1}
                    step={0.05}
                    onValueChange={([value]) => onUpdateTheme({ scrimOpacity: value })}
                    aria-label="Background overlay opacity"
                  />
                </Field>

                <Field
                  label="Background blur"
                  action={
                    <span className="tabular text-2xs text-muted-foreground">
                      {Math.round(theme.blurAmount ?? 0)}px
                    </span>
                  }
                  hint="Softens the image or video background behind the text."
                >
                  <Slider
                    value={[Math.min(40, Math.max(0, theme.blurAmount ?? 0))]}
                    min={0}
                    max={40}
                    step={1}
                    onValueChange={([value]) => onUpdateTheme({ blurAmount: value })}
                    aria-label="Background blur"
                  />
                </Field>
              </FieldGroup>

              {(globalVideoBgUrl || activeItem?.videoBackgroundUrl) && (
                <>
                  <Separator />
                  <FieldGroup title="Active service backgrounds">
                    {globalVideoBgUrl && (
                      <LayerRow
                        label="Whole service"
                        detail="Behind every slide"
                        onClear={onClearGlobalVideoBg}
                      />
                    )}
                    {activeItem?.videoBackgroundUrl && (
                      <LayerRow label={activeItem.title} detail="Behind this item's slides" onClear={onClearItemVideoBg} />
                    )}
                  </FieldGroup>
                </>
              )}

              <Separator />
            </>
          )}

          {/* Notes */}
          <FieldGroup title="Speaker notes" description="Visible to the operator and stage display only.">
            <Textarea
              value={speakerNotes}
              onChange={e => onUpdateSpeakerNotes(e.target.value)}
              placeholder="Notes for this item…"
              className="h-24"
              aria-label="Speaker notes"
            />
          </FieldGroup>
        </div>
      </SheetContent>
    </Sheet>
  );
};

/** One safe-area edge percentage input (0–45%). */
function SafeMarginField({
  side,
  value,
  onChange
}: {
  side: keyof SafeAreaMargins;
  value: number;
  onChange: (value: number) => void;
}) {
  const label = side.charAt(0).toUpperCase() + side.slice(1);
  return (
    <label className="block">
      <span className="mb-1 block text-2xs font-medium text-muted-foreground">{label}</span>
      <span className="relative flex items-center">
        <Input
          type="number"
          min={SAFE_AREA_MIN_PERCENT}
          max={SAFE_AREA_MAX_PERCENT}
          step={1}
          value={formatSafeMargin(value)}
          onChange={e => {
            const parsed = parseFloat(e.target.value);
            if (!Number.isFinite(parsed)) return;
            const clamped = Math.min(
              SAFE_AREA_MAX_PERCENT,
              Math.max(SAFE_AREA_MIN_PERCENT, Math.round(parsed * 10) / 10)
            );
            onChange(clamped);
          }}
          className="tabular h-7 pr-6 text-xs"
          aria-label={`Safe area ${side} margin`}
          data-testid={`safe-margin-${side}`}
        />
        <span className="pointer-events-none absolute right-2 text-2xs text-muted-foreground">%</span>
      </span>
    </label>
  );
}

/** One VideoPsalm-style band: label, visibility toggle and its own size cap. */
function ZoneSizeRow({
  label,
  value,
  min,
  max,
  enabled,
  onToggle,
  onChange
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  enabled?: boolean;
  onToggle?: (enabled: boolean) => void;
  onChange: (value: number) => void;
}) {
  return (
    <div className="rounded-md border border-border bg-muted/25 px-2.5 py-2">
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs font-medium text-foreground">{label}</span>
        <div className="flex items-center gap-2">
          <span className="tabular text-2xs text-muted-foreground">
            {value} px · max {max}
          </span>
          {onToggle && (
            <Switch
              checked={enabled !== false}
              onCheckedChange={next => onToggle(next)}
              aria-label={`${label} band`}
            />
          )}
        </div>
      </div>
      <div className={cn('mt-1.5 flex items-center gap-2', enabled === false && 'opacity-50')}>
        <Slider
          value={[value]}
          min={min}
          max={max}
          step={1}
          onValueChange={([next]) => onChange(next)}
          aria-label={`${label} size`}
        />
        <Input
          type="number"
          min={min}
          max={max}
          value={value}
          onChange={e => {
            const next = parseInt(e.target.value, 10);
            if (!Number.isNaN(next)) onChange(clampInt(next, min, max));
          }}
          className="tabular h-7 w-16 shrink-0 px-1 text-center text-xs"
          aria-label={`${label} size in pixels`}
        />
      </div>
    </div>
  );
}

function ColorField({ value,
  onChange,
  label
}: {
  value: string;
  onChange: (value: string) => void;
  label: string;
}) {
  return (
    <div className="flex h-8 items-center gap-2 rounded-md border border-input bg-background/60 px-1.5">
      <span className="relative h-4 w-4 shrink-0 overflow-hidden rounded-sm border border-border">
        <input
          type="color"
          value={value}
          onChange={e => onChange(e.target.value)}
          aria-label={label}
          className="absolute -left-2 -top-2 h-8 w-8 cursor-pointer border-0 bg-transparent p-0"
        />
      </span>
      <span className="tabular truncate text-2xs uppercase text-muted-foreground">{value}</span>
    </div>
  );
}

function GroupLabel({ children }: { children: React.ReactNode }) {
  return (
    <div className="px-2 py-1.5 text-2xs font-medium uppercase tracking-[0.06em] text-muted-foreground">{children}</div>
  );
}

function LayerRow({ label, detail, onClear }: { label: string; detail: string; onClear?: () => void }) {
  return (
    <div className="flex items-center justify-between gap-2 rounded-md border border-border bg-muted/30 px-2.5 py-2">
      <div className="min-w-0">
        <p className="truncate text-xs font-medium text-foreground">{label}</p>
        <p className="text-2xs text-muted-foreground">{detail}</p>
      </div>
      {onClear && (
        <Button variant="ghost" size="xs" onClick={onClear} className="shrink-0 text-muted-foreground hover:text-destructive">
          Clear
        </Button>
      )}
    </div>
  );
}
