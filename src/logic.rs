//! Pure behaviour, no OS calls: hover timing, typing detection, shortcut parsing,
//! fullscreen heuristics. Ports of `hover.py`, `typing_watch.py`, the pure parts of
//! `hotkeys.py`, `keys.py` and `winapi.py`.

use std::collections::HashSet;

// ───────────────────────────── hover ─────────────────────────────

/// Expanding needs a short dwell so the bar doesn't flicker open when the mouse
/// just passes by on its way to the taskbar. Collapsing waits a moment so a small
/// slip of the mouse doesn't close it under your finger.
#[derive(Debug, Clone)]
pub struct HoverTracker {
    dwell: f64,
    leave: f64,
    in_since: Option<f64>,
    out_since: Option<f64>,
}

impl Default for HoverTracker {
    fn default() -> Self {
        Self { dwell: 0.09, leave: 0.3, in_since: None, out_since: None }
    }
}

impl HoverTracker {
    pub fn reset(&mut self) {
        self.in_since = None;
        self.out_since = None;
    }

    /// `Some(true)` = expand now, `Some(false)` = collapse now, `None` = no change.
    pub fn update(&mut self, inside: bool, expanded: bool, now: f64) -> Option<bool> {
        if !expanded {
            self.out_since = None;
            if !inside {
                self.in_since = None;
                return None;
            }
            let since = *self.in_since.get_or_insert(now);
            if now - since >= self.dwell {
                self.reset();
                return Some(true);
            }
            None
        } else {
            self.in_since = None;
            if inside {
                self.out_since = None;
                return None;
            }
            let since = *self.out_since.get_or_insert(now);
            if now - since >= self.leave {
                self.reset();
                return Some(false);
            }
            None
        }
    }
}

// ───────────────────────────── typing watch ─────────────────────────────

/// Decides when the bar should gently pulse after you pause typing.
/// Only COUNTS characters - what you type is never stored or looked at.
#[derive(Debug, Clone)]
pub struct TypingWatch {
    pub idle_seconds: f64,
    pub cooldown_seconds: f64,
    typed: u32,
    last_key: f64,
    last_shown: f64,
}

impl Default for TypingWatch {
    fn default() -> Self {
        Self { idle_seconds: 1.2, cooldown_seconds: 25.0, typed: 0, last_key: 0.0, last_shown: 0.0 }
    }
}

impl TypingWatch {
    pub fn char(&mut self, now: f64) {
        self.typed += 1;
        self.last_key = now;
    }
    pub fn backspace(&mut self, now: f64) {
        self.typed = self.typed.saturating_sub(1);
        self.last_key = now;
    }
    pub fn enter(&mut self) {
        self.typed = 0;
    }
    pub fn reset(&mut self) {
        self.typed = 0;
    }
    pub fn typed(&self) -> u32 {
        self.typed
    }
    pub fn ready(&self, now: f64, min_chars: u32) -> bool {
        self.typed >= min_chars
            && now - self.last_key >= self.idle_seconds
            && now - self.last_shown >= self.cooldown_seconds
    }
    pub fn mark_shown(&mut self, now: f64) {
        self.last_shown = now;
        self.typed = 0;
    }
    pub fn snooze(&mut self, now: f64, seconds: f64) {
        self.last_shown = now + seconds;
    }
}

// ───────────────────────────── key codes & poller step ─────────────────────────────

pub const VK_BACK: u16 = 8;
pub const VK_RETURN: u16 = 13;
pub const VK_SHIFT: u16 = 16;
pub const VK_CONTROL: u16 = 17;
pub const VK_MENU: u16 = 18;
pub const VK_SPACE: u16 = 32;
pub const VK_END: u16 = 35;
pub const VK_LEFT: u16 = 37;
pub const VK_RIGHT: u16 = 39;
pub const VK_LWIN: u16 = 91;
pub const VK_RWIN: u16 = 92;
pub const VK_LCONTROL: u16 = 162;
pub const VK_RCONTROL: u16 = 163;
pub const VK_LMENU: u16 = 164;
pub const VK_RMENU: u16 = 165;

pub const MODIFIER_KEYS: [u16; 5] = [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN];

/// Virtual keys that produce a character: 0-9, A-Z, space, OEM keys, numpad.
pub fn is_char_key(vk: u16) -> bool {
    matches!(vk, 48..=57 | 65..=90 | VK_SPACE | 186..=192 | 219..=223 | 226 | 96..=111)
}

/// True while a shortcut-style combo is held (Ctrl+C, Win+E, ...). AltGr, which
/// Nordic and many other layouts use to type @ { } [ ] \ $, counts as typing.
pub fn typing_blocked(read: &dyn Fn(u16) -> bool) -> bool {
    let ctrl = read(VK_LCONTROL) || read(VK_RCONTROL);
    let alt = read(VK_LMENU) || read(VK_RMENU);
    let altgr = read(VK_RMENU) && read(VK_LCONTROL) && !read(VK_RCONTROL);
    let win = read(VK_LWIN) || read(VK_RWIN);
    (win || ctrl || alt) && !altgr
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum KeyEvent {
    Char,
    Backspace,
    Enter,
}

/// Counts typed characters by looking at key state. Never hooks the keyboard and
/// never records which key it was.
#[derive(Default)]
pub struct KeyPoller {
    prev: HashSet<u16>,
}

impl KeyPoller {
    pub fn clear(&mut self) {
        self.prev.clear();
    }

    /// One poll. `read(vk)` says whether a key is down right now.
    pub fn step(&mut self, read: &dyn Fn(u16) -> bool) -> Vec<KeyEvent> {
        let pressed: HashSet<u16> = (0u16..=255)
            .filter(|&vk| (is_char_key(vk) || vk == VK_BACK || vk == VK_RETURN) && read(vk))
            .collect();
        let new: Vec<u16> = pressed.difference(&self.prev).copied().collect();
        self.prev = pressed;
        if new.is_empty() || typing_blocked(read) {
            return vec![];
        }
        new.into_iter()
            .map(|vk| match vk {
                VK_BACK => KeyEvent::Backspace,
                VK_RETURN => KeyEvent::Enter,
                _ => KeyEvent::Char,
            })
            .collect()
    }
}

// ───────────────────────────── undo ─────────────────────────────

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Activity {
    None,
    /// Clicked or moved the caret: the text is still the same, its position may not be.
    Moved,
    /// Changed the text: from here on Ctrl+Z belongs to the app alone.
    Edited,
}

/// What the user did since the rewrite, from one look at the key state.
pub fn undo_activity(read: &dyn Fn(u16) -> bool) -> Activity {
    let shortcut = typing_blocked(read);
    let edits = |vk: u16| match vk {
        VK_BACK | VK_RETURN | 9 | 45 | 46 => true,
        // Ctrl+Z is the point, Ctrl+C and Ctrl+A change nothing
        _ if shortcut && matches!(vk as u8, b'Z' | b'C' | b'A') => false,
        _ => is_char_key(vk),
    };
    if (8u16..=255).any(|vk| edits(vk) && read(vk)) {
        return Activity::Edited;
    }
    // mouse buttons, page up/down, end, home, arrows, Ctrl+A
    if [1u16, 2, 4].into_iter().chain(33..=40).any(read) || (shortcut && read(b'A' as u16)) {
        return Activity::Moved;
    }
    Activity::None
}

pub fn to_lf(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}
/// Windows' own line endings; classic text boxes show nothing at a bare `\n`.
pub fn to_crlf(s: &str) -> String {
    to_lf(s).replace('\n', "\r\n")
}
/// Same text, whatever the line endings and trailing blank an app adds when copying.
pub fn same_text(a: &str, b: &str) -> bool {
    to_lf(a).trim_end() == to_lf(b).trim_end()
}
/// Roughly how many arrow-key presses it takes to cross `s`.
pub fn caret_steps(s: &str) -> usize {
    to_lf(s).chars().filter(|c| !matches!(*c as u32, 0x300..=0x36F | 0x200D | 0xFE00..=0xFE0F | 0x1F3FB..=0x1F3FF)).count()
}

// ───────────────────────────── shortcuts ─────────────────────────────

pub const MOD_ALT: u32 = 1;
pub const MOD_CONTROL: u32 = 2;
pub const MOD_SHIFT: u32 = 4;
pub const MOD_WIN: u32 = 8;

/// `"ctrl+shift+r"` -> (modifier flags, virtual key).
pub fn parse_combo(text: &str) -> Result<(u32, u32), String> {
    let bad = || format!("bad shortcut: {text:?}");
    let (mut mods, mut key): (u32, Option<u32>) = (0, None);
    for part in text.split('+').map(|p| p.trim().to_lowercase()) {
        match part.as_str() {
            "alt" => mods |= MOD_ALT,
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "win" | "windows" => mods |= MOD_WIN,
            _ => {
                if key.is_some() || part.is_empty() {
                    return Err(bad());
                }
                key = Some(match part.as_str() {
                    "space" => 32,
                    "enter" => 13,
                    "tab" => 9,
                    "esc" | "escape" => 27,
                    p if p.len() == 1 && p.as_bytes()[0].is_ascii_alphanumeric() => p.to_ascii_uppercase().as_bytes()[0] as u32,
                    p if p.starts_with('f') && p[1..].chars().all(|c| c.is_ascii_digit()) && !p[1..].is_empty() => {
                        match p[1..].parse::<u32>() {
                            Ok(n) if (1..=12).contains(&n) => 112 + n - 1,
                            _ => return Err(bad()),
                        }
                    }
                    _ => return Err(bad()),
                });
            }
        }
    }
    match key {
        Some(k) if mods != 0 => Ok((mods, k)),
        _ => Err(format!("a shortcut needs a modifier and a key: {text:?}")),
    }
}

// ───────────────────────────── fullscreen ─────────────────────────────

pub const WS_CAPTION: u32 = 0x00C0_0000;
const SHELL_CLASSES: [&str; 4] = ["progman", "workerw", "shell_traywnd", "shell_secondarytraywnd"];

/// Rects are (left, top, right, bottom). A window counts as fullscreen when it
/// covers its whole monitor and has no title bar - so a normal maximized window
/// doesn't count, even with an auto-hiding taskbar.
pub fn looks_fullscreen(win: (i32, i32, i32, i32), mon: (i32, i32, i32, i32), style: u32, class_name: &str) -> bool {
    if SHELL_CLASSES.contains(&class_name.to_lowercase().as_str()) {
        return false;
    }
    // 2 px of slack: borderless games often land a pixel or two short after DPI rounding.
    const SLACK: i32 = 2;
    let covers = win.0 <= mon.0 + SLACK && win.1 <= mon.1 + SLACK && win.2 >= mon.2 - SLACK && win.3 >= mon.3 - SLACK;
    covers && (style & WS_CAPTION) != WS_CAPTION
}

/// Borderless-windowed games that fill the work area (taskbar still reserved) instead of the
/// whole monitor. Only trusted when Windows itself reports a busy/fullscreen state
/// (`SHQueryUserNotificationState`), so a plain frameless maximized app doesn't count.
pub fn looks_borderless_fill(win: (i32, i32, i32, i32), work: (i32, i32, i32, i32), style: u32, class_name: &str, windows_says_busy: bool) -> bool {
    if !windows_says_busy || SHELL_CLASSES.contains(&class_name.to_lowercase().as_str()) {
        return false;
    }
    const SLACK: i32 = 2;
    let covers = win.0 <= work.0 + SLACK && win.1 <= work.1 + SLACK && win.2 >= work.2 - SLACK && win.3 >= work.3 - SLACK;
    covers && (style & WS_CAPTION) != WS_CAPTION
}

pub const BLOCKED_APPS: [&str; 9] = [
    "wt.exe", "cmd.exe", "pwsh.exe", "mintty.exe", "conhost.exe", "alacritty.exe", "powershell.exe", "wezterm-gui.exe", "windowsterminal.exe",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_needs_dwell_then_collapse_delay() {
        let mut h = HoverTracker::default();
        assert_eq!(h.update(true, false, 1.0), None);
        assert_eq!(h.update(true, false, 1.05), None);
        assert_eq!(h.update(true, false, 1.13), Some(true));
        // passing through: leaves before dwell -> never expands
        let mut h = HoverTracker::default();
        assert_eq!(h.update(true, false, 5.0), None);
        assert_eq!(h.update(false, false, 5.05), None);
        assert_eq!(h.update(true, false, 5.10), None);
        assert_eq!(h.update(true, false, 5.16), None); // timer restarted at 5.10
        assert_eq!(h.update(true, false, 5.20), Some(true));
        // expanded: slip out and back in keeps it open
        let mut h = HoverTracker::default();
        assert_eq!(h.update(false, true, 9.0), None);
        assert_eq!(h.update(true, true, 9.2), None);
        assert_eq!(h.update(false, true, 9.3), None);
        assert_eq!(h.update(false, true, 9.59), None);
        assert_eq!(h.update(false, true, 9.61), Some(false));
    }

    #[test]
    fn typing_watch_pulses_after_pause_and_respects_cooldown() {
        let mut w = TypingWatch::default();
        for i in 0..20 {
            w.char(100.0 + i as f64 * 0.1);
        }
        assert!(!w.ready(102.0, 15), "only 0.1s after last key");
        assert!(w.ready(104.0, 15));
        assert!(!w.ready(104.0, 25), "not enough characters");
        w.mark_shown(104.0);
        for i in 0..20 {
            w.char(105.0 + i as f64 * 0.1);
        }
        assert!(!w.ready(110.0, 15), "cooldown (25 s)");
        assert!(w.ready(131.0, 15));
        w.backspace(131.0);
        assert_eq!(w.typed(), 19);
        w.enter();
        assert_eq!(w.typed(), 0);
        w.backspace(1.0);
        assert_eq!(w.typed(), 0, "never underflows");
        w.snooze(200.0, 60.0);
        for _ in 0..20 { w.char(201.0); }
        assert!(!w.ready(230.0, 15));
        assert!(w.ready(300.0, 15));
    }

    #[test]
    fn typing_after_a_rewrite_hands_ctrl_z_back_to_the_app() {
        let with = |keys: &'static [u16]| undo_activity(&move |vk| keys.contains(&vk));
        assert_eq!(with(&[]), Activity::None);
        assert_eq!(with(&[VK_CONTROL, VK_LCONTROL]), Activity::None);
        assert_eq!(with(&[VK_CONTROL, VK_LCONTROL, b'Z' as u16]), Activity::None);
        assert_eq!(with(&[VK_CONTROL, VK_LCONTROL, b'C' as u16]), Activity::None);
        assert_eq!(with(&[1]), Activity::Moved, "mouse click");
        assert_eq!(with(&[VK_LEFT]), Activity::Moved);
        assert_eq!(with(&[b'Z' as u16]), Activity::Edited, "a plain z is typing");
        assert_eq!(with(&[VK_BACK]), Activity::Edited);
        assert_eq!(with(&[VK_CONTROL, VK_LCONTROL, b'V' as u16]), Activity::Edited);
    }

    #[test]
    fn text_comparison_and_line_endings() {
        assert_eq!(to_crlf("a\nb\r\nc\rd"), "a\r\nb\r\nc\r\nd");
        assert!(same_text("a\r\nb\r\n", "a\nb"));
        assert!(!same_text("a b", "a  b"));
        assert!(!same_text(" a", "a"));
        assert_eq!(caret_steps("a\r\nb"), 3);
        assert_eq!(caret_steps("e\u{301}\u{1F44D}\u{1F3FD}"), 2);
    }

    #[test]
    fn combos() {
        assert_eq!(parse_combo("ctrl+shift+r"), Ok((MOD_CONTROL | MOD_SHIFT, b'R' as u32)));
        assert_eq!(parse_combo(" Ctrl + Shift + Space "), Ok((MOD_CONTROL | MOD_SHIFT, 32)));
        assert_eq!(parse_combo("win+f12"), Ok((MOD_WIN, 123)));
        assert_eq!(parse_combo("alt+f1"), Ok((MOD_ALT, 112)));
        assert!(parse_combo("r").is_err(), "needs a modifier");
        assert!(parse_combo("ctrl+").is_err());
        assert!(parse_combo("ctrl+a+b").is_err());
        assert!(parse_combo("ctrl+f13").is_err());
        assert!(parse_combo("ctrl+nonsense").is_err());
        assert!(parse_combo("").is_err());
    }

    #[test]
    fn fullscreen_detection() {
        let mon = (0, 0, 1920, 1080);
        assert!(looks_fullscreen((0, 0, 1920, 1080), mon, 0x9000_0000 & !WS_CAPTION, "UnityWndClass"));
        assert!(!looks_fullscreen((0, 0, 1920, 1080), mon, 0x16CF_0000, "Chrome_WidgetWin_1"), "maximized window has a caption");
        assert!(!looks_fullscreen((0, 0, 1920, 1080), mon, 0, "Progman"), "desktop is not a game");
        assert!(!looks_fullscreen((100, 100, 800, 600), mon, 0, "Game"));
        assert!(looks_fullscreen((-8, -8, 1928, 1088), mon, 0, "Game"), "bleeds over the edges");
        assert!(looks_fullscreen((0, 0, 1919, 1079), mon, 0, "Game"), "1 px short from DPI rounding");
        assert!(!looks_fullscreen((0, 0, 1900, 1040), mon, 0, "Game"));
        let work = (0, 0, 1920, 1040);
        assert!(looks_borderless_fill((0, 0, 1920, 1040), work, 0, "Game", true), "borderless fills work area");
        assert!(!looks_borderless_fill((0, 0, 1920, 1040), work, 0, "Game", false), "needs Windows to agree");
        assert!(!looks_borderless_fill((0, 0, 1920, 1040), work, WS_CAPTION, "Game", true));
    }

    #[test]
    fn poller_counts_new_presses_only_and_ignores_shortcuts() {
        use std::cell::RefCell;
        let down: RefCell<HashSet<u16>> = RefCell::new(HashSet::new());
        let read = |vk: u16| down.borrow().contains(&vk);
        let mut p = KeyPoller::default();

        down.borrow_mut().insert(b'A' as u16);
        assert_eq!(p.step(&read), vec![KeyEvent::Char]);
        assert_eq!(p.step(&read), vec![], "held key is not a second press");
        down.borrow_mut().clear();
        assert_eq!(p.step(&read), vec![]);
        down.borrow_mut().insert(VK_BACK);
        assert_eq!(p.step(&read), vec![KeyEvent::Backspace]);
        down.borrow_mut().clear();
        p.step(&read);
        down.borrow_mut().insert(VK_RETURN);
        assert_eq!(p.step(&read), vec![KeyEvent::Enter]);
        down.borrow_mut().clear();
        p.step(&read);

        // Ctrl+C is a shortcut, not typing
        down.borrow_mut().extend([VK_LCONTROL, b'C' as u16]);
        assert_eq!(p.step(&read), vec![]);
        down.borrow_mut().clear();
        p.step(&read);

        // AltGr+2 (= @ on Nordic layouts): Windows reports RMENU + LCONTROL
        down.borrow_mut().extend([VK_RMENU, VK_LCONTROL, b'2' as u16]);
        assert_eq!(p.step(&read), vec![KeyEvent::Char], "AltGr counts as typing");
    }
}
