# Spectate

<img src="assets/LOGO@2x.png" alt="Spectate" width="96">

Spectate is a native Windows Twitch viewer: live channels and VODs, chat, and the channels you follow in one window, with no browser.

[Download](https://github.com/Ayinaki/Spectate/releases/latest) | [Latest release](https://github.com/Ayinaki/Spectate/releases/tag/v0.1.19) | [Documentation](docs/PLAN.md)

Contents: [Download](#download-and-install) | [Quick start](#quick-start) | [Features](#what-it-does) | [Keys](#keyboard-shortcuts) | [Settings](#settings-reference) | [Files](#files-and-data) | [Troubleshooting](#troubleshooting) | [Build](#build-from-source) | [Docs](#documentation)

## Screenshots
<p align="center">
  <img src="docs/images/spectate-home.png" alt="Spectate's home view with the chat column open" width="100%"><br>
  <em>The home view: channel search, the chat column, and the account row.</em><br><br>
  <img src="docs/images/spectate-streamer.png" alt="Spectate watching Jynxzi with the chat column open" width="100%"><br>
  <em>Watching a streamer: the live video, the chat column, the followed-channel sidebar, and the channel bar.</em>
</p>

## Download and install
Spectate needs Windows 10 or newer on x86_64.

1. Download `Spectate-Setup-0.1.19.exe` from the [latest release](https://github.com/Ayinaki/Spectate/releases/latest).
2. Compare it with `Spectate-Setup-0.1.19.exe.sha256` from the same release. In Command Prompt, in the download folder, run `certutil -hashfile Spectate-Setup-0.1.19.exe SHA256`. The two hashes must match.
3. Run the installer. It is per user, asks for no administrator rights, installs to `%LOCALAPPDATA%\Programs\Spectate`, and includes mpv. The desktop shortcut is off by default.

The portable copy is `spectate-v0.1.19-windows-x86_64.zip`. Unpack it and run `spectate.exe`. The folder holds `portable.txt`, which keeps settings, logs, and history in `config` beside the executable instead of `%APPDATA%`.

The build is unsigned, so SmartScreen may warn. Choose More info, then Run anyway. Release builds check the latest release on launch and show an update button when a newer installer exists. The installer is downloaded over HTTPS and checked against the release SHA-256. Starting the update stops playback and then runs the installer.

## Quick start
1. Start Spectate.
2. Type a Twitch login in the top bar and press Enter. A pasted Twitch URL or `#name` is reduced to the login. Playback needs no account.
3. For followed channels and chat sending, open Settings, Account, Log in with Twitch. Create a Public app with the Application Integration category and the redirect URL `http://localhost` at https://dev.twitch.tv/console/apps, then paste its Client ID. Enter the code at https://www.twitch.tv/activate.
4. Press C for the chat column. Enter sends once a chat-scoped login is active.
5. Press F1 for the shortcut list. Settings holds playback, chat, key, account, and update controls.

## What it does
### Watch a channel
- Type a login and press Enter; a pasted Twitch URL or `#name` is reduced to the login. Channel search opens a dropdown: Up and Down move, Enter watches, Esc closes.
- With Reopen the last channel on, the last watched channel starts when it is live, and playback recovers after sleep or a network drop.

### Quality and audio
- The channel bar's quality control offers Best available or a fixed rendition, and a VOD switch keeps its playhead and pause state. Remember channel quality starts each channel on the quality last picked there.
- 2K (1440p) needs a pasted session token; Twitch does not list it to anonymous or pairing sessions.
- Audio only hides the video window. Stats (S) shows resolution, codec, bitrate, buffer, dropped frames, and the delay behind live.
- With the local proxy on, clean segments are spliced through an ad break. With it off, Spectate moves to a clean full-quality session for the break and returns when the stream is clean.

### Two channels at once
- P or the player bar's Split button opens a second pane on the right half. Click a pane to focus it; the accent frame, quality, volume, transport keys, and chat follow that pane.
- Each pane keeps its own channel, quality, volume, mute, and loopback proxy. Split does nothing when no other followed channel is live, and the second pane has no VOD or adaptive quality.

### Chat
- Chat shows badges, colours, native Twitch emotes, and the 7TV, FFZ, and BTTV sets. Rest on a 7TV emote for its card, click a name for the person card, and use right-click to copy a message or username.
- Chat keeps the newest 200 messages at the bottom, and up to 2000 while you scroll up or pause. Scrolling up pauses the follow with a count of new messages.
- Typing a colon or pressing Emotes opens a matching emote row. Sending needs a login with both chat scopes: Enter sends, Esc leaves the field, and a message is capped at 500 characters. Spectate echoes it at once and allows 20 sends in 30 seconds.

### Followed channels
- A pairing login lists followed channels with avatar, live state, game, and viewers. Offline channels are dimmed and a click opens their VODs.
- Right-click for favourites or Open VODs; favourites sort first with a purple star, and History lists channels watched for 30 seconds or more. A live channel can flash the taskbar or raise a Windows notification.

### VODs and DVR
- History shows the last 50 started VODs; the channel bar's VODs button opens an archive, and Previous VOD and Next VOD step through it. Seek previews name the muted stretch under the pointer, and speed runs from 0.5x to 2x.
- Reopening a VOD asks to continue when Resume VODs is on. Chat replay is read-only and off by default. With the local proxy on, the DVR window allows 60, 180, or 300 seconds back. The Live label shows the delay, for example `Live 12s`, and a pause holds the window for one DVR window.

### Clips and the quick switcher
- Clip management is not supported. Ctrl+K or Ctrl+F opens the quick switcher over the saved channel, followed channels, an open archive, and watch history. Type to filter; when nothing local matches, it searches Twitch. Enter plays the row and Esc closes it.

### Settings and updates
- The settings sheet opens from the sidebar's account button; its pages are Account, Playback, Chat, Keys, and Diagnostics. Settings survive restarts, including sidebar state, per-channel quality and volume, saved VOD positions, and the window. Export settings and Import settings move the file to another PC.
- Release builds check for updates on launch, and starting an update stops playback, then runs the installer.

## Keyboard shortcuts
Press F1 for this list in the app. Settings, Keys rebinds the shortcuts it lists; the channel and chat field keys stay fixed.

### Keys
| Key | Action |
| --- | --- |
| `Space` / `K` | Pause or resume. |
| `M` | Mute or unmute. |
| `Up` / `Down` / `Home` / `End` | Volume by 5; `Home` and `End` jump to 0 or 100 with the volume control focused. |
| `Left` / `Right` | Seek 10 seconds on a VOD. |
| `Shift+Left` / `Shift+Right` | Seek 60 seconds on a VOD. |
| `C` | Show or hide the chat column. |
| `F3` | Search the chat buffer. |
| `Ctrl+P` | Open the person card for the newest message. |
| `F1` | Show the shortcut list. |
| `S` | Open Stats. |
| `Ctrl+K` / `Ctrl+F` | Open the quick switcher. |
| `Ctrl+A` / `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Select, copy, cut, and paste in the channel field or chat. |
| `Esc` | Clear a field, close a panel, or leave fullscreen or fill. |
| `Tab` / `Shift+Tab` | Move between controls. `Tab` from the shell enters the followed list. |
| `Shift+F10` | Open the followed row's menu. |
| `[` / `]` | Previous or next live followed channel. |
| `P` | Split the video into two panes, or close the second. |
| `F11` / `F12` / `F` | Borderless fullscreen, or windowed fill. |
| `Enter` | Send in the chat field, or watch the typed channel. |
| `Enter` / `Space` | Press the control in focus. |

## Settings reference
| Page | Setting | What it does |
| --- | --- | --- |
| Playback | Remember channel quality | Starts each channel on the quality last picked there. Off picks the best rendition each time. |
| Playback | Hardware decode | Uses the graphics card to decode video. Off uses the CPU. |
| Playback | Local proxy | Runs live video through a local copy with the DVR window and ad splicing. A change restarts live playback. |
| Playback | DVR window | Short 60 s, Normal 180 s (default), Long 300 s. Cache sizes are 64, 192, and 320 MiB. A change restarts live playback. |
| Playback | Live delay | Small 2 s, Normal 4 s (default), Large 8 s behind the edge. A change restarts live playback. |
| Playback | Reopen the last channel | Starts the last watched channel when it is live. |
| Playback | Resume VODs | Asks whether to continue a VOD from its saved position. |
| Playback | Flash the taskbar when a followed channel goes live | Alerts while the window is in the background, with no focus or sound. |
| Playback | Show a Windows notification when a followed channel goes live | Shows the channel, game, and viewers; a click plays the channel. |
| Playback | Move to the next live channel when a stream ends | Plays the next live followed channel when the current one goes offline. |
| Playback | Record watch history | Adds a channel to History after 30 seconds. Off keeps the existing entries. |
| Chat | Chat text size | Sets message and emote size from 10 to 16 px. The default is 12. |
| Chat | Chat panel width | Sets the column width from 240 to 420 px. The default is 300. |
| Chat | Timestamps | Shows the send time in front of each live message. |
| Chat | Command messages | Hides messages that start with `!`. On by default. |
| Chat | Bots | Hides Twitch's Chat Bot badge and common bot accounts. |
| Chat | Logins and Logins to hide | Hides the listed logins, separated by commas. |
| Keys | Shortcut rows and Reset keys | Click a chord, then press a new one. Reset keys restores the shipped chords. |
| Account | Log in with Twitch, Switch account, Log out | Manages the pairing login. Logging out deletes the sealed token. |
| Account | Export settings and Import settings | Moves the settings file. Import asks first and keeps `settings.json.bak`. |
| Account | Reset settings | Restores shipped defaults. Keeps the login, channels, favourites, per-channel quality and volume, history, VOD positions, and window. |
| Diagnostics | Version, Check for updates, Open log folder, Copy diagnostics | Shows the build, checks GitHub, opens the data folder, and copies build, system, playback facts, and the last 20 log lines with secrets redacted. |
| Diagnostics | Log rotation and Settings file | Rotates the log at 4 MiB and keeps `spectate.log.1`; shows the settings path. |

## Files and data
| Path | Contents |
| --- | --- |
| `%APPDATA%\Spectate\settings.json` | Settings, favourites, watch history, and saved VOD positions. |
| `%APPDATA%\Spectate\auth.bin` | Login tokens, sealed with Windows DPAPI. Logging out deletes it. |
| `%APPDATA%\Spectate\spectate.log` | Current log. It rotates at 4 MiB to `spectate.log.1`. |
| `%APPDATA%\Spectate\emote-cache\` | 7TV emote images, capped at 256 MiB. |
| `config\` beside `spectate.exe` | Portable data, when `portable.txt` is in the same folder. |

## Troubleshooting
| Symptom | Fix |
| --- | --- |
| Black screen while a stream loads | The video area shows the app background until the first frame. If no frame arrives, use Retry, Use the direct path, or Open in browser on the failure line. |
| A stream fails to open | The failure line names the cause and offers Retry, Open in browser, Use the direct path, or Sign in again. |
| The local proxy fails | The player bar shows `DVR failed` and playback uses the direct stream. The next ad break starts the proxy again. |
| No 2K (1440p) | Twitch lists 2K only to a website session. Paste a session token under Session token. A pairing login stops at 1080p. |
| SmartScreen blocks the installer | The build is unsigned. Choose More info, then Run anyway. |
| Twitch login expired | If Twitch rejects the refresh, sign in again with a pairing code. A network or server failure keeps the saved login and retries. A pasted session token cannot refresh; paste a new one. |

## Build from source
You need Windows, Git, Rust 1.89 from https://rustup.rs, and 7-Zip. `scripts/fetch-mpv.sh` downloads the pinned mpv build into `tools/mpv` and checks its SHA-256.

```
git clone https://github.com/Ayinaki/Spectate.git
cd Spectate
bash scripts/fetch-mpv.sh
cargo run -p spectate-app
```

Set `SEVEN_ZIP` if 7-Zip is not on `PATH`, or `SPECTATE_MPV` to another `mpv.exe`. The workspace has seven crates: `crates/app` (GPUI shell, app state, and the sealed login), `crates/twitch` (tokens, playlists, and ads), `crates/chat` (IRC and emotes), `crates/proxy` (local HLS proxy), `crates/store` (settings and paths), `crates/player` (renderer boundary), and `crates/fixture` (local HLS source for debug runs and CI).

Run `cargo fmt --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace`. CI runs them on Windows for every push and pull request.

## Documentation
| File | Contents |
| --- | --- |
| `docs/PLAN.md` | Scope, architecture, milestones, and risks. |
| `docs/PROTOCOL.md` | The Twitch playback pipeline and port notes. |
| `docs/RESEARCH.md` | What was inspected, the options, and the spikes. |
| `docs/FEATURE_IDEAS_2026-12.md` | Proposed features and their costs. |
| `CHANGELOG.md` | What changed in each build. |
