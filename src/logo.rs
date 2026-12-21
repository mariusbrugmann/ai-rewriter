//! The AI Rewriter logo: a four-point spark.
//!
//! Drawn from a handful of numbers on a 256-unit grid so the same geometry produces the tray
//! icon at runtime (tinted with your Windows accent), the window icon, the `.ico` and the SVG.

use crate::shapes::sparkle;
use crate::theme::Rgb;
use tiny_skia::{Color, FillRule, GradientStop, LinearGradient, Paint, Pixmap, Point, SpreadMode, Transform};

pub struct Geometry;
impl Geometry {
    pub const STAR: (f32, f32, f32, f32) = (128.0, 128.0, 120.0, 0.20); // cx, cy, R, k ratio
}

/// Gradient end-points for the tile, from the accent colour.
pub fn tile_colors(accent: Rgb) -> (Rgb, Rgb) {
    let (_, _, l) = accent.to_hsl();
    (accent.with_lightness((l + 0.10).min(0.72)), accent.with_lightness((l - 0.13).max(0.22)))
}

fn color(c: Rgb, a: u8) -> Color {
    Color::from_rgba8(c.0, c.1, c.2, a)
}

/// Draw the logo (just the star) into a fresh `size` x `size` pixmap.
pub fn render(size: u32, accent: Rgb) -> Pixmap {
    let mut pm = Pixmap::new(size, size).expect("size > 0");
    let s = size as f32 / 256.0;
    let t = Transform::from_scale(s, s);
    let (c1, c2) = tile_colors(accent);
    let (cx, cy, rr, k) = Geometry::STAR;
    let mut paint = Paint::default();
    paint.anti_alias = true;
    paint.shader = LinearGradient::new(
        Point::from_xy(cx - rr, cy - rr),
        Point::from_xy(cx + rr, cy + rr),
        vec![GradientStop::new(0.0, color(c1, 255)), GradientStop::new(1.0, color(c2, 255))],
        SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap_or(tiny_skia::Shader::SolidColor(color(accent, 255)));
    pm.fill_path(&sparkle(cx, cy, rr, k).unwrap(), &paint, FillRule::Winding, t, None);
    pm
}

/// Standalone SVG of the same logo (for README, store listings, favicons).
pub fn svg(accent: Rgb) -> String {
    let (c1, c2) = tile_colors(accent);
    let (cx, cy, rr, kr) = Geometry::STAR;
    let k = rr * kr;
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256" role="img" aria-label="AI Rewriter">
  <defs>
    <linearGradient id="g" x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}" gradientUnits="userSpaceOnUse">
      <stop offset="0" stop-color="{c1}"/>
      <stop offset="1" stop-color="{c2}"/>
    </linearGradient>
  </defs>
  <path d="M{cx} {top} Q{cxk} {cyk_} {right} {cy} Q{cxk} {cyk} {cx} {bot} Q{cxk_} {cyk} {left} {cy} Q{cxk_} {cyk_} {cx} {top}Z" fill="url(#g)"/>
</svg>
"##,
        x1 = cx - rr, y1 = cy - rr, x2 = cx + rr, y2 = cy + rr, c1 = c1.hex(), c2 = c2.hex(),
        top = cy - rr, bot = cy + rr, left = cx - rr, right = cx + rr,
        cxk = cx + k, cxk_ = cx - k, cyk = cy + k, cyk_ = cy - k,
    )
}

/// Pack PNG images into an `.ico` (Vista+ PNG-compressed entries).
pub fn ico(sizes: &[u32], accent: Rgb) -> Vec<u8> {
    let pngs: Vec<(u32, Vec<u8>)> = sizes.iter().map(|&s| (s, render(s, accent).encode_png().expect("png"))).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(pngs.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * pngs.len() as u32;
    for (s, data) in &pngs {
        let dim = if *s >= 256 { 0 } else { *s as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0, 1, 0, 32, 0]);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in pngs {
        out.extend_from_slice(&data);
    }
    out
}
