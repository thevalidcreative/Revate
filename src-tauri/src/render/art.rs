//! Vector artwork: pointers, text, badges and backgrounds.
//!
//! Everything is drawn from SVG at the exact size needed, so it stays sharp at
//! any zoom and in 4K. All of it is original artwork.

use std::sync::OnceLock;

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{fontdb, FontdbResolver, Options, Resolvers, Tree};

use super::image::Image;

/// The pointer grid: artwork is 32×32 and drawn around this hotspot.
const GRID: f64 = 32.0;
/// Room around the grid for the drop shadow.
const MARGIN: f64 = 6.0;

fn fonts() -> &'static FontdbResolver {
    static FONTS: OnceLock<FontdbResolver> = OnceLock::new();
    FONTS.get_or_init(|| {
        FontdbResolver::new(|| {
            let mut fonts = fontdb::Database::new();
            fonts.load_font_data(include_bytes!("../../assets/fonts/Inter.ttf").to_vec());
            // Other scripts and emoji come from the system.
            fonts.load_system_fonts();
            fonts
        })
    })
}

fn parse(svg: &str) -> Option<Tree> {
    let options = Options { font_family: "Inter".into(), ..Options::default() };
    let resolvers = Resolvers { font: fonts(), ..Resolvers::default() };
    match Tree::from_str(svg, &options, &resolvers) {
        Ok(tree) => Some(tree),
        Err(error) => {
            eprintln!("[render] artwork failed to parse: {error}");
            None
        }
    }
}

/// Rasterise an SVG at `scale`.
pub fn draw(svg: &str, scale: f64) -> Image {
    let Some(tree) = parse(svg) else { return Image::new(1, 1) };
    let width = (tree.size().width() as f64 * scale).ceil().clamp(1.0, 8192.0) as u32;
    let height = (tree.size().height() as f64 * scale).ceil().clamp(1.0, 8192.0) as u32;
    let Some(mut pixmap) = Pixmap::new(width, height) else { return Image::new(1, 1) };
    let scale = Transform::from_scale(scale as f32, scale as f32);
    resvg::render(&tree, scale, &mut pixmap.as_mut());
    Image { width, height, data: pixmap.take() }
}

/// A pointer sprite and the position of its hotspot inside it.
pub struct Pointer {
    pub image: Image,
    pub hot: (f64, f64),
}

/// Draw a pointer whose 32-unit grid is `size` pixels.
pub fn pointer(style: &str, color: &str, shape: &str, size: f64) -> Pointer {
    let color = safe_color(color);
    if style == "dot" {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="12" fill="{color}" fill-opacity=".45" stroke="#fff" stroke-width="2"/></svg>"##
        );
        let scale = size / GRID;
        return Pointer { image: draw(&svg, scale), hot: (16.0 * scale, 16.0 * scale) };
    }
    let (fill, line) = match style {
        "light" => ("#ffffff", "#15151c"),
        "accent" => (color.as_str(), "#ffffff"),
        "outline" => ("rgba(255,255,255,.18)", color.as_str()),
        _ => ("#0d0d12", "#ffffff"),
    };
    let (body, hot) = shape_path(shape);
    let full = GRID + 2.0 * MARGIN;
    // The outline is painted behind the fill, so joins stay clean.
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{full}" height="{full}">
        <defs><filter id="s" x="-50%" y="-50%" width="200%" height="200%"><feDropShadow dx="0" dy="1.2" stdDeviation="1.3" flood-color="#000" flood-opacity=".38"/></filter></defs>
        <g transform="translate({MARGIN} {MARGIN})" filter="url(#s)" stroke-linejoin="round" stroke-linecap="round">
        <path d="{body}" fill="{line}" stroke="{line}" stroke-width="3.4"/><path d="{body}" fill="{fill}"/></g></svg>"##
    );
    let scale = size / GRID;
    let hot = ((hot.0 + MARGIN) * scale, (hot.1 + MARGIN) * scale);
    Pointer { image: draw(&svg, scale), hot }
}

fn shape_path(shape: &str) -> (&'static str, (f64, f64)) {
    const DOUBLE_ARROW: (f64, f64) = (16.0, 16.0);
    match shape {
        "hand" => (
            "M11.5 4.8 a2.1 2.1 0 0 1 4.2 0 V13 a2 2 0 0 1 3.9 -.2 a2 2 0 0 1 3.8 .6 a1.9 1.9 0 0 1 3.6 .9 \
             V20.5 c0 5 -3 8 -7.6 8 c-4 0 -5.9 -1.6 -7.7 -4.6 L6.6 18.6 a2 2 0 0 1 3.2 -2.4 L11.5 18 Z",
            (13.6, 3.2),
        ),
        "text" => (
            "M11.5 5 H14 Q16 5 16 6.4 Q16 5 18 5 H20.5 V7 H18.3 Q17 7 17 8.6 V23.4 Q17 25 18.3 25 H20.5 V27 \
             H18 Q16 27 16 25.6 Q16 27 14 27 H11.5 V25 H13.7 Q15 25 15 23.4 V8.6 Q15 7 13.7 7 H11.5 Z",
            (16.0, 16.0),
        ),
        "crosshair" => (
            "M15.2 4 H16.8 V15.2 H28 V16.8 H16.8 V28 H15.2 V16.8 H4 V15.2 H15.2 Z",
            (16.0, 16.0),
        ),
        "grab" => (
            "M16 3 L20 8 H17.2 V14.8 H24 V12 L29 16 L24 20 V17.2 H17.2 V24 H20 L16 29 L12 24 H14.8 V17.2 \
             H8 V20 L3 16 L8 12 V14.8 H14.8 V8 H12 Z",
            (16.0, 16.0),
        ),
        "resize-ew" => (
            "M3 16 L9 10.5 V14.7 H23 V10.5 L29 16 L23 21.5 V17.3 H9 V21.5 Z",
            DOUBLE_ARROW,
        ),
        "resize-ns" => (
            "M16 3 L21.5 9 H17.3 V23 H21.5 L16 29 L10.5 23 H14.7 V9 H10.5 Z",
            DOUBLE_ARROW,
        ),
        "resize-nwse" => (
            "M6.5 6.5 H14.6 L11.7 9.4 L22.6 20.3 L25.5 17.4 V25.5 H17.4 L20.3 22.6 L9.4 11.7 L6.5 14.6 Z",
            DOUBLE_ARROW,
        ),
        "resize-nesw" => (
            "M25.5 6.5 V14.6 L22.6 11.7 L11.7 22.6 L14.6 25.5 H6.5 V17.4 L9.4 20.3 L20.3 9.4 L17.4 6.5 Z",
            DOUBLE_ARROW,
        ),
        _ => (
            "M6 3.2 V25 L11.3 20 L14.8 28.2 L18.6 26.6 L15.1 18.6 H22.4 Z",
            (6.0, 3.2),
        ),
    }
}

/// Colours come from a file, so only a strict `#rrggbb` reaches the SVG.
fn safe_color(color: &str) -> String {
    let [r, g, b] = crate::edit::parse_color(color);
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn escape(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// Width of a line at 100 px, measured with the real font.
fn measure(text: &str, weight: u32) -> f64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><text xml:space="preserve" font-family="Inter" font-size="100" font-weight="{weight}">{}</text></svg>"#,
        escape(text)
    );
    parse(&svg)
        .and_then(|tree| tree.root().bounding_box())
        .map_or(0.0, |bounds| bounds.right() as f64)
}

/// Break text into lines no wider than `limit` (at a 100 px font).
fn wrap(text: &str, weight: u32, limit: f64) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && measure(&candidate, weight) > limit {
                lines.push(std::mem::replace(&mut line, word.to_string()));
            } else {
                line = candidate;
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines
}

/// How a block of text looks.
pub struct TextStyle<'a> {
    pub size: f64,
    pub color: &'a str,
    /// `box`, `outline`, `highlight` or `plain`.
    pub look: &'a str,
    /// Longest line, in pixels.
    pub max_width: f64,
    /// Which word to emphasise, for the `highlight` look.
    pub word: Option<usize>,
}

/// A centred block of text.
pub fn text(content: &str, style: &TextStyle) -> Image {
    const WEIGHT: u32 = 650;
    let size = style.size.max(4.0);
    let lines = wrap(content, WEIGHT, style.max_width / size * 100.0);
    if lines.is_empty() {
        return Image::new(1, 1);
    }
    let widest = lines.iter().map(|l| measure(l, WEIGHT)).fold(0.0, f64::max) * size / 100.0;
    let (pad_x, pad_y, leading) = (size * 0.6, size * 0.38, size * 1.28);
    let width = widest + 2.0 * pad_x;
    let height = lines.len() as f64 * leading + 2.0 * pad_y;
    let color = safe_color(style.color);

    let mut spans = String::new();
    let mut word_index = 0;
    for (i, line) in lines.iter().enumerate() {
        let y = pad_y + leading * i as f64 + leading * 0.5 + size * 0.36;
        let words: Vec<String> = line
            .split(' ')
            .map(|word| {
                let lit = style.word == Some(word_index);
                word_index += 1;
                let word = escape(word);
                if lit { format!(r##"<tspan fill="#ffd54a">{word}</tspan>"##) } else { word }
            })
            .collect();
        spans.push_str(&format!(
            r#"<tspan x="{}" y="{y}">{}</tspan>"#,
            width / 2.0,
            words.join(" ")
        ));
    }
    let attributes = format!(
        r#"xml:space="preserve" text-anchor="middle" font-family="Inter" font-weight="{WEIGHT}" font-size="{size}""#
    );
    let mut body = String::new();
    match style.look {
        "outline" | "highlight" => body.push_str(&format!(
            r##"<text {attributes} fill="none" stroke="#000" stroke-opacity=".85" stroke-width="{}" stroke-linejoin="round">{spans}</text>"##,
            size * 0.16
        )),
        "plain" => {}
        _ => body.push_str(&format!(
            r##"<rect width="{width}" height="{height}" rx="{}" fill="#0c0c12" fill-opacity=".78"/>"##,
            size * 0.42
        )),
    }
    body.push_str(&format!(r#"<text {attributes} fill="{color}">{spans}</text>"#));
    draw(
        &format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}">{body}</svg>"#),
        1.0,
    )
}

/// The title bar of a window, for drawing around a recording.
pub fn title_bar(kind: &str, light: bool, title: &str, width: f64, height: f64) -> Image {
    let (fill, ink, field) =
        if light { ("#eceef2", "#3b3f4a", "#ffffff") } else { ("#24252d", "#c9ccd6", "#15161b") };
    let (h, middle) = (height, height / 2.0);
    let size = h * if kind == "browser" { 0.34 } else { 0.42 };
    let mut body = format!(r#"<rect width="{width}" height="{h}" fill="{fill}"/>"#);
    if kind == "windows" {
        let s = h * 0.13;
        let at = |i: f64| width - h * (0.75 + 1.3 * i);
        body.push_str(&format!(
            r#"<path d="M{a} {t}L{b} {u}M{b} {t}L{a} {u}M{c} {t}H{d}V{u}H{c}ZM{e} {middle}H{f}" fill="none" stroke="{ink}" stroke-width="{w}"/>"#,
            a = at(0.0) - s, b = at(0.0) + s, c = at(1.0) - s, d = at(1.0) + s, e = at(2.0) - s, f = at(2.0) + s,
            t = middle - s, u = middle + s, w = h * 0.035,
        ));
    } else {
        for (i, color) in ["#ff5f57", "#febc2e", "#28c840"].iter().enumerate() {
            let x = h * (0.62 + 0.55 * i as f64);
            body.push_str(&format!(r#"<circle cx="{x}" cy="{middle}" r="{}" fill="{color}"/>"#, h * 0.16));
        }
    }
    let title: String = title.chars().take(90).collect();
    let text = escape(&title);
    let y = middle + size * 0.36;
    let font = format!(r#"font-family="Inter" font-weight="500" font-size="{size}" fill="{ink}""#);
    match kind {
        "browser" => {
            let (x, w) = (width * 0.2, width * 0.6);
            body.push_str(&format!(
                r#"<rect x="{x}" y="{}" width="{w}" height="{}" rx="{}" fill="{field}"/>"#,
                h * 0.18, h * 0.64, h * 0.2
            ));
            body.push_str(&format!(r#"<text x="{}" y="{y}" text-anchor="middle" {font}>{text}</text>"#, width / 2.0));
        }
        "windows" => body.push_str(&format!(r#"<text x="{}" y="{y}" {font}>{text}</text>"#, h * 0.5)),
        _ => body.push_str(&format!(r#"<text x="{}" y="{y}" text-anchor="middle" {font}>{text}</text>"#, width / 2.0)),
    }
    draw(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{h}">{body}</svg>"#), 1.0)
}

/// Keyboard shortcut badge; `size` is the letter height.
pub fn keys(label: &str, size: f64) -> Image {
    let caps: Vec<&str> = label.split(" + ").collect();
    let gap = size * 0.32;
    let height = size * 2.0;
    let mut x = 0.0;
    let mut body = String::new();
    for cap in caps {
        let inner = measure(cap, 600) * size / 100.0;
        let width = (inner + size * 1.1).max(height);
        body.push_str(&format!(
            r##"<rect x="{x}" width="{width}" height="{height}" rx="{r}" fill="#14141c" fill-opacity=".9" stroke="#fff" stroke-opacity=".22" stroke-width="{s}"/><text x="{tx}" y="{ty}" text-anchor="middle" font-family="Inter" font-weight="600" font-size="{size}" fill="#fff">{text}</text>"##,
            r = size * 0.5,
            s = size * 0.06,
            tx = x + width / 2.0,
            ty = height / 2.0 + size * 0.36,
            text = escape(cap),
        ));
        x += width + gap;
    }
    let width = x - gap;
    draw(
        &format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}">{body}</svg>"#),
        1.0,
    )
}

/// An arrow from the start of the box to its end, on a sprite with a margin.
pub fn arrow(dx: f64, dy: f64, color: &str, thickness: f64) -> (Image, f64) {
    let margin = thickness * 4.0;
    let (w, h) = (dx.abs() + 2.0 * margin, dy.abs() + 2.0 * margin);
    let (x1, y1) = (margin + (-dx).max(0.0), margin + (-dy).max(0.0));
    let (x2, y2) = (x1 + dx, y1 + dy);
    let length = dx.hypot(dy).max(1.0);
    let (ux, uy) = (dx / length, dy / length);
    let head = (thickness * 3.6).min(length * 0.6);
    let (bx, by) = (x2 - ux * head, y2 - uy * head);
    let half = head * 0.55;
    let color = safe_color(color);
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><defs><filter id="s" x="-50%" y="-50%" width="200%" height="200%"><feDropShadow dx="0" dy="{d}" stdDeviation="{d}" flood-color="#000" flood-opacity=".35"/></filter></defs><g filter="url(#s)" fill="{color}" stroke="{color}" stroke-linejoin="round" stroke-linecap="round"><path d="M{x1} {y1} L{bx} {by}" fill="none" stroke-width="{thickness}"/><path d="M{x2} {y2} L{} {} L{} {} Z" stroke-width="{}"/></g></svg>"##,
        bx - uy * half,
        by + ux * half,
        bx + uy * half,
        by - ux * half,
        thickness * 0.4,
        d = thickness * 0.35,
    );
    (draw(&svg, 1.0), margin)
}

/// Built-in backgrounds: a base colour and soft lights as (x, y, radius, colour).
type Light = (f64, f64, f64, &'static str);
pub const GRADIENTS: [(&str, &str, [Light; 4]); 10] = [
    ("aurora", "#2b1c6b", [(0.1, 0.1, 0.8, "#7c5cff"), (0.95, 0.2, 0.7, "#ff6ec4"), (0.8, 1.0, 0.8, "#ffb36b"), (0.1, 1.0, 0.7, "#3a8dff")]),
    ("ocean", "#04263f", [(0.1, 0.0, 0.8, "#0fb5d6"), (1.0, 0.1, 0.7, "#1f6feb"), (0.9, 1.0, 0.7, "#0b3a7a"), (0.0, 1.0, 0.7, "#17c3a5")]),
    ("sunset", "#5c1636", [(0.0, 0.0, 0.8, "#ff9a5a"), (1.0, 0.0, 0.8, "#ff5e7e"), (1.0, 1.0, 0.8, "#8a2be2"), (0.1, 1.0, 0.7, "#ffcf70")]),
    ("forest", "#0d2b22", [(0.0, 0.1, 0.8, "#2fae7a"), (1.0, 0.0, 0.7, "#a6d86b"), (0.9, 1.0, 0.8, "#11695a"), (0.1, 1.0, 0.7, "#0f4c5c")]),
    ("graphite", "#16161c", [(0.1, 0.0, 0.8, "#3a3a48"), (1.0, 0.1, 0.7, "#2a2c3a"), (0.9, 1.0, 0.8, "#464a5c"), (0.0, 1.0, 0.7, "#1f2029")]),
    ("paper", "#e9e6df", [(0.1, 0.0, 0.8, "#ffffff"), (1.0, 0.1, 0.7, "#dfe7f2"), (0.9, 1.0, 0.8, "#f3dfd3"), (0.0, 1.0, 0.7, "#e2ddf0")]),
    ("candy", "#ffb3d1", [(0.0, 0.0, 0.8, "#ffd6e8"), (1.0, 0.0, 0.8, "#b5c7ff"), (1.0, 1.0, 0.8, "#ff9ec7"), (0.0, 1.0, 0.7, "#c9f0ff")]),
    ("ember", "#2a0b0b", [(0.0, 0.0, 0.7, "#ff5722"), (1.0, 0.1, 0.8, "#7a1f1f"), (0.9, 1.0, 0.7, "#ffb300"), (0.1, 1.0, 0.8, "#4a148c")]),
    ("mint", "#c9f2e3", [(0.0, 0.0, 0.8, "#ecfff8"), (1.0, 0.0, 0.7, "#9be7d1"), (1.0, 1.0, 0.8, "#b8e3ff"), (0.0, 1.0, 0.7, "#d9f7be")]),
    ("midnight", "#070b1f", [(0.1, 0.1, 0.8, "#1b2a6b"), (1.0, 0.0, 0.7, "#3b1d77"), (0.9, 1.0, 0.8, "#0f3d66"), (0.0, 1.0, 0.6, "#241052")]),
];

pub fn gradient(name: &str, width: u32, height: u32) -> Image {
    let (_, base, lights) = GRADIENTS.iter().find(|g| g.0 == name).unwrap_or(&GRADIENTS[0]);
    let mut defs = String::new();
    let mut body = format!(r#"<rect width="100" height="100" fill="{base}"/>"#);
    for (i, (x, y, r, color)) in lights.iter().enumerate() {
        defs.push_str(&format!(
            r#"<radialGradient id="g{i}" cx="{x}" cy="{y}" r="{r}"><stop offset="0" stop-color="{color}"/><stop offset=".55" stop-color="{color}" stop-opacity=".42"/><stop offset="1" stop-color="{color}" stop-opacity="0"/></radialGradient>"#
        ));
        body.push_str(&format!(r#"<rect width="100" height="100" fill="url(#g{i})"/>"#));
    }
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 100 100" preserveAspectRatio="none"><defs>{defs}</defs>{body}</svg>"#
    );
    let mut image = draw(&svg, 1.0);
    dither(&mut image);
    image
}

/// A pinch of fixed noise, or smooth gradients turn into visible bands once the
/// video is compressed.
fn dither(image: &mut Image) {
    let width = image.width as usize;
    for (i, pixel) in image.data.chunks_exact_mut(4).enumerate() {
        let (x, y) = ((i % width) as u32, (i / width) as u32);
        let mut h = x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263);
        h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
        let noise = ((h >> 16) % 5) as i16 - 2;
        for c in &mut pixel[..3] {
            *c = (*c as i16 + noise).clamp(0, 255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::shape::SHAPES;

    #[test]
    fn every_pointer_has_ink_at_its_hotspot() {
        for shape in SHAPES {
            for style in ["mac", "light", "accent", "outline", "dot"] {
                let pointer = pointer(style, "#ff0000", shape, 96.0);
                let (x, y) = pointer.hot;
                let found = (-3..=3).any(|dx: i32| {
                    pointer.image.pixel((x as i32 + dx).max(0) as u32, y as u32 + 2)[3] > 60
                });
                assert!(found, "{style} {shape} misses its hotspot");
            }
        }
    }

    #[test]
    fn long_captions_wrap_and_stay_inside_their_width() {
        let style = TextStyle { size: 40.0, color: "#ffffff", look: "box", max_width: 500.0, word: Some(2) };
        let one = text("Short", &style);
        let many = text("A much longer caption that cannot possibly fit on a single line <&>", &style);
        assert!(one.width < 300 && many.height > one.height * 2);
        assert!(many.width as f64 <= 500.0 + 49.0);
    }

    #[test]
    fn hostile_text_cannot_break_the_artwork() {
        assert!(keys("Ctrl + \"><script>", 20.0).width > 20);
        assert_eq!(safe_color("\"/><x"), "#ffffff");
    }
}
