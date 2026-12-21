//! Per-frame cost of the bar renderer: `cargo run --release --bin bench`
use ai_rewriter::core::STYLES;
use ai_rewriter::render::*;
use ai_rewriter::theme::*;
use std::time::Instant;

fn main() {
    let fonts = Fonts::load_system().expect("font");
    let styles: Vec<(&str, &str)> = STYLES.iter().map(|s| (s.id, s.label)).collect();
    let p = Painter::new(fonts, &styles, "rewrite");
    for scale in [1.0f32, 1.5, 2.0] {
        for (name, mode) in [("idle", Mode::Idle), ("hover", Mode::Hover), ("busy", Mode::Busy)] {
            let mut s = Scene::new(palette(Rgb(0, 120, 215), true));
            s.mode = mode;
            s.content = if mode == Mode::Idle { None } else { Some(mode) };
            s.alpha = 1.0;
            s.size = target_size(&p.fonts, &p.layout, mode, "");
            let n = 200;
            let t = Instant::now();
            let mut px = 0;
            for _ in 0..n {
                let pm = p.paint(&s, scale);
                px = pm.width() * pm.height();
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
            println!("scale {scale:.1} {name:<6} {px:>7} px  {ms:6.2} ms/frame");
        }
    }
}
