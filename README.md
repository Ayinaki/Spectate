<h1 align="center">Spectate</h1>

<p align="center">
  <img src="assets/LOGO@2x.png" alt="Spectate" width="96">
</p>

<p align="center">
  <a href="https://github.com/Ayinaki/Spectate/actions/workflows/ci.yml"><img src="https://github.com/Ayinaki/Spectate/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
</p>

A native Windows Twitch viewer in Rust and GPUI. One window for the stream, the chat, and the channels you follow. No browser.

Spectate plays live channels through mpv, with hardware decode on by default, and reads chat over IRC with native Twitch and 7TV emotes. It also switches live and VOD quality without a restart, plays VODs, and opens a fresh full-quality session when an ad break takes over the current one.

## Screenshots

<p align="center">
  <img src="docs/images/spectate-home.png" alt="Spectate's home view with the chat column open" width="100%">
  <br>
  <em>The home view: channel search, the chat column, and the account row.</em>
</p>

<p align="center">
  <img src="docs/images/spectate-streamer.png" alt="Spectate watching Jynxzi with the chat column open" width="100%">
  <br>
  <em>Watching a streamer: the live video, the chat column, the followed-channel sidebar, and the channel bar.</em>
</p>

## Download

Windows x86_64 builds are on the [releases page](https://github.com/Ayinaki/Spectate/releases/latest). Download `Spectate-Setup-<version>.exe` and run it. The installer is per user, needs no administrator prompt, installs under `%LOCALAPPDATA%\Programs\Spectate`, and includes mpv. The portable zip is still there if you would rather not install.

Release builds check the latest release on launch and show an update button in the top bar when a newer installer exists. The installer is downloaded over HTTPS, checked against the release SHA-256, and run after playback stops. The 0.1.0 zip predates the installer and updater, so it needs one manual installer run; later builds update in place.

The build is unsigned, so Windows may show a SmartScreen warning.

## Status

Current release: 0.1.1. The v1 feature set is in and has run against live Twitch. Playback, metadata, quality switching, F11 and Esc, chat delivery, both 7TV sets, a mid-break switch to a clean 720p60 session, invalid-token handling, and the public profile query have all been checked live. VODs, seek previews, pairing login, followed channels, and settings are implemented.

Still open: completing the pairing login with a real Twitch account, a full player-bar pass, long-duration runs, monitor-to-monitor DPI movement, a busy animated-emote pass, and refresh recovery. `docs/PLAN.md` tracks the rest.

## What works

- Live playback through an mpv video window, with hardware decode on by default and a switch in the Stats panel.
- Quality switching for live and VODs from the channel bar, with a VOD switch keeping its playhead and pause state. The player bar shows the decoded resolution with the controls, and a stats panel has the full stream details.
- 2K (1440p) renditions when the streamer offers them and the viewer is signed in with a Twitch web session token. Twitch withholds 2K from anonymous players; a pairing-only login falls back to the lower listing.
- Read-only IRC chat with badges, native emotes, and 7TV channel and global sets, with a chat sidebar that slides in and out.
- Followed channels and an account row after a Twitch pairing-code login. Tokens are sealed with Windows DPAPI.
- VODs: watch history, channel archives, seek previews, muted ranges in red, and skip-muted.
- Borderless fullscreen on F11, and a windowed fill mode on F12.
- Ad breaks: Spectate opens a fresh full-quality session when the current one is in a break. If every full-quality session is in the break, it falls back to a labelled 360p preview and keeps retrying.
- Settings survive restarts: sidebar state, per-channel quality and volume, and VOD positions.

## Why this exists

The web player is a browser tab pretending to be a TV. It ships the whole site, the recommendation rails, the ad stack, and a decoder path built for compatibility rather than latency.

The Alternate Player extension showed that a small client talking to Twitch's HLS directly can start faster, buffer less, and give real control. Spectate takes that idea out of the extension sandbox and into a native window.

## How it is built

- GPUI 0.2.2 owns the shell and chrome.
- mpv owns video in a separate window. It plays every codec Twitch serves and keeps decoder crashes away from the UI.
- `spectate-twitch` owns tokens, playlist selection, ad handling, and session state.
- `spectate-chat` owns the IRC socket, parsing, and the native plus 7TV emote resolver.
- `spectate-player` is the renderer boundary: mpv today, alhazen-gpui later as an experiment.
- The core never imports mpv types, and the player never parses HLS.

## Run

Windows, Rust stable, and 7-Zip for the mpv download.

```
bash scripts/fetch-mpv.sh
cargo run -p spectate-app
```

`scripts/fetch-mpv.sh` downloads the pinned mpv build into `tools/mpv`. Set `SEVEN_ZIP` if 7-Zip is not on `PATH`, or point `SPECTATE_MPV` at another `mpv.exe`. `scripts/run.sh` builds and opens the dev window on the bottom half of the secondary display.

Settings and `spectate.log` live in `%APPDATA%\Spectate`. Debug builds use the secondary-display placement; set `SPECTATE_WINDOW_PLACEMENT=saved` for a normal window, or `secondary-bottom` in a release build. `SPECTATE_AUTOPLAY=1` starts the saved channel on launch. Debug builds can point the updater at a test feed with `SPECTATE_UPDATE_FEED=http://127.0.0.1:8000/latest.json`.

## Package an installer

Install Inno Setup 6.3 or newer and 7-Zip, then build the installer and its checksum:

```
VERSION=0.1.1 bash scripts/package-windows.sh
```

The version must match `crates/app/Cargo.toml`, and the output lands in `dist/`. The Installer workflow runs the same script on Windows and uploads the files as an artifact without creating a release; the Release workflow attaches them to a tagged release.

## Login

Playback is anonymous. Login is only for followed channels and the account row.

Spectate uses Twitch's device code grant, which needs a public Client ID from an app you create once:

1. Create an app at https://dev.twitch.tv/console/apps. Any name works.
2. Set the client type to Public, the category to Application Integration, and the redirect URL to `http://localhost`.
3. Paste the Client ID into the login panel. It is public and stored in `settings.json`.

Spectate shows a short code. Enter it at https://www.twitch.tv/activate and approve `user:read:follows`. There is no client secret in the build or on disk.

The access and rotating refresh tokens are sealed with Windows DPAPI in `%APPDATA%\Spectate\auth.bin`. They are not written to `settings.json` or the log. The access token lasts about four hours; Spectate refreshes it and saves the new pair. Logging out deletes the file.

Pasting a website session token is still available under the Session token tab. Twitch does not guarantee that token carries `user:read:follows`, so follows can be missing on that path. Pairing always requests the scope. The website token is also what unlocks Twitch 2K (1440p) playback: Twitch does not list those renditions to anonymous playback sessions, and a pairing-only token is not accepted by the web playback client. Playback falls back to the anonymous listing rather than failing.

## Limits

- Windows only for now. The video window layer uses Win32.
- Chat is read-only. Sending needs a chat-scoped token.
- Twitch's private endpoints and its ad-free playlist are undocumented. They can change without notice, and using them may breach the developer agreement. Read the risks section in `docs/PLAN.md` before writing code.
- Not a Twitch replacement: no browsing, discovery feed, uploads, moderation, or mobile app.

## Documents

| File | What it holds |
| --- | --- |
| `docs/PLAN.md` | Scope, decisions, crate layout, milestones, risks |
| `docs/PROTOCOL.md` | The Twitch playback pipeline as observed, with port notes |
| `docs/RESEARCH.md` | What was inspected, what the options cost, what to test first |

## Name

Spectate: what you do when you are not playing.
