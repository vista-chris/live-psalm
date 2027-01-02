//! Built-in presentation slide layouts matching the legacy layout picker.
//!
//! Layouts create ordinary editable elements in canonical 1920×1080 slide
//! coordinates. Applying a layout can either replace the slide's elements or
//! append the layout above existing elements.

use crate::presentation::{
    Bounds, Color, Element, HorizontalAlign, ImageFit, PresentationSlide, ShapeKind, TextStyle,
    Theme,
};

/// Descriptor for one built-in layout preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentationLayoutPreset {
    /// Stable layout identifier.
    pub id: &'static str,
    /// Operator-facing name.
    pub name: &'static str,
    /// One-line description.
    pub description: &'static str,
}

/// All built-in layout presets in picker order.
pub const PRESENTATION_LAYOUTS: [PresentationLayoutPreset; 10] = [
    PresentationLayoutPreset {
        id: "blank",
        name: "Blank",
        description: "An empty slide. Nothing is added.",
    },
    PresentationLayoutPreset {
        id: "title",
        name: "Title slide",
        description: "A large centred title with an accent rule and optional subtitle.",
    },
    PresentationLayoutPreset {
        id: "title-content",
        name: "Title and content",
        description: "A heading with a body area for notes or a passage.",
    },
    PresentationLayoutPreset {
        id: "two-column",
        name: "Two columns",
        description: "A heading above two independent text columns.",
    },
    PresentationLayoutPreset {
        id: "image-caption",
        name: "Image with caption",
        description: "A large image with a caption underneath.",
    },
    PresentationLayoutPreset {
        id: "full-image",
        name: "Full-screen image",
        description: "A full-bleed image with no text.",
    },
    PresentationLayoutPreset {
        id: "quote",
        name: "Quote",
        description: "A large quotation with an attribution.",
    },
    PresentationLayoutPreset {
        id: "announcement",
        name: "Announcement",
        description: "A card with a heading and body, ready for notices.",
    },
    PresentationLayoutPreset {
        id: "scripture",
        name: "Scripture",
        description: "A centred verse with a reference line.",
    },
    PresentationLayoutPreset {
        id: "lower-third",
        name: "Lower third",
        description: "A name and role band for interviews or introductions.",
    },
];

/// Look up a layout preset, falling back to blank for unknown ids.
#[must_use]
pub fn presentation_layout(id: &str) -> &'static PresentationLayoutPreset {
    PRESENTATION_LAYOUTS
        .iter()
        .find(|preset| preset.id == id)
        .unwrap_or(&PRESENTATION_LAYOUTS[0])
}

/// Build the elements for a layout id.
#[must_use]
pub fn build_presentation_layout(layout_id: &str, theme: &Theme) -> Vec<Element> {
    let heading = theme.heading_font_family.clone();
    let body_font = theme.font_family.clone();
    let accent = theme.accent;
    let mut elements = Vec::new();
    match layout_id {
        "" | "blank" => {}
        "title" => {
            let mut title_style = TextStyle::for_theme(&heading, 112.0, theme.foreground);
            title_style.bold = true;
            let mut title = Element::text("A new beginning", Bounds::new(192.0, 330.0, 1536.0, 240.0), title_style);
            title.name = "Title".to_owned();
            elements.push(title);
            let mut rule = Element::shape(ShapeKind::Rect, Bounds::new(820.0, 590.0, 280.0, 10.0), accent);
            rule.name = "Accent rule".to_owned();
            rule.kind = crate::presentation::ElementKind::Shape(crate::presentation::ShapeElement {
                radius: 5.0,
                ..match rule.kind {
                    crate::presentation::ElementKind::Shape(shape) => shape,
                    _ => unreachable!(),
                }
            });
            elements.push(rule);
            let mut subtitle_style = TextStyle::for_theme(&body_font, 48.0, theme.foreground);
            subtitle_style.color.a = 200;
            let mut subtitle = Element::text(
                "Add a subtitle or speaker",
                Bounds::new(260.0, 650.0, 1400.0, 100.0),
                subtitle_style,
            );
            subtitle.name = "Subtitle".to_owned();
            elements.push(subtitle);
        }
        "title-content" => {
            let mut heading_style = TextStyle::for_theme(&heading, 88.0, theme.foreground);
            heading_style.bold = true;
            heading_style.align = HorizontalAlign::Left;
            let mut title = Element::text("Heading", Bounds::new(160.0, 120.0, 1600.0, 180.0), heading_style);
            title.name = "Title".to_owned();
            elements.push(title);
            let mut rule = Element::shape(ShapeKind::Rect, Bounds::new(160.0, 330.0, 260.0, 8.0), accent);
            rule.name = "Accent line".to_owned();
            elements.push(rule);
            let mut body_style = TextStyle::for_theme(&body_font, 52.0, theme.foreground);
            body_style.align = HorizontalAlign::Left;
            body_style.line_height = 1.35;
            let mut body = Element::text(
                "Add the main content for this slide.",
                Bounds::new(160.0, 400.0, 1600.0, 520.0),
                body_style,
            );
            body.name = "Content".to_owned();
            elements.push(body);
        }
        "two-column" => {
            let mut heading_style = TextStyle::for_theme(&heading, 84.0, theme.foreground);
            heading_style.bold = true;
            heading_style.align = HorizontalAlign::Left;
            let mut title = Element::text("Two columns", Bounds::new(160.0, 110.0, 1600.0, 170.0), heading_style);
            title.name = "Title".to_owned();
            elements.push(title);
            let mut rule = Element::shape(ShapeKind::Rect, Bounds::new(160.0, 310.0, 260.0, 8.0), accent);
            rule.name = "Accent line".to_owned();
            elements.push(rule);
            let mut body_style = TextStyle::for_theme(&body_font, 44.0, theme.foreground);
            body_style.align = HorizontalAlign::Left;
            body_style.vertical_align = crate::presentation::VerticalAlign::Top;
            let mut left = Element::text(
                "Left column",
                Bounds::new(160.0, 420.0, 760.0, 500.0),
                body_style.clone(),
            );
            left.name = "Left column".to_owned();
            elements.push(left);
            let mut right = Element::text(
                "Right column",
                Bounds::new(1000.0, 420.0, 760.0, 500.0),
                body_style,
            );
            right.name = "Right column".to_owned();
            elements.push(right);
        }
        "image-caption" => {
            let mut image = Element::image("", Bounds::new(160.0, 86.0, 1600.0, 734.0), ImageFit::Cover);
            image.name = "Image".to_owned();
            if let crate::presentation::ElementKind::Image(data) = &mut image.kind {
                data.radius = 18.0;
                data.border_color = accent;
                data.border_width = 2.0;
            }
            elements.push(image);
            let mut caption_style = TextStyle::for_theme(&body_font, 40.0, theme.foreground);
            caption_style.align = HorizontalAlign::Left;
            let mut caption = Element::text(
                "Caption for the image",
                Bounds::new(160.0, 864.0, 1600.0, 110.0),
                caption_style,
            );
            caption.name = "Caption".to_owned();
            elements.push(caption);
        }
        "full-image" => {
            let mut image = Element::image("", Bounds::new(0.0, 0.0, 1920.0, 1080.0), ImageFit::Cover);
            image.name = "Background image".to_owned();
            elements.push(image);
        }
        "quote" => {
            let mut quote_style = TextStyle::for_theme(&heading, 90.0, theme.foreground);
            quote_style.italic = true;
            let mut quote = Element::text(
                "“Add the quotation here.”",
                Bounds::new(250.0, 260.0, 1420.0, 480.0),
                quote_style,
            );
            quote.name = "Quote".to_owned();
            elements.push(quote);
            let mut attribution_style = TextStyle::for_theme(&body_font, 40.0, accent);
            attribution_style.align = HorizontalAlign::Right;
            let mut attribution = Element::text(
                "— Attribution",
                Bounds::new(900.0, 800.0, 770.0, 100.0),
                attribution_style,
            );
            attribution.name = "Attribution".to_owned();
            elements.push(attribution);
        }
        "announcement" => {
            let mut card = Element::shape(
                ShapeKind::Rect,
                Bounds::new(212.0, 216.0, 1496.0, 648.0),
                Color::rgba(15, 23, 42, 220),
            );
            card.name = "Card".to_owned();
            if let crate::presentation::ElementKind::Shape(data) = &mut card.kind {
                data.radius = 28.0;
                data.border_color = accent;
                data.border_width = 3.0;
            }
            elements.push(card);
            let mut heading_style = TextStyle::for_theme(&heading, 78.0, theme.foreground);
            heading_style.bold = true;
            let mut heading_text = Element::text(
                "Announcement",
                Bounds::new(272.0, 280.0, 1376.0, 140.0),
                heading_style,
            );
            heading_text.name = "Heading".to_owned();
            elements.push(heading_text);
            let body_style = TextStyle::for_theme(&body_font, 46.0, theme.foreground);
            let mut body = Element::text(
                "Add the notice details here.",
                Bounds::new(272.0, 470.0, 1376.0, 320.0),
                body_style,
            );
            body.name = "Body".to_owned();
            elements.push(body);
        }
        "scripture" => {
            let mut verse_style = TextStyle::for_theme(&heading, 86.0, theme.foreground);
            verse_style.line_height = 1.25;
            let mut verse = Element::text(
                "“Add the verse text here.”",
                Bounds::new(192.0, 216.0, 1536.0, 540.0),
                verse_style,
            );
            verse.name = "Verse".to_owned();
            elements.push(verse);
            let ref_style = TextStyle::for_theme(&body_font, 40.0, accent);
            let mut reference = Element::text(
                "Book chapter:verse",
                Bounds::new(192.0, 810.0, 1536.0, 100.0),
                ref_style,
            );
            reference.name = "Reference".to_owned();
            elements.push(reference);
        }
        "lower-third" => {
            let mut band = Element::shape(
                ShapeKind::Rect,
                Bounds::new(96.0, 756.0, 1152.0, 216.0),
                Color::rgba(0, 0, 0, 190),
            );
            band.name = "Band".to_owned();
            if let crate::presentation::ElementKind::Shape(data) = &mut band.kind {
                data.radius = 14.0;
                data.border_color = accent;
                data.border_width = 2.0;
            }
            elements.push(band);
            let mut name_style = TextStyle::for_theme(&heading, 64.0, theme.foreground);
            name_style.bold = true;
            name_style.align = HorizontalAlign::Left;
            let mut name_text = Element::text(
                "Name",
                Bounds::new(136.0, 784.0, 1060.0, 92.0),
                name_style,
            );
            name_text.name = "Name".to_owned();
            elements.push(name_text);
            let mut role_style = TextStyle::for_theme(&body_font, 36.0, accent);
            role_style.align = HorizontalAlign::Left;
            let mut role = Element::text("Role", Bounds::new(136.0, 884.0, 1060.0, 60.0), role_style);
            role.name = "Role".to_owned();
            elements.push(role);
        }
        _ => {}
    }
    elements
}

/// Apply a layout to a slide.
#[must_use]
pub fn apply_layout_to_slide(
    slide: &mut PresentationSlide,
    layout_id: &str,
    theme: &Theme,
    replace: bool,
) -> usize {
    let elements = build_presentation_layout(layout_id, theme);
    let count = elements.len();
    if replace {
        slide.elements = elements;
    } else {
        slide.elements.extend(elements);
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::builtin_themes;

    #[test]
    fn all_layout_presets_build_valid_elements() {
        let theme = &builtin_themes()[0];
        for preset in PRESENTATION_LAYOUTS {
            let elements = build_presentation_layout(preset.id, theme);
            for element in &elements {
                element.validate().expect("layout element validates");
            }
            let mut slide = PresentationSlide::new("Layout");
            apply_layout_to_slide(&mut slide, preset.id, theme, true);
            assert_eq!(slide.elements.len(), elements.len());
            slide.validate().expect("slide validates");
        }
        assert!(!build_presentation_layout("title", theme).is_empty());
        assert!(build_presentation_layout("blank", theme).is_empty());
        assert!(build_presentation_layout("unknown", theme).is_empty());
        let mut slide = PresentationSlide::new("Merge");
        apply_layout_to_slide(&mut slide, "title", theme, false);
        let first = slide.elements.len();
        apply_layout_to_slide(&mut slide, "title", theme, false);
        assert_eq!(slide.elements.len(), first * 2);
        apply_layout_to_slide(&mut slide, "scripture", theme, true);
        assert!(slide.elements.iter().all(|element| !element.id.is_empty()));
    }
}
