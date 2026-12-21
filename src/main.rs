#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    std::process::exit(ai_rewriter::win::app::run());
}

#[cfg(not(windows))]
fn main() {
    eprintln!("AI Rewriter's window layer is Windows-only. The portable core builds and tests everywhere: run `cargo test`.");
}
