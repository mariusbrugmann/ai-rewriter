#![allow(unused_unsafe)]
//! Settings window, "Command" design: a search box on top, one flat list of settings below.
//! The selected row has an accent rail; arrows move, Enter edits/toggles, Ctrl+S saves.
//! The whole list is custom painted; only the search box and one inline editor are real controls.

use super::app::{WM_SAVE, WM_SETTINGS_CLOSED};
use super::sys::*;
use crate::core::{self, Client, Config};
use crate::theme::{Palette, Rgb};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Mutex;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TEST_DONE: u32 = WM_APP + 30;
const WM_KEYFWD: u32 = WM_APP + 40; // from the edit subclass: wParam = vk, lParam = flags
const ID_SEARCH: i32 = 201;
const ID_INLINE: i32 = 202;

// logical layout, px at 96 dpi
const W: f32 = 480.0;
const M: f32 = 24.0;
const SEARCH_H: f32 = 48.0;
const ROW_H: f32 = 38.0;
const FOOT_H: f32 = 112.0;

static SAVED: Mutex<Option<(Config, bool, bool)>> = Mutex::new(None);
static TEST: Mutex<Option<(u32, bool, String)>> = Mutex::new(None);

pub fn take_saved() -> Option<(Config, bool, bool)> {
    SAVED.lock().unwrap().take()
}

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Provider,
    ServerUrl,
    ApiKey,
    GetKey,
    Model,
    Pulse,
    MinChars,
    Game,
    Startup,
    Test,
    Save,
}
const ALL: [Item; 11] = [Item::Provider, Item::ServerUrl, Item::ApiKey, Item::GetKey, Item::Model, Item::Pulse, Item::MinChars, Item::Game, Item::Startup, Item::Test, Item::Save];

impl Item {
    fn label(self) -> &'static str {
        match self {
            Item::Provider => "Provider",
            Item::ServerUrl => "Server address",
            Item::ApiKey => "API key",
            Item::GetKey => "Get a key",
            Item::Model => "Model",
            Item::Pulse => "Pulse while typing",
            Item::MinChars => "Pulse after characters",
            Item::Game => "Game mode",
            Item::Startup => "Start with Windows",
            Item::Test => "Test connection",
            Item::Save => "Save and close",
        }
    }
    fn desc(self, provider_label: &str) -> String {
        match self {
            Item::Provider => format!("{provider_label}. Press enter to switch to the next provider."),
            Item::ServerUrl => "Where your local model server listens. Ollama: http://localhost:11434/v1, LM Studio: http://localhost:1234/v1.".into(),
            Item::ApiKey => "Your key for this provider. It is kept in your config file on this PC.".into(),
            Item::GetKey => "Opens the provider's key page in your browser.".into(),
            Item::Model => "Leave as is unless you know you want a different one.".into(),
            Item::Pulse => "Pulse the bar when you pause while typing.".into(),
            Item::MinChars => "Only pulse after at least this many characters (3 to 500).".into(),
            Item::Game => "Pause in fullscreen apps and borderless-windowed games. Hides the bar and frees the shortcuts.".into(),
            Item::Startup => "Start AI Rewriter when you sign in to Windows.".into(),
            Item::Test => "Sends a test sentence with the current provider, key and model.".into(),
            Item::Save => "Save everything and close.".into(),
        }
    }
    fn editable(self) -> bool {
        matches!(self, Item::ServerUrl | Item::ApiKey | Item::Model | Item::MinChars)
    }
}

struct St {
    hwnd: isize,
    controller: isize,
    base: Config,
    welcome: bool,
    provider: String,
    keys: BTreeMap<String, String>,
    models: BTreeMap<String, String>,
    pulse: bool,
    game: bool,
    startup: bool,
    min_chars: u32,
    local_url: String,
    star: Option<tiny_skia::Pixmap>,
    icons: (isize, isize),
    pal: Palette,
    scale: f32,
    font: HFONT,
    font_small: HFONT,
    font_val: HFONT,
    font_hint: HFONT,
    bg: HBRUSH,
    field: HBRUSH,
    query: String,
    sel: usize,
    editing: Option<Item>,
    mask: bool,
    result: (String, u8), // text, 0 muted / 1 ok / 2 bad
    test_no: u32,         // a result only counts for the settings it was started with
    startup_was: bool,
    mouse: (i32, i32),
}
thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}
fn with_st<R>(f: impl FnOnce(&mut St) -> R) -> Option<R> {
    ST.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn rgb(c: Rgb) -> COLORREF {
    COLORREF(c.0 as u32 | (c.1 as u32) << 8 | (c.2 as u32) << 16)
}

impl St {
    fn label(&self, it: Item) -> &'static str {
        let local = self.provider == "local";
        match it {
            Item::ApiKey if local => "API key (optional)",
            Item::GetKey if local => "Get Ollama",
            _ => it.label(),
        }
    }

    fn value(&self, it: Item) -> String {
        let on = |b: bool| if b { "on" } else { "off" }.to_string();
        match it {
            Item::Provider => self.provider.clone(),
            Item::ServerUrl => self.local_url.clone(),
            Item::ApiKey => {
                let k = self.keys.get(&self.provider).cloned().unwrap_or_default();
                if k.is_empty() {
                    if self.provider == "local" { "none".into() } else { "not set".into() }
                } else {
                    let tail: String = k.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
                    format!("\u{2022}\u{2022}\u{2022}\u{2022}{tail}")
                }
            }
            Item::GetKey => "open".into(),
            Item::Model => self.models.get(&self.provider).cloned().unwrap_or_default(),
            Item::Pulse => on(self.pulse),
            Item::MinChars => self.min_chars.to_string(),
            Item::Game => on(self.game),
            Item::Startup => on(self.startup),
            Item::Test => "ctrl+t".into(),
            Item::Save => "ctrl+s".into(),
        }
    }

    fn visible(&self) -> Vec<Item> {
        let q = self.query.trim().to_lowercase();
        ALL.iter()
            .copied()
            .filter(|it| *it != Item::ServerUrl || self.provider == "local")
            .filter(|it| q.is_empty() || self.label(*it).to_lowercase().contains(&q) || self.value(*it).to_lowercase().contains(&q))
            .collect()
    }

    fn selected(&self) -> Option<Item> {
        self.visible().get(self.sel).copied()
    }

    fn banner_h(&self) -> f32 {
        if self.welcome { 54.0 } else { 0.0 }
    }
    fn rows_top(&self) -> f32 {
        self.banner_h() + SEARCH_H
    }
    fn client_h(&self) -> f32 {
        self.rows_top() + ROW_H * ALL.len() as f32 + FOOT_H
    }

    fn clear_result(&mut self) {
        self.result = (String::new(), 0);
        self.test_no += 1;
    }

    fn make_fonts(&mut self) {
        let s = self.scale;
        unsafe {
            for f in [self.font, self.font_small, self.font_val, self.font_hint] {
                let _ = DeleteObject(f.into());
            }
        }
        self.font = mkfont(w!("Segoe UI"), (14.0 * s) as i32, 400);
        self.font_small = mkfont(w!("Segoe UI"), (12.0 * s) as i32, 400);
        self.font_val = mkfont(w!("Consolas"), (13.0 * s) as i32, 400);
        self.font_hint = mkfont(w!("Consolas"), (11.0 * s) as i32, 400);
        self.star = Some(crate::logo::render((18.0 * s) as u32, self.pal.accent));
    }

    fn rebuild_brushes(&mut self) {
        unsafe {
            let _ = DeleteObject(self.bg.into());
            let _ = DeleteObject(self.field.into());
            self.bg = CreateSolidBrush(rgb(self.pal.bg));
            self.field = CreateSolidBrush(rgb(self.pal.surface_alt));
        }
    }

    /// Dark title bar + dark-mode control visuals when the apps theme is dark.
    fn apply_window_theme(&self) {
        let dark = self.pal.dark;
        unsafe {
            let v: i32 = dark as i32;
            let _ = DwmSetWindowAttribute(hwnd(self.hwnd), DWMWA_USE_IMMERSIVE_DARK_MODE, &v as *const i32 as *const _, 4);
            let theme = if dark { w!("DarkMode_Explorer") } else { w!("Explorer") };
            let _ = EnumChildWindows(Some(hwnd(self.hwnd)), Some(set_theme_cb), LPARAM(theme.0 as isize));
        }
    }
}

unsafe extern "system" fn set_theme_cb(h: HWND, lp: LPARAM) -> windows::core::BOOL {
    unsafe {
        let _ = SetWindowTheme(h, PCWSTR(lp.0 as *const u16), PCWSTR::null());
    }
    windows::core::BOOL(1)
}

pub fn focus(h: isize) {
    unsafe {
        let _ = ShowWindow(hwnd(h), SW_RESTORE);
        let _ = SetForegroundWindow(hwnd(h));
    }
}

/// The window uses the *apps* theme (light/dark), the bar uses the taskbar's.
fn apps_palette(p: &Palette) -> Palette {
    let dark = super::accent::apps_are_dark();
    if dark == p.dark { *p } else { crate::theme::palette(p.accent_raw, dark) }
}

pub fn retheme(h: isize, p: &Palette) {
    let pal = apps_palette(p);
    if with_st(|s| s.pal == pal).unwrap_or(true) {
        return;
    }
    with_st(|s| {
        s.pal = pal;
        s.star = Some(crate::logo::render((18.0 * s.scale) as u32, pal.accent));
        s.rebuild_brushes();
        s.apply_window_theme();
    });
    set_icons(h);
    unsafe {
        let _ = RedrawWindow(Some(hwnd(h)), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW);
    }
}

fn set_icons(h: isize) {
    let Some((s, accent)) = with_st(|s| (s.scale, s.pal.accent_raw)) else { return };
    let small = make_icon((16.0 * s).round() as u32, accent);
    let big = make_icon((32.0 * s).round() as u32, accent);
    send(hwnd(h), WM_SETICON, 0, small.0 as isize);
    send(hwnd(h), WM_SETICON, 1, big.0 as isize);
    if let Some(old) = with_st(|s| std::mem::replace(&mut s.icons, (small.0 as isize, big.0 as isize))) {
        unsafe {
            let _ = DestroyIcon(HICON(old.0 as *mut _));
            let _ = DestroyIcon(HICON(old.1 as *mut _));
        }
    }
}

/// Moved to a monitor with another scale: lay everything out again at that size.
fn rescale(h: HWND, dpi: u32, to: RECT) {
    if with_st(|s| s.editing.is_some()).unwrap_or(false) {
        end_edit(true);
    }
    let Some((s, top, font)) = with_st(|st| {
        st.scale = dpi as f32 / 96.0;
        st.make_fonts();
        (st.scale, st.banner_h(), st.font_val)
    }) else {
        return;
    };
    let px = |v: f32| (v * s) as i32;
    unsafe {
        let search = ctrl(ID_SEARCH);
        for e in [search, ctrl(ID_INLINE)] {
            send(e, WM_SETFONT, font.0 as usize, 1);
        }
        let _ = SetWindowPos(search, None, px(M + 20.0), px(top + 14.0), px(W - 2.0 * M - 20.0), px(20.0), SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = SetWindowPos(h, None, to.left, to.top, to.right - to.left, to.bottom - to.top, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    set_icons(h.0 as isize);
    repaint();
}

fn mkfont(face: PCWSTR, height_px: i32, weight: i32) -> HFONT {
    unsafe { CreateFontW(-height_px, 0, 0, 0, weight, 0, 0, 0, FONT_CHARSET(1), FONT_OUTPUT_PRECISION(0), FONT_CLIP_PRECISION(0), CLEARTYPE_QUALITY, 0, face) }
}

fn send(h: HWND, msg: u32, w: usize, l: isize) -> LRESULT {
    unsafe { SendMessageW(h, msg, Some(WPARAM(w)), Some(LPARAM(l))) }
}

pub fn open(cfg: &Config, welcome: bool, controller: isize, pal: &Palette) -> Option<isize> {
    let pal = apps_palette(pal);
    unsafe {
        let hinst = HINSTANCE(GetModuleHandleW(None).ok()?.0);
        let class = w!("AIRewriterSettings");
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hinst, lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW).ok()?, ..Default::default() };
        RegisterClassW(&wc);
        // Create it on the monitor it will be shown on, so its scale is right from the start.
        let mut cur = POINT::default();
        let _ = GetCursorPos(&mut cur);
        let (work, _) = work_area_at(cur);
        let h = CreateWindowExW(
            WS_EX_TOPMOST, class, w!("AI Rewriter - Settings"),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
            work.left, work.top, 500, 600, None, None, Some(hinst), None,
        ).ok()?;
        let dpi = GetDpiForWindow(h).max(96);
        let s = dpi as f32 / 96.0;
        let provider = if core::provider(&cfg.provider).is_some() { cfg.provider.clone() } else { "gemini".to_string() };
        let mut st = St {
            hwnd: h.0 as isize,
            controller,
            base: cfg.clone(),
            welcome,
            provider,
            keys: cfg.api_keys.clone(),
            models: cfg.models.clone(),
            pulse: cfg.reminder_enabled,
            game: cfg.pause_in_fullscreen,
            startup: get_startup(),
            min_chars: cfg.min_chars,
            local_url: cfg.local_url.clone(),
            star: None,
            icons: (0, 0),
            pal,
            scale: s,
            font: HFONT::default(),
            font_small: HFONT::default(),
            font_val: HFONT::default(),
            font_hint: HFONT::default(),
            bg: CreateSolidBrush(rgb(pal.bg)),
            field: CreateSolidBrush(rgb(pal.surface_alt)),
            query: String::new(),
            sel: if welcome { 1 } else { 0 },
            editing: None,
            mask: true,
            result: (String::new(), 0),
            test_no: 0,
            startup_was: get_startup(),
            mouse: (i32::MIN, 0),
        };
        st.make_fonts();
        let (font_val, client_h) = (st.font_val, st.client_h());
        ST.with(|x| *x.borrow_mut() = Some(st));

        // search box (always focused, like a command palette) and the inline value editor
        let top = with_st(|s| s.banner_h()).unwrap_or(0.0);
        let search = child(h, w!("EDIT"), "", 0x0080, ID_SEARCH, M + 20.0, top + 14.0, W - 2.0 * M - 20.0, 20.0, s, font_val);
        let cue = wide("search settings...");
        send(search, 0x1501, 1, cue.as_ptr() as isize);
        let inline = child(h, w!("EDIT"), "", 0x0080, ID_INLINE, 0.0, 0.0, 10.0, 10.0, s, font_val);
        let _ = ShowWindow(inline, SW_HIDE);
        for e in [search, inline] {
            let _ = SetWindowSubclass(e, Some(edit_sub), 1, if e == search { 0 } else { 1 });
            send(e, 0xD3 /* EM_SETMARGINS */, 3, 0);
        }

        // size the window so the client area is exactly what we laid out
        let mut r = RECT { left: 0, top: 0, right: (W * s) as i32, bottom: (client_h * s) as i32 };
        let _ = AdjustWindowRectExForDpi(&mut r, WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, false, WS_EX_TOPMOST, dpi);
        let (ww, wh) = (r.right - r.left, r.bottom - r.top);
        let (x, y) = (work.left + ((work.right - work.left) - ww) / 2, work.top + (((work.bottom - work.top) - wh) / 2).max(0));
        let _ = SetWindowPos(h, None, x, y, ww, wh, SWP_NOZORDER | SWP_NOACTIVATE);
        set_icons(h.0 as isize);
        with_st(|s| s.apply_window_theme());
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
        let _ = SetFocus(Some(search));
        Some(h.0 as isize)
    }
}

fn child(parent: HWND, class: PCWSTR, text: &str, style: u32, id: i32, x: f32, y: f32, wd: f32, ht: f32, s: f32, font: HFONT) -> HWND {
    let t = wide(text);
    unsafe {
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0), class, PCWSTR(t.as_ptr()), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
            (x * s) as i32, (y * s) as i32, (wd * s) as i32, (ht * s) as i32,
            Some(parent), Some(HMENU(id as usize as *mut _)), GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0)), None,
        )
        .unwrap_or_default();
        send(h, WM_SETFONT, font.0 as usize, 1);
        h
    }
}

fn ctrl(id: i32) -> HWND {
    let h = with_st(|s| s.hwnd).unwrap_or(0);
    unsafe { GetDlgItem(Some(hwnd(h)), id).unwrap_or_default() }
}
fn get_text(id: i32) -> String {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetWindowTextW(ctrl(id), &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}
fn set_text(id: i32, t: &str) {
    unsafe {
        let _ = SetWindowTextW(ctrl(id), PCWSTR(wide(t).as_ptr()));
    }
}
fn repaint() {
    let Some(h) = with_st(|s| s.hwnd) else { return }; // window 0 would mean the whole desktop
    unsafe {
        let _ = InvalidateRect(Some(hwnd(h)), None, false);
    }
}

// ── keyboard: both edit boxes forward the keys the list cares about ──

unsafe extern "system" fn edit_sub(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, kind: usize) -> LRESULT {
    unsafe {
        let ctrl_down = GetKeyState(0x11) < 0 && GetKeyState(0x12) >= 0; // AltGr also says Ctrl
        let shift_down = GetKeyState(0x10) < 0;
        match msg {
            WM_GETDLGCODE => return LRESULT(0x0004 | 0x0008 | 0x0080), // WANTALLKEYS | HASSETSEL | WANTCHARS
            WM_KEYDOWN => {
                let vk = wp.0 as u32;
                let wanted = match (kind, vk) {
                    (0, 0x26 | 0x28 | 0x0D | 0x1B | 0x09) => true,
                    (1, 0x0D | 0x1B | 0x09) => true,
                    (_, 0x53) | (0, 0x54) | (1, 0x48) => ctrl_down,
                    _ => false,
                };
                let held = lp.0 & (1 << 30) != 0;
                if wanted && held && matches!(vk, 0x0D | 0x53 | 0x54) {
                    return LRESULT(0); // holding the key down is one press
                }
                if wanted {
                    let flags = (ctrl_down as isize) | (shift_down as isize) << 1 | (kind as isize) << 8;
                    if let Ok(p) = GetParent(h) {
                        let _ = PostMessageW(Some(p), WM_KEYFWD, WPARAM(vk as usize), LPARAM(flags));
                    }
                    return LRESULT(0);
                }
            }
            WM_CHAR => {
                let c = wp.0 as u32;
                if matches!(c, 0x0D | 0x1B | 0x09 | 0x13 | 0x14) || (c == 0x08 && ctrl_down) {
                    return LRESULT(0); // no beep, no stray character
                }
            }
            _ => {}
        }
        DefSubclassProc(h, msg, wp, lp)
    }
}

// ── actions ──

fn move_sel(delta: i32) {
    with_st(|s| {
        let n = s.visible().len() as i32;
        if n > 0 {
            s.sel = ((s.sel as i32 + delta).rem_euclid(n)) as usize;
        }
    });
    repaint();
}

fn clamp_sel() {
    with_st(|s| {
        let n = s.visible().len();
        if s.sel >= n {
            s.sel = n.saturating_sub(1);
        }
    });
}

fn activate() {
    let Some(it) = with_st(|s| s.selected()).flatten() else { return };
    let filtered = with_st(|s| !s.query.trim().is_empty()).unwrap_or(false);
    match it {
        Item::Provider => {
            with_st(|s| {
                let i = core::PROVIDERS.iter().position(|p| p.id == s.provider).unwrap_or(0);
                s.provider = core::PROVIDERS[(i + 1) % core::PROVIDERS.len()].id.to_string();
                s.clear_result();
            });
        }
        Item::ServerUrl | Item::ApiKey | Item::Model | Item::MinChars => begin_edit(it),
        Item::GetKey => {
            if let Some(url) = with_st(|s| core::provider(&s.provider).map(|p| p.key_url)).flatten() {
                open_url(url);
            }
        }
        Item::Pulse => {
            with_st(|s| s.pulse = !s.pulse);
        }
        Item::Game => {
            with_st(|s| s.game = !s.game);
        }
        Item::Startup => {
            with_st(|s| s.startup = !s.startup);
        }
        Item::Test => test_connection(),
        Item::Save => return save(),
    }
    if filtered {
        keep_selected(it);
    }
    repaint();
}

/// Changing a value can change what a search matches. Stay on the row that was used.
fn keep_selected(it: Item) {
    if with_st(|s| !s.visible().contains(&it)).unwrap_or(false) {
        set_text(ID_SEARCH, "");
    }
    with_st(|s| {
        if let Some(i) = s.visible().iter().position(|x| *x == it) {
            s.sel = i;
        }
    });
    clamp_sel();
}

fn begin_edit(it: Item) {
    if !it.editable() {
        return;
    }
    let Some((text, mask, rect, s)) = with_st(|st| {
        let idx = st.visible().iter().position(|x| *x == it).unwrap_or(0);
        st.sel = idx;
        st.editing = Some(it);
        let text = match it {
            Item::ServerUrl => st.local_url.clone(),
            Item::ApiKey => st.keys.get(&st.provider).cloned().unwrap_or_default(),
            Item::Model => st.models.get(&st.provider).cloned().unwrap_or_default(),
            _ => st.min_chars.to_string(),
        };
        let y = st.rows_top() + ROW_H * idx as f32;
        (text, st.mask && it == Item::ApiKey, (W - M - 240.0, y + 9.0, 240.0, 22.0), st.scale)
    }) else {
        return;
    };
    let e = ctrl(ID_INLINE);
    unsafe {
        send(e, 0xCC /* EM_SETPASSWORDCHAR */, if mask { 0x2022 } else { 0 }, 0);
        let style = GetWindowLongW(e, GWL_STYLE) as u32;
        let num = if it == Item::MinChars { style | 0x2000 } else { style & !0x2000 };
        SetWindowLongW(e, GWL_STYLE, num as i32);
        let _ = SetWindowPos(e, None, ((rect.0 + 6.0) * s) as i32, (rect.1 * s) as i32 + (2.0 * s) as i32, ((rect.2 - 12.0) * s) as i32, (18.0 * s) as i32, SWP_NOZORDER | SWP_SHOWWINDOW);
    }
    set_text(ID_INLINE, &text);
    unsafe {
        send(e, 0xB1 /* EM_SETSEL */, 0, -1);
        let _ = SetFocus(Some(e));
    }
    repaint();
}

fn end_edit(commit: bool) {
    let Some(it) = with_st(|s| s.editing).flatten() else { return };
    let text = get_text(ID_INLINE).trim().to_string();
    with_st(|s| {
        if commit {
            let p = s.provider.clone();
            match it {
                Item::ServerUrl => {
                    s.local_url = if text.is_empty() { core::DEFAULT_LOCAL_URL.to_string() } else { text.clone() };
                }
                Item::ApiKey => {
                    s.keys.insert(p, text.clone());
                }
                Item::Model => {
                    s.models.insert(p, text.clone());
                }
                Item::MinChars => {
                    if let Ok(n) = text.parse::<i64>() {
                        s.min_chars = n.clamp(3, 500) as u32;
                    }
                }
                _ => {}
            }
            s.clear_result();
        }
        s.editing = None;
    });
    keep_selected(it);
    unsafe {
        let _ = ShowWindow(ctrl(ID_INLINE), SW_HIDE);
        let _ = SetFocus(Some(ctrl(ID_SEARCH)));
    }
    repaint();
}

fn build_cfg() -> Config {
    if with_st(|s| s.editing.is_some()).unwrap_or(false) {
        end_edit(true);
    }
    with_st(|s| {
        let mut cfg = s.base.clone();
        cfg.provider = s.provider.clone();
        cfg.api_keys = s.keys.iter().map(|(p, k)| (p.clone(), k.trim().to_string())).collect();
        cfg.models = s
            .models
            .iter()
            .map(|(p, m)| (p.clone(), if m.trim().is_empty() { core::provider(p).map(|x| x.model.to_string()).unwrap_or_default() } else { m.trim().to_string() }))
            .collect();
        cfg.local_url = s.local_url.trim().to_string();
        cfg.reminder_enabled = s.pulse;
        cfg.pause_in_fullscreen = s.game;
        cfg.min_chars = s.min_chars.clamp(3, 500);
        cfg
    })
    .unwrap_or_default()
}

fn test_connection() {
    let cfg = build_cfg();
    let (me, no) = with_st(|s| {
        s.clear_result();
        s.result = ("Testing...".into(), 0);
        (s.hwnd, s.test_no)
    })
    .unwrap_or((0, 0));
    std::thread::spawn(move || {
        let r = match Client::new().rewrite("this are a test sentense", "fix", &cfg) {
            Ok(t) => (no, true, t),
            Err(e) => (no, false, e.message),
        };
        *TEST.lock().unwrap() = Some(r);
        unsafe {
            let _ = PostMessageW(Some(hwnd(me)), WM_TEST_DONE, WPARAM(0), LPARAM(0));
        }
    });
}

fn save() {
    let cfg = build_cfg();
    let (ctl, welcome, startup, h) = with_st(|s| (s.controller, s.welcome, s.startup, s.hwnd)).unwrap_or((0, false, false, 0));
    *SAVED.lock().unwrap() = Some((cfg, startup, welcome));
    unsafe {
        let _ = PostMessageW(Some(hwnd(ctl)), WM_SAVE, WPARAM(0), LPARAM(0));
        let _ = DestroyWindow(hwnd(h));
    }
}

/// Esc or the X: don't lose changes (a pasted key, say) without asking.
fn close(h: HWND) {
    let cfg = build_cfg();
    let dirty = with_st(|s| cfg != s.base || s.startup != s.startup_was).unwrap_or(false);
    if dirty {
        let r = unsafe { MessageBoxW(Some(h), w!("Save your changes?"), w!("AI Rewriter"), MB_YESNOCANCEL | MB_ICONQUESTION | MB_TOPMOST) };
        match r {
            IDYES => return save(),
            IDNO => {}
            _ => return,
        }
    }
    unsafe {
        let _ = DestroyWindow(h);
    }
}

// ── painting ──

fn text(hdc: HDC, s: &str, r: RECT, font: HFONT, color: Rgb, fmt: DRAW_TEXT_FORMAT) {
    unsafe {
        let old = SelectObject(hdc, font.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, rgb(color));
        let mut t: Vec<u16> = s.encode_utf16().collect();
        let mut r = r;
        DrawTextW(hdc, &mut t, &mut r, fmt);
        SelectObject(hdc, old);
    }
}

fn fill(hdc: HDC, r: RECT, c: Rgb) {
    unsafe {
        let b = CreateSolidBrush(rgb(c));
        FillRect(hdc, &r, b);
        let _ = DeleteObject(b.into());
    }
}

fn draw_pixmap(hdc: HDC, x: i32, y: i32, pm: &tiny_skia::Pixmap) {
    unsafe {
        let mem = CreateCompatibleDC(Some(hdc));
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: pm.width() as i32, biHeight: -(pm.height() as i32), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        if let Ok(bmp) = CreateDIBSection(Some(mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(mem, bmp.into());
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, pm.data().len());
            for (d, sp) in dst.chunks_exact_mut(4).zip(pm.data().chunks_exact(4)) {
                d.copy_from_slice(&[sp[2], sp[1], sp[0], sp[3]]);
            }
            let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = AlphaBlend(hdc, x, y, pm.width() as i32, pm.height() as i32, mem, 0, 0, pm.width() as i32, pm.height() as i32, bf);
            SelectObject(mem, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(mem);
    }
}

fn make_icon(size: u32, accent: Rgb) -> HICON {
    let pm = crate::logo::render(size, accent);
    let mut xor = Vec::with_capacity((size * size * 4) as usize);
    for px in pm.pixels() {
        let c = px.demultiply();
        xor.extend_from_slice(&[c.blue(), c.green(), c.red(), c.alpha()]);
    }
    let and = vec![0u8; (size.div_ceil(16) * 2 * size) as usize]; // rows are padded to 16 bits
    unsafe {
        let hinst = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        CreateIcon(Some(hinst), size as i32, size as i32, 1, 32, and.as_ptr(), xor.as_ptr()).unwrap_or_default()
    }
}

fn paint(h: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let wdc = BeginPaint(h, &mut ps);
        let mut cr = RECT::default();
        let _ = GetClientRect(h, &mut cr);
        let (cw, ch) = (cr.right, cr.bottom);
        let dc = CreateCompatibleDC(Some(wdc));
        let bmp = CreateCompatibleBitmap(wdc, cw, ch);
        let old_bmp = SelectObject(dc, bmp.into());
        with_st(|s| {
            let sc = s.scale;
            let px = |v: f32| (v * sc) as i32;
            let hair = s.pal.bg.mix(s.pal.text, 0.14);
            let line = (sc.round() as i32).max(1);
            fill(dc, cr, s.pal.bg);
            let hline = |y: i32| fill(dc, RECT { left: px(M), top: y, right: cw - px(M), bottom: y + line }, hair);

            // welcome banner
            let bh = s.banner_h();
            if s.welcome {
                text(
                    dc,
                    "Pick an AI provider and paste an API key to get started. Google Gemini has a free tier, so it's a good place to begin.",
                    RECT { left: px(M), top: px(8.0), right: cw - px(M), bottom: px(bh - 4.0) },
                    s.font_small, s.pal.muted, DT_WORDBREAK | DT_VCENTER,
                );
                hline(px(bh) - line);
            }
            // search bar prompt
            text(dc, "\u{203a}", RECT { left: px(M), top: px(bh), right: px(M + 18.0), bottom: px(bh + SEARCH_H) }, s.font_val, s.pal.accent, DT_SINGLELINE | DT_VCENTER);
            hline(px(bh + SEARCH_H) - line);

            // rows
            let vis = s.visible();
            let top = s.rows_top();
            for (i, it) in vis.iter().enumerate() {
                let y0 = px(top + ROW_H * i as f32);
                let row = RECT { left: 0, top: y0, right: cw, bottom: px(top + ROW_H * (i + 1) as f32) };
                let selected = i == s.sel;
                if selected {
                    fill(dc, row, s.pal.bg.mix(s.pal.text, 0.07));
                    if let Some(star) = &s.star {
                        draw_pixmap(dc, px(M - 4.0), row.top + (row.bottom - row.top - star.height() as i32) / 2, star);
                    }
                }
                let lab_col = if *it == Item::Save { s.pal.accent } else { s.pal.text };
                text(dc, s.label(*it), RECT { left: px(M + 24.0), top: row.top, right: px(W / 2.0), bottom: row.bottom }, s.font, lab_col, DT_SINGLELINE | DT_VCENTER);
                if s.editing == Some(*it) {
                    // field box around the inline editor
                    let box_r = RECT { left: px(W - M - 240.0), top: row.top + px(7.0), right: px(W - M), bottom: row.top + px(33.0) };
                    fill(dc, box_r, s.pal.accent);
                    fill(dc, RECT { left: box_r.left + line, top: box_r.top + line, right: box_r.right - line, bottom: box_r.bottom - line }, s.pal.surface_alt);
                } else {
                    let v = s.value(*it);
                    let col = if selected { s.pal.accent } else { s.pal.muted };
                    text(dc, &v, RECT { left: px(W / 2.0 - 60.0), top: row.top, right: px(W - M), bottom: row.bottom }, s.font_val, col, DT_SINGLELINE | DT_VCENTER | DT_RIGHT | DT_END_ELLIPSIS);
                }
            }

            // footer
            let fy = px(top + ROW_H * ALL.len() as f32);
            hline(fy);
            let sel_it = s.selected();
            let plabel = core::provider(&s.provider).map(|p| p.label).unwrap_or("");
            if let Some(it) = sel_it {
                text(dc, &it.desc(plabel), RECT { left: px(M), top: fy + px(8.0), right: cw - px(M), bottom: fy + px(44.0) }, s.font_small, s.pal.muted, DT_WORDBREAK);
            }
            if !s.result.0.is_empty() {
                let c = match s.result.1 { 1 => s.pal.ok, 2 => s.pal.bad, _ => s.pal.muted };
                let msg = if s.result.1 == 1 { format!("Works! Test result: {}", s.result.0) } else { s.result.0.clone() };
                text(dc, &msg, RECT { left: px(M), top: fy + px(46.0), right: cw - px(M), bottom: fy + px(64.0) }, s.font_small, c, DT_SINGLELINE | DT_END_ELLIPSIS);
            }
            let hints = if s.editing.is_some() {
                if s.editing == Some(Item::ApiKey) { "enter done  \u{b7}  esc cancel  \u{b7}  ctrl+h show/hide" } else { "enter done  \u{b7}  esc cancel" }
            } else {
                "\u{2191}\u{2193} move  \u{b7}  enter edit  \u{b7}  ctrl+s save  \u{b7}  esc close"
            };
            text(dc, hints, RECT { left: px(M), top: fy + px(70.0), right: cw - px(M), bottom: fy + px(86.0) }, s.font_hint, s.pal.accent, DT_SINGLELINE);
            let keys = format!("{} repeat last rewrite  \u{b7}  {} open bar", s.base.hotkey_rewrite, s.base.hotkey_show);
            text(dc, &keys, RECT { left: px(M), top: fy + px(88.0), right: cw - px(M), bottom: fy + px(104.0) }, s.font_hint, s.pal.muted, DT_SINGLELINE);
        });
        let _ = BitBlt(wdc, 0, 0, cw, ch, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, old_bmp);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        let _ = EndPaint(h, &ps);
    }
}

fn lo(w: WPARAM) -> i32 {
    (w.0 & 0xFFFF) as i32
}
fn hi(w: WPARAM) -> i32 {
    ((w.0 >> 16) & 0xFFFF) as i32
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            paint(h);
            LRESULT(0)
        }
        WM_SETFOCUS => {
            let editing = with_st(|s| s.editing.is_some()).unwrap_or(false);
            unsafe {
                let _ = SetFocus(Some(ctrl(if editing { ID_INLINE } else { ID_SEARCH })));
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as f32);
            let changed = with_st(|s| {
                // Windows also reports a mouse that hasn't moved: that mustn't take the selection
                if std::mem::replace(&mut s.mouse, (x, y as i32)) == (x, y as i32) || s.editing.is_some() {
                    return false;
                }
                let rel = y / s.scale - s.rows_top();
                if rel < 0.0 {
                    return false;
                }
                let i = (rel / ROW_H) as usize;
                if i < s.visible().len() && i != s.sel {
                    s.sel = i;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if changed {
                repaint();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
            let hit = with_st(|s| {
                let rel = y / s.scale - s.rows_top();
                if rel < 0.0 {
                    return None;
                }
                let i = (rel / ROW_H) as usize;
                s.visible().get(i).map(|it| (i, *it))
            })
            .flatten();
            if let Some((i, it)) = hit {
                if with_st(|s| s.editing.is_some()).unwrap_or(false) {
                    end_edit(true);
                }
                with_st(|s| s.sel = s.visible().iter().position(|x| *x == it).unwrap_or(i));
                activate();
            }
            LRESULT(0)
        }
        WM_KEYFWD => {
            let (vk, flags) = (wp.0 as u32, lp.0 as isize);
            let (ctrl_down, shift, kind) = (flags & 1 != 0, flags & 2 != 0, (flags >> 8) & 0xFF);
            if kind == 1 {
                match vk {
                    0x0D | 0x09 => end_edit(true),
                    0x1B => end_edit(false),
                    0x48 if ctrl_down && with_st(|s| s.editing) == Some(Some(Item::ApiKey)) => {
                        let on = with_st(|s| {
                            s.mask = !s.mask;
                            s.mask
                        })
                        .unwrap_or(true);
                        unsafe { send(ctrl(ID_INLINE), 0xCC, if on { 0x2022 } else { 0 }, 0) };
                        unsafe { let _ = InvalidateRect(Some(ctrl(ID_INLINE)), None, true); }
                    }
                    0x53 if ctrl_down => save(),
                    _ => {}
                }
            } else {
                match vk {
                    0x26 => move_sel(-1),
                    0x28 => move_sel(1),
                    0x09 => move_sel(if shift { -1 } else { 1 }),
                    0x0D => activate(),
                    0x1B => {
                        if get_text(ID_SEARCH).is_empty() {
                            close(h);
                        } else {
                            set_text(ID_SEARCH, "");
                        }
                    }
                    0x53 if ctrl_down => save(),
                    0x54 if ctrl_down => {
                        test_connection();
                        repaint();
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let ctl = HWND(lp.0 as *mut _);
            let hdc = HDC(wp.0 as *mut _);
            let inline = unsafe { GetDlgCtrlID(ctl) } == ID_INLINE;
            let r = with_st(|s| {
                let (bk, br) = if inline { (s.pal.surface_alt, s.field) } else { (s.pal.bg, s.bg) };
                unsafe {
                    SetTextColor(hdc, rgb(s.pal.text));
                    SetBkColor(hdc, rgb(bk));
                }
                br.0 as isize
            });
            LRESULT(r.unwrap_or(0))
        }
        WM_COMMAND => {
            // clicking the search box finishes an open edit instead of forgetting it
            if lo(wp) == ID_SEARCH && hi(wp) as u32 == 0x0100 /* EN_SETFOCUS */ && with_st(|s| s.editing.is_some()).unwrap_or(false) {
                end_edit(true);
            }
            if lo(wp) == ID_SEARCH && hi(wp) as u32 == 0x0300 /* EN_CHANGE */ {
                let q = get_text(ID_SEARCH);
                with_st(|s| {
                    s.query = q;
                    s.sel = 0;
                });
                clamp_sel();
                repaint();
            }
            LRESULT(0)
        }
        WM_TEST_DONE => {
            if let Some((no, ok, m)) = TEST.lock().unwrap().take() {
                with_st(|s| {
                    if no == s.test_no {
                        s.result = (m, if ok { 1 } else { 2 });
                    }
                });
                repaint();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            close(h);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            rescale(h, (wp.0 & 0xFFFF) as u32, unsafe { *(lp.0 as *const RECT) });
            LRESULT(0)
        }
        WM_DESTROY => {
            let ctl = with_st(|s| {
                unsafe {
                    let _ = DeleteObject(s.bg.into());
                    let _ = DeleteObject(s.field.into());
                    let _ = DeleteObject(s.font.into());
                    let _ = DeleteObject(s.font_small.into());
                    let _ = DeleteObject(s.font_val.into());
                    let _ = DeleteObject(s.font_hint.into());
                    let _ = DestroyIcon(HICON(s.icons.0 as *mut _));
                    let _ = DestroyIcon(HICON(s.icons.1 as *mut _));
                }
                s.controller
            });
            ST.with(|x| *x.borrow_mut() = None);
            if let Some(c) = ctl {
                unsafe { let _ = PostMessageW(Some(hwnd(c)), WM_SETTINGS_CLOSED, WPARAM(0), LPARAM(0)); }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}
