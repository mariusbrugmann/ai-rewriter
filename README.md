<p align="center"><img src="docs/logo.svg" width="88" alt=""></p>
<h1 align="center">AI Rewriter</h1>
<p align="center">A small bar above the Windows taskbar.<br>Highlight text in any app, pick a style, and the new version takes its place.</p>

<p align="center">
  <a href="../../releases/latest"><b>Download for Windows</b></a> &nbsp;·&nbsp;
  <a href="https://mariusbrugmann.github.io/ai-rewriter/"><b>Website and demo</b></a> &nbsp;·&nbsp;
  <a href="#how-it-works">How it works</a> &nbsp;·&nbsp;
  <a href="#providers">AI services</a> &nbsp;·&nbsp;
  <a href="#build-from-source">Build</a>
</p>

<p align="center"><img src="docs/demo.gif" width="720" alt="A sentence is highlighted in a message, the bar opens, Polite is clicked, the sentence is replaced, and Ctrl+Z brings the original back."></p>

## What it does

Hover the thin line at the bottom of your screen and choose **Rewrite, Professional, Casual, Polite, Shorter** or **Fix**. If you highlighted something, only that changes. If you didn't, the whole text box is rewritten. `Ctrl+Z` brings your words back.

- **Small and native.** One program of about 1.5 MB, written in Rust. There is no runtime to install.
- **Follows Windows.** The bar, tray icon and settings use your accent colour and light or dark mode, and change when you do.
- **Stays out of the way.** When idle it is a line that clicks pass through. It hides in games and fullscreen apps, including a browser in fullscreen, unless you turn game mode off.
- **Your choice of AI.** Google Gemini (has a free tier), OpenAI, Anthropic, or a model running on your own PC.

![The open bar in five Windows accent colours](docs/accents.png)

## Download and install

1. Open the [latest release](../../releases/latest) and download `AI-Rewriter-Setup-*.exe`.
2. Run it. It installs for your user only (no admin rights), adds a Start Menu entry, can start with Windows, and can be removed from **Settings → Apps**.
3. Pick a provider and paste an API key (or choose a local model). Done.

Releases from 0.5.0 on also include `AI-Rewriter-Portable-*.exe`, which runs from anywhere without installing.

> The installer is not code-signed yet, so Windows SmartScreen may say "Unknown publisher". Choose **More info → Run anyway**.

## How it works

| Shortcut | Does |
|---|---|
| `Ctrl+Shift+Space` | Open the bar |
| `Ctrl+Shift+R` | Repeat the last rewrite |

1. The app copies what you highlighted. Only if nothing is highlighted does it select the whole text box.
2. It sends that text to the service you picked.
3. It checks that you are still in the same window, then pastes the result and puts back what you had copied before.

**Undo.** Your original stays in memory until your next edit, for up to five minutes. During that time `Ctrl+Z` in that window goes through AI Rewriter: it lets the app undo first, checks the text, and puts the original back if the app didn't.

**Where it doesn't work.** Terminal windows, and apps you run as administrator.

### Privacy

- Only the text you ask it to rewrite is sent, and only to the service you picked. With a local model it stays on your PC.
- There is no keyboard hook. To know when to pulse, the bar counts key presses without looking at which letters they are. Turn the pulse off and it stops counting.
- The rewritten text is kept out of Windows clipboard history. Your original may still appear there, because the other app is the one that copies it.
- API keys are stored in plain text in your config file.

### Settings

A search box and one list: hover or use the arrow keys to pick a row, `Enter` to edit or toggle, `Ctrl+S` to save, `Ctrl+T` to test the connection, `Esc` to close. If you have unsaved changes, it asks before closing.

Settings live in `%APPDATA%\AIRewriter\config.json`. To change the shortcuts, edit `hotkey_show` and `hotkey_rewrite` there, then restart the app.

## Providers

| Provider | Needs | Default model |
|---|---|---|
| Google Gemini | API key (free tier available) | `gemini-3.5-flash-lite` |
| OpenAI | API key | `gpt-4o-mini` |
| Anthropic | API key | `claude-haiku-5-5` |
| **Local model** | Nothing. Any OpenAI-compatible server | `llama3.2` |

For a local model, run [Ollama](https://ollama.com) (default address `http://localhost:11434/v1`) or LM Studio (`http://localhost:1234/v1`), choose **Local model** in Settings, and set the server address and model name if yours differ. Your text then never leaves your PC.

## Build from source

```bash
cargo build --release                                  # on Windows: target\release\ai-rewriter.exe
cargo build --release --target x86_64-pc-windows-gnu   # from Linux or macOS (needs mingw-w64)
cargo test                                             # the parts that run anywhere
cargo run --bin preview -- out                         # PNGs of every bar state
cargo run --bin gen_assets -- assets                   # logo as svg, png and ico
```

For the installer, build the release on Windows first, then run NSIS 3:

```bash
makensis -DVERSION=0.5.0 installer/ai-rewriter.nsi
```

Pushing a tag such as `v0.5.0` makes GitHub Actions build the installer and the portable program and attach both to a release.

### Layout

`core.rs` providers, prompts, config · `logic.rs` hover, typing and fullscreen rules · `render.rs` the bar (software renderer) · `theme.rs` accent-aware palette · `win/` Win32 layer (bar window, tray, hotkeys, settings), with copying, pasting and undo in `win/edit.rs`.

## Tests

`cargo test` covers the services, config, hover and fullscreen rules, and drawing. `tests/e2e_windows.rs` runs the real program against small test windows: highlighting, undo, slow apps, held keys and a busy clipboard. It takes over the keyboard and clipboard, so it only runs with `AIREWRITER_E2E=1`. GitHub Actions runs both on every push.

The tests can't cover every app. If a rewrite or undo goes wrong somewhere, please [open an issue](../../issues) and name the app.

## History

This is a rewrite of an earlier Python / PySide6 app (116 MB). A rewrite that a service cuts off at its length limit is now an error instead of being pasted over your text.
