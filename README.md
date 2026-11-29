# Spectate

A desktop Twitch viewer in Rust and GPUI. One window, native video, chat beside it with 7TV emotes, no browser.

Status: M1 in progress. The shell resolves a live channel anonymously and plays it through mpv in the GPUI window. Quality switching, fullscreen, and the 10-minute runs still need verification.

## Why this exists

The web player is a browser tab pretending to be a TV. It carries the whole site, the recommendation rails, the ad stack, and a decoder path tuned for compatibility rather than latency. The Alternate Player extension showed that a small client fetching Twitch's HLS directly can start faster, buffer less, and give real control over quality and delay.

Spectate takes that idea out of the extension sandbox and into a native window.

## Shape

- GPUI 0.2.2 for the shell and chrome.
- mpv as a child window for video in v1. It plays every codec Twitch serves and does hardware decode on Windows.
- alhazen-gpui as the integrated-surface experiment later. It is young, so it does not gate v1.
- A Rust core that owns tokens, playlist selection, ad handling, chat, and emote resolution.
- Chat is part of v1: IRC read, badges, native and 7TV emotes. Sending comes in v2.
- Borderless fullscreen is one key away: F11 fills the monitor, Esc returns, controls hide.

The core does not know which renderer is attached. That is the one architectural rule worth keeping.

## Run

```
bash scripts/fetch-mpv.sh
cargo run -p spectate-app
```

mpv is not committed. The script fetches the pinned build into `tools/mpv`; set `SEVEN_ZIP` if 7-Zip is not on `PATH`, or point `SPECTATE_MPV` at another `mpv.exe`. Debug builds open on the bottom half of the secondary monitor. Set `SPECTATE_WINDOW_PLACEMENT=saved` for a normal window, or `secondary-bottom` to force the dev placement in a release build. Settings and `spectate.log` live in `%APPDATA%\Spectate`. `SPECTATE_AUTOPLAY=1` plays the saved channel on launch for the dev loop.

## Documents

| File | What it holds |
| --- | --- |
| `docs/PLAN.md` | Scope, decisions, crate layout, milestones, risks |
| `docs/PROTOCOL.md` | The Twitch playback pipeline as observed, with port notes |
| `docs/RESEARCH.md` | What was inspected, what the options cost, what to test first |

## What this is not

- Not a Twitch replacement. No browsing, no discovery feed, no uploads.
- Not a mobile app.
- Not a streaming tool.
- Not something to distribute with credentials or ad-skip branding.

Twitch's private endpoints and its ad-free playlist are undocumented. They can change without notice, and using them may breach the developer agreement. Read the risks section of the plan before writing code.

## Name

Spectate: what you do when you are not playing.
