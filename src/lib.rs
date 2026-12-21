//! AI Rewriter - Rust port.
//!
//! Everything except `win` is platform-independent and is unit-tested on Linux/macOS CI.

pub mod core;
pub mod logic;
pub mod util;

#[cfg(windows)]
pub mod win;
pub mod theme;
pub mod logo;
pub mod shapes;
pub mod render;
