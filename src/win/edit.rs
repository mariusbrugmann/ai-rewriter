//! Everything that touches the user's text: copying it out, pasting the rewrite back, undoing it.
//! Runs on worker threads. The rule throughout: look before overwriting. If the text isn't where
//! we left it, the result goes to the clipboard and the user is told, instead of being pasted blind.

use super::sys::*;
use crate::core::{self, Client, Config, RewriteError};
use crate::logic::*;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const C: u16 = b'C' as u16;
const A: u16 = b'A' as u16;
const V: u16 = b'V' as u16;
const Z: u16 = b'Z' as u16;
/// How long the target app gets to read the pasted text before the old clipboard comes back.
const RESTORE_AFTER: Duration = Duration::from_millis(1500);

fn ms(n: u64) {
    std::thread::sleep(Duration::from_millis(n));
}
fn until(limit_ms: u64, step_ms: u64, mut ok: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(limit_ms);
    loop {
        if ok() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        ms(step_ms);
    }
}

// ── the user's own clipboard, set aside while we borrow it ──

struct Saved {
    snap: ClipSnapshot,
    /// Clipboard sequence number after our last use. If it differs later, someone else
    /// (the user, usually) copied something, and that must not be overwritten.
    seq: u32,
}
static SAVED: Mutex<Option<Saved>> = Mutex::new(None);
static BORROW: AtomicU32 = AtomicU32::new(0);

fn saved() -> std::sync::MutexGuard<'static, Option<Saved>> {
    SAVED.lock().unwrap_or_else(|e| e.into_inner())
}
fn clip_borrow() {
    BORROW.fetch_add(1, SeqCst); // cancels a pending delayed return
    let mut s = saved();
    if !matches!(&*s, Some(x) if x.seq == clip_seq()) {
        let snap = ClipSnapshot::take();
        *s = Some(Saved { snap, seq: clip_seq() });
    }
}
fn clip_touched() {
    if let Some(s) = saved().as_mut() {
        s.seq = clip_seq();
    }
}
/// Give the clipboard back now. Also called when the app quits.
pub fn clip_return() {
    if let Some(s) = saved().take() {
        if s.seq == clip_seq() {
            s.snap.restore();
        }
    }
}
fn clip_return_later() {
    let ticket = BORROW.load(SeqCst);
    std::thread::spawn(move || {
        std::thread::sleep(RESTORE_AFTER);
        if BORROW.load(SeqCst) == ticket {
            clip_return();
        }
    });
}
/// Leave `text` on the clipboard for the user instead of returning the old contents.
fn clip_hand_over(text: &str) {
    let _ = clip_set(text, false);
    *saved() = None;
}

// ── keys ──

fn keys_released(also: Option<u16>, limit_ms: u64) -> bool {
    until(limit_ms, 15, || !modifiers_down() && !also.is_some_and(is_down))
}

/// Focus is on `target` (bringing it back if one of our own windows or the taskbar had it).
fn on_target(target: isize) -> bool {
    let fg = foreground();
    if fg == target {
        return true;
    }
    if fg != 0 && !is_own_window(fg) && !is_taskbar(fg) {
        return false; // the user went somewhere else on purpose
    }
    focus_window(target);
    let ok = until(600, 20, || foreground() == target);
    ms(80);
    ok
}

// ── copying ──

enum Copied {
    Text(String),
    Nothing,
    NotText,
}

/// Press Ctrl+C and report what arrived. "Arrived" means the clipboard's sequence number moved,
/// so an old clipboard, a locked one or a slow app can't be mistaken for the selection.
fn copy_selection(target: isize) -> Copied {
    let before = clip_seq();
    let mut arrived = false;
    for wait in [450, 350] {
        send_combo(&[VK_CONTROL], C);
        arrived = until(wait, 10, || clip_seq() != before);
        if !arrived {
            wait_until_idle(target, 3000); // a busy app hasn't seen the key yet
            arrived = until(40, 10, || clip_seq() != before);
        }
        if arrived {
            break;
        }
    }
    if !arrived {
        return Copied::Nothing;
    }
    // Another program (clipboard history, remote desktop) may hold the clipboard for a moment,
    // and some apps empty it first and fill it a little later.
    let mut got = Clip::Locked;
    until(2000, 20, || {
        got = clip_read();
        !matches!(got, Clip::Locked)
    });
    if matches!(got, Clip::Empty) {
        until(250, 20, || {
            got = clip_read();
            matches!(got, Clip::Text(_) | Clip::Other)
        });
    }
    clip_touched();
    match got {
        Clip::Text(t) if !t.trim().is_empty() => Copied::Text(t),
        Clip::Other => Copied::NotText,
        _ => Copied::Nothing,
    }
}

fn copied_is(target: isize, want: &str) -> bool {
    matches!(copy_selection(target), Copied::Text(t) if same_text(&t, want))
}

fn select_all(target: isize) {
    send_combo(&[VK_CONTROL], A);
    ms(100);
    wait_until_idle(target, 1000);
}

fn paste(target: isize, text: &str) -> Result<(), RewriteError> {
    if !clip_set(text, true) {
        return Err(RewriteError::new("Another program is blocking the clipboard. Try again."));
    }
    clip_touched();
    ms(30);
    send_combo(&[VK_CONTROL], V);
    ms(60);
    wait_until_idle(target, 1500);
    Ok(())
}

// ── rewrite ──

/// What is needed to take a rewrite back. Kept in memory only, and dropped as soon as you type.
#[derive(Clone)]
pub struct Undo {
    pub target: isize,
    original: String,
    pasted: String,
    whole_box: bool,
}

pub fn rewrite(cfg: &Config, client: &Client, target: isize, style: &str, hotkey: Option<u16>) -> Result<Undo, RewriteError> {
    if !keys_released(hotkey, 5000) {
        return Err(RewriteError::new("Let go of the shortcut keys, then try again."));
    }
    if !on_target(target) {
        return Err(RewriteError::new("Click in the text box you want to rewrite first."));
    }
    clip_borrow();
    let mut whole_box = false;
    let r = rewrite_inner(cfg, client, target, style, &mut whole_box);
    match &r {
        Ok(_) => clip_return_later(),
        Err(_) => {
            if whole_box && foreground() == target {
                // we selected everything ourselves: un-select so typing doesn't wipe it
                send_combo(&[VK_CONTROL], VK_END);
            }
            clip_return();
        }
    }
    r
}

fn rewrite_inner(cfg: &Config, client: &Client, target: isize, style: &str, whole_box: &mut bool) -> Result<Undo, RewriteError> {
    // Highlighted text first; only if nothing is highlighted, everything in the box.
    let mut got = copy_selection(target);
    if matches!(got, Copied::Nothing) {
        select_all(target);
        *whole_box = true;
        got = copy_selection(target);
    }
    let text = match got {
        Copied::Text(t) => t,
        Copied::NotText => return Err(RewriteError::new("That isn't text. Highlight some text and try again.")),
        Copied::Nothing => return Err(RewriteError::new("Couldn't find any text to rewrite. Click in the text box first.")),
    };

    let new_text = to_crlf(&client.rewrite(&text, style, cfg)?);

    // The reply can take a while. Only paste if the same text is still selected in the same window.
    if clip_seq() != saved().as_ref().map_or(0, |s| s.seq) {
        clip_borrow(); // you copied something meanwhile: that is now the clipboard to give back
    }
    if !on_target(target) {
        clip_hand_over(&new_text);
        return Err(RewriteError::new("You switched windows, so nothing was replaced. The rewrite is on your clipboard."));
    }
    if !keys_released(None, 3000) || !copied_is(target, &text) {
        clip_hand_over(&new_text);
        *whole_box = false;
        return Err(RewriteError::new("The text or selection changed, so nothing was replaced. The rewrite is on your clipboard."));
    }
    if let Err(e) = paste(target, &new_text) {
        clip_hand_over(&new_text);
        return Err(e);
    }
    Ok(Undo { target, original: to_crlf(&text), pasted: new_text, whole_box: *whole_box })
}

// ── undo ──

/// Tap Ctrl+Z without letting go of a Ctrl the user is still holding.
pub fn tap_undo() {
    if is_down(VK_CONTROL) {
        send_combo(&[], Z);
    } else {
        send_combo(&[VK_CONTROL], Z);
    }
}

/// The app's own undo goes first, because it also brings back formatting. Then we check, and
/// where it did nothing (or only half the job) we put the original text back ourselves.
/// `moved`: the caret may no longer be where the paste left it.
pub fn undo(u: &Undo, moved: bool) -> Result<(), RewriteError> {
    tap_undo();
    ms(120);
    wait_until_idle(u.target, 1500);
    if !keys_released(Some(Z), 3000) || foreground() != u.target {
        return Ok(()); // the app's own undo is all we can do
    }
    clip_borrow();
    let r = if u.whole_box { check_whole(u, moved) } else { check_part(u, moved) };
    match &r {
        Ok(()) => clip_return_later(),
        Err(_) => clip_hand_over(&u.original),
    }
    r
}

fn check_whole(u: &Undo, moved: bool) -> Result<(), RewriteError> {
    select_all(u.target);
    let repair = match copy_selection(u.target) {
        // still there: undo did nothing, or brought the original back *next to* the rewrite,
        // which is what classic Windows text boxes do
        Copied::Text(t) => to_lf(&t).contains(&to_lf(&u.pasted)) && !same_text(&t, &u.original),
        Copied::Nothing => !moved, // first undo step only removed the rewrite
        Copied::NotText => false,
    };
    if repair {
        return paste(u.target, &u.original).map_err(|_| cant_undo());
    }
    send_combo(&[VK_CONTROL], VK_END);
    Ok(())
}

fn check_part(u: &Undo, moved: bool) -> Result<(), RewriteError> {
    let put_back = || paste(u.target, &u.original).map_err(|_| cant_undo());
    // Most apps re-select the text they brought back.
    if copied_is(u.target, &u.original) {
        return if rewrite_follows(u) { put_back() } else { Ok(()) };
    }
    if !moved {
        if select_back(u.target, &u.pasted) {
            return if original_precedes(u) || copied_is(u.target, &u.pasted) { put_back() } else { Err(cant_undo()) };
        }
        if select_back(u.target, &u.original) {
            if rewrite_follows(u) {
                return put_back();
            }
            send_combo(&[], VK_RIGHT);
            return Ok(());
        }
    }
    // Last resort: is the rewrite still in there somewhere?
    select_all(u.target);
    let still_there = matches!(copy_selection(u.target), Copied::Text(t) if to_lf(&t).contains(&to_lf(&u.pasted)));
    send_combo(&[VK_CONTROL], VK_END);
    if still_there { Err(cant_undo()) } else { Ok(()) }
}

/// The same with the rewrite selected: is the original already back, right in front of it?
fn original_precedes(u: &Undo) -> bool {
    let (pasted, both) = (to_lf(&u.pasted), to_lf(&format!("{}{}", u.original, u.pasted)));
    let n = caret_steps(&u.original);
    if n > 3000 {
        return false;
    }
    send_repeat(VK_SHIFT, VK_LEFT, n);
    wait_until_idle(u.target, 3000);
    ms(40);
    let Copied::Text(t) = copy_selection(u.target) else { return false };
    let t = to_lf(&t);
    if t == both {
        return true;
    }
    if let Some(extra) = t.strip_suffix(pasted.as_str()) {
        send_repeat(VK_SHIFT, VK_RIGHT, caret_steps(extra));
        wait_until_idle(u.target, 3000);
    }
    false
}

/// With the original selected: is the rewrite still there, right behind it? (Half an undo.)
/// If so both end up selected; if not, the selection is put back as it was.
fn rewrite_follows(u: &Undo) -> bool {
    let (original, both) = (to_lf(&u.original), to_lf(&format!("{}{}", u.original, u.pasted)));
    let n = caret_steps(&u.pasted);
    if n == 0 || n > 3000 {
        return false;
    }
    send_repeat(VK_SHIFT, VK_RIGHT, n);
    wait_until_idle(u.target, 3000);
    ms(40);
    let Copied::Text(t) = copy_selection(u.target) else { return false };
    let t = to_lf(&t);
    if t == both {
        return true;
    }
    if let Some(extra) = t.strip_prefix(original.as_str()) {
        send_repeat(VK_SHIFT, VK_LEFT, caret_steps(extra));
    }
    false
}

fn cant_undo() -> RewriteError {
    RewriteError::new("This app wouldn't undo it. Your original text is on the clipboard: paste it with Ctrl+V.")
}

/// Select the text just before the caret and make sure it is exactly `want`.
fn select_back(target: isize, want: &str) -> bool {
    let mut n = caret_steps(want);
    if n == 0 || n > 3000 {
        return false;
    }
    let want = to_lf(want);
    let mut taken = 0;
    // Apps disagree on how many steps an emoji takes, so correct the count from what was copied.
    for _ in 0..4 {
        send_repeat(VK_SHIFT, VK_LEFT, n);
        wait_until_idle(target, 3000);
        ms(40);
        let Copied::Text(t) = copy_selection(target) else { return false };
        let t = to_lf(&t);
        taken = caret_steps(&t);
        if t == want {
            return true;
        }
        if t.is_empty() || !want.ends_with(&t) {
            break;
        }
        n = caret_steps(&want[..want.len() - t.len()]);
    }
    // Walk the selection back to nothing. (A plain arrow key collapses it differently per app.)
    send_repeat(VK_SHIFT, VK_RIGHT, taken);
    false
}

/// Failures worth knowing about, without the user's text.
pub fn log_failure(e: &RewriteError) {
    core::log(&match e.status {
        Some(s) => format!("rewrite failed: HTTP {s}"),
        None => format!("rewrite failed: {}", e.message),
    });
}
