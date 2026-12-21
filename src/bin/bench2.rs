use ai_rewriter::core::STYLES;
use ai_rewriter::render::*;
use ai_rewriter::theme::*;
use std::time::Instant;
fn t<F: FnMut()>(name: &str, mut f: F) {
    let n = 100;
    let s = Instant::now();
    for _ in 0..n { f(); }
    println!("{name:<34} {:6.2} ms", s.elapsed().as_secs_f64() * 1000.0 / n as f64);
}
fn main() {
    let fonts = Fonts::load_system().unwrap();
    let styles: Vec<(&str, &str)> = STYLES.iter().map(|s| (s.id, s.label)).collect();
    let p = Painter::new(fonts, &styles, "rewrite");
    let mut s = Scene::new(palette(Rgb(0, 120, 215), true));
    s.mode = Mode::Hover; s.alpha = 1.0;
    s.size = target_size(&p.fonts, &p.layout, Mode::Hover, "");
    let mut bare = s.clone(); bare.content = None;
    let mut full = s.clone(); full.content = Some(Mode::Hover);
    t("body only (shadow+fill+border)", || { p.paint(&bare, 2.0); });
    t("full hover", || { p.paint(&full, 2.0); });
    let (w, h, pill) = s.window();
    let (pw, ph) = ((w * 2.0) as u32, (h * 2.0) as u32);
    t("alloc 1 pixmap", || { let _ = Pixmap::new(pw, ph); });
    let path = ai_rewriter::shapes::rrect(pill.x, pill.y, pill.w, pill.h, 23.0).unwrap();
    let sc = Transform::from_scale(2.0, 2.0);
    t("mask.fill_path", || { let mut m = Mask::new(pw, ph).unwrap(); m.fill_path(&path, FillRule::Winding, true, sc); });
    let layer = Pixmap::new(pw, ph).unwrap();
    let mut dst = Pixmap::new(pw, ph).unwrap();
    let mut m = Mask::new(pw, ph).unwrap(); m.fill_path(&path, FillRule::Winding, true, sc);
    t("draw_pixmap w/ mask+opacity", || { dst.draw_pixmap(0,0,layer.as_ref(),&PixmapPaint{opacity:0.5,..Default::default()},Transform::identity(),Some(&m)); });
    t("draw_pixmap no mask", || { dst.draw_pixmap(0,0,layer.as_ref(),&PixmapPaint{opacity:0.5,..Default::default()},Transform::identity(),None); });
    let mut paint = Paint::default(); paint.set_color_rgba8(0,0,0,40); paint.anti_alias = true;
    t("one big AA rrect fill", || { dst.fill_path(&path, &paint, FillRule::Winding, sc, None); });
}
