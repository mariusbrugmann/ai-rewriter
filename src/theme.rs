//! Colour palette derived from the Windows accent colour (and light/dark mode).
//!
//! A raw accent can be unreadable: yellow `#FFB900` with white text, or deep navy on a dark
//! pill. So we never use it blindly: the fill is nudged until it has enough contrast against
//! the surface it sits on, and the text colour on top of it is picked by contrast too.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgb(m(self.0, other.0), m(self.1, other.1), m(self.2, other.2))
    }

    /// WCAG relative luminance.
    pub fn luminance(self) -> f32 {
        let f = |c: u8| {
            let c = c as f32 / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(self.0) + 0.7152 * f(self.1) + 0.0722 * f(self.2)
    }

    /// WCAG contrast ratio, 1.0 ..= 21.0.
    pub fn contrast(self, other: Rgb) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }

    pub fn to_hsl(self) -> (f32, f32, f32) {
        let (r, g, b) = (self.0 as f32 / 255.0, self.1 as f32 / 255.0, self.2 as f32 / 255.0);
        let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
        let l = (mx + mn) / 2.0;
        if (mx - mn).abs() < 1e-6 {
            return (0.0, 0.0, l);
        }
        let d = mx - mn;
        let s = if l > 0.5 { d / (2.0 - mx - mn) } else { d / (mx + mn) };
        let h = if mx == r { (g - b) / d + if g < b { 6.0 } else { 0.0 } } else if mx == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
        (h * 60.0, s, l)
    }

    pub fn from_hsl(h: f32, s: f32, l: f32) -> Rgb {
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let hp = (h.rem_euclid(360.0)) / 60.0;
        let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
        let (r, g, b) = match hp as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = l - c / 2.0;
        let q = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
        Rgb(q(r), q(g), q(b))
    }

    pub fn with_lightness(self, l: f32) -> Rgb {
        let (h, s, _) = self.to_hsl();
        Rgb::from_hsl(h, s, l.clamp(0.0, 1.0))
    }

    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

/// The original app's violet, used when the system gives us no accent.
pub const DEFAULT_ACCENT: Rgb = Rgb(124, 92, 255);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// The user's accent exactly as Windows reports it (for the logo / window chrome).
    pub accent_raw: Rgb,
    /// Accent adjusted so it is visible on `bg` (chips, sparkle, buttons).
    pub accent: Rgb,
    pub accent_hover: Rgb,
    /// Text or icon colour that is readable on `accent`.
    pub on_accent: Rgb,
    /// Pill / window surface.
    pub bg: Rgb,
    pub surface_alt: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
    pub ok: Rgb,
    pub bad: Rgb,
    /// Colour used for hairline borders and hover overlays (white on dark, black on light).
    pub edge: Rgb,
}

/// Push `accent` towards lighter or darker until it reaches `min_contrast` against `bg`.
fn ensure_contrast(accent: Rgb, bg: Rgb, min_contrast: f32, prefer_lighter: bool) -> Rgb {
    let (_, _, l0) = accent.to_hsl();
    let mut l = l0;
    let step = if prefer_lighter { 0.015 } else { -0.015 };
    let mut c = accent;
    for _ in 0..70 {
        if c.contrast(bg) >= min_contrast {
            break;
        }
        l += step;
        if !(0.0..=1.0).contains(&l) {
            break;
        }
        c = accent.with_lightness(l);
    }
    c
}

pub fn palette(accent_raw: Rgb, dark: bool) -> Palette {
    // Surfaces: the original near-black / a soft near-white, tinted a few percent with the accent
    // so the whole bar subtly "belongs" to the user's colour.
    let (bg0, tint) = if dark { (Rgb(18, 18, 22), 0.07) } else { (Rgb(246, 246, 249), 0.06) };
    let bg = bg0.mix(accent_raw, tint);
    let surface_alt = if dark { bg.mix(Rgb(255, 255, 255), 0.07) } else { bg.mix(Rgb(0, 0, 0), 0.05) };

    let white = Rgb(255, 255, 255);
    let ink = Rgb(20, 20, 26);
    let best_label = |c: Rgb| if c.contrast(white) >= c.contrast(ink) { white } else { ink };

    let mut accent = ensure_contrast(accent_raw, bg, 3.0, dark);
    // Mid-tone accents (the default Windows blue, say) can fail both white and dark labels.
    // Move them in the direction that also helps against the surface - lighter + dark label on a
    // dark pill, darker + white label on a light one - until the label is comfortably readable.
    let mut l = accent.to_hsl().2;
    for _ in 0..70 {
        if accent.contrast(best_label(accent)) >= 4.5 {
            break;
        }
        l += if dark { 0.01 } else { -0.01 };
        if !(0.0..=1.0).contains(&l) {
            break;
        }
        accent = accent_raw.with_lightness(l);
    }
    let on_accent = best_label(accent);
    let l = accent.to_hsl().2;
    let accent_hover = if dark { accent.with_lightness(l + 0.07) } else { accent.with_lightness(l - 0.07) };

    if dark {
        Palette {
            dark, accent_raw, accent, accent_hover, on_accent, bg, surface_alt,
            text: Rgb(236, 236, 242), muted: Rgb(150, 150, 166),
            ok: Rgb(110, 231, 160), bad: Rgb(255, 138, 138), edge: white,
        }
    } else {
        Palette {
            dark, accent_raw, accent, accent_hover, on_accent, bg, surface_alt,
            text: Rgb(28, 28, 34), muted: Rgb(98, 98, 112),
            ok: Rgb(16, 108, 50), bad: Rgb(176, 28, 28), edge: Rgb(0, 0, 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_round_trip() {
        for c in [Rgb(124, 92, 255), Rgb(0, 120, 212), Rgb(255, 185, 0), Rgb(16, 124, 16), Rgb(10, 10, 10), Rgb(240, 240, 240)] {
            let (h, s, l) = c.to_hsl();
            let b = Rgb::from_hsl(h, s, l);
            for (x, y) in [(c.0, b.0), (c.1, b.1), (c.2, b.2)] {
                assert!((x as i32 - y as i32).abs() <= 1, "{c:?} -> {b:?}");
            }
        }
    }

    #[test]
    fn every_windows_accent_swatch_is_readable_in_both_modes() {
        // The 48 default Windows 10/11 accent colours.
        let swatches = [
            0xFFB900u32, 0xFF8C00, 0xF7630C, 0xCA5010, 0xDA3B01, 0xEF6950, 0xD13438, 0xFF4343, 0xE74856, 0xE81123,
            0xEA005E, 0xC30052, 0xE3008C, 0xBF0077, 0xC239B3, 0x9A0089, 0x0078D7, 0x0063B1, 0x8E8CD8, 0x6B69D6,
            0x8764B8, 0x744DA9, 0xB146C2, 0x881798, 0x0099BC, 0x2D7D9A, 0x00B7C3, 0x038387, 0x00B294, 0x018574,
            0x00CC6A, 0x10893E, 0x7A7574, 0x5D5A58, 0x68768A, 0x515C6B, 0x567C73, 0x486860, 0x498205, 0x107C10,
            0x767676, 0x4C4A48, 0x69797E, 0x4A5459, 0x647C64, 0x525E54, 0x847545, 0x7E735F,
        ];
        for hex in swatches {
            let c = Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
            for dark in [true, false] {
                let p = palette(c, dark);
                assert!(p.accent.contrast(p.bg) >= 2.9, "accent {hex:06x} dark={dark}: fill contrast {}", p.accent.contrast(p.bg));
                assert!(p.on_accent.contrast(p.accent) >= 4.5, "accent {hex:06x} dark={dark}: label contrast {}", p.on_accent.contrast(p.accent));
                assert!(p.text.contrast(p.bg) >= 10.0);
                assert!(p.muted.contrast(p.bg) >= 4.5, "muted text on {hex:06x} dark={dark}");
                assert!(p.ok.contrast(p.bg) >= 4.5 && p.bad.contrast(p.bg) >= 4.5, "status colours {hex:06x} dark={dark}");
            }
        }
    }

    #[test]
    fn hue_is_preserved_when_adjusting() {
        let navy = Rgb(0, 40, 120);
        let p = palette(navy, true);
        assert!(p.accent.luminance() > navy.luminance(), "navy is lifted on a dark surface");
        let (h0, _, _) = navy.to_hsl();
        let (h1, _, _) = p.accent.to_hsl();
        assert!((h0 - h1).abs() < 2.0);
        let yellow = Rgb(255, 185, 0);
        let p = palette(yellow, false);
        assert!(p.accent.luminance() < yellow.luminance(), "yellow is deepened on a light surface");
    }
}
