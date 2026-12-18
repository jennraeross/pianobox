//! Colors, fonts and drawing helpers for the Pianobox design.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use eframe::egui::epaint::text::{FontData, FontDefinitions};
use eframe::egui::epaint::{RectShape, Shape, StrokeKind};
use eframe::egui::{
    Align2, Color32, FontFamily, FontId, Id, Painter, Pos2, Rect, Stroke, TextureHandle,
    TextureOptions, Vec2, pos2, vec2,
};

// Surfaces
pub const BG: Color32 = Color32::from_rgb(10, 13, 22);
pub const SIDEBAR: Color32 = Color32::from_rgb(17, 22, 36);
pub const CARD: Color32 = Color32::from_rgb(19, 25, 40);
pub const CARD_INNER: Color32 = Color32::from_rgb(24, 32, 54);
pub const ITEM: Color32 = Color32::from_rgb(21, 27, 44);
pub const ITEM_ACTIVE: Color32 = Color32::from_rgb(27, 36, 64);
pub const BUTTON: Color32 = Color32::from_rgb(26, 34, 54);
pub const BUTTON_HOVER: Color32 = Color32::from_rgb(31, 41, 66);
pub const INPUT: Color32 = Color32::from_rgb(15, 20, 34);

// Lines
pub const STROKE_SIDEBAR: Color32 = Color32::from_rgb(32, 40, 64);
pub const STROKE_CARD: Color32 = Color32::from_rgb(35, 44, 68);
pub const STROKE_SOFT: Color32 = Color32::from_rgb(34, 43, 66);
pub const STROKE_BUTTON: Color32 = Color32::from_rgb(42, 53, 80);
pub const STROKE_ACTIVE: Color32 = Color32::from_rgb(51, 65, 107);
pub const STROKE_INPUT: Color32 = Color32::from_rgb(43, 53, 80);
pub const DIVIDER: Color32 = Color32::from_rgb(31, 39, 58);

// Text
pub const TEXT_STRONG: Color32 = Color32::from_rgb(255, 255, 255);
pub const TEXT: Color32 = Color32::from_rgb(245, 247, 252);
pub const TEXT_SOFT: Color32 = Color32::from_rgb(195, 202, 219);
pub const TEXT_BODY: Color32 = Color32::from_rgb(152, 163, 189);
pub const TEXT_DIM: Color32 = Color32::from_rgb(140, 151, 176);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(127, 138, 163);

// Accent
pub const ACCENT: Color32 = Color32::from_rgb(124, 155, 255);
pub const ACCENT_BRIGHT: Color32 = Color32::from_rgb(154, 180, 255);
pub const ACCENT_DARK: Color32 = Color32::from_rgb(107, 124, 255);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(143, 168, 255);
pub const ACCENT_GLOW: Color32 = Color32::from_rgb(75, 62, 208);
pub const ACCENT_GLOW_BLUE: Color32 = Color32::from_rgb(42, 75, 214);

// States
pub const GREEN_TEXT: Color32 = Color32::from_rgb(159, 231, 188);
pub const GREEN_BG: Color32 = Color32::from_rgb(20, 37, 31);
pub const GREEN_STROKE: Color32 = Color32::from_rgb(31, 70, 54);
pub const LOVED_BG: Color32 = Color32::from_rgb(58, 27, 42);
pub const LOVED_STROKE: Color32 = Color32::from_rgb(107, 42, 67);
pub const LOVED_TEXT: Color32 = Color32::from_rgb(255, 163, 184);
pub const LOVED_HEART: Color32 = Color32::from_rgb(255, 143, 176);
pub const BANNED_BG: Color32 = Color32::from_rgb(51, 33, 29);
pub const BANNED_STROKE: Color32 = Color32::from_rgb(90, 56, 44);
pub const BANNED_TEXT: Color32 = Color32::from_rgb(255, 176, 138);
pub const TIRED_BG: Color32 = Color32::from_rgb(37, 31, 61);
pub const TIRED_STROKE: Color32 = Color32::from_rgb(64, 51, 110);
pub const TIRED_TEXT: Color32 = Color32::from_rgb(196, 181, 253);
pub const ERROR_TEXT: Color32 = Color32::from_rgb(255, 138, 138);
pub const ERROR_BG: Color32 = Color32::from_rgb(46, 22, 28);
pub const ERROR_STROKE: Color32 = Color32::from_rgb(77, 36, 44);

pub const ART_STOPS: [Color32; 3] = [
    Color32::from_rgb(255, 154, 98),
    Color32::from_rgb(224, 68, 124),
    Color32::from_rgb(91, 63, 214),
];
pub const BRAND_STOPS: [Color32; 2] = [
    Color32::from_rgb(143, 168, 255),
    Color32::from_rgb(91, 63, 214),
];
pub const BUTTON_STOPS: [Color32; 2] = [ACCENT_BRIGHT, ACCENT_DARK];
pub const BUTTON_STOPS_HOVER: [Color32; 2] = [
    Color32::from_rgb(180, 200, 255),
    Color32::from_rgb(124, 140, 255),
];
pub const PLAY_STOPS: [Color32; 2] = [ACCENT_BRIGHT, ACCENT_DARK];
pub const PLAY_STOPS_OFF: [Color32; 2] = [
    Color32::from_rgb(74, 90, 140),
    Color32::from_rgb(55, 66, 110),
];
pub const THUMBS: [[Color32; 2]; 6] = [
    [
        Color32::from_rgb(91, 124, 255),
        Color32::from_rgb(63, 63, 214),
    ],
    [
        Color32::from_rgb(255, 154, 98),
        Color32::from_rgb(224, 68, 124),
    ],
    [
        Color32::from_rgb(64, 201, 162),
        Color32::from_rgb(31, 122, 99),
    ],
    [
        Color32::from_rgb(255, 184, 107),
        Color32::from_rgb(217, 115, 42),
    ],
    [
        Color32::from_rgb(124, 92, 255),
        Color32::from_rgb(59, 47, 158),
    ],
    [
        Color32::from_rgb(122, 138, 168),
        Color32::from_rgb(58, 68, 89),
    ],
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Medium,
    SemiBold,
    Bold,
}

impl Weight {
    fn family(self) -> FontFamily {
        let name = match self {
            Weight::Regular => "pianobox-regular",
            Weight::Medium => "pianobox-medium",
            Weight::SemiBold => "pianobox-semibold",
            Weight::Bold => "pianobox-bold",
        };
        FontFamily::Name(name.into())
    }
}

pub fn font(weight: Weight, size: f32) -> FontId {
    FontId::new(size, weight.family())
}

pub fn regular(size: f32) -> FontId {
    font(Weight::Regular, size)
}

pub fn medium(size: f32) -> FontId {
    font(Weight::Medium, size)
}

pub fn semi(size: f32) -> FontId {
    font(Weight::SemiBold, size)
}

pub fn bold(size: f32) -> FontId {
    font(Weight::Bold, size)
}

/// Load the UI fonts. On macOS this uses Avenir Next from the system font
/// collection. Windows tries Segoe UI. Other systems try DejaVu Sans or
/// Liberation Sans. The built-in egui fonts stay as fallbacks for missing
/// glyphs.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let base = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    #[cfg(target_os = "macos")]
    {
        if let Ok(bytes) = std::fs::read("/System/Library/Fonts/Avenir Next.ttc") {
            let blob: Arc<Vec<u8>> = Arc::new(bytes);
            // Faces in Avenir Next.ttc: 0 Bold, 2 Demi Bold, 5 Medium, 7 Regular.
            add_weight(
                &mut fonts,
                &base,
                Weight::Regular,
                "pb-regular",
                blob.clone(),
                7,
            );
            add_weight(
                &mut fonts,
                &base,
                Weight::Medium,
                "pb-medium",
                blob.clone(),
                5,
            );
            add_weight(
                &mut fonts,
                &base,
                Weight::SemiBold,
                "pb-semibold",
                blob.clone(),
                2,
            );
            add_weight(&mut fonts, &base, Weight::Bold, "pb-bold", blob, 0);
            finish_fonts(fonts, ctx);
            return;
        }
    }

    let mut candidates: Vec<(PathBuf, PathBuf)> = Vec::new();
    #[cfg(target_os = "windows")]
    {
        let windows_dir = std::env::var_os("WINDIR")
            .or_else(|| std::env::var_os("SystemRoot"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let fonts_dir = windows_dir.join("Fonts");
        candidates.push((
            fonts_dir.join("segoeui.ttf"),
            fonts_dir.join("segoeuib.ttf"),
        ));
    }
    candidates.extend([
        (
            PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
        ),
        (
            PathBuf::from("/usr/share/fonts/TTF/DejaVuSans.ttf"),
            PathBuf::from("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"),
        ),
        (
            PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf"),
        ),
        (
            PathBuf::from("/usr/share/fonts/liberation-sans/LiberationSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/liberation-sans/LiberationSans-Bold.ttf"),
        ),
    ]);
    for (regular_path, bold_path) in candidates {
        let (Ok(regular_bytes), Ok(bold_bytes)) =
            (std::fs::read(&regular_path), std::fs::read(&bold_path))
        else {
            continue;
        };
        let regular_blob: Arc<Vec<u8>> = Arc::new(regular_bytes);
        let bold_blob: Arc<Vec<u8>> = Arc::new(bold_bytes);
        add_weight(
            &mut fonts,
            &base,
            Weight::Regular,
            "pb-regular",
            regular_blob.clone(),
            0,
        );
        add_weight(
            &mut fonts,
            &base,
            Weight::Medium,
            "pb-medium",
            regular_blob.clone(),
            0,
        );
        add_weight(
            &mut fonts,
            &base,
            Weight::SemiBold,
            "pb-semibold",
            bold_blob.clone(),
            0,
        );
        add_weight(&mut fonts, &base, Weight::Bold, "pb-bold", bold_blob, 0);
        finish_fonts(fonts, ctx);
        return;
    }

    // No system fonts found: use the built-in egui fonts for every weight.
    for weight in [
        Weight::Regular,
        Weight::Medium,
        Weight::SemiBold,
        Weight::Bold,
    ] {
        fonts.families.insert(weight.family(), base.clone());
    }
    finish_fonts(fonts, ctx);
}

fn add_weight(
    fonts: &mut FontDefinitions,
    base: &[String],
    weight: Weight,
    key: &str,
    blob: Arc<Vec<u8>>,
    index: u32,
) {
    let data = FontData::from_blob(blob, index);
    fonts.font_data.insert(key.to_owned(), Arc::new(data));
    let mut list = vec![key.to_owned()];
    list.extend(base.iter().filter(|name| name.as_str() != key).cloned());
    fonts.families.insert(weight.family(), list);
}

fn finish_fonts(mut fonts: FontDefinitions, ctx: &egui::Context) {
    // Make the regular face the default for built-in widgets (text fields).
    if let Some(family) = fonts.families.get(&Weight::Regular.family()).cloned() {
        fonts.families.insert(FontFamily::Proportional, family);
    }
    ctx.set_fonts(fonts);
}

pub fn card(painter: &Painter, rect: Rect, radius: f32, fill: Color32, stroke: Option<Color32>) {
    let stroke = stroke
        .map(|color| Stroke::new(1.0, color))
        .unwrap_or(Stroke::NONE);
    painter.rect(rect, radius, fill, stroke, StrokeKind::Inside);
}

pub fn text(
    painter: &Painter,
    pos: Pos2,
    anchor: Align2,
    value: impl ToString,
    font: FontId,
    color: Color32,
) -> Rect {
    painter.text(pos, anchor, value, font, color)
}

pub fn text_width(painter: &Painter, value: &str, font: &FontId) -> f32 {
    painter
        .layout_no_wrap(value.to_owned(), font.clone(), Color32::WHITE)
        .size()
        .x
}

/// Lay out wrapped text at the top-left point. Returns the used rectangle.
#[allow(clippy::too_many_arguments)]
pub fn wrapped(
    painter: &Painter,
    pos: Pos2,
    value: &str,
    font: FontId,
    color: Color32,
    wrap_width: f32,
    max_rows: usize,
    line_height: Option<f32>,
    letter_spacing: f32,
) -> Rect {
    if value.is_empty() {
        return Rect::from_min_size(pos, Vec2::ZERO);
    }
    let mut format = egui::TextFormat::simple(font, color);
    format.line_height = line_height;
    format.extra_letter_spacing = letter_spacing;
    let mut job = egui::text::LayoutJob::default();
    job.append(value, 0.0, format);
    job.wrap.max_width = wrap_width.max(1.0);
    job.wrap.max_rows = max_rows.max(1);
    job.wrap.break_anywhere = max_rows <= 1;
    job.wrap.overflow_character = Some('…');
    let galley = painter.layout_job(job);
    let rect = Rect::from_min_size(pos, galley.size());
    painter.galley(pos, galley, color);
    rect
}

#[derive(Clone, Copy)]
pub enum Gradient {
    Vertical,
    Horizontal,
}

fn gradient_color(stops: &[Color32], t: f32) -> Color32 {
    if stops.is_empty() {
        return Color32::TRANSPARENT;
    }
    if stops.len() == 1 {
        return stops[0];
    }
    let t = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
    let index = (t.floor() as usize).min(stops.len() - 2);
    let local = t - index as f32;
    let a = stops[index];
    let b = stops[index + 1];
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * local).round() as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct GradientKey {
    horizontal: bool,
    stops: Vec<[u8; 4]>,
}

const GRADIENT_STEPS: usize = 256;

/// Get, or build, a small cached texture that holds the gradient colors.
/// The rounded shape is then drawn by egui itself, so the corners stay smooth.
fn gradient_texture(painter: &Painter, stops: &[Color32], direction: Gradient) -> TextureHandle {
    let key = GradientKey {
        horizontal: matches!(direction, Gradient::Horizontal),
        stops: stops
            .iter()
            .map(|color| [color.r(), color.g(), color.b(), color.a()])
            .collect(),
    };
    let ctx = painter.ctx();
    let cache_id = Id::unique("pianobox-gradient-textures");
    if let Some(cache) =
        ctx.data(|data| data.get_temp::<HashMap<GradientKey, TextureHandle>>(cache_id))
        && let Some(texture) = cache.get(&key)
    {
        return texture.clone();
    }

    let mut bytes = Vec::with_capacity(GRADIENT_STEPS * 4);
    for index in 0..GRADIENT_STEPS {
        let t = index as f32 / (GRADIENT_STEPS - 1) as f32;
        let color = gradient_color(stops, t);
        bytes.extend_from_slice(&[color.r(), color.g(), color.b(), 255]);
    }
    let size = if key.horizontal {
        [GRADIENT_STEPS, 1]
    } else {
        [1, GRADIENT_STEPS]
    };
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &bytes);
    let texture = ctx.load_texture("pianobox-gradient", image, TextureOptions::LINEAR);
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<HashMap<GradientKey, TextureHandle>>(cache_id)
            .insert(key, texture.clone());
    });
    texture
}

/// Fill a rounded rectangle with a linear gradient.
/// The gradient comes from a small texture, drawn in an anti-aliased rounded rect.
pub fn gradient_rect(
    painter: &Painter,
    rect: Rect,
    radius: f32,
    stops: &[Color32],
    direction: Gradient,
) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 || stops.is_empty() {
        return;
    }
    let radius = radius
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0)
        .max(0.0);
    let texture = gradient_texture(painter, stops, direction);
    // Keep the first and last texel centers at the ends, so the colors match the stops.
    let half = 0.5 / GRADIENT_STEPS as f32;
    let uv = match direction {
        Gradient::Vertical => Rect::from_min_max(pos2(0.0, half), pos2(1.0, 1.0 - half)),
        Gradient::Horizontal => Rect::from_min_max(pos2(half, 0.0), pos2(1.0 - half, 1.0)),
    };
    let shape = RectShape::filled(rect, radius, Color32::WHITE).with_texture(texture.id(), uv);
    painter.add(shape);
}

/// Draw an image into a rounded rectangle, with smooth corners.
pub fn image_rounded(painter: &Painter, rect: Rect, radius: f32, texture: &TextureHandle) {
    let radius = radius
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0)
        .max(0.0);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let shape = RectShape::filled(rect, radius, Color32::WHITE).with_texture(texture.id(), uv);
    painter.add(shape);
}

/// Soft round glow behind cards.
pub fn glow(painter: &Painter, center: Pos2, radius: f32, color: Color32, alpha: u8) {
    painter.circle_filled(
        center,
        radius,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha),
    );
}

/// The Pianobox brand mark: four white bars on a gradient tile.
pub fn brand_tile(painter: &Painter, top_left: Pos2, size: f32) {
    let rect = Rect::from_min_size(top_left, Vec2::splat(size));
    gradient_rect(painter, rect, size * 0.3, &BRAND_STOPS, Gradient::Vertical);
    let scale = size / 40.0;
    for (bx, by, bh) in [
        (8.0, 14.0, 12.0),
        (15.0, 8.0, 24.0),
        (22.0, 12.0, 16.0),
        (29.0, 16.0, 8.0),
    ] {
        let bar = Rect::from_min_size(
            pos2(top_left.x + bx * scale, top_left.y + by * scale),
            vec2(4.0 * scale, bh * scale),
        );
        painter.rect_filled(bar, (2.0 * scale).min(2.5), Color32::WHITE);
    }
}

pub fn heart(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = size;
    let top = center.y - s * 0.46;
    let r = s * 0.27;
    painter.circle_filled(pos2(center.x - s * 0.215, top + r), r, color);
    painter.circle_filled(pos2(center.x + s * 0.215, top + r), r, color);
    painter.add(Shape::convex_polygon(
        vec![
            pos2(center.x - s * 0.455, top + s * 0.31),
            pos2(center.x + s * 0.455, top + s * 0.31),
            pos2(center.x, top + s * 0.92),
        ],
        color,
        Stroke::NONE,
    ));
}

pub fn pause_icon(painter: &Painter, center: Pos2, color: Color32, height: f32) {
    let bar_w = height * 0.27;
    let gap = height * 0.27;
    let left = center.x - bar_w - gap / 2.0;
    let right = center.x + gap / 2.0;
    let top = center.y - height / 2.0;
    painter.rect_filled(
        Rect::from_min_size(pos2(left, top), vec2(bar_w, height)),
        bar_w / 2.0,
        color,
    );
    painter.rect_filled(
        Rect::from_min_size(pos2(right, top), vec2(bar_w, height)),
        bar_w / 2.0,
        color,
    );
}

pub fn play_icon(painter: &Painter, center: Pos2, color: Color32, size: f32) {
    let left = center.x - size * 0.28;
    painter.add(Shape::convex_polygon(
        vec![
            pos2(left, center.y - size * 0.42),
            pos2(left, center.y + size * 0.42),
            pos2(left + size * 0.72, center.y),
        ],
        color,
        Stroke::NONE,
    ));
}

pub fn next_icon(painter: &Painter, center: Pos2, color: Color32, size: f32) {
    let left = center.x - size * 0.49;
    let top = center.y - size * 0.5;
    painter.add(Shape::convex_polygon(
        vec![
            pos2(left, top),
            pos2(left + size * 0.69, center.y),
            pos2(left, top + size),
        ],
        color,
        Stroke::NONE,
    ));
    painter.rect_filled(
        Rect::from_min_size(pos2(left + size * 0.80, top), vec2(size * 0.18, size)),
        size * 0.06,
        color,
    );
}

pub fn speaker_icon(painter: &Painter, top_left: Pos2, height: f32, color: Color32) {
    let s = height / 20.0;
    let points = vec![
        pos2(top_left.x, top_left.y + 5.0 * s),
        pos2(top_left.x + 5.0 * s, top_left.y + 5.0 * s),
        pos2(top_left.x + 11.0 * s, top_left.y),
        pos2(top_left.x + 11.0 * s, top_left.y + 20.0 * s),
        pos2(top_left.x + 5.0 * s, top_left.y + 15.0 * s),
        pos2(top_left.x, top_left.y + 15.0 * s),
    ];
    painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
}
