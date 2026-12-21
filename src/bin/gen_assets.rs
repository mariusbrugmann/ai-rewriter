//! Generates the logo assets: `cargo run --bin gen_assets -- <out-dir>`.
use ai_rewriter::{logo, theme::*};
use std::path::PathBuf;

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "assets".into()));
    std::fs::create_dir_all(&out).unwrap();
    // The icon baked into the .exe uses the brand violet; the tray icon re-tints itself at runtime.
    let brand = Rgb(112, 84, 255);
    std::fs::write(out.join("icon.ico"), logo::ico(&[16, 20, 24, 32, 40, 48, 64, 128, 256], brand)).unwrap();
    std::fs::write(out.join("logo.svg"), logo::svg(brand)).unwrap();
    logo::render(512, brand).save_png(out.join("logo-512.png")).unwrap();
    // Preview sheet: the logo in a spread of Windows accents, at tray-size and big.
    let accents = [Rgb(0, 120, 215), Rgb(255, 185, 0), Rgb(231, 72, 86), Rgb(16, 137, 62), Rgb(135, 100, 184), Rgb(104, 118, 138)];
    let mut sheet = tiny_skia::Pixmap::new(6 * 140 + 20, 140 + 70 + 20).unwrap();
    sheet.fill(tiny_skia::Color::from_rgba8(32, 32, 36, 255));
    for (i, a) in accents.iter().enumerate() {
        let big = logo::render(128, *a);
        sheet.draw_pixmap(20 + i as i32 * 140, 10, big.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
        for (j, s) in [16u32, 24, 32].iter().enumerate() {
            let sm = logo::render(*s, *a);
            sheet.draw_pixmap(20 + i as i32 * 140 + j as i32 * 40, 150, sm.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
        }
    }
    sheet.save_png(out.join("preview-accents.png")).unwrap();
    println!("wrote assets to {}", out.display());
}
