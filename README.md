<p align="center"><img src="docs/logo.svg" width="96" alt="AI Rewriter logo"></p>
<h1 align="center">AI Rewriter</h1>
<p align="center">A tiny bar above your taskbar. Hover it, pick a style, and the text you were typing is rewritten in place.</p>

<p align="center">
  <a href="../../releases/latest"><b>Download for Windows</b></a> &nbsp;·&nbsp;
  <a href="#how-it-works">How it works</a> &nbsp;·&nbsp;
  <a href="#providers">Providers</a> &nbsp;·&nbsp;
  <a href="#build-from-source">Build</a>
</p>

![The bar in dark and light mode](docs/bar-dark.png)

## What it does

Type in any app, hover the thin line at the bottom of your screen, choose **Rewrite, Professional, Casual, Polite, Shorter** or **Fix**, and the text box is replaced with the new version. `Ctrl+Z` undoes it.

- **Tiny and native.** About 1.4 MB, written in Rust. No Python, no Qt, no runtime to install.
- **Follows Windows.** The bar, tray icon and settings use your Windows accent colour and light or dark mode, and change when you do.
- **Stays out of the way.** Idle, it is a click-through line. It pauses in fullscreen apps and borderless-windowed games.
- **Your choice of AI.** Google Gemini (has a free tier), OpenAI, Anthropic, or a model running on your own PC.

![Accent colours](docs/accents.png)

## Download and install

1. Open the [latest release](../../releases/latest) and download `AI-Rewriter-Setup-*.exe`.
2. Run it. It installs for your user only (no admin rights), adds a Start Menu entry, can start with Windows, and can be removed from **Settings → Apps**.
3. Pick a provider and paste an API key (or choose a local model). Done.

Prefer no installer? Download `AI-Rewriter-Portable-*.exe` and run it from anywhere.

> The installer is not code-signed yet, so Windows SmartScreen may say "Unknown publisher". Choose **More info → Run anyway**.

## How it works

| Shortcut | Does |
|---|---|
| `Ctrl+Shift+Space` | Open the bar |
| `Ctrl+Shift+R` | Repeat the last rewrite |

The app copies your text (`Ctrl+A`, `Ctrl+C`), sends only that text to the provider you picked, and pastes the result back. It does not use a keyboard hook, never records what you type, and only talks to the network when you ask for a rewrite.

### Settings

A search box and one list: hover or use the arrow keys to pick a row, `Enter` to edit or toggle, `Ctrl+S` to save, `Ctrl+T` to test the connection, `Esc` to close. Settings live in `%APPDATA%\AIRewriter\config.json`.

## Providers

| Provider | Needs | Default model |
|---|---|---|
| Google Gemini | API key (free tier available) | `gemini-3.5-flash-lite` |
| OpenAI | API key | `gpt-4o-mini` |
| Anthropic | API key | `claude-haiku-5-5` |
| **Local model** | Nothing. Any OpenAI-compatible server | `llama3.2` |

For a local model, run [Ollama](https://ollama.com) (default address `http://localhost:11434/v1`) or LM Studio (`http://localhost:1234/v1`), choose **Local model** in Settings, and set the server address and model name if yours differ. Your text then never leaves your PC.

API keys are stored in plain text in your config file on your PC.

## Build from source

```
cargo build --release                       # Windows: target\release\ai-rewriter.exe
cargo build --release --target x86_64-pc-windows-gnu   # cross-compile from Linux/macOS (mingw-w64)
cargo test                                  # portable core and renderer, runs anywhere
cargo run --bin preview -- out              # PNGs of every bar state
cargo run --bin gen_assets -- assets        # logo: svg, png, ico
makensis -DVERSION=0.4.0 installer/ai-rewriter.nsi   # installer (NSIS 3)
```

Pushing a tag such as `v0.4.0` makes GitHub Actions build the installer and attach it to a release.

### Layout

`core.rs` providers, prompts, config · `logic.rs` hover, typing and fullscreen rules · `render.rs` the bar (software renderer) · `theme.rs` accent-aware palette · `win/` Win32 layer (bar window, tray, hotkeys, settings).

## Status

The platform-independent parts (providers, config, hover and fullscreen logic, rendering) are covered by `cargo test`. The Win32 layer compiles for Windows and is tested by hand, so small runtime bugs are possible. Please open an issue.

## Notes on the Rust port

This is a rewrite of an earlier Python / PySide6 app (116 MB). Behaviour was kept, with two deliberate changes: Anthropic's output limit was raised from 2048 to 4096 tokens, and a rewrite that a provider cut off at its length limit is now an error instead of being pasted over your text.
