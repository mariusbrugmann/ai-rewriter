//! The controller: tray icon, hotkeys, typing watcher, rewrite worker, game mode.
//! Port of `main.py`'s `App`.

use super::accent;
use super::bar::{self, with_bar, WM_BAR_MENU, WM_BAR_STYLE};
use super::settings;
use super::sys::*;
use crate::core::{self, Client, Config, RewriteError};
use crate::logic::*;
use crate::render::{Fonts, Mode, Painter};
use crate::theme::{self, Palette, Rgb};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_WAKE: u32 = WM_APP + 10;
const WM_TRAY: u32 = WM_APP + 11;
pub const WM_SAVE: u32 = WM_APP + 12;
pub const WM_SETTINGS_CLOSED: u32 = WM_APP + 13;
const T_TICK: usize = 100;
const ID_SETTINGS: usize = 1;
const ID_PAUSE: usize = 2;
const ID_QUIT: usize = 3;

pub fn mono() -> f64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_secs_f64()
}

// ── worker → UI events ──

#[allow(dead_code)]
enum UiEvent {
    Busy,
    Done,
    Error(String),
    Notify(String),
    OpenSettings,
}
static EVENTS: Mutex<Vec<UiEvent>> = Mutex::new(Vec::new());
static CONTROLLER: AtomicIsize = AtomicIsize::new(0);

fn push(ev: UiEvent) {
    EVENTS.lock().unwrap().push(ev);
    let c = CONTROLLER.load(Ordering::Relaxed);
    if c != 0 {
        unsafe {
            let _ = PostMessageW(Some(hwnd(c)), WM_WAKE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Data the worker thread needs; shared with the UI thread.
struct Shared {
    busy: AtomicBool,
    target: AtomicIsize,
    watch: Mutex<TypingWatch>,
    poller_on: AtomicBool,
    quit: AtomicBool,
}

struct App {
    cfg: Config,
    client: Arc<Client>,
    shared: Arc<Shared>,
    paused: bool,
    last_style: String,
    game_mode: bool,
    warned_hotkeys: bool,
    registered: Vec<i32>,
    items: Vec<(i32, String, u32, u32, bool)>, // id, name, mods, vk, is_rewrite
    failed: Vec<String>,
    settings: Option<isize>,
    palette: Palette,
    tray_icon: HICON,
    controller: isize,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

pub fn current_palette() -> Palette {
    theme::palette(accent::accent().unwrap_or(theme::DEFAULT_ACCENT), accent::system_is_dark())
}

fn tray_icon_for(p: &Palette) -> HICON {
    let pm = crate::logo::render(32, p.accent_raw);
    let mut xor = Vec::with_capacity(32 * 32 * 4);
    for px in pm.pixels() {
        let c = px.demultiply();
        xor.extend_from_slice(&[c.blue(), c.green(), c.red(), c.alpha()]);
    }
    let and = vec![0u8; 32 * 32 / 8];
    unsafe {
        let hinst = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        CreateIcon(Some(hinst), 32, 32, 1, 32, and.as_ptr(), xor.as_ptr()).unwrap_or_default()
    }
}

// ── entry ──

pub fn run() -> i32 {
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_SINGLETHREADED};
    use windows::Win32::UI::HiDpi::*;
    std::panic::set_hook(Box::new(|i| core::log(&format!("panic: {i}"))));
    let Some(_lock) = single_instance() else { return 0 };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = RoInitialize(RO_INIT_SINGLETHREADED);
    }

    let cfg = core::load_config();
    let palette = current_palette();
    let Some(fonts) = Fonts::load_system() else {
        core::log("fatal: no usable font found");
        return 1;
    };
    let styles: Vec<(&str, &str)> = core::STYLES.iter().map(|s| (s.id, s.label)).collect();
    let painter = Painter::new(fonts, &styles, "rewrite");

    unsafe {
        let hinst = HINSTANCE(GetModuleHandleW(None).unwrap().0);
        let class = w!("AIRewriterController");
        let wc = WNDCLASSW { lpfnWndProc: Some(ctl_proc), hInstance: hinst, lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        // A hidden top-level window (not message-only) so it receives broadcasts such as
        // "TaskbarCreated" and system colour changes.
        let ctl = CreateWindowExW(WS_EX_TOOLWINDOW, class, w!("AI Rewriter"), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinst), None).unwrap();
        let c = ctl.0 as isize;
        CONTROLLER.store(c, Ordering::Relaxed);

        let bar_hwnd = bar::create(painter, palette, c).unwrap();
        let shared = Arc::new(Shared {
            busy: AtomicBool::new(false),
            target: AtomicIsize::new(0),
            watch: Mutex::new(TypingWatch::default()),
            poller_on: AtomicBool::new(true),
            quit: AtomicBool::new(false),
        });
        let mut app = App {
            cfg,
            client: Arc::new(Client::new()),
            shared: shared.clone(),
            paused: false,
            last_style: "rewrite".into(),
            game_mode: false,
            warned_hotkeys: false,
            registered: vec![],
            items: vec![],
            failed: vec![],
            settings: None,
            palette,
            tray_icon: tray_icon_for(&palette),
            controller: c,
        };
        app.load_hotkeys();
        let first_run_needs_settings = !app.cfg.has_key();
        let first_run = !app.cfg.first_run_done;
        APP.with(|a| *a.borrow_mut() = Some(app));

        spawn_poller(shared);
        add_tray(c);
        with_app(|a| a.register_hotkeys());
        with_bar(|b| b.start());
        let _ = bar_hwnd;
        SetTimer(Some(ctl), T_TICK, 250, None);

        if first_run_needs_settings {
            with_app(|a| a.open_settings(first_run));
        } else {
            notify("AI Rewriter is running. Hover the line at the bottom of your screen.");
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let sh = with_app(|a| a.settings).flatten();
            if let Some(s) = sh {
                if IsDialogMessageW(hwnd(s), &msg).as_bool() {
                    continue;
                }
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    0
}

/// Counts typing by watching key state. No hook, so it can't interfere with any key.
fn spawn_poller(shared: Arc<Shared>) {
    std::thread::spawn(move || {
        let mut poller = KeyPoller::default();
        while !shared.quit.load(Ordering::Relaxed) {
            if shared.poller_on.load(Ordering::Relaxed) {
                let read = |vk: u16| is_down(vk);
                for ev in poller.step(&read) {
                    let now = mono();
                    let mut w = shared.watch.lock().unwrap();
                    match ev {
                        KeyEvent::Char => w.char(now),
                        KeyEvent::Backspace => w.backspace(now),
                        KeyEvent::Enter => w.enter(),
                    }
                }
            } else {
                poller.clear();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
}

// ── tray ──

fn nid(c: isize) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd(c), uID: 1, ..Default::default() }
}
fn copy_wide(dst: &mut [u16], s: &str) {
    for (d, c) in dst.iter_mut().zip(s.encode_utf16().chain(Some(0))) {
        *d = c;
    }
    if let Some(last) = dst.last_mut() {
        *last = 0;
    }
}
fn add_tray(c: isize) {
    let icon = with_app(|a| a.tray_icon).unwrap_or_default();
    let mut n = nid(c);
    n.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    n.uCallbackMessage = WM_TRAY;
    n.hIcon = icon;
    copy_wide(&mut n.szTip, core::APP_NAME);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &n);
    }
}
fn notify(msg: &str) {
    let c = CONTROLLER.load(Ordering::Relaxed);
    let mut n = nid(c);
    n.uFlags = NIF_INFO;
    copy_wide(&mut n.szInfoTitle, core::APP_NAME);
    copy_wide(&mut n.szInfo, msg);
    n.dwInfoFlags = NIIF_NONE;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
    }
}

fn show_menu(c: isize, x: i32, y: i32, above: bool) {
    let paused = with_app(|a| a.paused).unwrap_or(false);
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, ID_SETTINGS, w!("Settings..."));
        let _ = AppendMenuW(menu, MF_STRING | if paused { MF_CHECKED } else { MF_UNCHECKED }, ID_PAUSE, w!("Pause nudges"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_QUIT, w!("Quit"));
        let _ = SetForegroundWindow(hwnd(c)); // required so the menu closes when you click elsewhere
        let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON | if above { TPM_BOTTOMALIGN | TPM_CENTERALIGN } else { TPM_BOTTOMALIGN | TPM_RIGHTALIGN };
        let cmd = TrackPopupMenu(menu, flags, x, if above { y - 8 } else { y }, None, hwnd(c), None).0 as usize;
        let _ = PostMessageW(Some(hwnd(c)), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match cmd {
            ID_SETTINGS => {
                with_app(|a| a.open_settings(false));
            }
            ID_PAUSE => {
                with_app(|a| a.paused = !a.paused);
            }
            ID_QUIT => quit(c),
            _ => {}
        }
    }
}

fn quit(c: isize) {
    with_app(|a| {
        a.shared.quit.store(true, Ordering::Relaxed);
        a.unregister_hotkeys();
    });
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid(c));
        PostQuitMessage(0);
    }
}

// ── App behaviour ──

impl App {
    fn load_hotkeys(&mut self) {
        self.items.clear();
        let specs = [(1, "hotkey_rewrite", true), (2, "hotkey_show", false)];
        for (id, name, is_rewrite) in specs {
            let def = core::Config::default();
            let text = if is_rewrite { self.cfg.hotkey_rewrite.clone() } else { self.cfg.hotkey_show.clone() };
            let (mods, vk) = match parse_combo(&text) {
                Ok(v) => v,
                Err(_) => {
                    core::log(&format!("invalid {name} in config, using default"));
                    let d = if is_rewrite { def.hotkey_rewrite } else { def.hotkey_show };
                    if is_rewrite { self.cfg.hotkey_rewrite = d.clone() } else { self.cfg.hotkey_show = d.clone() }
                    parse_combo(&d).unwrap()
                }
            };
            self.items.push((id, if is_rewrite { self.cfg.hotkey_rewrite.clone() } else { self.cfg.hotkey_show.clone() }, mods, vk, is_rewrite));
        }
    }

    /// Windows only tells us when the exact combo is pressed and never holds back or reorders any
    /// other key, so games keep working normally.
    fn register_hotkeys(&mut self) {
        if !self.registered.is_empty() {
            return;
        }
        self.failed.clear();
        for (id, name, mods, vk, _) in &self.items {
            let ok = unsafe { RegisterHotKey(Some(hwnd(self.controller)), *id, HOT_KEY_MODIFIERS(*mods | 0x4000), *vk) }.is_ok();
            if ok { self.registered.push(*id) } else { self.failed.push(name.clone()) }
        }
    }
    fn unregister_hotkeys(&mut self) {
        for id in self.registered.drain(..) {
            unsafe {
                let _ = UnregisterHotKey(Some(hwnd(self.controller)), id);
            }
        }
    }

    fn set_game_mode(&mut self, on: bool) {
        self.game_mode = on;
        if on { self.unregister_hotkeys() } else { self.register_hotkeys() }
        self.shared.poller_on.store(!on, Ordering::Relaxed);
        with_bar(|b| b.set_suppressed(on));
        self.shared.watch.lock().unwrap().reset();
    }

    fn tick(&mut self) {
        let fg = foreground();
        if fg != 0 && !is_own_window(fg) {
            self.shared.target.store(fg, Ordering::Relaxed);
        }
        let fullscreen = self.cfg.pause_in_fullscreen && is_fullscreen(fg);
        if fullscreen != self.game_mode && !self.shared.busy.load(Ordering::Relaxed) {
            self.set_game_mode(fullscreen);
        }
        if self.game_mode {
            return;
        }
        if !self.failed.is_empty() && !self.warned_hotkeys {
            self.warned_hotkeys = true;
            notify(&format!("Another app is already using: {}. Change the shortcut in config.json (see README).", self.failed.join(", ")));
        }
        self.maybe_nudge(fg);
    }

    fn maybe_nudge(&mut self, fg: isize) {
        let idle = with_bar(|b| b.mode() == Mode::Idle).unwrap_or(false);
        if !(self.cfg.reminder_enabled && !self.paused && !self.shared.busy.load(Ordering::Relaxed) && self.settings.is_none() && idle && self.cfg.has_key()) {
            return;
        }
        let now = mono();
        let mut watch = self.shared.watch.lock().unwrap();
        if !watch.ready(now, self.cfg.min_chars) {
            return;
        }
        if fg == 0 || is_own_window(fg) || BLOCKED_APPS.contains(&process_name(fg).as_str()) {
            watch.reset();
            return;
        }
        watch.mark_shown(now);
        drop(watch);
        with_bar(|b| b.nudge());
    }

    fn start_rewrite(&mut self, style: &str) {
        if self.shared.busy.load(Ordering::Relaxed) {
            return;
        }
        if !self.cfg.has_key() {
            let first = !self.cfg.first_run_done;
            self.open_settings(first);
            return;
        }
        self.last_style = style.to_string();
        let (cfg, client, shared, style) = (self.cfg.clone(), self.client.clone(), self.shared.clone(), style.to_string());
        std::thread::spawn(move || do_rewrite(cfg, client, shared, &style));
    }

    fn open_settings(&mut self, welcome: bool) {
        if let Some(h) = self.settings {
            settings::focus(h);
            return;
        }
        self.settings = settings::open(&self.cfg, welcome, self.controller, &self.palette);
    }

    fn save_settings(&mut self, cfg: Config, start_at_login: bool, welcome: bool) {
        let had_key = cfg.has_key();
        let mut cfg = cfg;
        cfg.first_run_done = true;
        self.cfg = cfg;
        if let Err(e) = core::save_config(&self.cfg) {
            core::log(&format!("save config failed: {e}"));
            notify("Couldn't save your settings. See log.txt in %APPDATA%\\AIRewriter.");
        }
        set_startup(start_at_login);
        if welcome && had_key {
            notify("You're all set! Hover the line at the bottom of your screen to rewrite.");
        }
    }

    fn refresh_theme(&mut self) {
        let p = current_palette();
        if p == self.palette {
            return;
        }
        self.palette = p;
        with_bar(|b| b.set_palette(p));
        let old = std::mem::replace(&mut self.tray_icon, tray_icon_for(&p));
        let mut n = nid(self.controller);
        n.uFlags = NIF_ICON;
        n.hIcon = self.tray_icon;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
            let _ = DestroyIcon(old);
        }
        if let Some(s) = self.settings {
            settings::retheme(s, &p);
        }
    }
}

// ── the rewrite itself (worker thread) ──

fn wait_modifiers_released() {
    let end = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < end && modifiers_down() {
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn copy_selection() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let sentinel = format!("airewriter-{:x}-{:x}", std::process::id(), nanos);
    clip_set(&sentinel);
    send_combo(&[crate::logic::VK_CONTROL], b'C' as u16);
    let end = Instant::now() + Duration::from_millis(800);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
        let t = clip_get();
        if t != sentinel {
            return t;
        }
    }
    String::new()
}

/// Selected text, or - if nothing is selected - everything in the box.
fn grab_text(auto_selected: &mut bool) -> String {
    let text = copy_selection();
    if !text.trim().is_empty() {
        return text;
    }
    send_combo(&[crate::logic::VK_CONTROL], b'A' as u16);
    *auto_selected = true;
    std::thread::sleep(Duration::from_millis(120));
    copy_selection()
}

struct BusyGuard(Arc<Shared>);
impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::SeqCst);
    }
}

fn do_rewrite(cfg: Config, client: Arc<Client>, shared: Arc<Shared>, style: &str) {
    if shared.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let _guard = BusyGuard(shared.clone()); // busy is cleared even if something panics
    let old_clip = clip_get();
    let mut auto_selected = false;

    let result: Result<(), RewriteError> = (|| {
        let fg = foreground();
        if fg != 0 && !is_own_window(fg) {
            shared.target.store(fg, Ordering::Relaxed);
        } else if shared.target.load(Ordering::Relaxed) != 0 {
            focus_window(shared.target.load(Ordering::Relaxed));
            std::thread::sleep(Duration::from_millis(150));
        }
        let target = shared.target.load(Ordering::Relaxed);
        if target == 0 {
            return Err(RewriteError::new("Click in the text box you want to rewrite first."));
        }
        if BLOCKED_APPS.contains(&process_name(target).as_str()) {
            return Err(RewriteError::new("AI Rewriter doesn't work in terminal windows."));
        }
        push(UiEvent::Busy);
        wait_modifiers_released();
        let text = grab_text(&mut auto_selected);
        if text.trim().is_empty() {
            return Err(RewriteError::new("Couldn't find any text to rewrite. Click in the text box first."));
        }
        let new_text = client.rewrite(&text, style, &cfg)?;
        clip_set(&new_text);
        std::thread::sleep(Duration::from_millis(80));
        send_combo(&[crate::logic::VK_CONTROL], b'V' as u16);
        std::thread::sleep(Duration::from_millis(400));
        push(UiEvent::Done);
        Ok(())
    })();

    if let Err(e) = result {
        if auto_selected {
            // we selected everything ourselves: un-select so typing doesn't wipe it
            send_combo(&[crate::logic::VK_CONTROL], crate::logic::VK_END);
        }
        if e.status.is_none() && e.message.starts_with("Something") {
            core::log(&format!("rewrite failed: {e}"));
        }
        push(UiEvent::Error(e.message));
    }
    clip_set(&old_clip);
    shared.watch.lock().unwrap().reset();
}

// ── window procedure ──

unsafe extern "system" fn ctl_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let c = h.0 as isize;
    match msg {
        WM_TIMER if wp.0 == T_TICK => {
            with_app(|a| {
                if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| a.tick())) {
                    core::log(&format!("tick error: {e:?}"));
                }
            });
            LRESULT(0)
        }
        WM_HOTKEY => {
            match wp.0 {
                1 => {
                    with_app(|a| {
                        let s = a.last_style.clone();
                        a.start_rewrite(&s)
                    });
                }
                2 => {
                    with_bar(|b| b.peek(4000.0));
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_WAKE => {
            let events: Vec<UiEvent> = std::mem::take(&mut *EVENTS.lock().unwrap());
            for ev in events {
                match ev {
                    UiEvent::Busy => { with_bar(|b| b.set_busy()); }
                    UiEvent::Done => { with_bar(|b| b.set_done()); }
                    UiEvent::Error(m) => { with_bar(|b| b.set_error(&m)); }
                    UiEvent::Notify(m) => notify(&m),
                    UiEvent::OpenSettings => { with_app(|a| a.open_settings(false)); }
                }
            }
            LRESULT(0)
        }
        WM_BAR_STYLE => {
            if let Some(Some(key)) = with_bar(|b| b.chip_key(wp.0)) {
                with_app(|a| a.start_rewrite(&key));
            }
            LRESULT(0)
        }
        WM_BAR_MENU => {
            show_menu(c, wp.0 as i32, lp.0 as i32, true);
            LRESULT(0)
        }
        WM_TRAY => {
            match (lp.0 & 0xFFFF) as u32 {
                WM_LBUTTONDBLCLK => { with_app(|a| a.open_settings(false)); }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let mut p = POINT::default();
                    unsafe { let _ = GetCursorPos(&mut p); }
                    show_menu(c, p.x, p.y, false);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_SAVE => {
            if let Some((cfg, start, welcome)) = settings::take_saved() {
                with_app(|a| a.save_settings(cfg, start, welcome));
            }
            LRESULT(0)
        }
        WM_SETTINGS_CLOSED => {
            with_app(|a| a.settings = None);
            LRESULT(0)
        }
        // accent colour / light-dark switch
        WM_SETTINGCHANGE => {
            let is_colors = lp.0 != 0 && unsafe { PCWSTR(lp.0 as *const u16).to_string().map(|s| s == "ImmersiveColorSet").unwrap_or(false) };
            if is_colors {
                with_app(|a| a.refresh_theme());
            }
            LRESULT(0)
        }
        0x0320 /* WM_DWMCOLORIZATIONCOLORCHANGED */ => {
            with_app(|a| a.refresh_theme());
            LRESULT(0)
        }
        m if m == taskbar_created() => {
            add_tray(c); // Explorer restarted
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

fn taskbar_created() -> u32 {
    static M: OnceLock<u32> = OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

pub fn _unused(_: Rgb) {}
