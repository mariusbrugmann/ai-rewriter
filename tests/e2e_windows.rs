//! End-to-end: starts the real `ai-rewriter.exe`, points it at a mock AI server, and presses the
//! real shortcuts over a real text box whose quirks can be switched on (slow copy, slow paste,
//! broken undo, a clipboard manager holding the clipboard...).
//!
//! It takes over the keyboard focus and clipboard, so it only runs when asked:
//!   Windows:  set AIREWRITER_E2E=1 && cargo test --test e2e_windows
//!   Linux:    see .github/workflows/ci.yml (Wine + Xvfb)
//! Extra arguments pick scenarios by name.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    if std::env::var_os("AIREWRITER_E2E").is_none() {
        println!("e2e_windows: skipped (set AIREWRITER_E2E=1 to run)");
        return;
    }
    std::process::exit(e2e::run());
}

#[cfg(windows)]
mod e2e {
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering::SeqCst};
    use std::sync::Mutex;
    use std::thread::sleep;
    use std::time::{Duration, Instant};
    use windows::core::w;
    use windows::Win32::Foundation::*;
    use windows::Win32::System::DataExchange::{CloseClipboard, OpenClipboard};
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::*;

    // window handles
    static MAIN: AtomicIsize = AtomicIsize::new(0);
    static EDIT: AtomicIsize = AtomicIsize::new(0);
    static OTHER: AtomicIsize = AtomicIsize::new(0);
    static OTHER_EDIT: AtomicIsize = AtomicIsize::new(0);
    // quirks
    static COPY_DELAY: AtomicU64 = AtomicU64::new(0);
    static PASTE_DELAY: AtomicU64 = AtomicU64::new(0);
    static LOCK_AFTER_COPY: AtomicU64 = AtomicU64::new(0);
    static LINE_COPY: AtomicBool = AtomicBool::new(false);
    /// 0 = normal, 1 = Ctrl+Z ignored, 2 = needs two presses (first only removes the paste),
    /// 3 = brings the old text back but leaves the pasted text behind it, 4 = same with the
    /// caret after both
    static UNDO: AtomicU64 = AtomicU64::new(0);
    static REPLACED: Mutex<(usize, String)> = Mutex::new((0, String::new()));
    static UNDOS_SEEN: AtomicU64 = AtomicU64::new(0);
    // mock AI
    static AI_DELAY: AtomicU64 = AtomicU64::new(0);
    static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static REPLY: Mutex<String> = Mutex::new(String::new());

    fn ms(n: u64) {
        sleep(Duration::from_millis(n))
    }
    fn h(a: &AtomicIsize) -> HWND {
        HWND(a.load(SeqCst) as *mut _)
    }
    fn send(hw: HWND, m: u32, wp: usize, lp: isize) -> isize {
        unsafe { SendMessageW(hw, m, Some(WPARAM(wp)), Some(LPARAM(lp))).0 }
    }
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    fn text_of(hw: HWND) -> String {
        let mut b = vec![0u16; 20_000];
        let n = send(hw, WM_GETTEXT, b.len(), b.as_mut_ptr() as isize) as usize;
        String::from_utf16_lossy(&b[..n])
    }
    fn selection(hw: HWND) -> (usize, usize) {
        let (mut a, mut b) = (0u32, 0u32);
        send(hw, 0xB0, &mut a as *mut _ as usize, &mut b as *mut _ as isize);
        (a as usize, b as usize)
    }

    unsafe extern "system" fn box_proc(hw: HWND, m: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
        let ctrl = unsafe { GetKeyState(0x11) } < 0;
        let shift = unsafe { GetKeyState(0x10) } < 0;
        if m == WM_CHAR && (ctrl || wp.0 < 8) {
            return LRESULT(0);
        }
        if m == WM_KEYDOWN && ctrl && !shift {
            match wp.0 as u8 {
                b'A' => {
                    send(hw, 0xB1, 0, -1);
                    return LRESULT(0);
                }
                b'C' => {
                    ms(COPY_DELAY.load(SeqCst));
                    let (a, b) = selection(hw);
                    let all: Vec<u16> = text_of(hw).encode_utf16().collect();
                    let (mut a, mut b) = (a, b);
                    if a == b && LINE_COPY.load(SeqCst) {
                        (a, b) = (0, all.len()); // like VS Code: no selection copies the line
                        let _c = clipboard_win::Clipboard::new_attempts(20);
                        let f = clipboard_win::register_format("MSDEVLineSelect").unwrap();
                        let _ = clipboard_win::raw::empty();
                        let _ = clipboard_win::raw::set_string_with(&String::from_utf16_lossy(&all[a..b]), clipboard_win::options::NoClear);
                        let _ = clipboard_win::raw::set_without_clear(f.get(), &[1u8]);
                        return LRESULT(0);
                    }
                    if a != b {
                        let _ = clipboard_win::set_clipboard_string(&String::from_utf16_lossy(&all[a..b]));
                        let lock = LOCK_AFTER_COPY.load(SeqCst);
                        if lock > 0 {
                            std::thread::spawn(move || unsafe {
                                while OpenClipboard(None).is_err() {}
                                ms(lock);
                                let _ = CloseClipboard();
                            });
                            ms(5);
                        }
                    }
                    return LRESULT(0);
                }
                b'V' => {
                    ms(PASTE_DELAY.load(SeqCst));
                    if let Ok(t) = clipboard_win::get_clipboard_string() {
                        let (a, b) = selection(hw);
                        let all: Vec<u16> = text_of(hw).encode_utf16().collect();
                        *REPLACED.lock().unwrap() = (a, String::from_utf16_lossy(&all[a..b]));
                        send(hw, 0xC2, 1, wide(&t).as_ptr() as isize);
                    }
                    return LRESULT(0);
                }
                b'Z' => {
                    UNDOS_SEEN.fetch_add(1, SeqCst);
                    match UNDO.load(SeqCst) {
                        0 => {
                            send(hw, 0xC7, 0, 0);
                        }
                        3 | 4 if UNDOS_SEEN.load(SeqCst) == 1 => {
                            let (at, old) = REPLACED.lock().unwrap().clone();
                            send(hw, 0xB1, at, at as isize);
                            send(hw, 0xC2, 1, wide(&old).as_ptr() as isize);
                            let end = at + old.encode_utf16().count();
                            if UNDO.load(SeqCst) == 3 {
                                send(hw, 0xB1, at, end as isize);
                            } else {
                                let end = end + REPLY.lock().unwrap().len();
                                send(hw, 0xB1, end, end as isize);
                            }
                        }
                        2 if UNDOS_SEEN.load(SeqCst) == 1 => {
                            send(hw, WM_SETTEXT, 0, wide("").as_ptr() as isize);
                        }
                        _ => {}
                    }
                    return LRESULT(0);
                }
                _ => {}
            }
        }
        unsafe { DefSubclassProc(hw, m, wp, lp) }
    }
    unsafe extern "system" fn wnd(hw: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if m == WM_SETFOCUS {
            unsafe {
                let _ = SetFocus(GetWindow(hw, GW_CHILD).ok());
            }
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hw, m, wp, lp) }
    }

    fn make_window(y: i32) -> (isize, isize) {
        unsafe {
            let hw = CreateWindowExW(WINDOW_EX_STYLE(0), w!("E2EBox"), w!("box"), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 20, y, 500, 160, None, None, None, None).unwrap();
            let ed = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), w!(""), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x4 | 0x40), 0, 0, 480, 120, Some(hw), None, None, None).unwrap();
            let _ = SetWindowSubclass(ed, Some(box_proc), 1, 0);
            (hw.0 as isize, ed.0 as isize)
        }
    }

    fn serve() -> u16 {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let (mut buf, mut tmp) = (Vec::new(), [0u8; 4096]);
                let body = loop {
                    let n = s.read(&mut tmp).unwrap_or(0);
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..p]).to_lowercase();
                        let cl: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).map(|v| v.trim().parse().unwrap()).unwrap_or(0);
                        if buf.len() >= p + 4 + cl {
                            break buf[p + 4..].to_vec();
                        }
                    }
                    if n == 0 {
                        break vec![];
                    }
                };
                let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                ASKED.lock().unwrap().push(v["messages"][1]["content"].as_str().unwrap_or("?").to_string());
                ms(AI_DELAY.load(SeqCst));
                let out = serde_json::json!({"choices":[{"message":{"content": *REPLY.lock().unwrap()}}]}).to_string();
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
            }
        });
        port
    }

    // ── driving ──

    fn key(vk: u16, up: bool) {
        let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() };
        unsafe { SendInput(&[INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }], std::mem::size_of::<INPUT>() as i32) };
    }
    fn chord(keys: &[u16], hold: u64) {
        keys.iter().for_each(|&k| key(k, false));
        ms(hold);
        keys.iter().rev().for_each(|&k| key(k, true));
    }
    fn focus(hw: HWND) {
        unsafe {
            let _ = SetForegroundWindow(hw);
        }
        ms(80);
    }
    fn hotkey() {
        chord(&[0x11, 0x10, b'R' as u16], 40);
    }
    fn undo() {
        chord(&[0x11, b'Z' as u16], 40);
    }

    /// Put `text` in the box, select `sel`, set what the AI answers, reset all quirks.
    fn setup(text: &str, sel: Option<(usize, usize)>, reply: &str) {
        for a in [&COPY_DELAY, &PASTE_DELAY, &LOCK_AFTER_COPY, &UNDO, &UNDOS_SEEN, &AI_DELAY] {
            a.store(0, SeqCst);
        }
        LINE_COPY.store(false, SeqCst);
        ASKED.lock().unwrap().clear();
        *REPLY.lock().unwrap() = reply.into();
        let _ = clipboard_win::set_clipboard_string("OLD CLIPBOARD");
        send(h(&OTHER_EDIT), WM_SETTEXT, 0, wide("").as_ptr() as isize);
        focus(h(&OTHER)); 
        ms(300);
        focus(h(&MAIN));
        send(h(&EDIT), WM_SETTEXT, 0, wide(text).as_ptr() as isize);
        let end = text.encode_utf16().count();
        let (a, b) = sel.unwrap_or((end, end));
        send(h(&EDIT), 0xB1, a, b as isize);
        ms(300);
    }
    fn wait_text(want: &str, max: u64) -> bool {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(max) {
            if text_of(h(&EDIT)) == want {
                return true;
            }
            ms(30);
        }
        false
    }
    fn asked() -> Vec<String> {
        ASKED.lock().unwrap().clone()
    }
    fn clip() -> String {
        clipboard_win::get_clipboard_string().unwrap_or_else(|_| "<none>".into())
    }
    fn expect_text(want: &str) -> Result<(), String> {
        if wait_text(want, 5000) { Ok(()) } else { Err(format!("box is {:?}, wanted {want:?}; AI was asked {:?}", text_of(h(&EDIT)), asked())) }
    }
    fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
        if ok { Ok(()) } else { Err(why()) }
    }

    type R = Result<(), String>;
    const SCENARIOS: &[(&str, fn() -> R)] = &[
        ("highlight_only", || {
            setup("one two three", Some((4, 7)), "TWO");
            hotkey();
            expect_text("one TWO three")?;
            ms(2500);
            check(clip() == "OLD CLIPBOARD", || format!("clipboard is {:?}", clip()))
        }),
        ("whole_box", || {
            setup("one two three", None, "ALL NEW");
            hotkey();
            expect_text("ALL NEW")
        }),
        ("highlight_keeps_trailing_space", || {
            setup("one two three", Some((4, 8)), "TWO");
            hotkey();
            expect_text("one TWO three")
        }),
        ("highlight_in_slow_app", || {
            setup("one two three", Some((4, 7)), "TWO");
            COPY_DELAY.store(1000, SeqCst);
            hotkey();
            wait_text("one TWO three", 7000);
            expect_text("one TWO three")
        }),
        ("highlight_with_clipboard_manager", || {
            setup("one two three", Some((4, 7)), "TWO");
            LOCK_AFTER_COPY.store(900, SeqCst);
            hotkey();
            expect_text("one TWO three")
        }),
        ("highlight_with_keys_held", || {
            setup("one two three", Some((4, 7)), "TWO");
            chord(&[0x11, 0x10, b'R' as u16], 2500);
            expect_text("one TWO three")
        }),
        ("editor_that_copies_line_without_selection", || {
            setup("one two three", None, "ALL NEW");
            LINE_COPY.store(true, SeqCst);
            hotkey();
            expect_text("ALL NEW")
        }),
        ("line_breaks_survive", || {
            setup("a\r\nb", None, "A\nB");
            hotkey();
            expect_text("A\r\nB")
        }),
        ("slow_paste_gets_the_rewrite", || {
            setup("one two three", Some((4, 7)), "TWO");
            PASTE_DELAY.store(700, SeqCst);
            hotkey();
            wait_text("one TWO three", 4000);
            expect_text("one TWO three")
        }),
        ("switching_windows_while_waiting", || {
            setup("one two three", Some((4, 7)), "TWO");
            AI_DELAY.store(1200, SeqCst);
            hotkey();
            ms(700);
            focus(h(&OTHER));
            ms(2500);
            let o = text_of(h(&OTHER_EDIT));
            check(o.is_empty(), || format!("pasted into the wrong window: {o:?}"))?;
            check(clip() == "TWO", || format!("rewrite was lost, clipboard is {:?}", clip()))
        }),
        ("selection_lost_while_waiting", || {
            setup("one two three", Some((4, 7)), "TWO");
            AI_DELAY.store(1200, SeqCst);
            hotkey();
            ms(700);
            send(h(&EDIT), 0xB1, 0, 0);
            ms(3500);
            let t = text_of(h(&EDIT));
            check(t == "one two three", || format!("inserted in the wrong place: {t:?}"))?;
            check(clip() == "TWO", || format!("rewrite was lost, clipboard is {:?}", clip()))
        }),
        ("copied_files_survive", || {
            setup("one two three", Some((4, 7)), "TWO");
            {
                let _c = clipboard_win::Clipboard::new_attempts(20);
                let _ = clipboard_win::raw::empty();
                let _ = clipboard_win::raw::set_without_clear(8, &[40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9, 9, 9, 9]);
            }
            hotkey();
            expect_text("one TWO three")?;
            ms(2500);
            check(clipboard_win::is_format_avail(8), || "the copied image is gone".into())
        }),
        ("undo_native", || {
            setup("one two three", Some((4, 7)), "TWO");
            hotkey();
            expect_text("one TWO three")?;
            ms(1500);
            undo();
            expect_text("one two three")?;
            ms(3500);
            expect_text("one two three")?;
            let sel = selection(h(&EDIT));
            check(sel.0 == sel.1 || sel == (4, 7), || format!("selection was left at {sel:?}"))
        }),
        ("undo_right_away", || {
            setup("one two three", None, "ALL NEW");
            hotkey();
            expect_text("ALL NEW")?;
            ms(60);
            undo();
            expect_text("one two three")?;
            ms(2500);
            expect_text("one two three")
        }),
        ("undo_broken_app_whole_box", || {
            setup("one two three", None, "ALL NEW");
            UNDO.store(1, SeqCst);
            hotkey();
            expect_text("ALL NEW")?;
            ms(1500);
            undo();
            expect_text("one two three")
        }),
        ("undo_broken_app_highlight", || {
            setup("one two\r\n\u{1F600} three", Some((4, 11)), "TWO\nx\u{1F600}");
            UNDO.store(1, SeqCst);
            hotkey();
            expect_text("one TWO\r\nx\u{1F600} three")?;
            ms(1500);
            undo();
            expect_text("one two\r\n\u{1F600} three")
        }),
        ("undo_two_step_app", || {
            setup("one two three", None, "ALL NEW");
            UNDO.store(2, SeqCst);
            hotkey();
            expect_text("ALL NEW")?;
            ms(1500);
            undo();
            expect_text("one two three")
        }),
        ("undo_half_done_highlight", || {
            setup("one two three", Some((4, 7)), "TWO!");
            UNDO.store(3, SeqCst);
            hotkey();
            expect_text("one TWO! three")?;
            ms(1500);
            undo();
            expect_text("one two three")
        }),
        ("undo_half_done_whole_box", || {
            setup("one two three", None, "ALL NEW");
            UNDO.store(3, SeqCst);
            hotkey();
            expect_text("ALL NEW")?;
            ms(1500);
            undo();
            expect_text("one two three")
        }),
        ("undo_half_done_caret_at_the_end", || {
            setup("one two three", Some((4, 7)), "TWO!");
            UNDO.store(4, SeqCst);
            hotkey();
            expect_text("one TWO! three")?;
            ms(1500);
            undo();
            expect_text("one two three")
        }),
        ("undo_after_typing_is_left_to_the_app", || {
            setup("one two three", None, "NEW");
            UNDO.store(1, SeqCst);
            hotkey();
            expect_text("NEW")?;
            ms(1500);
            chord(&[b'Q' as u16], 60);
            ms(300);
            undo();
            ms(1500);
            let t = text_of(h(&EDIT));
            check(t.eq_ignore_ascii_case("NEWq") && UNDOS_SEEN.load(SeqCst) == 1, || format!("{t:?}, the app saw {} undos", UNDOS_SEEN.load(SeqCst)))
        }),
    ];

    pub fn run() -> i32 {
        let only: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with('-')).collect();
        let port = serve();
        let dir = std::env::temp_dir().join("airewriter-e2e");
        let _ = std::fs::create_dir_all(&dir);
        let cfg = serde_json::json!({"provider":"local","local_url":format!("http://127.0.0.1:{port}/v1"),"first_run_done":true,"reminder_enabled":false,"pause_in_fullscreen":false});
        std::fs::write(dir.join("config.json"), cfg.to_string()).unwrap();
        let exe = std::env::var("AIREWRITER_EXE").unwrap_or_else(|_| env!("CARGO_BIN_EXE_ai-rewriter").into());
        let mut app = std::process::Command::new(exe).env("AIREWRITER_CONFIG_DIR", &dir).env_remove("HTTP_PROXY").env_remove("http_proxy").env_remove("ALL_PROXY").env_remove("all_proxy").spawn().unwrap();

        let ui = std::thread::spawn(|| unsafe {
            let wc = WNDCLASSW { lpfnWndProc: Some(wnd), lpszClassName: w!("E2EBox"), ..Default::default() };
            RegisterClassW(&wc);
            let (o, oe) = make_window(300);
            let (m, me) = make_window(20);
            OTHER.store(o, SeqCst);
            OTHER_EDIT.store(oe, SeqCst);
            EDIT.store(me, SeqCst);
            MAIN.store(m, SeqCst);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        while MAIN.load(SeqCst) == 0 {
            ms(20);
        }
        ms(2500);
        let mut failed = 0;
        for (name, f) in SCENARIOS {
            if !only.is_empty() && !only.iter().any(|o| name.contains(o.as_str()) || o.strip_prefix('^').is_some_and(|p| name.starts_with(p))) {
                continue;
            }
            match f() {
                Ok(()) => println!("ok    {name}"),
                Err(e) => {
                    failed += 1;
                    println!("FAIL  {name}: {e}");
                }
            }
            ms(1500);
        }
        let _ = app.kill();
        drop(ui);
        println!("{failed} failed");
        failed
    }
}
