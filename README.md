# Spectate

A desktop Twitch viewer in Rust and GPUI. One window, native video, chat beside it with 7TV emotes, no browser.

Status: v1 implemented, plus the identity slice pulled forward from v2. The shell plays a live channel anonymously through an mpv video window, shows the channel title, game, and viewers in the top bar, switches quality without restarting, fills a monitor in borderless fullscreen, and shows read-only chat with native and 7TV emotes. Settings, stats, reconnect, and ad-session switching are in, with a labelled 360p preview as the last resort when every full-quality session carries the break. Login with a Twitch pairing code and a followed-channel sidebar are in as well: the device code flow grants `user:read:follows`, the tokens are sealed with DPAPI, and public channel profiles come from GQL. Pasting a session token remains as a fallback. VOD playback is in: the top bar's VODs button lists the last 50 VODs you started, with right-click removal and resume, while the player bar's VODs button or an offline followed row lists up to 100 archives. Both play in the same window with quality switching, a seek bar, Twitch's muted ranges in red, and a Skip muted toggle that seeks past them. Clicking the video pauses or resumes it. Chat is hidden while a VOD plays. Hovering the seek bar shows a storyboard thumbnail and the hovered time in a non-activating popup above the bar. A watch position is saved every five seconds and resumed on the next open. The sidebar remembers whether it was collapsed, and the native Windows frame is replaced by an app-drawn top bar with its own drag region and minimize, maximize, and close controls. Live checks covered metadata, playback, a quality switch to 720p60, F11 and Esc, chat delivery, both 7TV sets, a mid-break switch to a clean 720p60 session, invalid-token handling, and the public profile query. VOD listing, token, master playlist, and the seek bar metadata query were checked against Twitch; the new player bar still needs a real run. The pairing login still needs a live run against a real Twitch account. Long runs, busy animated chat, monitor moves, and token expiry still need checking; M4 and M5 are later work.

## Why this exists

The web player is a browser tab pretending to be a TV. It carries the whole site, the recommendation rails, the ad stack, and a decoder path tuned for compatibility rather than latency. The Alternate Player extension showed that a small client fetching Twitch's HLS directly can start faster, buffer less, and give real control over quality and delay.

Spectate takes that idea out of the extension sandbox and into a native window.

## Shape

- GPUI 0.2.2 for the shell and chrome.
- mpv in a separate video window for v1. It plays every codec Twitch serves, with hardware decode on by default and a switch in the Quality panel.
- alhazen-gpui as the integrated-surface experiment later. It is young, so it does not gate v1.
- A Rust core that owns tokens, playlist selection, ad handling, chat, and emote resolution.
- Chat is part of v1: IRC read, badges, native and 7TV emotes. Sending comes in v2.
- Borderless fullscreen is one key away: F11 fills the monitor, Esc returns, controls hide. F12 fills the current window with the video without resizing it. The normal window is borderless too, with app-drawn window controls.

The core does not know which renderer is attached. That is the one architectural rule worth keeping.

## Run

```
bash scripts/fetch-mpv.sh
cargo run -p spectate-app
```

mpv is not committed. The script fetches the pinned build into `tools/mpv`; set `SEVEN_ZIP` if 7-Zip is not on `PATH`, or point `SPECTATE_MPV` at another `mpv.exe`. Debug builds open on the bottom half of the secondary monitor. Set `SPECTATE_WINDOW_PLACEMENT=saved` for a normal window, or `secondary-bottom` to force the dev placement in a release build. Settings and `spectate.log` live in `%APPDATA%\Spectate`. `SPECTATE_AUTOPLAY=1` plays the saved channel on launch for the dev loop.

## Login

Click Log in and Spectate asks Twitch for a pairing code. The first time, create one app so Twitch knows who is asking:

1. Open https://dev.twitch.tv/console/apps and create an app. Any name works.
2. Choose Public as the client type, pick Application Integration as the category, and use `http://localhost` as the redirect URL.
3. Paste its Client ID into the login panel. The id is public and stored in `settings.json`.

Spectate then shows a short code. Open https://www.twitch.tv/activate on a phone or browser, enter the code, and approve `user:read:follows`. The app polls Twitch until you approve, with no password or cookie copied into Spectate. Twitch's device code flow is for public clients, so there is no client secret in the build or on disk.

The access token and rotating refresh token are sealed with Windows DPAPI at `%APPDATA%\Spectate\auth.bin`, not written to `settings.json` or the log. The access token lasts about four hours; Spectate refreshes it and saves the new pair. Logging out deletes the file.

Pasting a session token is still available under the Session token tab. Twitch does not guarantee that a website token carries `user:read:follows`, so follows can be missing on that path; pairing always requests it. The fetch stops after five pages of 100, and the sidebar renders every fetched channel in a scrolling column. Hovering a live row shows a card with the stream preview, title, game, and viewer count, whether the sidebar is expanded or collapsed to avatars; the collapsed rail opens the card beside itself. Chat send is not implemented.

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
