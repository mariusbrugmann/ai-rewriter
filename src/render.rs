//! Software renderer for the floating bar (port of `bar.py`'s painting and metrics).
//!
//! Everything is drawn with tiny-skia into a premultiplied RGBA pixmap, which the Windows layer
//! hands to `UpdateLayeredWindow`. Because nothing here touches the OS, the exact pixels can be
//! checked on any machine - the `preview` binary writes them to PNG.

use crate::shapes::{circle, rrect, sparkle};
use crate::theme::{Palette, Rgb};
use ab_glyph::{point, Font, FontArc, PxScale, ScaleFont};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
pub use tiny_skia::*;

pub const IDLE_W: f32 = 48.0;
pub const IDLE_H: f32 = 6.0;
pub const EXP_H: f32 = 46.0;
pub const STATUS_H: f32 = 40.0;
pub const MARGIN: f32 = 12.0;
pub const BOTTOM_GAP: f32 = 12.0;
const PAD: f32 = 8.0;
const CHIP_H: f32 = 30.0;
const CHIP_PAD_X: f32 = 14.0;
const CHIP_GAP: f32 = 2.0;
const SPARK_W: f32 = 18.0;
const PT: f32 = 96.0 / 72.0; // Qt point sizes were at 96 dpi

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Idle,
    Hover,
    Busy,
    Done,
    Error,
}

// ───────────────────────────── fonts ─────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Main,
    Small,
}

/// A line of text rasterised once (coverage only), so animating frames just blit it.
pub struct TextBitmap {
    /// Offset of the bitmap's top-left from the pen origin (x) / baseline (y), in px.
    ox: i32,
    oy: i32,
    w: usize,
    h: usize,
    cov: Vec<u8>,
}

pub struct Fonts {
    main: FontArc,
    small: FontArc,
    cache: RefCell<HashMap<(bool, String, u32), Rc<TextBitmap>>>,
}

impl Fonts {
    pub fn from_bytes(main: Vec<u8>, small: Vec<u8>) -> Option<Fonts> {
        Some(Fonts { main: FontArc::try_from_vec(main).ok()?, small: FontArc::try_from_vec(small).ok()?, cache: RefCell::new(HashMap::new()) })
    }

    /// Segoe UI on Windows (Semibold for the chips, like the original's Medium weight).
    pub fn load_system() -> Option<Fonts> {
        let read = |names: &[&str]| -> Option<Vec<u8>> {
            let user = std::env::var("AIREWRITER_FONT").ok();
            user.iter().map(|s| s.as_str()).chain(names.iter().copied()).find_map(|p| std::fs::read(p).ok())
        };
        let main = read(&[r"C:\Windows\Fonts\seguisb.ttf", r"C:\Windows\Fonts\segoeui.ttf", r"C:\Windows\Fonts\arial.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"])?;
        let small = read(&[r"C:\Windows\Fonts\segoeui.ttf", r"C:\Windows\Fonts\arial.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"])?;
        Fonts::from_bytes(main, small)
    }

    fn font(&self, f: Face) -> &FontArc {
        if f == Face::Main { &self.main } else { &self.small }
    }
    fn px(f: Face) -> f32 {
        if f == Face::Main { 9.5 * PT } else { 8.5 * PT }
    }

    /// Width of `text` in logical pixels (kerning included).
    pub fn advance(&self, f: Face, text: &str) -> f32 {
        let sf = self.font(f).as_scaled(PxScale::from(Self::px(f)));
        let mut w = 0.0;
        let mut prev = None;
        for c in text.chars() {
            let id = sf.glyph_id(c);
            if let Some(p) = prev {
                w += sf.kern(p, id);
            }
            w += sf.h_advance(id);
            prev = Some(id);
        }
        w
    }
    pub fn ascent(&self, f: Face) -> f32 {
        self.font(f).as_scaled(PxScale::from(Self::px(f))).ascent()
    }
    pub fn height(&self, f: Face) -> f32 {
        let s = self.font(f).as_scaled(PxScale::from(Self::px(f)));
        s.ascent() - s.descent()
    }
    fn line_height(&self, f: Face) -> f32 {
        let s = self.font(f).as_scaled(PxScale::from(Self::px(f)));
        s.ascent() - s.descent() + s.line_gap()
    }

    /// Greedy word wrap to `max_w` logical px (long words are broken).
    pub fn wrap(&self, f: Face, text: &str, max_w: f32) -> Vec<String> {
        let mut lines = Vec::new();
        for para in text.split('\n') {
            let mut cur = String::new();
            for word in para.split(' ') {
                let trial = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                if self.advance(f, &trial) <= max_w || cur.is_empty() && word.is_empty() {
                    cur = trial;
                    continue;
                }
                if !cur.is_empty() {
                    lines.push(std::mem::take(&mut cur));
                }
                // word alone too long -> break by characters
                let mut piece = String::new();
                for ch in word.chars() {
                    let t = format!("{piece}{ch}");
                    if self.advance(f, &t) > max_w && !piece.is_empty() {
                        lines.push(std::mem::take(&mut piece));
                    }
                    piece.push(ch);
                }
                cur = piece;
            }
            lines.push(cur);
        }
        lines
    }

    fn rasterise(&self, f: Face, text: &str, scale: f32) -> TextBitmap {
        let font = self.font(f);
        let sf = font.as_scaled(PxScale::from(Self::px(f) * scale));
        let mut glyphs = Vec::new();
        let (mut pen, mut prev) = (0.0f32, None);
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for c in text.chars() {
            let id = sf.glyph_id(c);
            if let Some(p) = prev {
                pen += sf.kern(p, id);
            }
            let g = id.with_scale_and_position(sf.scale(), point(pen, 0.0));
            pen += sf.h_advance(id);
            prev = Some(id);
            if let Some(og) = font.outline_glyph(g) {
                let b = og.px_bounds();
                x0 = x0.min(b.min.x.floor() as i32);
                y0 = y0.min(b.min.y.floor() as i32);
                x1 = x1.max(b.max.x.ceil() as i32);
                y1 = y1.max(b.max.y.ceil() as i32);
                glyphs.push(og);
            }
        }
        if glyphs.is_empty() {
            return TextBitmap { ox: 0, oy: 0, w: 0, h: 0, cov: vec![] };
        }
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let mut cov = vec![0u8; w * h];
        for og in glyphs {
            let b = og.px_bounds();
            og.draw(|gx, gy, c| {
                let px = b.min.x as i32 + gx as i32 - x0;
                let py = b.min.y as i32 + gy as i32 - y0;
                if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                    let i = py as usize * w + px as usize;
                    cov[i] = cov[i].saturating_add((c * 255.0).round() as u8);
                }
            });
        }
        TextBitmap { ox: x0, oy: y0, w, h, cov }
    }

    /// Draw one line; `x`,`baseline` in physical px, `scale` = DPI factor.
    #[allow(clippy::too_many_arguments)]
    fn draw(&self, pm: &mut Pixmap, f: Face, text: &str, x: f32, baseline: f32, scale: f32, color: Rgb, alpha: f32) {
        let key = (f == Face::Main, text.to_string(), scale.to_bits());
        let bmp = {
            let mut c = self.cache.borrow_mut();
            if c.len() > 400 {
                c.clear(); // error messages are arbitrary; keep the cache bounded
            }
            c.entry(key).or_insert_with(|| Rc::new(self.rasterise(f, text, scale))).clone()
        };
        if bmp.w == 0 {
            return;
        }
        // snap to whole pixels: crisp text that doesn't shimmer while the pill grows
        let (bx, by) = (x.round() as i32 + bmp.ox, baseline.round() as i32 + bmp.oy);
        let (pw, ph) = (pm.width() as i32, pm.height() as i32);
        let data = pm.data_mut();
        let a_mul = alpha.clamp(0.0, 1.0);
        for row in 0..bmp.h as i32 {
            let py = by + row;
            if py < 0 || py >= ph {
                continue;
            }
            for col in 0..bmp.w as i32 {
                let px = bx + col;
                if px < 0 || px >= pw {
                    continue;
                }
                let c = bmp.cov[row as usize * bmp.w + col as usize];
                if c == 0 {
                    continue;
                }
                let a = c as f32 / 255.0 * a_mul;
                let i = ((py * pw + px) * 4) as usize;
                let inv = 1.0 - a;
                data[i] = (color.0 as f32 * a + data[i] as f32 * inv) as u8;
                data[i + 1] = (color.1 as f32 * a + data[i + 1] as f32 * inv) as u8;
                data[i + 2] = (color.2 as f32 * a + data[i + 2] as f32 * inv) as u8;
                data[i + 3] = (255.0 * a + data[i + 3] as f32 * inv) as u8;
            }
        }
    }
}

// ───────────────────────────── layout ─────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl RectF {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
    fn translated(&self, dx: f32, dy: f32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.w, self.h)
    }
}

#[derive(Clone, Debug)]
pub struct Chip {
    pub key: String,
    pub label: String,
    pub rect: RectF,
    pub accent: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub chips: Vec<Chip>,
    pub exp_w: f32,
}

pub fn build_layout(fonts: &Fonts, styles: &[(&str, &str)], accent_key: &str) -> Layout {
    let mut x = PAD;
    let mut chips = Vec::new();
    for (key, label) in styles {
        let accent = *key == accent_key;
        let w = fonts.advance(Face::Main, label) + 2.0 * CHIP_PAD_X + if accent { SPARK_W } else { 0.0 };
        chips.push(Chip { key: key.to_string(), label: label.to_string(), rect: RectF::new(x, (EXP_H - CHIP_H) / 2.0, w, CHIP_H), accent });
        x += w + CHIP_GAP;
    }
    Layout { chips, exp_w: x - CHIP_GAP + PAD }
}

/// (width, height, text width, text height) of a status pill.
pub fn status_metrics(fonts: &Fonts, mode: Mode, error_text: &str) -> (f32, f32, f32, f32) {
    let (padx, icon, gap) = (18.0, 16.0, 10.0);
    let fh = fonts.height(Face::Main);
    match mode {
        Mode::Busy => {
            let tw = fonts.advance(Face::Main, "Rewriting") + gap + 30.0;
            (padx * 2.0 + icon + gap + tw, STATUS_H, tw, fh)
        }
        Mode::Done => {
            let tw = fonts.advance(Face::Main, "Done") + gap + fonts.advance(Face::Small, "Ctrl+Z to undo");
            (padx * 2.0 + icon + gap + tw, STATUS_H, tw, fh)
        }
        _ => {
            let lines = fonts.wrap(Face::Main, error_text, 340.0);
            let bw = lines.iter().map(|l| fonts.advance(Face::Main, l)).fold(0.0, f32::max);
            let bh = lines.len() as f32 * fonts.line_height(Face::Main);
            ((padx * 2.0 + icon + gap + bw), STATUS_H.max(bh + 24.0), bw, bh)
        }
    }
}

pub fn target_size(fonts: &Fonts, layout: &Layout, mode: Mode, error_text: &str) -> (f32, f32) {
    match mode {
        Mode::Idle => (IDLE_W, IDLE_H),
        Mode::Hover => (layout.exp_w, EXP_H),
        m => {
            let (w, h, _, _) = status_metrics(fonts, m, error_text);
            (w, h)
        }
    }
}

// ───────────────────────────── scene ─────────────────────────────

#[derive(Clone, Debug)]
pub struct Scene {
    pub mode: Mode,
    /// What the pill is currently showing inside (kept while fading out).
    pub content: Option<Mode>,
    pub alpha: f32,
    pub size: (f32, f32),
    pub pulse: f32,
    pub hover_chip: i32,
    pub press_chip: i32,
    pub error_text: String,
    /// Seconds, for the busy animation.
    pub time: f64,
    pub palette: Palette,
}

impl Scene {
    pub fn new(palette: Palette) -> Self {
        Self { mode: Mode::Idle, content: None, alpha: 0.0, size: (IDLE_W, IDLE_H), pulse: 0.0, hover_chip: -1, press_chip: -1, error_text: String::new(), time: 0.0, palette }
    }
    pub fn pill_size(&self) -> (f32, f32) {
        (self.size.0 + 18.0 * self.pulse, self.size.1 + 2.0 * self.pulse)
    }
    /// Logical size of the whole (transparent) window and where the pill sits in it.
    pub fn window(&self) -> (f32, f32, RectF) {
        let (w, h) = self.pill_size();
        let (ww, wh) = (w.ceil() + 2.0 * MARGIN, h.ceil() + 2.0 * MARGIN);
        (ww, wh, RectF::new((ww - w) / 2.0, wh - MARGIN - h, w, h))
    }
}

pub struct Painter {
    pub fonts: Fonts,
    pub layout: Layout,
}

fn paint_rgba(c: Rgb, a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c.0, c.1, c.2, a);
    p.anti_alias = true;
    p
}

impl Painter {
    pub fn new(fonts: Fonts, styles: &[(&str, &str)], accent_key: &str) -> Self {
        let layout = build_layout(&fonts, styles, accent_key);
        Self { fonts, layout }
    }

    /// Which chip is under (x, y), given in logical window coordinates? -1 for none.
    pub fn chip_at(&self, scene: &Scene, x: f32, y: f32) -> i32 {
        if scene.mode != Mode::Hover || scene.alpha < 0.6 {
            return -1;
        }
        let (_, _, pill) = scene.window();
        let (ox, oy) = (pill.x + pill.w / 2.0 - self.layout.exp_w / 2.0, pill.y + pill.h / 2.0 - EXP_H / 2.0);
        self.layout.chips.iter().position(|c| c.rect.translated(ox, oy).contains(x, y)).map(|i| i as i32).unwrap_or(-1)
    }

    /// Render the window contents. Returns a premultiplied RGBA pixmap of the whole window.
    pub fn paint(&self, scene: &Scene, scale: f32) -> Pixmap {
        let (ww, wh, pill) = scene.window();
        let mut pm = Pixmap::new((ww * scale).ceil() as u32, (wh * scale).ceil() as u32).expect("non-empty");
        let s = Transform::from_scale(scale, scale);
        let pal = &scene.palette;
        let (r, _) = (pill, ());
        if r.w <= 0.0 || r.h <= 0.0 {
            return pm;
        }
        let t = ((r.h - IDLE_H) / (EXP_H - IDLE_H)).clamp(0.0, 1.0);
        let radius = (r.h / 2.0).min(23.0);

        // soft shadow
        for (grow, a) in [(7.0f32, 7.0f32), (5.0, 10.0), (3.0, 14.0), (1.5, 18.0)] {
            let alpha = (a * (0.35 + 0.65 * t)) as u8;
            if let Some(p) = rrect(r.x - grow, r.y - grow + 3.0, r.w + 2.0 * grow, r.h + 2.0 * grow, radius + grow) {
                pm.fill_path(&p, &paint_rgba(Rgb(0, 0, 0), alpha), FillRule::Winding, s, None);
            }
        }
        // pulse glow
        if scene.pulse > 0.0 {
            if let Some(p) = rrect(r.x - 5.0, r.y - 5.0, r.w + 10.0, r.h + 10.0, radius + 5.0) {
                pm.fill_path(&p, &paint_rgba(pal.accent, (80.0 * scene.pulse) as u8), FillRule::Winding, s, None);
            }
        }
        // body + hairline border
        let body = pal.bg.mix(pal.accent, 0.85 * scene.pulse);
        let body_alpha = (205.0 + 38.0 * t) as u8;
        let pill_path = rrect(r.x, r.y, r.w, r.h, radius).unwrap();
        pm.fill_path(&pill_path, &paint_rgba(body, body_alpha), FillRule::Winding, s, None);
        let edge_a = (if pal.dark { 78.0 } else { 52.0 } - 48.0 * t * if pal.dark { 1.0 } else { 0.6 }) as u8;
        if let Some(p) = rrect(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, radius) {
            let stroke = Stroke { width: 1.0, ..Default::default() };
            pm.stroke_path(&p, &paint_rgba(pal.edge, edge_a), &stroke, s, None);
        }

        let Some(content) = scene.content else { return pm };
        if scene.alpha < 0.01 {
            return pm;
        }
        // content is drawn on its own layer so it can be clipped to the pill and faded
        let mut layer = Pixmap::new(pm.width(), pm.height()).unwrap();
        match content {
            Mode::Hover => self.paint_chips(&mut layer, scene, pill, scale),
            m => self.paint_status(&mut layer, scene, pill, m, scale),
        }
        let mut mask = Mask::new(pm.width(), pm.height()).unwrap();
        mask.fill_path(&pill_path, FillRule::Winding, true, s);
        let pp = PixmapPaint { opacity: scene.alpha.clamp(0.0, 1.0), ..Default::default() };
        pm.draw_pixmap(0, 0, layer.as_ref(), &pp, Transform::identity(), Some(&mask));
        pm
    }

    fn text_line(&self, pm: &mut Pixmap, f: Face, text: &str, rect: RectF, center: bool, scale: f32, color: Rgb, alpha: f32) {
        let h = self.fonts.height(f);
        let x = if center { rect.x + (rect.w - self.fonts.advance(f, text)) / 2.0 } else { rect.x };
        let baseline = rect.y + (rect.h - h) / 2.0 + self.fonts.ascent(f);
        self.fonts.draw(pm, f, text, x * scale, baseline * scale, scale, color, alpha);
    }

    fn paint_chips(&self, pm: &mut Pixmap, scene: &Scene, pill: RectF, scale: f32) {
        let pal = &scene.palette;
        let s = Transform::from_scale(scale, scale);
        let (ox, oy) = (pill.x + pill.w / 2.0 - self.layout.exp_w / 2.0, pill.y + pill.h / 2.0 - EXP_H / 2.0);
        for (i, chip) in self.layout.chips.iter().enumerate() {
            let cr = chip.rect.translated(ox, oy);
            let hov = i as i32 == scene.hover_chip;
            let pressed = i as i32 == scene.press_chip;
            let fill: Option<(Rgb, u8)> = if chip.accent {
                Some((if hov { pal.accent_hover } else { pal.accent }, 255))
            } else if hov || pressed {
                Some((pal.edge, if pressed { 46 } else { 28 }))
            } else {
                None
            };
            if let Some((c, a)) = fill {
                if let Some(p) = rrect(cr.x, cr.y, cr.w, cr.h, CHIP_H / 2.0) {
                    pm.fill_path(&p, &paint_rgba(c, a), FillRule::Winding, s, None);
                }
            }
            if chip.accent {
                if let Some(p) = sparkle(cr.x + CHIP_PAD_X + 6.0, cr.y + cr.h / 2.0, 6.5, 0.16) {
                    pm.fill_path(&p, &paint_rgba(pal.on_accent, 255), FillRule::Winding, s, None);
                }
                let tr = RectF::new(cr.x + CHIP_PAD_X + SPARK_W, cr.y, cr.w - 2.0 * CHIP_PAD_X - SPARK_W + CHIP_PAD_X, cr.h);
                self.text_line(pm, Face::Main, &chip.label, tr, false, scale, pal.on_accent, 1.0);
            } else {
                self.text_line(pm, Face::Main, &chip.label, cr, true, scale, pal.text, 1.0);
            }
        }
    }

    fn paint_status(&self, pm: &mut Pixmap, scene: &Scene, pill: RectF, mode: Mode, scale: f32) {
        let pal = &scene.palette;
        let s = Transform::from_scale(scale, scale);
        let (w, h, tw, th) = status_metrics(&self.fonts, mode, &scene.error_text);
        let (ox, oy) = (pill.x + pill.w / 2.0 - w / 2.0, pill.y + pill.h / 2.0 - h / 2.0);
        let (padx, icon, gap) = (18.0, 16.0, 10.0);
        let vpad = (h - th) / 2.0;
        let (icx, icy) = (ox + padx + icon / 2.0, oy + vpad + self.fonts.height(Face::Main) / 2.0);
        let tx = ox + padx + icon + gap;
        let text_rect = RectF::new(tx, oy + vpad, tw, th);
        let round = |wd: f32| Stroke { width: wd, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };

        match mode {
            Mode::Busy => {
                let beat = 1.0 + 0.12 * (scene.time * 6.0).sin() as f32;
                if let Some(p) = sparkle(icx, icy, 7.5 * beat, 0.16) {
                    pm.fill_path(&p, &paint_rgba(pal.accent_hover, 255), FillRule::Winding, s, None);
                }
                self.text_line(pm, Face::Main, "Rewriting", text_rect, false, scale, pal.text, 1.0);
                let dx = tx + self.fonts.advance(Face::Main, "Rewriting") + gap + 4.0;
                for i in 0..3 {
                    let phase = 0.5 + 0.5 * (std::f64::consts::TAU * (scene.time * 1.1 - i as f64 * 0.18)).sin() as f32;
                    if let Some(p) = circle(dx + i as f32 * 9.0, icy + 1.0, 2.5) {
                        pm.fill_path(&p, &paint_rgba(pal.text, (90.0 + 165.0 * phase) as u8), FillRule::Winding, s, None);
                    }
                }
            }
            Mode::Done => {
                let mut pb = PathBuilder::new();
                pb.move_to(icx - 5.0, icy);
                pb.line_to(icx - 1.5, icy + 3.5);
                pb.line_to(icx + 5.5, icy - 4.0);
                pm.stroke_path(&pb.finish().unwrap(), &paint_rgba(pal.ok, 255), &round(2.2), s, None);
                self.text_line(pm, Face::Main, "Done", text_rect, false, scale, pal.text, 1.0);
                let dw = self.fonts.advance(Face::Main, "Done");
                let r2 = RectF::new(tx + dw + gap, oy + vpad, tw, th);
                self.text_line(pm, Face::Small, "Ctrl+Z to undo", r2, false, scale, pal.muted, 1.0);
            }
            _ => {
                let red = paint_rgba(pal.bad, 255);
                let st = round(1.8);
                pm.stroke_path(&circle(icx, icy, 7.5).unwrap(), &red, &st, s, None);
                let mut pb = PathBuilder::new();
                pb.move_to(icx, icy - 3.5);
                pb.line_to(icx, icy + 0.5);
                pm.stroke_path(&pb.finish().unwrap(), &red, &st, s, None);
                pm.fill_path(&circle(icx, icy + 3.8, 0.9).unwrap(), &red, FillRule::Winding, s, None);
                let lines = self.fonts.wrap(Face::Main, &scene.error_text, 340.0);
                let lh = self.fonts.line_height(Face::Main);
                let top = oy + vpad + (th - lines.len() as f32 * lh) / 2.0;
                for (i, l) in lines.iter().enumerate() {
                    let baseline = top + i as f32 * lh + self.fonts.ascent(Face::Main);
                    self.fonts.draw(pm, Face::Main, l, tx * scale, baseline * scale, scale, pal.text, 1.0);
                }
            }
        }
    }
}

/// Qt-style easing curves used by the original animations.
pub mod ease {
    pub fn out_cubic(t: f32) -> f32 {
        let t = t - 1.0;
        t * t * t + 1.0
    }
    pub fn in_out_cubic(t: f32) -> f32 {
        let t = t * 2.0;
        if t < 1.0 { 0.5 * t * t * t } else { let t = t - 2.0; 0.5 * (t * t * t + 2.0) }
    }
}
