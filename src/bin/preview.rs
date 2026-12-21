//! Writes PNGs of every bar state: `cargo run --bin preview -- <out-dir>`
use ai_rewriter::core::STYLES;
use ai_rewriter::render::*;
use ai_rewriter::theme::*;

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "preview".into()));
    std::fs::create_dir_all(&out).unwrap();
    let fonts = Fonts::load_system().expect("no font found (set AIREWRITER_FONT)");
    let styles: Vec<(&str, &str)> = STYLES.iter().map(|s| (s.id, s.label)).collect();
    let painter = Painter::new(fonts, &styles, "rewrite");
    let accents = [("blue", Rgb(0, 120, 215)), ("yellow", Rgb(255, 185, 0)), ("violet", Rgb(124, 92, 255))];
    let scene_for = |pal: Palette, mode: Mode| {
        let mut sc = Scene::new(pal);
        sc.mode = mode;
        sc.alpha = 1.0;
        sc.content = Some(mode);
        sc.time = 0.4;
        sc.size = target_size(&painter.fonts, &painter.layout, mode, "Your API key was rejected. Check it in Settings.");
        sc.error_text = "Your API key was rejected. Check it in Settings.".into();
        if mode == Mode::Idle { sc.content = None; sc.alpha = 0.0; }
        if mode == Mode::Hover { sc.hover_chip = 2; }
        sc
    };
    let modes = [Mode::Idle, Mode::Hover, Mode::Busy, Mode::Done, Mode::Error];
    for dark in [true, false] {
        for (name, acc) in accents {
            let pal = palette(acc, dark);
            // stack all modes vertically on a fake desktop
            let scenes: Vec<_> = modes.iter().map(|m| scene_for(pal, *m)).collect();
            let imgs: Vec<_> = scenes.iter().map(|sc| painter.paint(sc, 2.0)).collect();
            let wmax = imgs.iter().map(|i| i.width()).max().unwrap();
            let htot: u32 = imgs.iter().map(|i| i.height()).sum::<u32>();
            let mut sheet = Pixmap::new(wmax + 40, htot + 20).unwrap();
            let bg = if dark { (30, 32, 38) } else { (225, 228, 235) };
            sheet.fill(Color::from_rgba8(bg.0, bg.1, bg.2, 255));
            let mut y = 10;
            for im in &imgs {
                sheet.draw_pixmap(((wmax - im.width()) / 2 + 20) as i32, y, im.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                y += im.height() as i32;
            }
            sheet.save_png(out.join(format!("bar-{}-{}.png", if dark { "dark" } else { "light" }, name))).unwrap();
        }
    }
    println!("ok");
}
