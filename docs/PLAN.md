# Spectate: plan

Last updated: 2026-11-29.
Status: M0 done. M1 in progress: anonymous resolution, playlist selection, and mpv child-window playback work. Quality switching, fullscreen, the three-channel 10-minute runs, and token-expiry recovery are next.

## What v1 is

One window that plays one live Twitch channel, with chat, at the quality and delay you choose.

v1 is done when all of these are true on a normal Windows machine:

1. Launch, type a channel, playback starts. No browser process, no web view.
2. The quality picker lists what Twitch reports for that channel and switching does not restart the app.
3. Chat scrolls in a side panel, with native and 7TV emotes.
4. F11 gives a borderless fullscreen video on the current monitor, and Esc returns.
5. An ad break does not interrupt playback when the clean playlist is available.
6. Settings survive a restart.
7. A 30 minute session does not drift into buffering.

That is the whole product. Everything else is later.

## Scope

| Version | In |
| --- | --- |
| v1 | One stream, quality picker, play/pause, volume, mute, borderless fullscreen, chat read with native and 7TV emotes, ad break handling, settings, stats overlay |
| v2 | Auth token paste, chat send, followed channels, channel search, low-latency mode, audio-only |
| v3 | Local HLS proxy for clean ad transitions, short DVR window, 7TV badges, paints, and personal emotes |
| v4 | Multi-stream grid, per-stream audio, chat target picker |
| Never | Browsing the directory as a full site, VOD library, clips management, moderation tools, mobile |

## Decisions

### 1. mpv child window before an integrated surface

mpv gets a window handle with `--wid=<HWND>` and draws into it. It already handles live HLS, MPEG-TS, fMP4, H.264, HEVC, AV1, hardware decode, and cache tuning on Windows. That deletes the two hardest parts of the extension: the MPEG-TS-to-fMP4 remuxer and the MediaSource buffer manager.

The cost is real: the video is a separate native window. GPUI cannot paint on top of it. The v1 controls live in a strip outside the video rectangle or use mpv's own OSC. A transparent always-on-top overlay window is possible later if the strip feels wrong.

The app now spawns mpv with `--wid`, finds the child by its `mpv` window class, sets `WS_EX_NOACTIVATE` and reads it back, and fits the child between a 60px top bar and a 28px status bar. The fit is retried from the event pump until mpv creates the window. A live run played 1920x1080 at 59.94 fps in a 1080x872 child.

The alternative, `libmpv` render API into a GPUI texture, needs a GPU interop path GPUI does not expose on the DirectX 11 backend. Per-frame BGRA upload at 1080p60 is about 500 MB/s of copying, which is the cost alhazen pays and why it is the v5 experiment rather than the foundation.

### 2. The core owns playback, the renderer is a backend

Token resolution, playlist parsing, variant choice, ad detection, and session state live in `spectate-twitch`. The renderer receives a resolved playlist URL and commands. Nothing in the core imports mpv types, and nothing in the mpv backend parses HLS.

This is what makes the alhazen experiment cheap: a second backend, not a second player.

### 3. Ad handling: switch lists, do not watch or fake

Twitch marks ad segments in the media playlist. The extension never enqueues them, and during a break it opens a second session with `playerType: "picture-by-picture"`, which returns a playlist with the break removed. Spectate does the same at the playlist level.

Two rules:

- Never enqueue a segment whose `#EXTINF` title says it is an ad.
- Never send ad impression or quartile events for an ad that was not shown.

The second rule is a deliberate departure from the extension. It fires impression, four quartiles, and pod-complete events three seconds after a break begins, for ads it skipped. That misreports delivery. If the streamer should be paid, the honest paths are watching the ad or subscribing.

### 4. Credentials: anonymous first, paste second, import third

Most public streams resolve a playback token without any login. Start there. If a stream needs auth, accept a pasted `auth_token` and `unique_id` from the user's own browser session. Browser cookie import is a later convenience, not a v1 requirement.

Never store a password. Never log a token. Keep tokens in memory and, if persisted, in Windows Credential Manager rather than a config file.

### 5. Chat over IRC, read-only in v1

`wss://irc-ws.chat.twitch.tv:443` with IRCv3 tags gives display names, colors, badges, and native emotes in one socket. Anonymous read uses a `justinfan` nick. Sending needs a chat-scoped OAuth token, which is a separate credential problem. Read-only is enough for v1.

EventSub is the fallback if Twitch retires IRC. It needs an app token and subscriptions, so it is more setup for the same messages.

### 6. No Helix dependency for playback

Helix has no playback URL. Playback comes from GQL plus usher. Use GQL anonymously for channel and stream metadata. Add Helix only when followed channels need a user token.

### 7. 7TV is the first third-party emote source

Twitch native emotes alone look broken on channels that use 7TV, so 7TV is part of the chat feature, not a decoration. FFZ and BTTV can follow behind the same resolver.

Resolution is client-side and pure: message text plus two emote sets in, fragments out. The channel set comes from `GET /v3/users/twitch/{channel_id}`, with the split fetch fallback to `/v3/emote-sets/{set_id}` when the inline set is null. The global set comes from `GET /v3/emote-sets/global`. Cache both per channel, refresh on join, and resolve channel names before global ones.

Badges, paints, and personal emotes need per-user lookups, so they are v3. The EventAPI is not needed until a mid-stream set change has to appear live.

The protocol section has the endpoints and the field shapes.

### 8. Fullscreen is a borderless window

F11 calls `Window::toggle_fullscreen()` on the GPUI window; Esc leaves. On Windows this is expected to cover the monitor without decorations rather than switch display modes, so alt-tab, the taskbar, and multi-monitor behavior stay normal. Confirm in the M1 spike.

The mpv child resizes with the parent. Because GPUI cannot paint over it, the controls do not overlay the video: on mouse move the video rect shrinks by the height of the control strip, and it grows back when the pointer leaves. Chat hides in fullscreen and returns with the controls. A transparent topmost overlay window is the later alternative if the resize feels wrong.

Keyboard focus is the trap. A click on the video gives focus to mpv's child window, and GPUI shortcuts stop arriving. Set `WS_EX_NOACTIVATE` on the child after spawn so clicks never take focus, keep `--no-input-default-bindings` on mpv, and drive everything over IPC. This is the one place a small `unsafe` Win32 call is justified.

## Architecture

```
+--------------------------------------------------+
| GPUI window                                      |
|  +----------+  +---------------------+  +------+ |
|  | channels |  | video surface       |  | chat | |
|  | sidebar  |  | v1: mpv child HWND  |  |      | |
|  +----------+  +---------------------+  +------+ |
|                | controls / stats    |           |
+--------------------------------------------------+

spectate-twitch
  auth      GQL playback token, optional viewer token
  usher     URL construction, master playlist
  playlist  parse, variant selection, ad predicate
  session   state machine, retry, ad break switch
        |
        v
spectate-player
  VideoBackend trait
    MpvBackend   spawn mpv, JSON IPC over named pipe
    AlhazenBackend (later)
```

### Crates

```
spectate/
  Cargo.toml          workspace
  crates/
    app/              GPUI shell, windows, input, settings UI
    twitch/           auth, GQL, usher, playlist, ad logic
    player/           VideoBackend, mpv IPC backend
    chat/             IRC client, message model, emote resolver, 7TV cache
    store/            settings, channel history, token storage
  docs/
```

Package names: `spectate-app`, `spectate-twitch`, `spectate-player`, `spectate-chat`, `spectate-store`. One binary: `spectate`.

### Key types

```rust
struct StreamSession {
    channel: String,
    token: PlaybackToken,
    master_url: Url,
    variants: Vec<Variant>,
    selected: VariantId,
}

struct Variant {
    id: String,          // "chunked", "720p60", "audio_only"
    bitrate_kbps: u32,
    codecs: String,
    url: Url,
}

enum SessionState {
    Idle,
    Resolving,
    Tuning,
    Playing,
    AdBreak,
    Recovering,
    Ended,
}
```

`VideoBackend` stays small:

```rust
trait VideoBackend {
    fn load(&mut self, url: &Url, start_paused: bool) -> Result<()>;
    fn set_paused(&mut self, paused: bool) -> Result<()>;
    fn set_volume(&mut self, volume: f32) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    fn stats(&self) -> BackendStats;
}
```

Do not put playlist logic behind this trait. It is a transport for a URL.

Chat resolution is separate and equally pure:

```rust
struct ChatMessage {
    author: Author,        // display name, color, badges
    fragments: Vec<Fragment>,
    sent_at: i64,
}

enum Fragment {
    Text(String),
    Emote(Emote),
}

struct Emote {
    id: String,
    name: String,
    source: EmoteSource,   // Twitch, SevenTv
    zero_width: bool,
}
```

The resolver takes the message plus the cached sets and returns fragments. No network, no rendering.

### mpv control

Spawn a bundled `mpv.exe`:

```
mpv.exe --wid=<hwnd> --no-config --no-border --no-osc --no-input-default-bindings
       --focus-on=never --idle=yes --input-ipc-server=\\.\pipe\spectate-mpv-<id>
       --cache=yes --demuxer-max-bytes=64MiB --network-timeout=10
```

mpv starts idle, then the app sends `loadfile <playlist-url> replace` over the pipe. The URL is not in the process command line. mpv 0.42 removed `--focus-on-open`; `--focus-on=never` replaces it.

Talk JSON IPC over the named pipe: `loadfile`, `set_property pause`, `set_property volume`, `get_property`, and observe `file-loaded`, `end-file`, `property-change`. Parse one JSON object per line. No libmpv linking, no C build step, and the player can be replaced without recompiling the core.

### Session state machine

```
Idle -> Resolving -> Tuning -> Playing
                        |          |
                        |          +--> AdBreak -> Playing
                        +--> Recovering -> Playing
                                        |
                                        +--> Ended
```

`Resolving`: GQL token. `Tuning`: usher, master, variant. `Playing`: media playlist polling at half the target duration. `AdBreak`: normal list ends with an ad, clean list is running. `Recovering`: token expired, playlist 404, or mpv `end-file`.

## Milestones

### M0: shell

GPUI window opens, settings load and save, a channel name can be typed, tracing goes to a file. No video.

Exit: window opens at the saved size, settings round-trip, `cargo clippy` clean.

### M1: play a stream

Resolve a public channel anonymously, fetch the master playlist, pick the best variant at or below the saved quality, hand the URL to mpv in the child window. Quality switch reloads mpv at the new variant.

Exit: three channels play for 10 minutes each; quality switch works; borderless fullscreen tracks a monitor change; token expiry is handled by re-resolving.

The embedding part is verified: a live app run resolved a channel, fitted the mpv child to the video rect, kept focus off it, and cleaned up both processes on close. The exit criteria above are not met yet.

This is the go/no-go milestone. If embedding mpv in GPUI is miserable, stop and rethink before building chrome around it.

### M2: chrome and chat

Top bar with channel, title, game, viewers. Bottom controls outside the video rect, hidden in fullscreen until the pointer moves. Chat panel with IRC read, badges, colors, native emotes, and 7TV emotes from cached sets. Settings window.

Exit: a full session is usable without touching a terminal, and 7TV emotes render correctly in a channel that leans on them.

### M3: clean playback

Ad predicate, ad-free second session, list switching at segment boundaries. Stats overlay with resolution, codec, bitrate, buffer, dropped frames, delay. Reconnect handling.

Exit: a two hour stream with at least three ad breaks plays through without a visible ad and without a permanent stall.

### M4: local HLS proxy

A localhost HTTP server that presents one synthetic media playlist to mpv. It fetches the normal and clean lists, drops ad segments, splices clean segments with `#EXT-X-DISCONTINUITY`, and keeps a sliding window. This removes the reload on every break and gives a small DVR buffer.

Exit: switching into and out of a break costs less than 500 ms of playback, measured; seeking back 60 seconds works.

### M5: experiments

Two spikes, no commitment:

- alhazen-gpui backend playing the same resolved URL, measured for CPU, A/V sync, and latency.
- Multi-stream grid with two mpv child windows and per-window volume.

Exit: a written comparison. Adopt alhazen only if it is within 10% CPU of mpv at 1080p60 and holds sync for an hour.

## Risks

**The private path can close.** Playback tokens come from an internal GQL query, and usher is not in the public API. Twitch can require `Client-Integrity` on that query, change the ad-free player type, or retire the endpoint. The extension already had to add an integrity token for other GQL calls; the playback query currently does not send one.

**Ad-free may require a viewer session.** The clean playlist uses the same web auth token as the normal one. Whether `picture-by-picture` works anonymously is untested. If it does not, ad handling needs credentials or does not ship.

**Encryption and DRM.** Live HLS is currently clear. If Twitch moves to Widevine or AES-128 keys, mpv can handle AES-128 but not Widevine. Native playback would be over.

**Terms of service.** The developer agreement expects the embeddable player and does not authorize a third-party client. This is a personal-use project; do not distribute it with credentials, and do not market ad skipping. That is a legal risk, not a technical one to hide.

**Window compositing.** A child HWND cannot be painted over by GPUI. Controls must live outside the video or in a second window. Test DPI changes, fullscreen, and focus before building the control layout.

**7TV is another dependency.** The v3 user endpoint can return a null inline emote set and force a second request, per-user badge and paint lookups multiply on a large channel, and the API sits outside Twitch's uptime. Treat emote resolution as best-effort: cache sets, bound the image cache, and render plain text when a lookup fails.

**Fullscreen focus.** A child HWND can take keyboard focus from GPUI, which silently breaks shortcuts after a click on the video. The `WS_EX_NOACTIVATE` fix is small but platform-specific; test it before the control layout depends on it.

**GPUI is pre-1.0.** The 0.2.2 crate was last updated 2026-10-30. APIs move. Pin the version and keep GPUI types out of the core crates.

**Token leakage.** Logs, crash reports, and the mpv command line can all expose a stream token. The current build sends the URL over the named pipe instead of argv, so it is not in the process list. The pipe is local and per-user. The local proxy in M4 still gives mpv a tokenless localhost URL, which is the stronger boundary.

## Fallbacks

- If the playback token starts requiring integrity: wrap Twitch's embed in WebView2 and keep the native chrome. Worse, but alive.
- If only authenticated playback works: make token paste part of setup and document it.
- If ad-free disappears: ship without ad handling. The player still has value.
- If mpv embedding fails: use a separate mpv window with `--ontop` and no embedding, or move the alhazen spike forward.

## Open questions

1. Does `streamPlaybackAccessToken` ever return `failed integrity check` for anonymous callers? Test with 50 calls across a week.
2. Does the `picture-by-picture` playlist return segments without a viewer token?
3. Is `justinfan` anonymous chat still accepted?
4. Can the web `authToken` authenticate IRC send, or does it need a separate chat token?
5. Does mpv reload a local playlist cleanly across `#EXT-X-DISCONTINUITY` with a changing media sequence?
6. What is the real startup time from process launch to first frame with mpv? Measure before promising anything.
7. How often does 7TV return a null inline emote set and force the split fetch?
8. What do animated 7TV emotes cost in GPUI on a channel with heavy chat? Measure decode, paint, and memory.
9. Do 7TV badges and paints stay affordable with a per-user cache on a channel with thousands of chatters?
10. Does `Window::toggle_fullscreen()` on Windows give a borderless window, and does the child HWND follow a monitor move?

## Backlog

Near:

- Remember per-channel quality and volume.
- Audio-only mode.
- Mini player: always-on-top, video only.
- Global mute hotkey.
- Stream title in the taskbar.
- Copy stream URL and open in browser.

Later:

- FFZ and BTTV emotes through the same resolver.
- Raid following.
- Per-channel audio compressor and EQ (the traumvogel fork has a 5-band EQ worth copying).
- Multi-stream grid with independent audio.
- Clip creation through GQL.
- VOD playback, if the same token path works for videos.
- Chat-only mode for background listening.
- Latency slider backed by mpv cache settings.

Probably not:

- A plugin system.
- Themes beyond dark and system.
- Notifications for followed channels (that is a tray app, not a player).

## Conventions

- `rustfmt`, `clippy -D warnings` in CI from M0.
- `thiserror` in library crates, `anyhow` at the app edge.
- No `unsafe` unless a platform API forces it. Reading the HWND from GPUI's window handle does not.
- Bundled mpv is pinned to an exact build; version drift between dev machines is a class of bug worth avoiding.
- Tokens never enter `tracing` fields, error strings, or the config file.
- Every network call has a timeout and one retry with jitter.
- Keep the ad logic pure: playlist text in, decisions out. It is the part most worth testing.
- Keep the emote resolver pure too: message text and cached sets in, fragments out. It is the second thing worth testing.
