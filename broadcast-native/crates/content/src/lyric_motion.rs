//! Lyric/scripture entrance motion model and presets (myPresenter-compatible).
//!
//! The native renderer evaluates the settled state of a slide; these settings
//! are persisted per theme and inherited through Bible/song scope overrides so
//! the editor, preview and settings UI share one exact model.

use serde::{Deserialize, Serialize};

pub const LYRIC_MOTION_MIN_MS: u32 = 100;
pub const LYRIC_MOTION_MAX_MS: u32 = 10_000;
pub const LYRIC_MOTION_DRIFT_MS: u32 = 8_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum LyricMotionEffect {
    #[default]
    #[serde(alias = "off")]
    None,
    Fade,
    Rise,
    Lines,
    Words,
    Characters,
    FocusCharacters,
    FocusWords,
    PopWords,
    WaveCharacters,
    SlideLines,
    ZoomLines,
    LightSweep,
    UnveilLines,
    CurtainLines,
    GatherLines,
    CascadeLetters,
    SwingWords,
    BounceWords,
    FoldWords,
    ScatterLetters,
    ElasticLines,
    Carousel,
}

impl LyricMotionEffect {
    pub const ALL: [Self; 23] = [
        Self::None,
        Self::Fade,
        Self::Rise,
        Self::Lines,
        Self::Words,
        Self::Characters,
        Self::FocusCharacters,
        Self::FocusWords,
        Self::PopWords,
        Self::WaveCharacters,
        Self::SlideLines,
        Self::ZoomLines,
        Self::LightSweep,
        Self::UnveilLines,
        Self::CurtainLines,
        Self::GatherLines,
        Self::CascadeLetters,
        Self::SwingWords,
        Self::BounceWords,
        Self::FoldWords,
        Self::ScatterLetters,
        Self::ElasticLines,
        Self::Carousel,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Fade => "fade",
            Self::Rise => "rise",
            Self::Lines => "lines",
            Self::Words => "words",
            Self::Characters => "characters",
            Self::FocusCharacters => "focus-characters",
            Self::FocusWords => "focus-words",
            Self::PopWords => "pop-words",
            Self::WaveCharacters => "wave-characters",
            Self::SlideLines => "slide-lines",
            Self::ZoomLines => "zoom-lines",
            Self::LightSweep => "light-sweep",
            Self::UnveilLines => "unveil-lines",
            Self::CurtainLines => "curtain-lines",
            Self::GatherLines => "gather-lines",
            Self::CascadeLetters => "cascade-letters",
            Self::SwingWords => "swing-words",
            Self::BounceWords => "bounce-words",
            Self::FoldWords => "fold-words",
            Self::ScatterLetters => "scatter-letters",
            Self::ElasticLines => "elastic-lines",
            Self::Carousel => "carousel",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "Off (static text)",
            Self::Fade => "Fade",
            Self::Rise => "Rise",
            Self::Lines => "Lines",
            Self::Words => "Words",
            Self::Characters => "Characters",
            Self::FocusCharacters => "Focus characters",
            Self::FocusWords => "Focus words",
            Self::PopWords => "Pop words",
            Self::WaveCharacters => "Wave characters",
            Self::SlideLines => "Slide lines",
            Self::ZoomLines => "Zoom lines",
            Self::LightSweep => "Light sweep",
            Self::UnveilLines => "Unveil lines",
            Self::CurtainLines => "Curtain lines",
            Self::GatherLines => "Gather lines",
            Self::CascadeLetters => "Cascade letters",
            Self::SwingWords => "Swing words",
            Self::BounceWords => "Bounce words",
            Self::FoldWords => "Fold words",
            Self::ScatterLetters => "Scatter letters",
            Self::ElasticLines => "Elastic lines",
            Self::Carousel => "Carousel",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LyricRevealDirection {
    #[default]
    Start,
    Center,
    End,
}

impl LyricRevealDirection {
    pub const ALL: [Self; 3] = [Self::Start, Self::Center, Self::End];
    pub const fn label(self) -> &'static str {
        match self { Self::Start => "Start", Self::Center => "Center", Self::End => "End" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LyricAfterMotion {
    #[default]
    None,
    Grow,
    Shrink,
    Up,
    Down,
}

impl LyricAfterMotion {
    pub const ALL: [Self; 5] = [Self::None, Self::Grow, Self::Shrink, Self::Up, Self::Down];
    pub const fn label(self) -> &'static str {
        match self { Self::None => "Still", Self::Grow => "Grow", Self::Shrink => "Shrink", Self::Up => "Up", Self::Down => "Down" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LyricMotionAmount {
    #[default]
    Subtle,
    Standard,
    Dramatic,
}

impl LyricMotionAmount {
    pub const ALL: [Self; 3] = [Self::Subtle, Self::Standard, Self::Dramatic];
    pub const fn label(self) -> &'static str {
        match self { Self::Subtle => "Subtle", Self::Standard => "Standard", Self::Dramatic => "Dramatic" }
    }
    pub const fn scale(self) -> f32 {
        match self { Self::Subtle => 0.02, Self::Standard => 0.04, Self::Dramatic => 0.07 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LyricMotionSettings {
    pub effect: LyricMotionEffect,
    pub duration_ms: Option<u32>,
    pub direction: LyricRevealDirection,
    pub after_motion: LyricAfterMotion,
    pub amount: LyricMotionAmount,
    pub adaptive: bool,
    pub around_opacity: f32,
}

impl Default for LyricMotionSettings {
    fn default() -> Self {
        Self {
            effect: LyricMotionEffect::None,
            duration_ms: None,
            direction: LyricRevealDirection::Start,
            after_motion: LyricAfterMotion::None,
            amount: LyricMotionAmount::Subtle,
            adaptive: false,
            around_opacity: 35.0,
        }
    }
}

impl LyricMotionSettings {
    pub fn validate(&self) -> Result<(), String> {
        if !self.around_opacity.is_finite() || !(0.0..=100.0).contains(&self.around_opacity) {
            return Err("lyric motion around opacity must be between 0 and 100".to_owned());
        }
        if let Some(duration) = self.duration_ms
            && !(LYRIC_MOTION_MIN_MS..=LYRIC_MOTION_MAX_MS).contains(&duration)
        {
            return Err("lyric motion duration must be between 100 and 10000 ms".to_owned());
        }
        Ok(())
    }

    pub fn normalized(mut self) -> Self {
        if !self.around_opacity.is_finite() {
            self.around_opacity = 35.0;
        }
        self.around_opacity = self.around_opacity.clamp(0.0, 100.0);
        self.duration_ms = self.duration_ms.map(|value| value.clamp(LYRIC_MOTION_MIN_MS, LYRIC_MOTION_MAX_MS));
        if self.effect == LyricMotionEffect::None {
            self.after_motion = LyricAfterMotion::None;
            self.duration_ms = None;
        } else if self.effect == LyricMotionEffect::Carousel {
            self.after_motion = LyricMotionAfterMotionCompat::none();
        }
        self
    }

    pub fn enabled(&self) -> bool {
        self.effect != LyricMotionEffect::None
    }

    pub fn splits(&self) -> bool {
        !matches!(
            self.effect,
            LyricMotionEffect::None | LyricMotionEffect::Fade | LyricMotionEffect::Rise | LyricMotionEffect::Carousel
        )
    }

    pub fn supports_after_motion(&self) -> bool {
        !matches!(self.effect, LyricMotionEffect::None | LyricMotionEffect::Carousel)
    }

    pub fn default_duration_ms(&self) -> u32 {
        match self.effect {
            LyricMotionEffect::None => 0,
            LyricMotionEffect::Carousel => 900,
            LyricMotionEffect::Fade | LyricMotionEffect::Rise => 250,
            _ => 1440,
        }
    }

    pub fn duration_ms(&self, text: &str) -> u32 {
        if self.effect == LyricMotionEffect::None {
            return 0;
        }
        let base = self.duration_ms.unwrap_or(self.default_duration_ms()).clamp(LYRIC_MOTION_MIN_MS, LYRIC_MOTION_MAX_MS);
        if self.adaptive && self.effect != LyricMotionEffect::Carousel {
            let letters = text.chars().take(96).count() as f32;
            let cap = (1800.0 - 12.0 * letters).clamp(480.0, 1440.0) as u32;
            base.min(cap)
        } else {
            base
        }
    }

    pub fn total_duration_ms(&self, text: &str) -> u32 {
        let duration = self.duration_ms(text);
        if duration == 0 {
            return 0;
        }
        if self.supports_after_motion() && self.after_motion != LyricAfterMotion::None {
            duration + LYRIC_MOTION_DRIFT_MS
        } else {
            duration
        }
    }

    pub fn timing_key(&self, text: &str) -> String {
        if self.effect == LyricMotionEffect::None {
            return "off".to_owned();
        }
        format!(
            "{}|{}|{}|{}|{}|{}|{}",
            self.effect.id(),
            self.duration_ms(text),
            format!("{:?}", self.direction).to_lowercase(),
            format!("{:?}", self.after_motion).to_lowercase(),
            format!("{:?}", self.amount).to_lowercase(),
            if self.adaptive { 1 } else { 0 },
            self.around_opacity.round() as i32
        )
    }

    pub fn mood_matches(&self, mood: &LyricMotionMood) -> bool {
        self.effect == mood.effect
            && self.duration_ms.unwrap_or(self.default_duration_ms()) == mood.duration_ms
            && self.direction == mood.direction
            && self.after_motion == LyricAfterMotion::None
    }
}

// Small compatibility helper kept so normalization stays readable.
struct LyricMotionAfterMotionCompat;
impl LyricMotionAfterMotionCompat {
    fn none() -> LyricAfterMotion { LyricAfterMotion::None }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LyricMotionMood {
    pub id: &'static str,
    pub label: &'static str,
    pub effect: LyricMotionEffect,
    pub duration_ms: u32,
    pub direction: LyricRevealDirection,
}

pub const LYRIC_MOTION_MOODS: [LyricMotionMood; 21] = [
    LyricMotionMood { id: "reflective", label: "Reflective", effect: LyricMotionEffect::FocusCharacters, duration_ms: 1800, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "peaceful", label: "Peaceful", effect: LyricMotionEffect::FocusWords, duration_ms: 1280, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "reverent", label: "Reverent", effect: LyricMotionEffect::ZoomLines, duration_ms: 1100, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "gentle", label: "Gentle", effect: LyricMotionEffect::Fade, duration_ms: 650, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "majestic", label: "Majestic", effect: LyricMotionEffect::Rise, duration_ms: 950, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "prayer", label: "Prayer", effect: LyricMotionEffect::Words, duration_ms: 1440, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "radiant", label: "Radiant", effect: LyricMotionEffect::LightSweep, duration_ms: 1640, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "hopeful", label: "Hopeful", effect: LyricMotionEffect::UnveilLines, duration_ms: 1220, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "dawn", label: "Dawn", effect: LyricMotionEffect::CurtainLines, duration_ms: 1050, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "spacious", label: "Spacious", effect: LyricMotionEffect::GatherLines, duration_ms: 1480, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "rain", label: "Rain", effect: LyricMotionEffect::CascadeLetters, duration_ms: 1350, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "joyful", label: "Joyful", effect: LyricMotionEffect::PopWords, duration_ms: 480, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "celebration", label: "Celebration", effect: LyricMotionEffect::WaveCharacters, duration_ms: 620, direction: LyricRevealDirection::Center },
    LyricMotionMood { id: "dynamic", label: "Dynamic", effect: LyricMotionEffect::SlideLines, duration_ms: 440, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "bold", label: "Bold", effect: LyricMotionEffect::Lines, duration_ms: 340, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "bright", label: "Bright", effect: LyricMotionEffect::Characters, duration_ms: 540, direction: LyricRevealDirection::Center },
    LyricMotionMood { id: "playful", label: "Playful", effect: LyricMotionEffect::SwingWords, duration_ms: 660, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "groove", label: "Groove", effect: LyricMotionEffect::BounceWords, duration_ms: 580, direction: LyricRevealDirection::Start },
    LyricMotionMood { id: "confident", label: "Confident", effect: LyricMotionEffect::FoldWords, duration_ms: 530, direction: LyricRevealDirection::Center },
    LyricMotionMood { id: "sparkle", label: "Sparkle", effect: LyricMotionEffect::ScatterLetters, duration_ms: 760, direction: LyricRevealDirection::Center },
    LyricMotionMood { id: "triumphant", label: "Triumphant", effect: LyricMotionEffect::ElasticLines, duration_ms: 520, direction: LyricRevealDirection::Start },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LyricMotionGroup {
    Line,
    Word,
    Character,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricMotionToken {
    pub text: String,
    pub unit_index: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LyricMotionLine {
    pub text: String,
    pub tokens: Vec<LyricMotionToken>,
    pub unit_indices: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LyricMotionDrift {
    pub after_motion: LyricAfterMotion,
    pub amount: LyricMotionAmount,
    pub amount_scale: f32,
    pub duration_ms: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LyricMotionPlan {
    pub settings: LyricMotionSettings,
    pub effect: LyricMotionEffect,
    pub group: LyricMotionGroup,
    pub duration_ms: u32,
    pub total_duration_ms: u32,
    pub lines: Vec<LyricMotionLine>,
    pub unit_count: usize,
    pub delays: Vec<f32>,
    pub drift: Option<LyricMotionDrift>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LyricMotionUnitState {
    pub delay: f32,
    pub opacity: f32,
    pub dx_em: f32,
    pub dy_em: f32,
    pub dy_height: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rotate: f32,
    pub blur_em: f32,
    pub letter_spacing_em: f32,
    pub clip_x: Option<f32>,
    pub clip_y: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LyricMotionCarouselFrame {
    pub progress: f32,
    pub spring: f32,
    pub offset_fraction: f32,
    pub around: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LyricMotionFrame {
    pub progress: f32,
    pub elapsed_ms: f32,
    pub elapsed_after_ms: f32,
    pub units: Vec<LyricMotionUnitState>,
    pub drift_scale: f32,
    pub drift_dy_height: f32,
    pub drift_amount: f32,
    pub carousel: Option<LyricMotionCarouselFrame>,
    pub done: bool,
}

fn smoothstep(t: f32) -> f32 {
    let value = t.clamp(0.0, 1.0);
    value * value * (3.0 - 2.0 * value)
}

pub fn lyric_motion_order_delay(index: usize, count: usize, direction: LyricRevealDirection) -> f32 {
    if count <= 1 {
        return 0.0;
    }
    let last = (count - 1) as f32;
    match direction {
        LyricRevealDirection::End => (last - index as f32) / last,
        LyricRevealDirection::Center => {
            if count < 3 {
                return 0.0;
            }
            let last_i = (count - 1) as i32;
            let value = (2 * index as i32 - last_i).abs() / 2;
            value as f32 / (last_i / 2).max(1) as f32
        }
        LyricRevealDirection::Start => index as f32 / last,
    }
}

fn motion_group(effect: LyricMotionEffect) -> LyricMotionGroup {
    match effect {
        LyricMotionEffect::Characters
        | LyricMotionEffect::FocusCharacters
        | LyricMotionEffect::WaveCharacters
        | LyricMotionEffect::LightSweep
        | LyricMotionEffect::CascadeLetters
        | LyricMotionEffect::ScatterLetters => LyricMotionGroup::Character,
        LyricMotionEffect::Words
        | LyricMotionEffect::FocusWords
        | LyricMotionEffect::PopWords
        | LyricMotionEffect::BounceWords
        | LyricMotionEffect::SwingWords
        | LyricMotionEffect::FoldWords => LyricMotionGroup::Word,
        _ => LyricMotionGroup::Line,
    }
}

fn tokenize_line(line: &str, group: LyricMotionGroup) -> Vec<(String, bool)> {
    if line.is_empty() {
        return vec![(String::new(), false)];
    }
    match group {
        LyricMotionGroup::Line => vec![(line.to_owned(), !line.trim().is_empty())],
        LyricMotionGroup::Word => {
            let mut tokens = Vec::new();
            let mut current = String::new();
            let mut current_space = line.chars().next().is_some_and(char::is_whitespace);
            for ch in line.chars() {
                let is_space = ch.is_whitespace();
                if !current.is_empty() && is_space != current_space {
                    tokens.push((std::mem::take(&mut current), !current_space));
                    current_space = is_space;
                }
                current.push(ch);
            }
            if !current.is_empty() {
                tokens.push((current, !current_space));
            }
            if tokens.is_empty() {
                tokens.push((line.to_owned(), !line.trim().is_empty()));
            }
            tokens
        }
        LyricMotionGroup::Character => {
            let mut tokens = Vec::new();
            for ch in line.chars() {
                let is_space = ch.is_whitespace();
                tokens.push((ch.to_string(), !is_space));
            }
            tokens
        }
    }
}

pub fn build_lyric_motion_plan_from_lines(
    input_lines: &[String],
    settings: &LyricMotionSettings,
) -> LyricMotionPlan {
    let resolved = settings.normalized();
    let group = motion_group(resolved.effect);
    let mut lines = Vec::with_capacity(input_lines.len());
    let mut unit_count = 0usize;
    for raw in input_lines {
        let line = raw.replace(['\r', '\n'], " ");
        let draft = tokenize_line(&line, group);
        let mut tokens = Vec::new();
        let mut unit_indices = Vec::new();
        for (text, animated) in draft {
            if animated {
                let unit_index = unit_count;
                unit_count += 1;
                unit_indices.push(unit_index);
                tokens.push(LyricMotionToken {
                    text,
                    unit_index: Some(unit_index),
                });
            } else {
                tokens.push(LyricMotionToken {
                    text,
                    unit_index: None,
                });
            }
        }
        lines.push(LyricMotionLine {
            text: line,
            tokens,
            unit_indices,
        });
    }
    let mut delays = vec![0.0; unit_count];
    for index in 0..unit_count {
        if resolved.effect == LyricMotionEffect::Carousel {
            delays[index] = 0.0;
            continue;
        }
        let mut delay = lyric_motion_order_delay(index, unit_count, resolved.direction);
        if resolved.effect == LyricMotionEffect::ScatterLetters && unit_count > 1 {
            delay = 0.35 * delay
                + 0.65 * (((index * 37 + 19) % 97) as f32 / 96.0);
        }
        delays[index] = delay;
    }
    let text = lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let enabled = resolved.effect != LyricMotionEffect::None;
    let duration_ms = if enabled {
        resolved.duration_ms(&text)
    } else {
        0
    };
    let drift = (enabled
        && resolved.supports_after_motion()
        && resolved.after_motion != LyricAfterMotion::None)
        .then(|| LyricMotionDrift {
            after_motion: resolved.after_motion,
            amount: resolved.amount,
            amount_scale: resolved.amount.scale(),
            duration_ms: LYRIC_MOTION_DRIFT_MS,
        });
    LyricMotionPlan {
        settings: resolved,
        effect: resolved.effect,
        group,
        duration_ms: duration_ms as u32,
        total_duration_ms: duration_ms + drift.map_or(0, |drift| drift.duration_ms),
        lines,
        unit_count,
        delays,
        drift,
    }
}

pub fn build_lyric_motion_plan(
    text: &str,
    settings: &LyricMotionSettings,
) -> LyricMotionPlan {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines = normalized.split('\n').map(ToOwned::to_owned).collect::<Vec<_>>();
    build_lyric_motion_plan_from_lines(&lines, settings)
}

fn identity_unit(delay: f32) -> LyricMotionUnitState {
    LyricMotionUnitState {
        delay,
        opacity: 1.0,
        dx_em: 0.0,
        dy_em: 0.0,
        dy_height: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        rotate: 0.0,
        blur_em: 0.0,
        letter_spacing_em: 0.0,
        clip_x: None,
        clip_y: None,
    }
}

fn evaluate_unit(plan: &LyricMotionPlan, index: usize, progress: f32) -> LyricMotionUnitState {
    let effect = plan.effect;
    let delay = plan.delays.get(index).copied().unwrap_or(0.0);
    if matches!(effect, LyricMotionEffect::Carousel | LyricMotionEffect::None) {
        return identity_unit(delay);
    }
    let is_fade_rise = matches!(effect, LyricMotionEffect::Fade | LyricMotionEffect::Rise);
    let focus = matches!(
        effect,
        LyricMotionEffect::FocusCharacters | LyricMotionEffect::FocusWords
    );
    let spread = if focus { 0.56 } else { 0.4 };
    let t = (if is_fade_rise {
        (progress - 0.3) / 0.7
    } else {
        (progress - 0.12 - spread * delay) / (0.88 - spread)
    })
    .clamp(0.0, 1.0);
    if t >= 1.0 && effect != LyricMotionEffect::LightSweep {
        return identity_unit(delay);
    }
    let u = 1.0 - t;
    let base_opacity = smoothstep(t);
    let mut opacity = base_opacity;
    let mut state = LyricMotionUnitState {
        delay,
        opacity,
        ..identity_unit(delay)
    };
    let alternate = index % 2 == 1;
    match effect {
        LyricMotionEffect::Fade | LyricMotionEffect::Rise => {
            if effect == LyricMotionEffect::Rise {
                state.dy_height = 0.015 * u * u * u;
            }
        }
        LyricMotionEffect::Lines => state.dy_height = 0.012 * u * u * u,
        LyricMotionEffect::Words => state.dy_height = 0.006 * u * u * u,
        LyricMotionEffect::Characters => {}
        LyricMotionEffect::FocusCharacters | LyricMotionEffect::FocusWords => {
            state.blur_em = 0.16 * (1.0 - base_opacity);
            opacity = smoothstep(t / 0.68);
        }
        LyricMotionEffect::PopWords => {
            opacity = smoothstep(t / 0.48);
            let scale = 1.0 - 0.32 * u * u * (1.0 - 2.4 * t).powi(2);
            state.scale_x = scale;
            state.scale_y = scale;
        }
        LyricMotionEffect::WaveCharacters => {
            opacity = smoothstep(t / 0.56);
            state.dy_em = u * u * (0.42 - 1.6 * t);
        }
        LyricMotionEffect::SlideLines => {
            state.dx_em = (if alternate { 0.9 } else { -0.9 }) * u * u;
        }
        LyricMotionEffect::ZoomLines => {
            let scale = 1.0 - 0.12 * u * u;
            state.scale_x = scale;
            state.scale_y = scale;
        }
        LyricMotionEffect::LightSweep => {
            if t >= 1.0 {
                return identity_unit(delay);
            }
            state.blur_em = 0.18 * base_opacity * (1.0 - base_opacity);
            opacity = smoothstep((progress - 0.12) / 0.12)
                * (0.38 + 0.62 * smoothstep(t / 0.6));
        }
        LyricMotionEffect::UnveilLines => {
            state.clip_x = Some(base_opacity);
            opacity = smoothstep(t / 0.22);
        }
        LyricMotionEffect::CurtainLines => {
            opacity = smoothstep(t / 0.38);
            state.clip_y = Some((1.35 - 1.6 * u * u * u).clamp(0.0, 1.0));
            state.dy_em = 1.6 * u * u * u;
        }
        LyricMotionEffect::GatherLines => state.letter_spacing_em = 0.1 * u * u,
        LyricMotionEffect::CascadeLetters => {
            opacity = smoothstep(t / 0.78);
            state.dy_em = -0.72 * u * u;
        }
        LyricMotionEffect::SwingWords => {
            opacity = smoothstep(t / 0.5);
            state.rotate = (if alternate { 0.24 } else { -0.24 }) * u * u * (1.0 - 2.0 * t);
            state.dy_em = 0.28 * u * u;
        }
        LyricMotionEffect::BounceWords => {
            opacity = smoothstep(t / 0.28);
            state.dy_em = -0.52 * (t * std::f32::consts::PI * 2.0).sin().abs() * u * u;
        }
        LyricMotionEffect::FoldWords => {
            opacity = smoothstep(t / 0.4);
            state.scale_y = 1.0 - u * u * (1.0 - 1.8 * t);
        }
        LyricMotionEffect::ScatterLetters => {
            opacity = smoothstep(t / 0.72);
            state.dy_em = (if alternate { 0.35 } else { -0.35 }) * u * u;
        }
        LyricMotionEffect::ElasticLines => {
            opacity = smoothstep(t / 0.45);
            state.scale_x = 1.0 - 0.45 * u * u * (1.0 - 3.0 * t);
        }
        LyricMotionEffect::Carousel | LyricMotionEffect::None => {}
    }
    state.opacity = opacity.clamp(0.0, 1.0);
    state
}

pub fn evaluate_lyric_motion(plan: &LyricMotionPlan, elapsed_ms: f32) -> LyricMotionFrame {
    let elapsed = if elapsed_ms.is_finite() { elapsed_ms.max(0.0) } else { 0.0 };
    let progress = if plan.duration_ms == 0 {
        1.0
    } else {
        (elapsed / plan.duration_ms as f32).clamp(0.0, 1.0)
    };
    let units = (0..plan.unit_count)
        .map(|index| evaluate_unit(plan, index, progress))
        .collect::<Vec<_>>();
    let mut drift_scale = 1.0;
    let mut drift_dy_height = 0.0;
    let mut drift_amount = 0.0;
    if let Some(drift) = plan.drift {
        let t = ((elapsed - plan.duration_ms as f32) / drift.duration_ms as f32).clamp(0.0, 1.0);
        let amount = smoothstep(t) * drift.amount_scale;
        drift_amount = amount;
        match drift.after_motion {
            LyricAfterMotion::Grow => drift_scale = 1.0 + amount,
            LyricAfterMotion::Shrink => drift_scale = 1.0 - amount,
            LyricAfterMotion::Up => drift_dy_height = -amount / 2.0,
            LyricAfterMotion::Down => drift_dy_height = amount / 2.0,
            LyricAfterMotion::None => {}
        }
    }
    let carousel = if plan.effect == LyricMotionEffect::Carousel && plan.duration_ms > 0 {
        let spring = if progress < 1.0 {
            let x = 9.2 * progress;
            1.0 - (1.0 + x) * (-x).exp()
        } else {
            1.0
        };
        Some(LyricMotionCarouselFrame {
            progress,
            spring,
            offset_fraction: if progress >= 1.0 {
                0.0
            } else {
                (1.0 - spring).max(0.0)
            },
            around: plan.settings.around_opacity.clamp(0.0, 100.0) / 100.0,
        })
    } else {
        None
    };
    LyricMotionFrame {
        progress,
        elapsed_ms: elapsed,
        elapsed_after_ms: (elapsed - plan.duration_ms as f32).max(0.0),
        units,
        drift_scale,
        drift_dy_height,
        drift_amount,
        carousel,
        done: plan.total_duration_ms == 0 || elapsed >= plan.total_duration_ms as f32,
    }
}

pub fn lyric_motion_final_frame(plan: &LyricMotionPlan) -> LyricMotionFrame {
    evaluate_lyric_motion(plan, plan.total_duration_ms as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_defaults_normalization_and_adaptive_cap_match_reference() {
        let default = LyricMotionSettings::default().normalized();
        assert_eq!(default.effect, LyricMotionEffect::None);
        assert_eq!(default.around_opacity, 35.0);
        assert!(default.duration_ms("anything") == 0);

        let prayer = LyricMotionSettings {
            effect: LyricMotionEffect::Words,
            duration_ms: None,
            direction: LyricRevealDirection::Start,
            after_motion: LyricAfterMotion::None,
            amount: LyricMotionAmount::Subtle,
            adaptive: false,
            around_opacity: 35.0,
        };
        assert_eq!(prayer.duration_ms("short"), 1440);
        assert!(prayer.mood_matches(&LYRIC_MOTION_MOODS[5]));
        let adaptive = LyricMotionSettings { adaptive: true, ..prayer.clone() };
        assert_eq!(adaptive.duration_ms(&"x".repeat(96)), 648);
        let carousel = LyricMotionSettings {
            effect: LyricMotionEffect::Carousel,
            duration_ms: None,
            direction: LyricRevealDirection::Start,
            after_motion: LyricAfterMotion::Grow,
            amount: LyricMotionAmount::Subtle,
            adaptive: false,
            around_opacity: 35.0,
        }
        .normalized();
        assert_eq!(carousel.after_motion, LyricAfterMotion::None);
        assert_eq!(carousel.default_duration_ms(), 900);
    }

    #[test]
    fn effect_catalog_contains_all_reference_effects() {
        assert_eq!(LyricMotionEffect::ALL.len(), 23);
        assert_eq!(LYRIC_MOTION_MOODS.len(), 21);
        assert_eq!(LyricMotionEffect::FocusCharacters.id(), "focus-characters");
        assert_eq!(LyricMotionEffect::Carousel.label(), "Carousel");
    }
    #[test]
    fn motion_plan_groups_delays_and_carousel_match_reference() {
        use super::*;
        let settings = LyricMotionSettings {
            effect: LyricMotionEffect::Words,
            duration_ms: Some(1440),
            direction: LyricRevealDirection::Start,
            after_motion: LyricAfterMotion::None,
            amount: LyricMotionAmount::Subtle,
            adaptive: false,
            around_opacity: 35.0,
        };
        let plan = build_lyric_motion_plan("one two\nthree", &settings);
        assert_eq!(plan.group, LyricMotionGroup::Word);
        assert_eq!(plan.unit_count, 3);
        assert_eq!(plan.duration_ms, 1440);
        assert!(plan.delays[0] <= plan.delays[1]);
        let middle = evaluate_lyric_motion(&plan, 700.0);
        assert!(middle.units.iter().any(|unit| unit.opacity < 1.0));
        let settled = lyric_motion_final_frame(&plan);
        assert!(settled.done);
        assert!(settled.units.iter().all(|unit| (unit.opacity - 1.0).abs() < 1e-5));

        let carousel = LyricMotionSettings {
            effect: LyricMotionEffect::Carousel,
            duration_ms: Some(900),
            direction: LyricRevealDirection::Start,
            after_motion: LyricAfterMotion::None,
            amount: LyricMotionAmount::Subtle,
            adaptive: false,
            around_opacity: 35.0,
        };
        let plan = build_lyric_motion_plan("one\ntwo", &carousel);
        let frame = evaluate_lyric_motion(&plan, 300.0);
        assert!(frame.carousel.is_some_and(|c| c.offset_fraction > 0.0));
        let final_frame = lyric_motion_final_frame(&plan);
        assert_eq!(final_frame.carousel.unwrap().offset_fraction, 0.0);
        assert!(final_frame.done);
    }

}
