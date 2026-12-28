//! Small Windows helpers (port of `winapi.py` and the Win32 half of `keys.py`).

use crate::logic::*;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn foreground() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}
pub fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

pub fn focus_window(h: isize) {
    if h != 0 {
        unsafe {
            let _ = SetForegroundWindow(hwnd(h));
        }
    }
}

fn pid_of(h: isize) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd(h), Some(&mut pid)) };
    pid
}

pub fn is_own_window(h: isize) -> bool {
    h != 0 && pid_of(h) == std::process::id()
}

fn class_name(h: isize) -> String {
    let mut cls = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd(h), &mut cls) }.max(0) as usize;
    String::from_utf16_lossy(&cls[..n])
}

/// The taskbar takes focus when clicked, but is never what you want rewritten.
pub fn is_taskbar(h: isize) -> bool {
    h != 0 && matches!(class_name(h).to_lowercase().as_str(), "shell_traywnd" | "shell_secondarytraywnd")
}

/// Lower-case exe file name of the window's process ("" if unknown).
pub fn process_name(h: isize) -> String {
    if h == 0 {
        return String::new();
    }
    unsafe {
        let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid_of(h)) else { return String::new() };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(proc, PROCESS_NAME_FORMAT(0), windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(proc);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase()
    }
}

pub fn is_fullscreen(h: isize) -> bool {
    if h == 0 || is_own_window(h) {
        return false;
    }
    unsafe {
        let hw = hwnd(h);
        let mut wr = RECT::default();
        if GetWindowRect(hw, &mut wr).is_err() {
            return false;
        }
        let mon = MonitorFromWindow(hw, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if mon.is_invalid() || !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let style = GetWindowLongW(hw, GWL_STYLE) as u32;
        let m = mi.rcMonitor;
        let k = mi.rcWork;
        let name = class_name(h);
        let win = (wr.left, wr.top, wr.right, wr.bottom);
        if looks_fullscreen(win, (m.left, m.top, m.right, m.bottom), style, &name) {
            return true;
        }
        // Borderless windowed games that stop at the taskbar: only if Windows also says
        // a fullscreen/busy app is running.
        let busy = matches!(
            windows::Win32::UI::Shell::SHQueryUserNotificationState(),
            Ok(s) if s == windows::Win32::UI::Shell::QUNS_BUSY || s == windows::Win32::UI::Shell::QUNS_RUNNING_D3D_FULL_SCREEN || s == windows::Win32::UI::Shell::QUNS_PRESENTATION_MODE
        );
        looks_borderless_fill(win, (k.left, k.top, k.right, k.bottom), style, &name, busy)
    }
}

// ── window flags ──

/// The bar must never steal keyboard focus from the app you're typing in.
pub fn make_noactivate(h: isize) {
    unsafe {
        let hw = hwnd(h);
        let style = GetWindowLongW(hw, GWL_EXSTYLE) as u32;
        SetWindowLongW(hw, GWL_EXSTYLE, (style | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as i32);
    }
}

/// While the bar is the tiny idle line, let mouse clicks pass straight through it.
pub fn set_click_through(h: isize, on: bool) {
    unsafe {
        let hw = hwnd(h);
        let style = GetWindowLongW(hw, GWL_EXSTYLE) as u32;
        let new = if on { style | WS_EX_TRANSPARENT.0 } else { style & !WS_EX_TRANSPARENT.0 };
        if new != style {
            SetWindowLongW(hw, GWL_EXSTYLE, new as i32);
        }
    }
}

/// Windows sometimes drops "always on top" (e.g. after the taskbar is clicked).
pub fn keep_topmost(h: isize) {
    unsafe {
        let _ = SetWindowPos(hwnd(h), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

// ── input ──

pub fn is_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16) & 0x8000 != 0 }
}

fn key_event(vk: u16, up: bool) -> INPUT {
        let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
        if matches!(vk, crate::logic::VK_END | crate::logic::VK_LEFT | crate::logic::VK_RIGHT) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    wScan: unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
}

/// Press the modifiers, tap the key, release everything.
pub fn send_combo(mods: &[u16], key: u16) {
    let mut events: Vec<INPUT> = mods.iter().map(|&m| key_event(m, false)).collect();
    events.push(key_event(key, false));
    events.push(key_event(key, true));
    events.extend(mods.iter().rev().map(|&m| key_event(m, true)));
    unsafe { SendInput(&events, std::mem::size_of::<INPUT>() as i32) };
}

/// Hold `modifier` and tap `key` `n` times.
pub fn send_repeat(modifier: u16, key: u16, n: usize) {
    let mut events = vec![key_event(modifier, false)];
    for _ in 0..n {
        events.push(key_event(key, false));
        events.push(key_event(key, true));
    }
    events.push(key_event(modifier, true));
    unsafe { SendInput(&events, std::mem::size_of::<INPUT>() as i32) };
}

/// Wait until the app has worked through its input (it answers a do-nothing message).
pub fn wait_until_idle(h: isize, ms: u32) {
    unsafe {
        let tid = GetWindowThreadProcessId(hwnd(h), None);
        let mut gui = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let to = if GetGUIThreadInfo(tid, &mut gui).is_ok() && !gui.hwndFocus.is_invalid() { gui.hwndFocus } else { hwnd(h) };
        SendMessageTimeoutW(to, WM_NULL, WPARAM(0), LPARAM(0), SMTO_NORMAL, ms, None);
    }
}

pub fn modifiers_down() -> bool {
    MODIFIER_KEYS.iter().any(|&k| is_down(k))
}

// ── clipboard ──

pub enum Clip {
    Text(String),
    Other,
    Empty,
    Locked,
}

/// Goes up every time anyone changes the clipboard. Reading it needs no lock.
pub fn clip_seq() -> u32 {
    unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() }
}

fn clip_open() -> Option<clipboard_win::Clipboard> {
    for _ in 0..12 {
        if let Ok(c) = clipboard_win::Clipboard::new_attempts(3) {
            return Some(c);
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    None
}

fn fmt(name: &str) -> u32 {
    clipboard_win::register_format(name).map(|f| f.get()).unwrap_or(0)
}

pub fn clip_read() -> Clip {
    use clipboard_win::raw;
    let Ok(_c) = clipboard_win::Clipboard::new_attempts(3) else { return Clip::Locked };
    if copied_without_selection() {
        return Clip::Empty;
    }
    if raw::is_format_avail(13) {
        let mut out = Vec::new();
        return match raw::get_string(&mut out) {
            Ok(_) => Clip::Text(String::from_utf8_lossy(&out).trim_end_matches('\0').to_string()),
            Err(_) => Clip::Locked,
        };
    }
    if raw::EnumFormats::new().next().is_some() { Clip::Other } else { Clip::Empty }
}

/// Code editors copy the whole line when nothing is highlighted, and mark it as such.
fn copied_without_selection() -> bool {
    use clipboard_win::raw;
    if ["MSDEVLineSelect", "VisualStudioEditorOperationsLineCutCopyClipboardTag"].iter().any(|n| raw::is_format_avail(fmt(n))) {
        return true;
    }
    let mut data = Vec::new();
    let web = fmt("Chromium Web Custom MIME Data Format"); // VS Code and other Electron editors
    raw::is_format_avail(web) && raw::get_vec(web, &mut data).is_ok() && {
        let needle: Vec<u8> = "\"isFromEmptySelection\":true".encode_utf16().flat_map(u16::to_le_bytes).collect();
        data.windows(needle.len()).any(|w| w == needle)
    }
}

/// `private` text is only passing through: ask clipboard history and cloud sync to skip it.
pub fn clip_set(text: &str, private: bool) -> bool {
    use clipboard_win::{options::NoClear, raw};
    let Some(_c) = clip_open() else { return false };
    if raw::empty().is_err() || raw::set_string_with(text, NoClear).is_err() {
        return false;
    }
    if private {
        for name in ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
            let _ = raw::set_without_clear(fmt(name), &0u32.to_le_bytes());
        }
    }
    true
}

/// A copy of what was on the clipboard: text, rich text, web content, files and images.
pub struct ClipSnapshot(Option<Vec<(u32, Vec<u8>)>>);

impl ClipSnapshot {
    pub fn take() -> Self {
        use clipboard_win::raw;
        const LIMIT: usize = 200 << 20;
        let Some(_c) = clip_open() else { return Self(None) };
        // CF_UNICODETEXT, CF_HDROP, CF_DIBV5, CF_DIB + the registered ones apps really use.
        // (Windows derives the remaining standard formats from these.)
        let mut wanted = vec![13, 15];
        wanted.extend(["HTML Format", "Rich Text Format", "PNG", "Preferred DropEffect", "Shell IDList Array"].map(fmt));
        // only one of the two bitmap formats is real, the other is synthesized: keep the first
        wanted.extend(raw::EnumFormats::new().find(|f| *f == 8 || *f == 17));
        let mut out = Vec::new();
        let mut total = 0;
        for f in wanted {
            if f == 0 || !raw::is_format_avail(f) {
                continue;
            }
            let mut v = Vec::new();
            if raw::get_vec(f, &mut v).is_ok() && !v.is_empty() && total + v.len() < LIMIT {
                total += v.len();
                out.push((f, v));
            }
        }
        Self(Some(out))
    }

    pub fn restore(&self) {
        use clipboard_win::raw;
        let Some(items) = &self.0 else { return };
        let Some(_c) = clip_open() else { return };
        let _ = raw::empty();
        for (f, v) in items {
            let _ = raw::set_without_clear(*f, v);
        }
    }
}

// ── start with Windows ──

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");

/// Where Task Manager's "Startup apps" page records that it switched an entry off.
const APPROVED_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");

pub fn get_startup() -> bool {
    unsafe {
        let mut flag = [0u8; 12];
        let mut size = flag.len() as u32;
        let r = RegGetValueW(HKEY_CURRENT_USER, APPROVED_KEY, w!("AIRewriter"), RRF_RT_REG_BINARY, None, Some(flag.as_mut_ptr() as *mut _), Some(&mut size));
        if r == ERROR_SUCCESS && flag[0] & 1 == 1 {
            return false;
        }
        let mut size = 0u32;
        RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, w!("AIRewriter"), RRF_RT_REG_SZ, None, None, Some(&mut size)) == ERROR_SUCCESS
    }
}

pub fn set_startup(enabled: bool) {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut key) != ERROR_SUCCESS {
            return;
        }
        if enabled {
            if let Ok(exe) = std::env::current_exe() {
                let cmd = wide(&format!("\"{}\"", exe.display()));
                let bytes = std::slice::from_raw_parts(cmd.as_ptr() as *const u8, cmd.len() * 2);
                let _ = RegSetValueExW(key, w!("AIRewriter"), None, REG_SZ, Some(bytes));
                if !get_startup() {
                    let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED_KEY, w!("AIRewriter"));
                }
            }
        } else {
            let _ = RegDeleteValueW(key, w!("AIRewriter"));
        }
        let _ = RegCloseKey(key);
    }
}

/// Keeps the mutex alive; `None` means another copy is already running.
pub struct InstanceLock(#[allow(dead_code)] HANDLE);
pub fn single_instance() -> Option<InstanceLock> {
    unsafe {
        let h = CreateMutexW(None, false, w!(r"Local\AIRewriterSingleInstance")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return None;
        }
        Some(InstanceLock(h))
    }
}

pub fn open_url(url: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    let u = wide(url);
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(u.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

// ── DPI / monitor ──

/// (work-area rect of the monitor under `pt`, scale factor)
pub fn work_area_at(pt: POINT) -> (RECT, f32) {
    use windows::Win32::UI::HiDpi::*;
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut _dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut _dy);
        (mi.rcWork, dx as f32 / 96.0)
    }
}
