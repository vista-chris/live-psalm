//! Conversion of legacy Electron JSON documents into native Live Psalms
//! content records. Legacy JSON is read with `serde_json::Value` so missing or
//! extra fields from older Electron versions are tolerated and reported rather
//! than failing the whole import.

use content::presentation::{
    Background, BorderStyle, Bounds, Color, Element, ElementKind, HorizontalAlign, ImageCrop,
    ImageFit, Presentation, PresentationMetadata, PresentationSettings, PresentationSlide,
    ShadowStyle, ShapeGradient, ShapeKind, TextShadow, TextStyle, Theme, Transition,
    TransitionKind, VerticalAlign,
};
use content::slide_settings::TextTransform;
use content::service::{Service, ServiceItem, ServiceItemKind, ServiceItemSource};
use content::song::{CopyrightInfo, SectionKind, Song, SongSection};
use serde_json::Value;
use sha2::{Digest, Sha256};

const IMPORT_TIMESTAMP: &str = "1970-01-01T00:00:00.000Z";

#[derive(Debug, Default)]
pub struct ConvertedContent {
    pub songs: Vec<Song>,
    pub themes: Vec<Theme>,
    pub presentations: Vec<Presentation>,
    pub services: Vec<Service>,
    pub warnings: Vec<String>,
    pub skipped_shapes: usize,
}

pub fn stable_legacy_id(prefix: &str, raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        let hash = short_hash(raw.as_bytes());
        format!("{prefix}-{hash}")
    } else if trimmed.starts_with(&format!("{prefix}-")) {
        trimmed.to_owned()
    } else {
        format!("{prefix}-{trimmed}")
    }
}

pub fn short_hash(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hash_json(value: &Value) -> String {
    short_hash(value.to_string().as_bytes())
}

fn string_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn non_empty_string(value: &Value, key: &str) -> Option<String> {
    string_field(value, key)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn bool_field(value: &Value, key: &str, fallback: bool) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(fallback)
}

fn number_field(value: &Value, key: &str, fallback: f64) -> f64 {
    value
        .get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .unwrap_or(fallback)
}

fn u16_field(value: &Value, key: &str, fallback: u16) -> u16 {
    number_field(value, key, f64::from(fallback))
        .round()
        .clamp(0.0, f64::from(u16::MAX)) as u16
}

pub fn parse_color(value: Option<&Value>, fallback: Color) -> Color {
    let Some(text) = value.and_then(Value::as_str) else {
        return fallback;
    };
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        let expanded = match hex.len() {
            3 => hex.chars().flat_map(|ch| [ch, ch]).collect::<String>(),
            6 | 8 => hex.to_owned(),
            _ => return fallback,
        };
        return Color::from_hex(&format!("#{expanded}")).unwrap_or(fallback);
    }
    let lower = text.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))
        .and_then(|value| value.strip_suffix(')'))
    {
        let parts = inner.split(',').map(str::trim).collect::<Vec<_>>();
        if parts.len() >= 3 {
            let channel = |part: &str| -> Option<u8> {
                if let Some(percent) = part.strip_suffix('%') {
                    percent
                        .parse::<f32>()
                        .ok()
                        .map(|value| (value * 2.55).round().clamp(0.0, 255.0) as u8)
                } else {
                    part.parse::<f32>()
                        .ok()
                        .map(|value| value.round().clamp(0.0, 255.0) as u8)
                }
            };
            if let (Some(r), Some(g), Some(b)) =
                (channel(parts[0]), channel(parts[1]), channel(parts[2]))
            {
                let alpha = parts
                    .get(3)
                    .and_then(|part| part.parse::<f32>().ok())
                    .map(|value| {
                        if value <= 1.0 {
                            (value * 255.0).round().clamp(0.0, 255.0) as u8
                        } else {
                            value.round().clamp(0.0, 255.0) as u8
                        }
                    })
                    .unwrap_or(255);
                return Color::rgba(r, g, b, alpha);
            }
        }
    }
    fallback
}

fn section_kind(label: &str) -> SectionKind {
    let lower = label.trim().to_ascii_lowercase();
    if lower.starts_with("verse") {
        SectionKind::Verse
    } else if lower.starts_with("chorus") {
        SectionKind::Chorus
    } else if lower.starts_with("bridge") {
        SectionKind::Bridge
    } else if lower.starts_with("pre-chorus") || lower.starts_with("pre chorus") {
        SectionKind::PreChorus
    } else if lower.starts_with("intro") {
        SectionKind::Intro
    } else if lower.starts_with("interlude") || lower.starts_with("instrumental") {
        SectionKind::Interlude
    } else if lower.starts_with("tag") {
        SectionKind::Tag
    } else if lower.starts_with("outro") || lower.starts_with("ending") {
        SectionKind::Ending
    } else {
        SectionKind::Verse
    }
}

pub fn convert_song(
    value: &Value,
    prefix: &str,
    warnings: &mut Vec<String>,
) -> Result<Song, String> {
    let raw_id = non_empty_string(value, "id")
        .unwrap_or_else(|| format!("song-{}", hash_json(value)));
    let title = non_empty_string(value, "title")
        .ok_or_else(|| "legacy song has no title".to_owned())?;
    let artist = string_field(value, "artist").unwrap_or_default().trim().to_owned();
    let author = string_field(value, "author").unwrap_or_default().trim().to_owned();
    let authors = if author.is_empty() {
        vec!["Traditional".to_owned()]
    } else {
        author
            .split([',', ';'])
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    };
    let mut song = Song::new(title.clone(), authors);
    song.id = stable_legacy_id(prefix, &raw_id);
    song.artist = artist;
    song.copyright = CopyrightInfo {
        notice: string_field(value, "copyright").unwrap_or_default().to_owned(),
        publisher: String::new(),
        year: String::new(),
        ccli_number: non_empty_string(value, "ccli"),
        license: String::new(),
    };
    song.key = string_field(value, "key").unwrap_or_default().trim().to_owned();
    song.tempo_bpm = string_field(value, "tempo")
        .and_then(|value| value.parse::<u16>().ok())
        .filter(|value| (20..=400).contains(value));
    song.tags = value
        .get("tags")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let mut sections = Vec::new();
    if let Some(items) = value.get("sections").and_then(Value::as_array) {
        for (index, item) in items.iter().enumerate() {
            let label = non_empty_string(item, "label")
                .unwrap_or_else(|| format!("Verse {}", index + 1));
            let lyrics = string_field(item, "lyrics").unwrap_or_default().trim().to_owned();
            if lyrics.is_empty() {
                continue;
            }
            let mut section = SongSection::new(section_kind(&label), label, lyrics);
            let section_key = non_empty_string(item, "id")
                .unwrap_or_else(|| format!("{}-section-{index}", song.id));
            section.id = stable_legacy_id("legacy-sec", &section_key);
            sections.push(section);
        }
    }
    if sections.is_empty() {
        let lyrics = string_field(value, "lyrics").unwrap_or_default().trim().to_owned();
        if lyrics.is_empty() {
            return Err(format!("legacy song {title:?} has no lyric sections"));
        }
        song.sections = Song::from_plain_lyrics(song.title.clone(), song.artist.clone(), "", &lyrics)
            .sections;
    } else {
        song.sections = sections;
    }
    if song.tags.is_empty() {
        warnings.push(format!(
            "Song {:?} has no tags; imported without tags.",
            song.title
        ));
    }
    song.ensure_arrangements();
    for (index, arrangement) in song.arrangements.iter_mut().enumerate() {
        arrangement.id = stable_legacy_id("legacy-arr", &format!("{}-{index}", song.id));
    }
    song.default_arrangement_id = song.arrangements.first().map(|arrangement| arrangement.id.clone());
    song.created_at = IMPORT_TIMESTAMP.to_owned();
    song.updated_at = IMPORT_TIMESTAMP.to_owned();
    song.validate()
        .map_err(|error| format!("invalid legacy song {raw_id}: {error}"))?;
    Ok(song)
}

fn background_from_url(
    background_type: Option<&str>,
    url: Option<&str>,
    color: Color,
    warnings: &mut Vec<String>,
    label: &str,
) -> Background {
    let Some(url) = url.map(str::trim).filter(|value| !value.is_empty()) else {
        return Background::Solid { color };
    };
    match background_type.unwrap_or("image") {
        "video" => {
            warnings.push(format!(
                "{label}: video background {:?} was preserved as a still reference; video backgrounds belong to scene/source phase.",
                url
            ));
            Background::Image {
                source: url.to_owned(),
                fit: ImageFit::Cover,
                overlay: None,
            }
        }
        "color" => Background::Solid { color },
        _ => Background::Image {
            source: url.to_owned(),
            fit: ImageFit::Cover,
            overlay: None,
        },
    }
}


fn ensure_theme(converted: &mut ConvertedContent, desired_id: Option<String>) -> String {
    if let Some(desired) = desired_id {
        if let Some(existing) = converted.themes.iter().find(|theme| theme.id == desired) {
            return existing.id.clone();
        }
        let theme = Theme {
            id: desired.clone(),
            name: "Legacy Default".to_owned(),
            background: Background::Solid {
                color: Color::rgb(11, 17, 32),
            },
            foreground: Color::WHITE,
            accent: Color::rgb(99, 102, 241),
            font_family: "Inter".to_owned(),
            heading_font_family: "Inter".to_owned(),
            body_size: 120.0,
            title_size: 50.0,
            builtin: false,
            ..Theme::default()
        };
        converted.themes.push(theme);
        return desired;
    }
    if let Some(existing) = converted.themes.first() {
        return existing.id.clone();
    }
    let theme = Theme {
        id: "legacy-theme-default".to_owned(),
        name: "Legacy Default".to_owned(),
        background: Background::Solid {
            color: Color::rgb(11, 17, 32),
        },
        foreground: Color::WHITE,
        accent: Color::rgb(99, 102, 241),
        font_family: "Inter".to_owned(),
        heading_font_family: "Inter".to_owned(),
        body_size: 120.0,
        title_size: 50.0,
        builtin: false,
        ..Theme::default()
    };
    let id = theme.id.clone();
    converted.themes.push(theme);
    id
}

pub fn convert_legacy_theme(value: &Value, warnings: &mut Vec<String>) -> Result<Theme, String> {
    let raw_id = non_empty_string(value, "id")
        .unwrap_or_else(|| format!("theme-{}", hash_json(value)));
    let name = non_empty_string(value, "name")
        .or_else(|| non_empty_string(value, "id"))
        .unwrap_or_else(|| "Legacy theme".to_owned());
    let foreground = parse_color(value.get("textColor"), Color::WHITE);
    let accent = parse_color(value.get("accentColor"), Color::rgb(99, 102, 241));
    let background = background_from_url(
        string_field(value, "backgroundType"),
        string_field(value, "backgroundUrl"),
        Color::rgb(11, 17, 32),
        warnings,
        &format!("Theme {name:?}"),
    );
    let font = non_empty_string(value, "fontFamily").unwrap_or_else(|| "Inter".to_owned());
    let body_size = number_field(value, "fontSize", 120.0).clamp(4.0, 1000.0) as f32;
    let title_size = number_field(value, "topFontSize", 50.0).clamp(4.0, 1000.0) as f32;
    let mut theme = Theme {
        id: stable_legacy_id("legacy-theme", &raw_id),
        name: format!("{name} (Legacy)"),
        background,
        foreground,
        accent,
        font_family: font.clone(),
        heading_font_family: font,
        body_size,
        title_size,
        builtin: false,
        ..Theme::default()
    };
    theme.background_url = string_field(value, "backgroundUrl").map(str::to_owned);
    theme.background_type = string_field(value, "backgroundType").map(str::to_owned);
    theme.align = match string_field(value, "align").as_deref() {
        Some("left") => content::presentation::HorizontalAlign::Left,
        Some("right") => content::presentation::HorizontalAlign::Right,
        _ => content::presentation::HorizontalAlign::Center,
    };
    theme.font_weight = string_field(value, "fontWeight")
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(700)
        .clamp(100, 900);
    theme.line_height = value.get("lineHeight").and_then(Value::as_f64).map(|v| v as f32);
    theme.scrim_opacity = number_field(value, "scrimOpacity", 0.45).clamp(0.0, 1.0) as f32;
    theme.blur_amount = number_field(value, "blurAmount", 0.0).clamp(0.0, 40.0) as f32;
    theme.lower_third_style = value.get("lowerThirdStyle").and_then(Value::as_bool).unwrap_or(false);
    theme.italic = value.get("italic").and_then(Value::as_bool).unwrap_or(false);
    theme.text_transform = match string_field(value, "textTransform").as_deref() {
        Some("uppercase") => content::slide_settings::TextTransform::Uppercase,
        Some("capitalize") => content::slide_settings::TextTransform::Capitalize,
        Some("lowercase") => content::slide_settings::TextTransform::Lowercase,
        _ => content::slide_settings::TextTransform::None,
    };
    theme.top_font_size = number_field(value, "topFontSize", 50.0).clamp(8.0, 70.0) as f32;
    theme.bottom_font_size = number_field(value, "bottomFontSize", 35.0).clamp(8.0, 70.0) as f32;
    theme.show_top_zone = value.get("showTopZone").and_then(Value::as_bool).unwrap_or(true);
    theme.show_bottom_zone = value.get("showBottomZone").and_then(Value::as_bool).unwrap_or(true);
    theme.band_placement = if string_field(value, "bandPlacement").as_deref() == Some("grouped") {
        content::presentation::BandPlacement::Grouped
    } else {
        content::presentation::BandPlacement::Edges
    };
    theme.main_vertical_align = match string_field(value, "mainVerticalAlign").as_deref() {
        Some("top") => content::presentation::VerticalAlign::Top,
        Some("bottom") => content::presentation::VerticalAlign::Bottom,
        _ => content::presentation::VerticalAlign::Middle,
    };
    if let Some(margins) = value.get("safeMargins").and_then(Value::as_object) {
        let read = |key: &str| margins.get(key).and_then(Value::as_f64).map(|v| v as f32).unwrap_or(5.0);
        theme.safe_margins = content::safe_area::SafeAreaMargins {
            top: read("top"),
            right: read("right"),
            bottom: read("bottom"),
            left: read("left"),
        }
        .normalized();
    }
    theme
        .validate()
        .map_err(|error| format!("invalid legacy theme {raw_id}: {error}"))?;
    Ok(theme)
}

fn presentation_background(value: Option<&Value>, warnings: &mut Vec<String>) -> Background {
    let Some(value) = value else {
        return Background::Theme;
    };
    let kind = string_field(value, "type").unwrap_or("color");
    match kind {
        "color" => Background::Solid {
            color: parse_color(value.get("color"), Color::rgb(11, 17, 32)),
        },
        "gradient" => Background::Gradient {
            start: parse_color(value.get("gradientFrom"), Color::rgb(15, 23, 42)),
            end: parse_color(value.get("gradientTo"), Color::rgb(2, 6, 23)),
            angle_degrees: number_field(value, "gradientAngle", 135.0) as f32,
        },
        "image" | "video" => {
            let source = non_empty_string(value, "assetId")
                .or_else(|| non_empty_string(value, "src"));
            if kind == "video" {
                warnings.push(
                    "Legacy presentation video background imported as a media reference; playback attaches to the native media phase."
                        .to_owned(),
                );
            }
            match source {
                Some(source) => Background::Image {
                    source,
                    fit: map_fit(value.get("fit"), ImageFit::Cover),
                    overlay: None,
                },
                None => Background::Theme,
            }
        }
        _ => Background::Theme,
    }
}

fn map_fit(value: Option<&Value>, fallback: ImageFit) -> ImageFit {
    match value.and_then(Value::as_str) {
        Some("contain") => ImageFit::Contain,
        Some("cover") => ImageFit::Cover,
        Some("fill") | Some("stretch") => ImageFit::Stretch,
        _ => fallback,
    }
}

fn map_horizontal_align(value: Option<&Value>) -> HorizontalAlign {
    match value.and_then(Value::as_str) {
        Some("left") => HorizontalAlign::Left,
        Some("right") => HorizontalAlign::Right,
        Some("justify") => HorizontalAlign::Justify,
        _ => HorizontalAlign::Center,
    }
}

fn map_vertical_align(value: Option<&Value>) -> VerticalAlign {
    match value.and_then(Value::as_str) {
        Some("top") => VerticalAlign::Top,
        Some("bottom") => VerticalAlign::Bottom,
        _ => VerticalAlign::Middle,
    }
}

fn map_transition(kind: Option<&str>, duration_ms: u16) -> (Transition, Option<String>) {
    let normalized = kind.unwrap_or("fade");
    let (kind, warning) = match normalized {
        "cut" => (TransitionKind::None, None),
        "fade" => (TransitionKind::Fade, None),
        "dissolve" => (TransitionKind::Dissolve, None),
        "slide" | "slide-left" => (TransitionKind::SlideLeft, None),
        "zoom" => (
            TransitionKind::Fade,
            Some("Legacy zoom transition mapped to Fade; native zoom needs scene transition support.".to_owned()),
        ),
        other => (
            TransitionKind::Fade,
            Some(format!("Unknown legacy transition {other:?} mapped to Fade.")),
        ),
    };
    (
        Transition {
            kind,
            duration_ms: duration_ms.min(10_000),
        },
        warning,
    )
}

fn map_border_style(value: Option<&Value>) -> BorderStyle {
    match value.and_then(Value::as_str).unwrap_or("solid") {
        "dashed" => BorderStyle::Dashed,
        "dotted" => BorderStyle::Dotted,
        _ => BorderStyle::Solid,
    }
}

fn map_shape_kind(value: Option<&Value>) -> ShapeKind {
    match value.and_then(Value::as_str).unwrap_or("rect") {
        "ellipse" => ShapeKind::Ellipse,
        "triangle" => ShapeKind::Triangle,
        "line" => ShapeKind::Line,
        "arrow" => ShapeKind::Arrow,
        "star" => ShapeKind::Star,
        _ => ShapeKind::Rect,
    }
}

fn map_text_transform(value: Option<&Value>) -> TextTransform {
    match value.and_then(Value::as_str).unwrap_or("none") {
        "uppercase" => TextTransform::Uppercase,
        "lowercase" => TextTransform::Lowercase,
        "capitalize" => TextTransform::Capitalize,
        _ => TextTransform::None,
    }
}

fn parse_shadow_style(value: Option<&Value>) -> ShadowStyle {
    let Some(object) = value.and_then(Value::as_object) else {
        return ShadowStyle::default();
    };
    ShadowStyle {
        enabled: object
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        color: parse_color(object.get("color"), Color::rgba(0, 0, 0, 140)),
        blur: object
            .get("blur")
            .and_then(Value::as_f64)
            .unwrap_or(18.0)
            .clamp(0.0, 500.0) as f32,
        offset_x: object
            .get("offsetX")
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32,
        offset_y: object
            .get("offsetY")
            .and_then(Value::as_f64)
            .unwrap_or(10.0) as f32,
    }
}

fn convert_text_object(object: &Value) -> Element {
    let bounds = Bounds::new(
        number_field(object, "x", 0.0) as f32,
        number_field(object, "y", 0.0) as f32,
        number_field(object, "width", 100.0).max(1.0) as f32,
        number_field(object, "height", 100.0).max(1.0) as f32,
    );
    let mut style = TextStyle::default();
    style.font_family = non_empty_string(object, "fontFamily").unwrap_or_else(|| "Inter".to_owned());
    style.font_size = number_field(object, "fontSize", 52.0).clamp(4.0, 1000.0) as f32;
    style.color = parse_color(object.get("color"), Color::WHITE);
    style.bold = number_field(object, "fontWeight", 500.0) >= 600.0;
    style.italic = bool_field(object, "italic", false);
    style.underline = bool_field(object, "underline", false);
    style.align = map_horizontal_align(object.get("align"));
    style.vertical_align = map_vertical_align(object.get("verticalAlign"));
    style.line_height = number_field(object, "lineHeight", 1.2).clamp(0.5, 4.0) as f32;
    style.letter_spacing = number_field(object, "letterSpacing", 0.0).clamp(-200.0, 200.0) as f32;
    if bool_field(object, "shadow", false) {
        style.shadow = Some(TextShadow {
            color: parse_color(object.get("shadowColor"), Color::rgba(0, 0, 0, 166)),
            offset_x: number_field(object, "shadowOffsetX", 0.0) as f32,
            offset_y: number_field(object, "shadowOffsetY", 8.0) as f32,
            blur: number_field(object, "shadowBlur", 18.0).max(0.0) as f32,
        });
    }
    style.strikethrough = bool_field(object, "strikethrough", false);
    style.text_transform = map_text_transform(object.get("textTransform"));
    let bg_opacity = number_field(object, "backgroundOpacity", 0.0).clamp(0.0, 1.0) as f32;
    if bg_opacity > 0.0 {
        style.background_color = Some(parse_color(object.get("backgroundColor"), Color::BLACK));
        style.background_opacity = bg_opacity;
    }
    style.padding = number_field(object, "padding", 0.0).clamp(0.0, 500.0) as f32;
    style.wrap = bool_field(object, "wrap", true);
    style.auto_fit = bool_field(object, "autoFit", false);
    style.radius = number_field(object, "radius", 0.0).clamp(0.0, 1000.0) as f32;
    let content = string_field(object, "content").unwrap_or_default().to_owned();
    let mut element = Element::text(content, bounds, style);
    apply_base_object_fields(&mut element, object);
    element
}

fn apply_base_object_fields(element: &mut Element, object: &Value) {
    let raw_id = non_empty_string(object, "id").unwrap_or_else(|| hash_json(object));
    element.id = stable_legacy_id("legacy-el", &raw_id);
    if let Some(name) = non_empty_string(object, "name") {
        element.name = name;
    }
    element.rotation_degrees = number_field(object, "rotation", 0.0) as f32;
    element.opacity = number_field(object, "opacity", 1.0).clamp(0.0, 1.0) as f32;
    element.visible = bool_field(object, "visible", true);
    element.locked = bool_field(object, "locked", false);
    element.group_id = non_empty_string(object, "groupId")
        .map(|group| stable_legacy_id("legacy-group", &group));
}

fn convert_editor_slide(value: &Value, index: usize, converted: &mut ConvertedContent) -> Result<PresentationSlide, String> {
    let name = non_empty_string(value, "name")
        .or_else(|| non_empty_string(value, "title"))
        .unwrap_or_else(|| format!("Slide {}", index + 1));
    let raw_id = non_empty_string(value, "id")
        .unwrap_or_else(|| format!("slide-{}", hash_json(value)));
    let mut slide = PresentationSlide::new(name.clone());
    slide.id = stable_legacy_id("legacy-slide", &raw_id);
    slide.background = presentation_background(value.get("background"), &mut converted.warnings);
    let (transition, warning) = map_transition(
        string_field(value, "transition"),
        u16_field(value, "transitionMs", 400),
    );
    if let Some(warning) = warning {
        converted.warnings.push(warning);
    }
    slide.transition = transition;
    slide.auto_advance_seconds =
        u16_field(value, "autoAdvanceSeconds", 0).min(3_600);
    slide.notes = string_field(value, "notes").unwrap_or_default().to_owned();
    let mut objects = value
        .get("objects")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    objects.sort_by(|a, b| {
        number_field(a, "zIndex", 0.0)
            .partial_cmp(&number_field(b, "zIndex", 0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for object in &objects {
        let kind = string_field(object, "type").unwrap_or_default();
        let bounds = Bounds::new(
            number_field(object, "x", 0.0) as f32,
            number_field(object, "y", 0.0) as f32,
            number_field(object, "width", 100.0).max(1.0) as f32,
            number_field(object, "height", 100.0).max(1.0) as f32,
        );
        match kind {
            "text" => slide.elements.push(convert_text_object(object)),
            "image" => {
                let source = non_empty_string(object, "assetId")
                    .or_else(|| non_empty_string(object, "src"))
                    .unwrap_or_default();
                let mut element = Element::image(source, bounds, map_fit(object.get("fit"), ImageFit::Cover));
                if let ElementKind::Image(image) = &mut element.kind {
                    image.alt_text = non_empty_string(object, "name").unwrap_or_default();
                    if let Some(crop) = object.get("crop").and_then(Value::as_object) {
                        image.crop = ImageCrop {
                            top: crop.get("top").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 45.0) as f32,
                            right: crop.get("right").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 45.0) as f32,
                            bottom: crop.get("bottom").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 45.0) as f32,
                            left: crop.get("left").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 45.0) as f32,
                        };
                    }
                    image.radius = number_field(object, "radius", 0.0).clamp(0.0, 2000.0) as f32;
                    image.border_color = parse_color(object.get("borderColor"), Color::WHITE);
                    image.border_width = number_field(object, "borderWidth", 0.0).clamp(0.0, 500.0) as f32;
                    image.border_style = map_border_style(object.get("borderStyle"));
                    image.shadow = parse_shadow_style(object.get("shadow"));
                    image.lock_aspect = bool_field(object, "lockAspect", true);
                }
                apply_base_object_fields(&mut element, object);
                slide.elements.push(element);
            }
            "video" => {
                let source = non_empty_string(object, "assetId")
                    .or_else(|| non_empty_string(object, "src"))
                    .unwrap_or_default();
                let mut element = Element::video(source, bounds);
                if let ElementKind::Video(video) = &mut element.kind {
                    video.poster = non_empty_string(object, "poster");
                    video.autoplay = bool_field(object, "autoplay", false);
                    video.loop_playback = bool_field(object, "loop", false);
                    video.muted = bool_field(object, "muted", true);
                    video.fit = map_fit(object.get("fit"), ImageFit::Cover);
                    video.radius = number_field(object, "radius", 0.0).clamp(0.0, 2000.0) as f32;
                    video.border_color = parse_color(object.get("borderColor"), Color::WHITE);
                    video.border_width = number_field(object, "borderWidth", 0.0).clamp(0.0, 500.0) as f32;
                    video.border_style = map_border_style(object.get("borderStyle"));
                    video.shadow = parse_shadow_style(object.get("shadow"));
                    video.lock_aspect = bool_field(object, "lockAspect", true);
                    video.volume = number_field(object, "volume", 1.0).clamp(0.0, 1.0) as f32;
                    video.start_ms = number_field(object, "startMs", 0.0).max(0.0) as u64;
                }
                apply_base_object_fields(&mut element, object);
                slide.elements.push(element);
            }
            "shape" => {
                let shape_kind = map_shape_kind(object.get("shape"));
                let fill = parse_color(object.get("fill"), Color::rgb(99, 102, 241));
                let mut element = Element::shape(shape_kind, bounds, fill);
                if let ElementKind::Shape(shape) = &mut element.kind {
                    if let Some(gradient) = object.get("gradient").and_then(Value::as_object) {
                        shape.gradient = ShapeGradient {
                            enabled: gradient
                                .get("enabled")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            from: parse_color(gradient.get("from"), fill),
                            to: parse_color(gradient.get("to"), fill),
                            angle_degrees: gradient
                                .get("angle")
                                .and_then(Value::as_f64)
                                .unwrap_or(90.0) as f32,
                        };
                    }
                    shape.border_color = parse_color(object.get("borderColor"), Color::WHITE);
                    shape.border_width = number_field(object, "borderWidth", 0.0).clamp(0.0, 500.0) as f32;
                    shape.border_style = map_border_style(object.get("borderStyle"));
                    shape.radius = number_field(object, "radius", 0.0).clamp(0.0, 2000.0) as f32;
                    shape.shadow = parse_shadow_style(object.get("shadow"));
                }
                apply_base_object_fields(&mut element, object);
                slide.elements.push(element);
            }
            other => converted.warnings.push(format!(
                "Slide {name:?}: unsupported legacy object type {other:?} skipped."
            )),
        }
    }
    slide
        .validate()
        .map_err(|error| format!("invalid legacy presentation slide {raw_id}: {error}"))?;
    Ok(slide)
}

fn convert_presentation_theme(value: &Value, warnings: &mut Vec<String>) -> Result<Theme, String> {
    let raw_id = non_empty_string(value, "id").unwrap_or_else(|| "midnight".to_owned());
    let name = non_empty_string(value, "name").unwrap_or_else(|| "Legacy theme".to_owned());
    let body_font = non_empty_string(value, "bodyFont").unwrap_or_else(|| "Inter".to_owned());
    let heading_font = non_empty_string(value, "headingFont").unwrap_or_else(|| body_font.clone());
    let theme = Theme {
        id: stable_legacy_id("legacy-theme", &raw_id),
        name: format!("{name} (Presentation)"),
        background: presentation_background(value.get("background"), warnings),
        foreground: parse_color(value.get("textColor"), Color::WHITE),
        accent: parse_color(value.get("accentColor"), Color::rgb(99, 102, 241)),
        font_family: body_font,
        heading_font_family: heading_font,
        body_size: number_field(value, "bodySize", 52.0).clamp(4.0, 1000.0) as f32,
        title_size: number_field(value, "headingSize", 96.0).clamp(4.0, 1000.0) as f32,
        builtin: false,
        ..Theme::default()
    };
    theme
        .validate()
        .map_err(|error| format!("invalid legacy presentation theme: {error}"))?;
    Ok(theme)
}

pub fn convert_presentation_document(
    value: &Value,
    prefix: &str,
    converted: &mut ConvertedContent,
    include_embedded_theme: bool,
) -> Result<Presentation, String> {
    let raw_id = non_empty_string(value, "id")
        .unwrap_or_else(|| format!("presentation-{}", hash_json(value)));
    let title = non_empty_string(value, "title").unwrap_or_else(|| "Imported presentation".to_owned());
    let mut presentation = Presentation::new(title);
    presentation.id = stable_legacy_id(prefix, &raw_id);
    presentation.metadata = PresentationMetadata {
        title: presentation.metadata.title.clone(),
        subtitle: String::new(),
        author: value
            .get("metadata")
            .and_then(|metadata| non_empty_string(metadata, "author"))
            .unwrap_or_default(),
        description: value
            .get("metadata")
            .and_then(|metadata| non_empty_string(metadata, "description"))
            .unwrap_or_default(),
        language: "en".to_owned(),
        tags: value
            .get("metadata")
            .and_then(|metadata| metadata.get("tags"))
            .and_then(Value::as_array)
            .map(|tags| {
                tags.iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
    };
    if let Some(theme_value) = value.get("theme").filter(|theme| theme.is_object()) {
        let theme = convert_presentation_theme(theme_value, &mut converted.warnings)?;
        presentation.theme_id = theme.id.clone();
        if include_embedded_theme {
            converted.themes.push(theme);
        }
    } else if let Some(theme_id) = non_empty_string(value, "themeId") {
        let mapped = stable_legacy_id("legacy-theme", &theme_id);
        presentation.theme_id = ensure_theme(converted, Some(mapped));
    } else {
        presentation.theme_id = ensure_theme(converted, None);
    }
    let slides = value
        .get("slides")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("legacy presentation {raw_id} has no slides array"))?;
    presentation.slides = slides
        .iter()
        .enumerate()
        .map(|(index, slide)| convert_editor_slide(slide, index, converted))
        .collect::<Result<Vec<_>, _>>()?;
    if presentation.slides.is_empty() {
        return Err(format!("legacy presentation {raw_id} has no slides"));
    }
    presentation.settings = PresentationSettings::default();
    presentation.created_at = IMPORT_TIMESTAMP.to_owned();
    presentation.updated_at = IMPORT_TIMESTAMP.to_owned();
    presentation
        .validate()
        .map_err(|error| format!("invalid legacy presentation {raw_id}: {error}"))?;
    Ok(presentation)
}

pub fn convert_saved_data(value: &Value, converted: &mut ConvertedContent) -> Result<(), String> {
    if let Some(songs) = value.get("songs").and_then(Value::as_array) {
        for song in songs {
            converted.songs.push(convert_song(
                song,
                "legacy-song",
                &mut converted.warnings,
            )?);
        }
    }
    if let Some(themes) = value.get("themes").and_then(Value::as_array) {
        for theme in themes {
            converted.themes.push(convert_legacy_theme(theme, &mut converted.warnings)?);
        }
    }
    if let Some(playlist) = value.get("playlist").and_then(Value::as_array) {
        let service = convert_playlist_service(
            "Legacy Service",
            "legacy-service-saved",
            playlist,
            value.get("songs").and_then(Value::as_array).map(Vec::as_slice),
            converted,
        )?;
        converted.services.push(service);
    }
    Ok(())
}

fn service_kind(type_name: &str) -> ServiceItemKind {
    match type_name {
        "song" => ServiceItemKind::Song,
        "bible" => ServiceItemKind::BiblePassage,
        "media" | "pdf" => ServiceItemKind::Media,
        "announcement" => ServiceItemKind::Announcement,
        "countdown" => ServiceItemKind::Countdown,
        "sermon" => ServiceItemKind::Sermon,
        "header" => ServiceItemKind::Header,
        "benediction" => ServiceItemKind::Benediction,
        _ => ServiceItemKind::Presentation,
    }
}

fn convert_banded_slide(
    value: &Value,
    fallback_id: &str,
    index: usize,
    converted: &mut ConvertedContent,
) -> Result<PresentationSlide, String> {
    let title = non_empty_string(value, "title").unwrap_or_default();
    let content_text = string_field(value, "content").unwrap_or_default().to_owned();
    let subtitle = non_empty_string(value, "subtitle").unwrap_or_default();
    let name = if !title.is_empty() {
        title.clone()
    } else if !content_text.trim().is_empty() {
        content_text.lines().next().unwrap_or("Slide").chars().take(48).collect()
    } else {
        format!("Slide {}", index + 1)
    };
    let raw_id = non_empty_string(value, "id").unwrap_or_else(|| fallback_id.to_owned());
    let mut slide = PresentationSlide::new(name.clone());
    slide.id = stable_legacy_id("legacy-slide", &raw_id);
    let fallback_color = parse_color(value.get("backgroundColor"), Color::rgb(11, 17, 32));
    slide.background = background_from_url(
        string_field(value, "backgroundType"),
        string_field(value, "backgroundUrl"),
        fallback_color,
        &mut converted.warnings,
        "Legacy slide",
    );
    slide.notes = string_field(value, "speakerNotes")
        .or_else(|| string_field(value, "notes"))
        .unwrap_or_default()
        .to_owned();
    let base_text = TextStyle {
        font_family: "Inter".to_owned(),
        font_size: 104.0,
        color: Color::WHITE,
        bold: true,
        align: HorizontalAlign::Center,
        vertical_align: VerticalAlign::Middle,
        line_height: 1.12,
        ..TextStyle::default()
    };
    if !title.is_empty() {
        let mut style = base_text.clone();
        style.font_size = 50.0;
        let mut element = Element::text(
            title,
            Bounds::new(80.0, 36.0, 1760.0, 96.0),
            style,
        );
        element.id = stable_legacy_id("legacy-el", &format!("{raw_id}-top"));
        element.name = "Top band".to_owned();
        slide.elements.push(element);
    }
    if !content_text.is_empty() {
        let mut element = Element::text(
            content_text,
            Bounds::new(120.0, 170.0, 1680.0, 700.0),
            base_text.clone(),
        );
        element.id = stable_legacy_id("legacy-el", &format!("{raw_id}-main"));
        element.name = "Main text".to_owned();
        slide.elements.push(element);
    }
    if !subtitle.is_empty() {
        let mut style = base_text.clone();
        style.font_size = 35.0;
        let mut element = Element::text(
            subtitle,
            Bounds::new(80.0, 900.0, 1760.0, 84.0),
            style,
        );
        element.id = stable_legacy_id("legacy-el", &format!("{raw_id}-footer"));
        element.name = "Footer band".to_owned();
        slide.elements.push(element);
    }
    if slide.elements.is_empty() {
        let mut element = Element::text(
            name.clone(),
            Bounds::new(160.0, 380.0, 1600.0, 320.0),
            base_text,
        );
        element.id = stable_legacy_id("legacy-el", &format!("{raw_id}-title"));
        element.name = "Title".to_owned();
        slide.elements.push(element);
    }
    slide.validate().map_err(|error| error.to_string())?;
    Ok(slide)
}

fn convert_playlist_service(
    service_title: &str,
    service_id_seed: &str,
    playlist: &[Value],
    songs_source: Option<&[Value]>,
    converted: &mut ConvertedContent,
) -> Result<Service, String> {
    let mut service = Service::new(service_title);
    service.created_at = IMPORT_TIMESTAMP.to_owned();
    service.updated_at = IMPORT_TIMESTAMP.to_owned();
    service.id = stable_legacy_id("legacy-service", service_id_seed);
    service.notes = "Imported from legacy Live Psalms data.".to_owned();
    let song_id_map: std::collections::HashMap<String, String> = songs_source
        .map(|songs| {
            songs
                .iter()
                .filter_map(|song| {
                    let raw = non_empty_string(song, "id")?;
                    Some((raw.clone(), stable_legacy_id("legacy-song", &raw)))
                })
                .collect()
        })
        .unwrap_or_default();
    for (index, item) in playlist.iter().enumerate() {
        let type_name = string_field(item, "type").unwrap_or("presentation");
        let kind = service_kind(type_name);
        let title = non_empty_string(item, "title").unwrap_or_else(|| format!("Item {}", index + 1));
        let raw_id = non_empty_string(item, "id")
            .unwrap_or_else(|| format!("{service_id_seed}-item-{index}"));
        let item_id = stable_legacy_id("legacy-item", &raw_id);
        let mut native = ServiceItem::new(kind, title.clone());
        native.id = item_id;
        native.detail = non_empty_string(item, "subtitle")
            .or_else(|| non_empty_string(item, "category"))
            .unwrap_or_else(|| kind.label().to_owned());
        native.notes = non_empty_string(item, "speakerNotes")
            .or_else(|| non_empty_string(item, "notes"))
            .unwrap_or_default();
        native.duration_minutes = u16_field(item, "durationMinutes", 0);
        let slides = item
            .get("slides")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if kind != ServiceItemKind::Header && !slides.is_empty() {
            let mut presentation = Presentation::new(title.clone());
            presentation.id = stable_legacy_id("legacy-pres", &format!("item-{raw_id}"));
            presentation.created_at = IMPORT_TIMESTAMP.to_owned();
            presentation.updated_at = IMPORT_TIMESTAMP.to_owned();
            presentation.metadata.title = title;
            presentation.theme_id = ensure_theme(converted, None);
            presentation.slides = slides
                .iter()
                .enumerate()
                .map(|(slide_index, slide)| {
                    convert_banded_slide(
                        slide,
                        &format!("{raw_id}-slide-{slide_index}"),
                        slide_index,
                        converted,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            presentation.validate().map_err(|error| error.to_string())?;
            let presentation_id = presentation.id.clone();
            converted.presentations.push(presentation);
            native.source = Some(ServiceItemSource::Presentation {
                presentation_id,
            });
        } else if kind == ServiceItemKind::Song {
            if let Some(raw_song_id) = non_empty_string(item, "songId") {
                if let Some(mapped) = song_id_map
                    .get(&raw_song_id)
                    .cloned()
                    .or_else(|| Some(stable_legacy_id("legacy-song", &raw_song_id)))
                {
                    native.source = Some(ServiceItemSource::Song {
                        song_id: mapped,
                        arrangement_id: None,
                    });
                }
            }
        } else if kind == ServiceItemKind::Header {
            native.detail.clear();
        }
        native
            .validate()
            .map_err(|error| format!("invalid imported service item {raw_id}: {error}"))?;
        service.items.push(native);
    }
    service.validate().map_err(|error| error.to_string())?;
    Ok(service)
}

pub fn convert_service_package(
    value: &Value,
    file_seed: &str,
    converted: &mut ConvertedContent,
) -> Result<(), String> {
    let songs = value.get("songs").and_then(Value::as_array).cloned().unwrap_or_default();
    for song in &songs {
        converted.songs.push(convert_song(song, "legacy-song", &mut converted.warnings)?);
    }
    if let Some(themes) = value.get("themes").and_then(Value::as_array) {
        for theme in themes {
            converted.themes.push(convert_legacy_theme(theme, &mut converted.warnings)?);
        }
    }
    let title = non_empty_string(value, "serviceTitle").unwrap_or_else(|| "Imported Service".to_owned());
    let playlist = value
        .get("playlist")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let service = convert_playlist_service(
        &title,
        file_seed,
        &playlist,
        Some(songs.as_slice()),
        converted,
    )?;
    converted.services.push(service);
    Ok(())
}

pub fn convert_native_project(
    value: &Value,
    converted: &mut ConvertedContent,
) -> Result<(), String> {
    let file: content::project::ProjectFile = serde_json::from_value(value.clone())
        .map_err(|error| format!("invalid live-psalm-project file: {error}"))?;
    if file.format != content::project::PROJECT_FORMAT {
        return Err(format!("expected format {}, found {}", content::project::PROJECT_FORMAT, file.format));
    }
    if file.format_version == 0 || file.format_version > content::project::PROJECT_FORMAT_VERSION {
        return Err(format!("unsupported project format version {}", file.format_version));
    }
    for mut song in file.project.songs {
        song.id = stable_legacy_id("legacy-song", &song.id);
        song.validate().map_err(|error| error.to_string())?;
        converted.songs.push(song);
    }
    for mut theme in file.project.themes {
        theme.id = stable_legacy_id("legacy-theme", &theme.id);
        theme.builtin = false;
        theme.validate().map_err(|error| error.to_string())?;
        converted.themes.push(theme);
    }
    for mut presentation in file.project.presentations {
        presentation.id = stable_legacy_id("legacy-pres", &presentation.id);
        presentation.theme_id = stable_legacy_id("legacy-theme", &presentation.theme_id);
        presentation.validate().map_err(|error| error.to_string())?;
        converted.presentations.push(presentation);
    }
    for mut service in file.project.services {
        service.id = stable_legacy_id("legacy-service", &service.id);
        for item in &mut service.items {
            item.id = stable_legacy_id("legacy-item", &item.id);
            if let Some(ServiceItemSource::Presentation { presentation_id }) = &mut item.source {
                *presentation_id = stable_legacy_id("legacy-pres", presentation_id);
            }
            if let Some(ServiceItemSource::Song { song_id, .. }) = &mut item.source {
                *song_id = stable_legacy_id("legacy-song", song_id);
            }
        }
        service.validate().map_err(|error| error.to_string())?;
        converted.services.push(service);
    }
    Ok(())
}

