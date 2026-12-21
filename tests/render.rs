//! Renderer + geometry checks (no OS needed).
use ai_rewriter::core::STYLES;
use ai_rewriter::render::*;
use ai_rewriter::theme::*;

fn painter() -> Painter {
    let fonts = Fonts::load_system().expect("a system font (set AIREWRITER_FONT)");
    let styles: Vec<(&str, &str)> = STYLES.iter().map(|s| (s.id, s.label)).collect();
    Painter::new(fonts, &styles, "rewrite")
}
fn scene(p: &Painter, mode: Mode) -> Scene {
    let mut s = Scene::new(palette(Rgb(0, 120, 215), true));
    s.mode = mode;
    s.content = if mode == Mode::Idle { None } else { Some(mode) };
    s.alpha = if mode == Mode::Idle { 0.0 } else { 1.0 };
    s.error_text = "Something went wrong. Your text wasn't changed.".into();
    s.size = target_size(&p.fonts, &p.layout, mode, &s.error_text);
    s
}
fn opaque_pixels(pm: &Pixmap) -> usize {
    pm.data().chunks_exact(4).filter(|p| p[3] > 8).count()
}

#[test]
fn idle_pill_is_tiny_and_sits_at_the_bottom_of_its_window() {
    let p = painter();
    let s = scene(&p, Mode::Idle);
    let (w, h, pill) = s.window();
    assert_eq!((pill.w, pill.h), (IDLE_W, IDLE_H));
    assert_eq!(w, IDLE_W + 2.0 * MARGIN);
    assert!((pill.y + pill.h) - (h - MARGIN) < 0.01, "pill bottom is MARGIN above the window bottom");
    assert!(((pill.x + pill.w / 2.0) - w / 2.0).abs() < 0.01, "centred");
}

#[test]
fn chips_are_laid_out_like_the_original() {
    let p = painter();
    let l = &p.layout;
    assert_eq!(l.chips.len(), 6);
    assert_eq!(l.chips[0].key, "rewrite");
    assert!(l.chips[0].accent && l.chips.iter().skip(1).all(|c| !c.accent), "only Rewrite gets the accent + sparkle");
    assert_eq!(l.chips[0].rect.x, 8.0, "starts at PAD");
    for pair in l.chips.windows(2) {
        assert!((pair[1].rect.x - (pair[0].rect.x + pair[0].rect.w + 2.0)).abs() < 0.01, "2px gap");
    }
    let last = l.chips.last().unwrap().rect;
    assert!((l.exp_w - (last.x + last.w + 8.0)).abs() < 0.01);
    assert!(l.chips.iter().all(|c| c.rect.h == 30.0 && (c.rect.y - 8.0).abs() < 0.01));
}

#[test]
fn hit_testing_finds_the_chip_under_the_pointer() {
    let p = painter();
    let s = scene(&p, Mode::Hover);
    let (_, _, pill) = s.window();
    let ox = pill.x + pill.w / 2.0 - p.layout.exp_w / 2.0;
    let oy = pill.y + pill.h / 2.0 - EXP_H / 2.0;
    for (i, c) in p.layout.chips.iter().enumerate() {
        assert_eq!(p.chip_at(&s, ox + c.rect.x + c.rect.w / 2.0, oy + c.rect.y + c.rect.h / 2.0), i as i32);
    }
    assert_eq!(p.chip_at(&s, 1.0, 1.0), -1);
    let mut fading = s.clone();
    fading.alpha = 0.3;
    assert_eq!(p.chip_at(&fading, ox + 30.0, oy + 20.0), -1, "chips aren't clickable while still fading in");
    assert_eq!(p.chip_at(&scene(&p, Mode::Done), ox + 30.0, oy + 20.0), -1);
}

#[test]
fn every_state_renders_something_and_stays_inside_the_window() {
    let p = painter();
    let mut counts = vec![];
    for m in [Mode::Idle, Mode::Hover, Mode::Busy, Mode::Done, Mode::Error] {
        let s = scene(&p, m);
        for scale in [1.0, 1.5, 2.0] {
            let pm = p.paint(&s, scale);
            let (w, h, _) = s.window();
            assert_eq!((pm.width(), pm.height()), ((w * scale).ceil() as u32, (h * scale).ceil() as u32));
            assert!(opaque_pixels(&pm) > 100, "{m:?} @ {scale}");
            // nothing may touch the outermost pixel ring (the shadow must fade out inside the margin)
            let (pw, ph) = (pm.width() as usize, pm.height() as usize);
            let d = pm.data();
            let edge = (0..pw).any(|x| d[x * 4 + 3] > 3 || d[((ph - 1) * pw + x) * 4 + 3] > 3) || (0..ph).any(|y| d[y * pw * 4 + 3] > 3 || d[(y * pw + pw - 1) * 4 + 3] > 3);
            assert!(!edge, "{m:?} @ {scale} bleeds to the window edge");
        }
        counts.push(opaque_pixels(&p.paint(&s, 1.0)));
    }
    assert!(counts[1] > counts[0] * 4, "hover pill is much bigger than the idle line");
}

#[test]
fn pulse_grows_the_pill_and_adds_a_glow() {
    let p = painter();
    let calm = scene(&p, Mode::Idle);
    let mut pulsing = calm.clone();
    pulsing.pulse = 1.0;
    assert_eq!(pulsing.pill_size(), (IDLE_W + 18.0, IDLE_H + 2.0));
    assert!(opaque_pixels(&p.paint(&pulsing, 1.0)) > opaque_pixels(&p.paint(&calm, 1.0)));
}

#[test]
fn error_pill_wraps_long_messages_instead_of_growing_forever() {
    let p = painter();
    let short = status_metrics(&p.fonts, Mode::Error, "Nope.");
    let long = status_metrics(&p.fonts, Mode::Error, &"The AI service returned an error (400). Something quite long happened here. ".repeat(4));
    assert!(long.0 <= 18.0 * 2.0 + 16.0 + 10.0 + 340.0 + 0.5, "text column capped at 340px, got {}", long.0);
    assert!(long.1 > short.1, "taller instead");
    assert_eq!(short.1, STATUS_H);
}

#[test]
fn the_status_pill_text_is_actually_drawn_in_the_text_colour() {
    let p = painter();
    let s = scene(&p, Mode::Done);
    let pm = p.paint(&s, 2.0);
    let pal = s.palette;
    let near = |a: u8, b: u8| (a as i32 - b as i32).abs() < 12;
    let n = pm.data().chunks_exact(4).filter(|q| q[3] > 240 && near(q[0], pal.text.0) && near(q[1], pal.text.1) && near(q[2], pal.text.2)).count();
    assert!(n > 40, "expected solid text-coloured glyph pixels, found {n}");
}

#[test]
fn easing_curves_hit_their_endpoints() {
    use ai_rewriter::render::ease::*;
    for f in [out_cubic as fn(f32) -> f32, in_out_cubic] {
        assert!(f(0.0).abs() < 1e-6 && (f(1.0) - 1.0).abs() < 1e-6);
    }
    assert!(out_cubic(0.5) > 0.5, "out-cubic starts fast");
    assert!((in_out_cubic(0.5) - 0.5).abs() < 1e-6);
}

#[test]
fn logo_ico_is_a_valid_multi_size_icon() {
    let bytes = ai_rewriter::logo::ico(&[16, 32, 256], Rgb(112, 84, 255));
    assert_eq!(&bytes[0..4], &[0, 0, 1, 0]);
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 3);
    assert_eq!(bytes[6], 16, "first entry is 16px");
    assert_eq!(bytes[6 + 32], 0, "256 is encoded as 0");
    let off = u32::from_le_bytes([bytes[6 + 12], bytes[6 + 13], bytes[6 + 14], bytes[6 + 15]]) as usize;
    assert_eq!(&bytes[off..off + 4], &[0x89, b'P', b'N', b'G']);
    assert!(ai_rewriter::logo::svg(Rgb(0, 120, 215)).contains("<svg"));
}
