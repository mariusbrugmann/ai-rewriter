//! The floating bar window (port of the behaviour in `bar.py`).
//!
//! Idle: a tiny pill just above the taskbar. Hover: grows into the style chips. Click: becomes a
//! status pill (working -> done / error), then shrinks back. One transparent, non-activating,
//! topmost window, painted by `render::Painter` and pushed with `UpdateLayeredWindow`.

use super::sys::*;
use crate::logic::HoverTracker;
use crate::render::*;
use crate::theme::Palette;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::OnceLock;
use std::time::Instant;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_BAR_STYLE: u32 = WM_APP + 1; // wParam = chip index
pub const WM_BAR_MENU: u32 = WM_APP + 2; // wParam = x, lParam = y (screen)

const T_POLL: usize = 1;
const T_IDLE: usize = 3;
const WM_FRAME: u32 = WM_APP + 3;

// ── vsync-locked frame ticker ──
// `SetTimer` only ticks at ~15.6 ms steps, can jitter to ~31 ms, and WM_TIMER is the lowest-priority
// message - that is what made the expansion feel chubby. While an animation runs, this thread wakes
// once per display refresh (DwmFlush) and posts WM_FRAME. Animations are driven by the clock, not
// by counting frames, so a late frame just means a bigger step, never slow motion.
static ANIMATING: AtomicBool = AtomicBool::new(false);
static FRAME_PENDING: AtomicBool = AtomicBool::new(false);
static BAR_HWND: AtomicIsize = AtomicIsize::new(0);
static TICKER: OnceLock<std::thread::Thread> = OnceLock::new();

fn ticker() -> &'static std::thread::Thread {
    TICKER.get_or_init(|| {
        std::thread::Builder::new()
            .name("frame-ticker".into())
            .spawn(|| loop {
                while !ANIMATING.load(Ordering::Acquire) {
                    std::thread::park();
                }
                if unsafe { windows::Win32::Graphics::Dwm::DwmFlush() }.is_err() {
                    std::thread::sleep(std::time::Duration::from_millis(8)); // DWM off: fall back
                }
                // never queue more than one frame: if drawing is slower than the display, skip
                if !FRAME_PENDING.swap(true, Ordering::AcqRel) {
                    let h = BAR_HWND.load(Ordering::Relaxed);
                    if h != 0 && unsafe { PostMessageW(Some(hwnd(h)), WM_FRAME, WPARAM(0), LPARAM(0)) }.is_err() {
                        FRAME_PENDING.store(false, Ordering::Release);
                    }
                }
            })
            .expect("spawn ticker")
            .thread()
            .clone()
    })
}

struct Anim {
    from: (f32, f32),
    to: (f32, f32),
    start: f64,
    dur: f64,
    ease: fn(f32) -> f32,
}
impl Anim {
    fn at(&self, now: f64) -> ((f32, f32), bool) {
        let t = ((now - self.start) / self.dur).clamp(0.0, 1.0) as f32;
        let e = (self.ease)(t);
        ((self.from.0 + (self.to.0 - self.from.0) * e, self.from.1 + (self.to.1 - self.from.1) * e), t >= 1.0)
    }
}

pub struct Bar {
    hwnd: isize,
    controller: isize,
    painter: Painter,
    scene: Scene,
    t0: Instant,
    size_anim: Option<Anim>,
    alpha_anim: Option<Anim>,
    pulse_start: Option<f64>,
    hover: HoverTracker,
    peek_until: f64,
    anchor: POINT,
    cand: Option<(POINT, f64)>,
    scale: f32,
    ticks: u32,
    suppressed: bool,
    frame_timer: bool,
    metrics: Option<(RECT, f32)>,
    dib: Option<Dib>,
}

struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    bits: *mut u8,
    w: u32,
    h: u32,
}

thread_local! {
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
}

/// Run `f` on the bar, if it exists and isn't already borrowed (re-entrancy from Win32 callbacks).
pub fn with_bar<R>(f: impl FnOnce(&mut Bar) -> R) -> Option<R> {
    BAR.with(|b| b.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

pub fn create(painter: Painter, palette: Palette, controller: isize) -> windows::core::Result<isize> {
    unsafe {
        let hinst = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("AIRewriterBar");
        let wc = WNDCLASSW { lpfnWndProc: Some(bar_proc), hInstance: hinst, lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
        RegisterClassW(&wc);
        let hw = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("AI Rewriter bar"),
            WS_POPUP,
            0, 0, 10, 10,
            None, None, Some(hinst), None,
        )?;
        let h = hw.0 as isize;
        BAR_HWND.store(h, Ordering::Relaxed);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let bar = Bar {
            hwnd: h,
            controller,
            painter,
            scene: Scene::new(palette),
            t0: Instant::now(),
            size_anim: None,
            alpha_anim: None,
            pulse_start: None,
            hover: HoverTracker::default(),
            peek_until: 0.0,
            anchor: pt,
            cand: None,
            scale: 1.0,
            ticks: 0,
            suppressed: false,
            frame_timer: false,
            metrics: None,
            dib: None,
        };
        BAR.with(|b| *b.borrow_mut() = Some(bar));
        Ok(h)
    }
}

impl Bar {
    fn now(&self) -> f64 {
        self.t0.elapsed().as_secs_f64()
    }
    pub fn mode(&self) -> Mode {
        self.scene.mode
    }

    pub fn start(&mut self) {
        self.show();
        unsafe { SetTimer(Some(hwnd(self.hwnd)), T_POLL, 16, None) };
    }

    fn show(&mut self) {
        make_noactivate(self.hwnd);
        set_click_through(self.hwnd, self.scene.mode == Mode::Idle);
        unsafe {
            let _ = ShowWindow(hwnd(self.hwnd), SW_SHOWNOACTIVATE);
        }
        self.present();
    }

    pub fn set_palette(&mut self, p: Palette) {
        self.scene.palette = p;
        self.present();
    }

    pub fn set_suppressed(&mut self, on: bool) {
        if on == self.suppressed {
            return;
        }
        self.suppressed = on;
        if on {
            unsafe {
                let _ = KillTimer(Some(hwnd(self.hwnd)), T_IDLE);
            }
            self.size_anim = None;
            self.alpha_anim = None;
            self.pulse_start = None;
            self.hover.reset();
            self.peek_until = 0.0;
            self.scene.pulse = 0.0;
            self.scene.size = (IDLE_W, IDLE_H);
            self.scene.alpha = 0.0;
            self.scene.content = None;
            self.scene.mode = Mode::Idle;
            self.set_frame_timer(false);
            unsafe {
                let _ = ShowWindow(hwnd(self.hwnd), SW_HIDE);
            }
        } else {
            self.show();
        }
    }

    /// Gently pulse to say "I can rewrite that" (idle only).
    pub fn nudge(&mut self) {
        if self.suppressed || self.scene.mode != Mode::Idle || self.pulse_start.is_some() {
            return;
        }
        self.pulse_start = Some(self.now());
        self.set_frame_timer(true);
    }

    /// Expand for `ms` even if the mouse isn't there (the "show" hotkey).
    pub fn peek(&mut self, ms: f64) {
        if self.suppressed || !matches!(self.scene.mode, Mode::Idle | Mode::Hover) {
            return;
        }
        self.peek_until = self.now() + ms / 1000.0;
        self.go(Mode::Hover);
    }

    pub fn set_busy(&mut self) {
        self.kill_idle_timer();
        self.peek_until = 0.0; // don't pop open again when this is done
        self.go(Mode::Busy);
    }
    pub fn set_done(&mut self) {
        self.go(Mode::Done);
        self.set_idle_timer(2200);
    }
    pub fn set_error(&mut self, msg: &str) {
        self.scene.error_text = msg.to_string();
        self.go(Mode::Error);
        self.set_idle_timer((3500 + 45 * msg.chars().count()).min(9000) as u32);
    }

    fn kill_idle_timer(&self) {
        unsafe {
            let _ = KillTimer(Some(hwnd(self.hwnd)), T_IDLE);
        }
    }
    fn set_idle_timer(&self, ms: u32) {
        unsafe { SetTimer(Some(hwnd(self.hwnd)), T_IDLE, ms, None) };
    }
    fn set_frame_timer(&mut self, on: bool) {
        if on != self.frame_timer {
            self.frame_timer = on;
            ANIMATING.store(on, Ordering::Release);
            if on {
                ticker().unpark();
            }
        }
    }

    fn go(&mut self, mode: Mode) {
        let now = self.now();
        self.scene.mode = mode;
        self.scene.hover_chip = -1;
        self.scene.press_chip = -1;
        if mode == Mode::Idle {
            self.pulse_start = None;
            self.scene.pulse = 0.0;
        }
        set_click_through(self.hwnd, mode == Mode::Idle);
        let target = target_size(&self.painter.fonts, &self.painter.layout, mode, &self.scene.error_text);
        let opening = target.0 >= self.scene.size.0;
        self.size_anim = Some(Anim {
            from: self.scene.size,
            to: target,
            start: now,
            dur: if opening { 0.26 } else { 0.22 },
            ease: if opening { ease::out_cubic } else { ease::in_out_cubic },
        });
        if mode == Mode::Idle {
            self.alpha_anim = Some(Anim { from: (self.scene.alpha, 0.0), to: (0.0, 0.0), start: now, dur: 0.11, ease: |t| t });
        } else {
            self.scene.content = Some(mode);
            self.alpha_anim = Some(Anim { from: (0.0, 0.0), to: (1.0, 0.0), start: now, dur: 0.24, ease: ease::out_cubic });
        }
        self.set_frame_timer(true);
        self.on_frame();
    }

    /// Advance animations; returns true if anything moved.
    fn step(&mut self) -> bool {
        let now = self.now();
        let mut moved = false;
        if let Some(a) = &self.size_anim {
            let (v, done) = a.at(now);
            self.scene.size = v;
            moved = true;
            if done {
                self.size_anim = None;
            }
        }
        if let Some(a) = &self.alpha_anim {
            let (v, done) = a.at(now);
            self.scene.alpha = v.0;
            moved = true;
            if done {
                if self.scene.mode == Mode::Idle {
                    self.scene.content = None;
                }
                self.alpha_anim = None;
            }
        }
        if let Some(s) = self.pulse_start {
            // two pulses of 0.95 s each
            let t = (now - s) / 0.95;
            if t >= 2.0 {
                self.pulse_start = None;
                self.scene.pulse = 0.0;
            } else {
                self.scene.pulse = (std::f64::consts::PI * (t % 1.0)).sin() as f32;
            }
            moved = true;
        }
        self.scene.time = now;
        moved || self.scene.mode == Mode::Busy
    }

    pub fn on_frame(&mut self) {
        let active = self.step();
        if active {
            self.present();
        }
        if !active {
            self.set_frame_timer(false);
        }
    }

    pub fn on_idle_timer(&mut self) {
        self.kill_idle_timer();
        if matches!(self.scene.mode, Mode::Done | Mode::Error) {
            self.hover.reset();
            self.go(Mode::Idle);
        }
    }

    // ── geometry ──

    /// Work area + DPI scale of the monitor the bar lives on. Cached: asking Windows several
    /// times per frame (hover test, hit test, present) was pure overhead. Refreshed when the bar
    /// moves monitors and every couple of seconds (taskbar / resolution / DPI changes).
    fn metrics(&mut self) -> (RECT, f32) {
        if self.metrics.is_none() {
            self.metrics = Some(work_area_at(self.anchor));
        }
        let m = self.metrics.unwrap();
        self.scale = m.1;
        m
    }

    /// Window origin and pixel size.
    fn window_rect(&mut self) -> (i32, i32, u32, u32, RectF) {
        let (work, s) = self.metrics();
        let (ww, wh, pill) = self.scene.window();
        let (pw, ph) = ((ww * s).ceil() as i32, (wh * s).ceil() as i32);
        let x = work.left + ((work.right - work.left) - pw) / 2;
        let y = work.bottom - (BOTTOM_GAP * s) as i32 + (MARGIN * s) as i32 - ph;
        (x, y, pw as u32, ph as u32, pill)
    }

    fn pill_global(&mut self) -> (f32, f32, f32, f32) {
        let (x, y, _, _, p) = self.window_rect();
        let s = self.scale;
        (x as f32 + p.x * s, y as f32 + p.y * s, p.w * s, p.h * s)
    }

    fn hover_region(&mut self) -> (f32, f32, f32, f32) {
        let (l, t, w, h) = self.pill_global();
        let s = self.scale;
        if self.scene.mode == Mode::Idle {
            (l - 40.0 * s, t - 18.0 * s, w + 80.0 * s, h + (18.0 + BOTTOM_GAP) * s)
        } else {
            (l - 14.0 * s, t - 14.0 * s, w + 28.0 * s, h + (14.0 + BOTTOM_GAP) * s)
        }
    }

    // ── polling (hover, screen following, always-on-top) ──

    pub fn poll(&mut self) {
        if self.suppressed {
            return;
        }
        let now = self.now();
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        self.ticks += 1;
        if self.ticks % 120 == 0 {
            keep_topmost(self.hwnd);
            let old = self.metrics.map(|m| (m.0.left, m.0.top, m.0.right, m.0.bottom, m.1));
            self.metrics = Some(work_area_at(self.anchor));
            let new = self.metrics.map(|m| (m.0.left, m.0.top, m.0.right, m.0.bottom, m.1));
            if old != new {
                self.present();
            }
        }
        if self.scene.mode == Mode::Idle && self.scene.pulse == 0.0 {
            self.follow_screen(pt, now);
        }
        if matches!(self.scene.mode, Mode::Idle | Mode::Hover) {
            let (l, t, w, h) = self.hover_region();
            let mut inside = (pt.x as f32) >= l && (pt.x as f32) < l + w && (pt.y as f32) >= t && (pt.y as f32) < t + h;
            // dragging something past the bar shouldn't open it
            if self.scene.mode == Mode::Idle && (is_down(VK_LBUTTON.0) || is_down(VK_RBUTTON.0) || is_down(VK_MBUTTON.0)) {
                inside = false;
            }
            if self.peek_until > now {
                inside = true;
            }
            match self.hover.update(inside, self.scene.mode == Mode::Hover, now) {
                Some(true) => self.go(Mode::Hover),
                Some(false) => self.go(Mode::Idle),
                None => {}
            }
        }
        if self.scene.mode == Mode::Hover {
            let (x, y, _, _, _) = self.window_rect();
            let s = self.scale;
            let idx = self.painter.chip_at(&self.scene, (pt.x - x) as f32 / s, (pt.y - y) as f32 / s);
            if idx != self.scene.hover_chip {
                self.scene.hover_chip = idx;
                self.present();
            }
        }
    }

    /// Move to another monitor only after the mouse has stayed there a moment (1.2 s).
    fn follow_screen(&mut self, pt: POINT, now: f64) {
        let mon = |p: POINT| unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST).0 as isize };
        if mon(pt) == mon(self.anchor) {
            self.cand = None;
            return;
        }
        match self.cand {
            Some((c, _)) if mon(c) != mon(pt) => self.cand = Some((pt, now)),
            None => self.cand = Some((pt, now)),
            Some((_, since)) if now - since > 1.2 => {
                self.anchor = pt;
                self.cand = None;
                self.metrics = None;
                self.present();
            }
            _ => {}
        }
    }

    // ── mouse ──

    pub fn mouse_down(&mut self, x: i32, y: i32) {
        if self.scene.mode == Mode::Hover {
            self.scene.press_chip = self.painter.chip_at(&self.scene, x as f32 / self.scale, y as f32 / self.scale);
            self.present();
        }
    }
    /// Returns the chip index that was clicked, if any.
    pub fn mouse_up(&mut self, x: i32, y: i32) -> Option<usize> {
        if self.scene.mode != Mode::Hover {
            return None;
        }
        let idx = self.painter.chip_at(&self.scene, x as f32 / self.scale, y as f32 / self.scale);
        let pressed = std::mem::replace(&mut self.scene.press_chip, -1);
        self.present();
        (idx >= 0 && idx == pressed).then_some(idx as usize)
    }
    pub fn chip_key(&self, idx: usize) -> Option<String> {
        self.painter.layout.chips.get(idx).map(|c| c.key.clone())
    }
    pub fn hovering_chip(&self) -> bool {
        self.scene.hover_chip >= 0
    }

    // ── presenting ──

    fn ensure_dib(&mut self, w: u32, h: u32) -> bool {
        if let Some(d) = &self.dib {
            if d.w >= w && d.h >= h {
                return true;
            }
        }
        unsafe {
            if let Some(d) = self.dib.take() {
                let _ = DeleteObject(d.bmp.into());
                let _ = DeleteDC(d.dc);
            }
            let (nw, nh) = (w.max(640), h.max(160));
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            ReleaseDC(None, screen);
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: nw as i32,
                    biHeight: -(nh as i32), // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return false;
            };
            SelectObject(dc, bmp.into());
            self.dib = Some(Dib { dc, bmp, bits: bits as *mut u8, w: nw, h: nh });
        }
        true
    }

    pub fn present(&mut self) {
        if self.suppressed {
            return;
        }
        let (x, y, pw, ph, _) = self.window_rect();
        let pm = self.painter.paint(&self.scene, self.scale);
        let (w, h) = (pm.width().min(pw.max(pm.width())), pm.height());
        if !self.ensure_dib(w, h) {
            return;
        }
        let d = self.dib.as_ref().unwrap();
        // tiny-skia: premultiplied RGBA. Layered windows want premultiplied BGRA.
        let src = pm.data();
        unsafe {
            for row in 0..h as usize {
                let dst = std::slice::from_raw_parts_mut(d.bits.add(row * d.w as usize * 4), w as usize * 4);
                let s = &src[row * w as usize * 4..(row + 1) * w as usize * 4];
                for (dp, sp) in dst.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
                    dp[0] = sp[2];
                    dp[1] = sp[1];
                    dp[2] = sp[0];
                    dp[3] = sp[3];
                }
            }
            let pos = POINT { x, y };
            let size = SIZE { cx: w as i32, cy: h as i32 };
            let src_pt = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(hwnd(self.hwnd), None, Some(&pos), Some(&size), Some(d.dc), Some(&src_pt), COLORREF(0), Some(&blend), ULW_ALPHA);
        }
        let _ = (pw, ph);
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        unsafe {
            if let Some(d) = self.dib.take() {
                let _ = DeleteObject(d.bmp.into());
                let _ = DeleteDC(d.dc);
            }
        }
    }
}

fn lo(l: LPARAM) -> i32 {
    (l.0 & 0xFFFF) as i16 as i32
}
fn hi(l: LPARAM) -> i32 {
    ((l.0 >> 16) & 0xFFFF) as i16 as i32
}

unsafe extern "system" fn bar_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            match wp.0 {
                T_POLL => {
                    with_bar(|b| b.poll());
                }
                T_IDLE => {
                    with_bar(|b| b.on_idle_timer());
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_FRAME => {
            FRAME_PENDING.store(false, Ordering::Release);
            with_bar(|b| b.on_frame());
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            let hand = with_bar(|b| b.hovering_chip()).unwrap_or(false);
            if let Ok(c) = unsafe { LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW }) } {
                unsafe { SetCursor(Some(c)) };
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            with_bar(|b| b.mouse_down(lo(lp), hi(lp)));
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some((Some(idx), ctl)) = with_bar(|b| (b.mouse_up(lo(lp), hi(lp)), b.controller)) {
                let _ = unsafe { PostMessageW(Some(hwnd(ctl)), WM_BAR_STYLE, WPARAM(idx), LPARAM(0)) };
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let mut p = POINT::default();
            let _ = unsafe { GetCursorPos(&mut p) };
            if let Some(ctl) = with_bar(|b| b.controller) {
                let _ = unsafe { PostMessageW(Some(hwnd(ctl)), WM_BAR_MENU, WPARAM(p.x as isize as usize), LPARAM(p.y as isize)) };
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}
