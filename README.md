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

Current release: 0.1.16. Most of the v1 feature set is in and has run against live Twitch. Playback, metadata, quality switching, F11 and Esc, chat delivery, both 7TV sets, a mid-break switch to a clean 720p60 session, invalid-token handling, and the public profile query have all been checked live. VODs, seek previews, VOD chat replay, pairing login, followed channels, settings, chat sending, its local echo, the 20-per-30-second send budget, the chat text-scale slider, per-channel audio, VOD playback speed, the clickable elapsed/remaining label, local author highlights, and the keyboard shortcuts are implemented; chat sending and the newer chat surfaces have not been checked live. The saved window place and the settings reset have unit tests, but neither has run on a second monitor or a real install.

Still open: one real chat send with a chat-scoped login, completing the pairing login with a real Twitch account, a full player-bar pass, long-duration runs, monitor-to-monitor DPI movement, a measured busy animated-emote pass, and refresh recovery. `docs/PLAN.md` tracks the rest.

## What works

- A launch splash: the brand mark and wordmark centred on the app background, held while the first follow refresh runs, so the login, followed channels, avatars, and stream titles are already loading behind it, then faded out over about 260ms while the shell appears underneath. A slow refresh can keep the splash up longer. An indeterminate bar under the wordmark, a 168x3 track with a 56px fill that sweeps back and forth every 1.1 seconds, shows the app is working while the splash waits; it is not a percentage.
- Live playback through an mpv video window, with hardware decode on by default and a switch in the settings sheet's Playback section.
- Quality switching for live and VODs from the channel bar, with a VOD switch keeping its playhead and pause state. The player bar shows the decoded resolution with the controls, and a stats panel has the full stream details.
- Channel search opens a compact dropdown under the top-bar field in its own non-activating window, so it stays above the native video. The window hugs its rows: it starts one row tall for "Searching channels..." and grows with the results, up to six rows, so the dropdown never frames an empty box. Up and Down move, Enter watches the selected channel, and Esc closes it.
- 2K (1440p) renditions when the streamer offers them and the viewer is signed in with a Twitch web session token. Twitch withholds 2K from anonymous players; a pairing-only login falls back to the lower listing.
- IRC chat with badges, native emotes, and 7TV channel and global sets, a send composer, and a chat sidebar that slides in and out. The chat list is virtualized with GPUI's variable-height list: it keeps up to 200 messages but lays out, paints, and animates only visible rows plus 320px of overdraw, so history and offscreen emotes do not keep costing frames. Resolved text and emote fragments are cached per message, and a trimmed row releases its emote image reference so the image cache does not churn. Animated emotes paint from one app clock, so every copy of the same emote shows the same frame and joins the current phase; a slow paint skips frames rather than slowing playback. A wheel scroll up pauses the follow, with a Chat paused due to scroll pill and a return button that counts the messages since; scrolling back to the bottom or clicking the button follows again, and new messages while paused do not snap the list down. Resting on a 7TV emote for 220ms opens a 208px card with the emote's largest decodable image (preferring 4x), its name, the uploader, and the line "7TV Channel Emotes" for the channel set or "7TV Global Emotes" for the global set, in its own non-activating window above the video; scrolling chat closes it, and native Twitch emotes have no card. Image downloads are capped at 8 in flight and 128 waiting, and image completions repaint in the next 250ms background poll instead of once per image.
- Followed channels and an account row after a Twitch pairing-code login. Tokens are sealed with Windows DPAPI. Right-clicking a followed channel offers Add to favourites or Remove from favourites and Open VODs; live favourites sort above the other live channels in the live group and offline favourites sort above the offline group, and Open VODs opens that channel's archive without starting a stream. The menu opens as its own small window beside the sidebar above the video, so it sits clear of the followed rows and is not cut off at the edge of the sidebar or the video. A right-click on another channel closes it and opens that row's menu. A favourited channel shows an easy-to-see star in the brand purple: beside its name when the sidebar is expanded, and in the avatar's top corner in the collapsed rail.
- VODs: watch history, channel archives, seek previews that name the whole muted stretch under the pointer, and an optional chat replay that follows the playback position. Chat replay is off by default. Right-clicking a watch history row offers Remove from watch history.
- Borderless fullscreen and a windowed fill mode.
- Ad breaks: with the local proxy off, Spectate moves to one clean full-quality session per break and returns to the original playlist when it is clean again. If every full-quality session is in the break, it falls back to a labelled 360p preview and keeps retrying.
- The local proxy splices clean streams through ad breaks and keeps a short DVR window. Its switch is in the settings sheet's Playback section; the player bar shows DVR off when the proxy is disabled, then a -10s button once the window is seekable.
- Settings live in an in-app sheet opened from the sidebar's account button: Account (the login, Log out, Export settings and Import settings, and Reset settings), Playback (the quality pickers, Remember channel quality, Hardware decode, Local proxy, Reopen the last channel, and Resume VODs), Chat (text size, column width, and message timestamps), and Diagnostics (the version, the update check, the log path with Open log folder, log rotation, and the settings file path). The sheet fades and scales in over a dimmed shell in 180ms and out in 140ms, stays clamped between 440x320 and 760x560, and closes on Esc, the close button, or a click outside the card. Tab and Shift+Tab walk the nav entries and the section's controls; Esc, a click outside the card, and the close button all dismiss it.
- Export settings and Import settings in the sheet's Account section move the settings file between PCs. Export writes a settings.json; Import reads one through the same validation as launch, asks first and lists every field the file replaces, and copies the current settings.json to settings.json.bak. Both pick the file through the Windows save and open dialogs, which run on their own thread with COM initialised, so the dialog cannot re-enter the app while its state is borrowed.
- Settings survive restarts: the window's size, place, and maximized state, the sidebar state, per-channel quality and volume, and VOD positions.

## Controls

The channel field takes a login; pasting a Twitch URL or a `#` channel pulls out the login, and Ctrl+A, Ctrl+C, Ctrl+X, and Ctrl+V work inside it. Enter watches the channel.

F11 toggles borderless fullscreen and F12 the windowed fill; Esc leaves either, closes the quality or stats panel or the settings sheet, or resets the channel field. In fullscreen the player bar's Chat toggle shows chat in a right column; it starts from the chat state you had before fullscreen, and on a VOD it follows the Chat replay setting.

The player bar has play or pause, a Go live button on live playback, mute, a 0 to 100 volume slider, fullscreen, with fill at wide widths and a Chat toggle in fullscreen. Audio only is the Audio rendition in the quality menu rather than a button on the bar: it is the only audio-only control, picking it hides the video window, and picking a video rendition brings the window back. Once the local proxy has a DVR window, it also shows a -10s button. On a VOD it also has a 0.5x to 2x speed button and a clickable time label that switches between elapsed and remaining. Speed shows from the Compact player-bar tier up; on the narrowest Tiny pane it is hidden. The settings sheet's Chat section has the sliders for text size and column width, plus the timestamps switch, which labels each live message with its send time. With the sheet open, Tab reaches a slider, Left and Right step it, Shift steps further, and Home and End jump to its ends. Space or K pauses, Left and Right seek 10 seconds (Shift seeks 60), Up and Down change the volume by 5, and M mutes. C toggles the chat column, F (or F12) fills the window, and S opens Stats. Tab moves the keyboard through the channel field, the player bar, the quality button, the open quality drawer, and the followed list, then wraps back to the field. Enter and Space activate the focused control; in the followed list, Up and Down move the cursor, Enter watches the row's channel or opens its VODs, and the focused live row shows the same preview card a hover shows. Shift+F10 or the menu key opens the row's menu on its first entry; Up and Down walk its entries, Enter chooses one, and Esc closes it back to the list. While the channel search dropdown is open, Down steps into its results, Up and Down walk them, Enter watches the highlighted channel, and Esc clears the highlight and leaves the query in the field. Esc closes the quality drawer, the settings sheet, or a dialog and gives the keyboard back to the shell. The channel field and the composer keep their own keys first, so a letter typed there never reaches these. The chat composer sends on Enter, Backspace edits, and Esc leaves the field; a message is trimmed to one line and capped at 500 characters. Sent messages are echoed locally at once because Twitch does not echo them back on the sending connection, the local budget allows 20 sends in 30 seconds, and a Twitch rejection notice removes the echo and shows the reason in the chat status. Go live re-resolves the current channel and starts a fresh live edge without clearing the chat or the rest of the layout. It does not seek the open live playlist by percent, because a live HLS playlist has no reliable duration and a long pause can outlive the original stream URL. If the fresh resolve fails, Go live falls back to that stored clean URL and the existing reconnect path. A VOD adds 10 second jumps, a Skip muted toggle, and a Chat replay toggle at wide widths. Skip muted seeks once past the whole muted stretch, joining ranges Twitch split into touching parts; Chat replay turns the VOD's chat replay on or off and is off by default. The VOD's seek bar drags its thumb, opens the preview tile after the pointer rests there, and paints Twitch's muted ranges in the brand purple. The preview shows the hovered time and, when a muted range covers it, says Muted 1:20:00 to 1:25:00 in the brand purple, naming the whole stretch even when Twitch split it into touching ranges. Clicking an author in chat highlights that user locally; the Highlight @name chip clears it. Per-channel volume and mute are saved and override the global audio state when that channel starts.

The channel bar carries the quality picker once a channel resolves, the VODs button for the channel's archive list, and the chat toggle, which hides while the VODs list is open or a VOD plays with chat replay off. A VOD adds Previous VOD and Next VOD buttons to that actions row beside Quality and VODs, labelled Previous and Next at narrow widths; each appears only when the open archive has a neighbour, and they step through that archive newest first. All four share one row, height and baseline. The stream title stays on one nowrap line and is clipped by the identity column, so it always shows real text instead of collapsing to just an ellipsis. The top bar's History button opens the last 50 VODs that started. That panel slides into the right column over 200ms instead of appearing in one frame; when the chat already shows, the two swap in place at the same width, and closing it slides out when the chat is hidden.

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

Settings and `spectate.log` live in `%APPDATA%\Spectate` (with `portable.txt` beside `spectate.exe`, they live in `config` there instead), and `RUST_LOG=spectate=debug` sets the log filter for a source run. Debug builds use the secondary-display placement and move the console to the app display's top; set `SPECTATE_WINDOW_PLACEMENT=saved` for a normal window, or `secondary-bottom` in a release build. The Playback setting reopens the saved channel on launch, and `SPECTATE_AUTOPLAY=1` forces that when the setting is off. Debug builds can point the updater at a test feed with `SPECTATE_UPDATE_FEED=http://127.0.0.1:8000/latest.json`. `SPECTATE_WINDOW_SIZE=900x600` starts a debug window at that size for the three-size shell pass, still bottom-anchored. Release builds play through the local HLS proxy by default; a debug build turns it on with `SPECTATE_HLS_PROXY=1` or the Playback setting, and the direct stream is always the fallback. `SPECTATE_HLS_PROXY_CHECK=1` with it runs its self check (loopback playback, a quality switch, a stop, and an injected proxy fault) and quits the app when the check ends. `SPECTATE_MPV_LOG=info` (or `v`) widens mpv's own message capture for a diagnostic run; the default keeps warnings plus ffmpeg's own lines, which are the last fifty messages written to the log when a live file ends on its own.

To measure playback against a real channel without opening a window, run `cargo run -p spectate-proxy --example live-probe -- <channel>`. It prints launch to the first decoded frame, ad detection to clean playback, a 60 second seek back, and the longest playback stall inside a break the run actually saw, all headless, so the numbers cover decoding rather than rendering; `SPECTATE_PROBE_SECS` sets its duration.

## Package an installer

Install Inno Setup 6.3 or newer and 7-Zip, then build the installer and its checksum:

```
VERSION=0.1.16 bash scripts/package-windows.sh
```

The version must match `crates/app/Cargo.toml`, and the output lands in `dist/`. Set `ISCC` if Inno Setup is not in a default location. The Installer workflow runs the same script on Windows and uploads the files as an artifact without creating a release; the Release workflow attaches them to a tagged release.

## Login

Playback is anonymous. Login is for followed channels, the account row, and chat sending, which needs both chat scopes.

Spectate uses Twitch's device code grant, which needs a public Client ID from an app you create once:

1. Create an app at https://dev.twitch.tv/console/apps. Any name works.
2. Set the client type to Public, the category to Application Integration, and the redirect URL to `http://localhost`.
3. Paste the Client ID into the login panel. It is public and stored in `settings.json`.

Spectate shows a short code. Enter it at https://www.twitch.tv/activate and approve `user:read:follows`. There is no client secret in the build or on disk.

The access and rotating refresh tokens are sealed with Windows DPAPI in `%APPDATA%\Spectate\auth.bin`. They are not written to `settings.json` or the log. The access token lasts about four hours; Spectate refreshes it and saves the new pair. Logging out deletes the file.

Pasting a website session token is still available under the Session token tab. It is what unlocks Twitch 2K (1440p) playback: Twitch does not list those renditions to anonymous or pairing sessions. That token is effectively the whole Twitch session, so treat it like a password, and invalidating it elsewhere can sign this app out. The token field says so, and the app asks once per token before it saves it. Twitch does not guarantee it carries `user:read:follows`; when it does not, the followed list explains the missing scope and offers a pairing login instead of showing an error. Pairing always requests the scope, and also asks for `chat:edit` and `chat:read`, so the composer is enabled only after a login with both grants. A token pasted from the website may lack them and still read chat anonymously.

## Limits

- Windows only for now. The video window layer uses Win32.
- Chat sending needs the chat-scoped login from pairing. VOD replay is read-only.
- Twitch's private endpoints and its ad-free playlist are undocumented. They can change without notice, and using them may breach the developer agreement. Read the risks section in `docs/PLAN.md` before writing code.
- Not a Twitch replacement: no browsing, discovery feed, uploads, moderation, or mobile app.
- OBS's Game Capture source hooks the foreground fullscreen window in "Capture any fullscreen application" mode, but the app marks its window as a regular maximized window while it is fullscreen, so that mode skips it. GPUI's fullscreen style drops `WS_CAPTION`, which contains the border bit, so the window procedure keeps both in the style change before it applies, and it keeps the client area equal to the window, so no frame shows at the monitor edge. "Capture specific window" and the hotkey mode still capture Spectate when you ask them to. A source that already hooked Spectate keeps capturing it until you toggle that source off and on, because OBS only looks for a fullscreen window while the source is not capturing.
- Game Capture does not include the video, because mpv renders it in its own process, and Window Capture leaves it out too. Display Capture is the one OBS source that shows both windows, so use it to stream Spectate. `docs/RESEARCH.md` has the source details.

## Accessibility

Spectate builds on gpui 0.2.2, which has no accessibility layer. A screen reader sees the window title and nothing inside the window: no channel field, chat, player bar, or dialog text. Keyboard control works, but it is not exposed to assistive technology.

## Documents

| File | What it holds |
| --- | --- |
| `docs/PLAN.md` | Scope, decisions, crate layout, milestones, risks |
| `docs/PROTOCOL.md` | The Twitch playback pipeline as observed, with port notes |
| `docs/RESEARCH.md` | What was inspected, what the options cost, what to test first |

## Name

Spectate: what you do when you are not playing.
