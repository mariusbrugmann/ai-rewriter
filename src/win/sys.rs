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
        let mut cls = [0u16; 256];
        let n = GetClassNameW(hw, &mut cls).max(0) as usize;
        let style = GetWindowLongW(hw, GWL_STYLE) as u32;
        let m = mi.rcMonitor;
        let k = mi.rcWork;
        let name = String::from_utf16_lossy(&cls[..n]);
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

/// Press the modifiers, tap the key, release everything.
pub fn send_combo(mods: &[u16], key: u16) {
    let ev = |vk: u16, up: bool| {
        let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
        if vk == crate::logic::VK_END {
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
    };
    let mut events: Vec<INPUT> = mods.iter().map(|&m| ev(m, false)).collect();
    events.push(ev(key, false));
    events.push(ev(key, true));
    events.extend(mods.iter().rev().map(|&m| ev(m, true)));
    unsafe { SendInput(&events, std::mem::size_of::<INPUT>() as i32) };
}

pub fn modifiers_down() -> bool {
    MODIFIER_KEYS.iter().any(|&k| is_down(k))
}

// ── clipboard (with the retry the original had) ──

pub fn clip_get() -> String {
    for _ in 0..5 {
        if let Ok(t) = clipboard_win::get_clipboard_string() {
            return t;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    String::new()
}
pub fn clip_set(text: &str) {
    for _ in 0..5 {
        if clipboard_win::set_clipboard_string(text).is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

// ── start with Windows ──

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");

pub fn get_startup() -> bool {
    unsafe {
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
