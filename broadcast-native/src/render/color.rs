//! CSS colour parsing for scene documents.
//!
//! Scene documents store colours as free-form CSS strings (`#rrggbb`,
//! `#rrggbbaa`, `rgb()`, `rgba()`, a small set of named colours). The renderer
//! parses them into `tiny_skia::Color`; invalid values are reported as warnings
//! and fall back to a caller-supplied default rather than failing the frame.

use tiny_skia::Color;

/// Parse a CSS colour string. Returns `None` for empty/invalid input.
pub fn parse_color(value: &str) -> Option<Color> {
    let raw = value.trim();
    if raw.is_empty() {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    match lower.as_str() {
        "transparent" => return Some(Color::from_rgba8(0, 0, 0, 0)),
        "black" => return Some(Color::from_rgba8(0, 0, 0, 255)),
        "white" => return Some(Color::from_rgba8(255, 255, 255, 255)),
        "red" => return Some(Color::from_rgba8(255, 0, 0, 255)),
        "green" => return Some(Color::from_rgba8(0, 128, 0, 255)),
        "blue" => return Some(Color::from_rgba8(0, 0, 255, 255)),
        "gray" | "grey" => return Some(Color::from_rgba8(128, 128, 128, 255)),
        "silver" => return Some(Color::from_rgba8(192, 192, 192, 255)),
        "yellow" => return Some(Color::from_rgba8(255, 255, 0, 255)),
        "cyan" | "aqua" => return Some(Color::from_rgba8(0, 255, 255, 255)),
        "magenta" | "fuchsia" => return Some(Color::from_rgba8(255, 0, 255, 255)),
        _ => {}
    }
    if let Some(hex) = raw.strip_prefix('#') {
        return parse_hex(hex);
    }
    if let Some(inner) = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return parse_rgb_function(inner);
    }
    if let Some(inner) = lower
        .strip_prefix("hsl(")
        .or_else(|| lower.strip_prefix("hsla("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return parse_hsl_function(inner);
    }
    None
}

fn parse_hex(hex: &str) -> Option<Color> {
    let valid = hex.chars().all(|c| c.is_ascii_hexdigit());
    if !valid {
        return None;
    }
    let nibble = |c: u8| -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => 0,
        }
    };
    let bytes = hex.as_bytes();
    match bytes.len() {
        3 => {
            let r = nibble(bytes[0]);
            let g = nibble(bytes[1]);
            let b = nibble(bytes[2]);
            Some(Color::from_rgba8(r * 17, g * 17, b * 17, 255))
        }
        4 => {
            let r = nibble(bytes[0]);
            let g = nibble(bytes[1]);
            let b = nibble(bytes[2]);
            let a = nibble(bytes[3]);
            Some(Color::from_rgba8(r * 17, g * 17, b * 17, a * 17))
        }
        6 | 8 => {
            let r = nibble(bytes[0]) * 16 + nibble(bytes[1]);
            let g = nibble(bytes[2]) * 16 + nibble(bytes[3]);
            let b = nibble(bytes[4]) * 16 + nibble(bytes[5]);
            let a = if bytes.len() == 8 {
                nibble(bytes[6]) * 16 + nibble(bytes[7])
            } else {
                255
            };
            Some(Color::from_rgba8(r, g, b, a))
        }
        _ => None,
    }
}

fn parse_channel(token: &str) -> Option<f32> {
    let token = token.trim();
    if let Some(percent) = token.strip_suffix('%') {
        let value: f32 = percent.trim().parse().ok()?;
        Some((value / 100.0).clamp(0.0, 1.0))
    } else {
        let value: f32 = token.parse().ok()?;
        Some((value / 255.0).clamp(0.0, 1.0))
    }
}

fn parse_alpha(token: &str) -> Option<f32> {
    let token = token.trim();
    if let Some(percent) = token.strip_suffix('%') {
        let value: f32 = percent.trim().parse().ok()?;
        Some((value / 100.0).clamp(0.0, 1.0))
    } else {
        let value: f32 = token.parse().ok()?;
        Some(value.clamp(0.0, 1.0))
    }
}

fn parse_rgb_function(inner: &str) -> Option<Color> {
    // Accept both comma-separated and whitespace/slash CSS Color 4 syntax.
    let normalized = inner.replace(',', " ").replace('/', " ");
    let parts: Vec<&str> = normalized.split_whitespace().collect();
    if parts.len() < 3 {
        return None;
    }
    let r = parse_channel(parts[0])?;
    let g = parse_channel(parts[1])?;
    let b = parse_channel(parts[2])?;
    let a = if parts.len() >= 4 {
        parse_alpha(parts[3])?
    } else {
        1.0
    };
    Color::from_rgba(r, g, b, a)
}

fn parse_hsl_function(inner: &str) -> Option<Color> {
    let normalized = inner.replace(',', " ").replace('/', " ");
    let parts: Vec<&str> = normalized.split_whitespace().collect();
    if parts.len() < 3 {
        return None;
    }
    let hue_token = parts[0]
        .trim_end_matches("deg")
        .trim_end_matches("DEG")
        .trim();
    let hue = hue_token.parse::<f32>().ok()?.rem_euclid(360.0);
    let saturation = parts[1]
        .trim_end_matches('%')
        .parse::<f32>()
        .ok()?
        .clamp(0.0, 100.0)
        / 100.0;
    let lightness = parts[2]
        .trim_end_matches('%')
        .parse::<f32>()
        .ok()?
        .clamp(0.0, 100.0)
        / 100.0;
    let alpha = if parts.len() >= 4 {
        parse_alpha(parts[3])?
    } else {
        1.0
    };
    let (r, g, b) = hsl_to_rgb(hue, saturation, lightness);
    Color::from_rgba(r, g, b, alpha)
}

fn hsl_to_rgb(hue: f32, saturation: f32, lightness: f32) -> (f32, f32, f32) {
    if saturation <= 0.0 {
        return (lightness, lightness, lightness);
    }
    let c = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let h = hue / 60.0;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = lightness - c / 2.0;
    (r1 + m, g1 + m, b1 + m)
}

/// Fallback used when a scene document carries an unparseable colour.
pub fn fallback_background() -> Color {
    Color::from_rgba8(14, 14, 16, 255)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_rgb_rgba_named_and_hsl() {
        let c = parse_color("#ff8000").unwrap();
        assert!((c.red() - 1.0).abs() < 0.01);
        assert!((c.green() - 0.502).abs() < 0.01);
        assert!((c.blue() - 0.0).abs() < 0.01);
        assert_eq!(c.alpha(), 1.0);

        let c = parse_color("#f80").unwrap();
        assert!((c.red() - 1.0).abs() < 0.01);
        assert!((c.green() - 0.533).abs() < 0.01);

        let c = parse_color("rgba(10, 20, 30, 0.5)").unwrap();
        assert!((c.red() - 10.0 / 255.0).abs() < 0.01);
        assert!((c.alpha() - 0.5).abs() < 0.01);

        assert!(parse_color("transparent").unwrap().alpha() == 0.0);
        assert!((parse_color("white").unwrap().red() - 1.0).abs() < 0.01);
        let hsl = parse_color("hsl(120, 100%, 50%)").unwrap();
        assert!((hsl.green() - 1.0).abs() < 0.01);
        assert!(parse_color("not-a-color").is_none());
        assert!(parse_color("#12").is_none());
    }
}
