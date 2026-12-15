# Research notes

What was inspected, what the options cost, and what to test before committing.

## How this was gathered

- Extracted CoolCmd's Firefox build `twitch_5-2026.6.21.xpi` and read `player.js`, `worker.js`, `gqltoken.js`, `background.js`, and `player.html`.
- Read SummaDiaboli's Chrome port from `main`, where the player core is split into 3,749 lines across `src/player` and `src/entries`.
- Checked crates.io and docs.rs for GPUI and the video crates on 2026-11-29.
- Read the 7TV API v3 docs and the EventAPI subscription syntax on 2026-11-29.
- Compared the two extension builds to see which parts of the pipeline are stable and which are moving.

Except for the live checks below, this is source reading and documentation, so every claim is either a line in a file or a published version number.

## The extension lineage

CoolCmd's Alternate Player for Twitch.tv has shipped since 2016, most recently as a Firefox MV2 extension, version 2026.6.21, BSD 3-Clause. Chrome-stats lists about 42,800 daily Firefox users (2026-11-13), so the approach has survived a decade of Twitch changes.

Two forks matter:

- **SummaDiaboli/alternate-player-twitch**, created 2026-05-14, 28 commits. Chrome MV3 port. It replaces `webRequest` with `declarativeNetRequest`, moves the player into a module layout, and adds tests. This is the version to read for protocol details because the identifiers are English and the files are small.
- **traumvogel's fork**, published on AMO as `twitch5-fork@traumvogel`. Firefox, still MV2. It adds a navigation sidebar, QHD and above, a FrankerFaceZ-style audio compressor, a 5-band EQ, and raid following. Its release notes mention repeated work on ad transitions, which suggests the clean-list switch is the part that needs the most tuning.

Neither fork is a native client. Both still run inside a browser and both still remux MPEG-TS in a worker.

## What the MV3 port changed

The protocol is the same. The engineering around it is not.

- **Modules instead of one file.** `player.js` was about 358 KB and 6,300 lines. It is now `src/player/playback.js`, `variants.js`, `twitch.js`, `loader.js`, `converter.js`, `chat.js`, and a dozen UI modules.
- **Integrity token acquisition.** The old build captured the token by wrapping `window.fetch` on the Twitch page. The new build also asks KPSDK for a token directly, POSTs to `/integrity`, stores it in a cookie, and retries once on `failed integrity check`. This is the clearest sign that Twitch is tightening GQL.
- **fMP4 support.** The old parser rejected `#EXT-X-MAP`. The new one accepts it, loads the init segment, and appends media segments without the worker. It negotiates `av1,h265,h264` instead of `h264` only, and builds codec strings for `hvc1`, `hev1`, `av01`, `vp09`, `mp4a`, `ac-3`, `ec-3`, `opus`, and `flac`.
- **Usher parameters.** Added `fast_bread=true`, `playlist_include_framerate=true`, and a random `p` value. Codec support widened.
- **Tests.** `node --test` plus `tsc -b`, with contract, settings, migration, URL and syntax tests. Small, but more than most extensions have.
- **Split streams.** A design doc for two streams in a grid, implemented with iframes and hash routing (`#chan1,chan2`). Phases 3 and 4 are still open. The iframe approach exists because refactoring the 6,300-line player for two video elements was worse.

The split-stream doc is useful as a warning: multi-stream is a layout problem, not a second decoder. A native app gets it for free by creating a second mpv instance; the two-pane split shipped in 0.1.19 with its own channel, quality, volume and proxy for the second pane.

## GPUI today

GPUI is the UI framework behind Zed. It is published as `gpui` 0.2.2, last updated 2026-10-30. It is pre-1.0 and the API moves.

On Windows it renders through DirectX 11. A GPUI `Window` implements `raw-window-handle::HasWindowHandle`, so the HWND is reachable for embedding. That is the hook the mpv route depends on.

`Window::toggle_fullscreen()` gives a borderless window on Windows, which is what the plan wanted; F11 and Esc shipped and were checked in a live run. The video is a separate owned window because GPUI's DirectComposition surface does not composite a child HWND. It is created with `WS_EX_NOACTIVATE` and `WS_EX_TRANSPARENT`, so it cannot take keyboard focus or intercept clicks. Every command still goes through IPC.

The limitation that shapes the design: GPUI has no way to import an external GPU texture. Its surface path (`paint_surface`) takes 8-bit BGRA pixel buffers, is macOS-oriented, and draws with a fixed BT.601 matrix. On the wgpu backends there is no zero-copy video path. A video frame therefore has to be converted and uploaded through the CPU, at roughly 8.3 MB per 1080p frame, or 500 MB/s at 60 fps.

`gpui-component` 0.11.0 provides the usual widget set, but it depends on `gpui-pre` 0.3.14 rather than `gpui` 0.2.2, so it cannot be mixed with the published GPUI. M0 uses plain GPUI elements and a small hand-rolled single-line input. Revisit the widget set when the dependency lines up.

The practical reading: GPUI is a good shell and a bad video surface. Build the shell in it and put the video somewhere else until an integration crate earns its place.

## M1 playback spike

The backend and the embedding were tested on 2026-11-29 against a live channel.

**Pinned build.** mpv `v0.42.0-38-gbcde6b93c`, shinchiro release `20261111`, archive `mpv-x86_64-20261111-git-bcde6b93cc.7z`, SHA-256 `f259b5fd4b5c395617c948a4fadcdf55bba1c5282fb7c13e88626b3f71072baf`. `scripts/fetch-mpv.sh` downloads and verifies it into `tools/mpv`, which is gitignored. The extracted binary reports FFmpeg `N-128766-gcd4e96eb3`.

**Flag drift.** `--no-focus-on-open` no longer exists in this build. mpv exits with `Option --focus-on-open was removed: Replaced by --focus-on`. The replacement is `--focus-on=never`.

**Headless probe.** `cargo run -p spectate-player --example probe -- ohnepixel` resolved 1080p60 at 8042 kbps and played live HLS with `--vo=null --ao=null`. mpv reported 1920x1080, H.264, 59.94 fps, a 4.9 second demuxer cache, and volume 100. This proves the pipe protocol, load, and stats without a window.

**Embedded run (2026-11-29).** The app resolved the same channel, created an owned video window, and spawned mpv with `--wid` against it. The video window is `WS_EX_NOACTIVATE` and `WS_EX_TRANSPARENT`, sits above the GPUI window inside the 180px sidebar, 56px top bar, 280px chat, and 64px info strip shell recorded on that run, and mpv's `mpv` child fills it. The current shell uses a 220px sidebar, a 300px chat column and a 76px player bar. It stays visible while Spectate is in the background, so the app can be watched on a second monitor; it hides only while Spectate is minimized. With a plain child HWND, audio played but the video stayed hidden under GPUI's DirectComposition surface. With the owned window, the window tree shows the video window visible above the GPUI window and the `mpv` child at 1450x952 inside a 1450x1040 client. mpv reported 1920x1080 at 59.94 fps. A graceful window close removed both the app and its mpv process.

**First-frame paint.** Creating mpv's child under a hidden video window leaves the video black until the host is resized. The host is now shown before mpv spawns, and `FileLoaded` resizes it by two pixels and restores it to force the first frame. A background run with another app in the foreground showed the video window and its `mpv` child visible at 620x840 while mpv decoded 30.1 fps. Screen samples found non-black pixels in the video rectangle; the sampled channel was dark and static, so visible motion was not confirmed.

**Video z-order.** An unfocused autoplay run showed a black video rectangle with the app in the background. `GetWindow(owner, GW_HWNDPREV)` reported the video below the owner, and a screen grid over the video rect read as black. The cause was `show_video_window` passing the owner as `hWndInsertAfter`: `SetWindowPos` inserts after that window, which is below. Clicking the app activated it and the owned video rose above the owner, which is why a click made the picture appear. The window is now inserted above its owner, after whatever window is currently above the owner, with `HWND_TOP` when there is none. A fresh unfocused launch reported `owner prev=video` and a screen grid with non-zero content without a click.

**Second Watch hang.** Reusing a stopped mpv blocked the UI thread in `NtWriteFile` when the next `loadfile` was written to its control pipe. Watch now terminates the old mpv and starts a fresh one. `Mpv::drop` kills the child directly instead of writing `quit`, so a stopped pipe cannot block shutdown. A double Watch run logged `playback stopped`, a new resolve, and a new `playback started`, left one mpv process, and the window answered `WM_NULL`.

**Pause hang.** A click paused the video once, and the next click froze the app. The UI thread was blocked in `NtWriteFile` inside `set_property pause`. mpv's Windows IPC client is a synchronous named-pipe handle; a writer sharing that handle with a reader blocked on the same pipe stalls, and once mpv stops reading the connection the write fails with `ERROR_NO_DATA` (232) instead of reaching the player. The control path now opens two mpv clients: one writes the property observes and then only reads events, and the other writes a command and reads its reply on the same thread, so no connection ever reads and writes at once. All writes run on a dedicated `mpv-control` thread, so a stalled pipe cannot block the UI. The headless probe loaded a file in 143 ms, completed 10 pause/resume rounds, and seeked to 2.5 s.

The layout was checked from the reported rectangle, not from a screenshot. Click focus and DPI changes between monitors are still unverified.

**Top-bar metadata.** The anonymous GQL query returned `pge4` live with a title, `VALORANT`, and 2,482 viewers, and `zackrawrr` live with 41,271 viewers. The metadata request ran alongside playback resolution; the top-bar fields were populated before the first `FileLoaded`. A metadata error only replaces the info block, so it cannot take playback down.

**v1 live pass.** A later run at 1080x960 on the bottom half of the secondary display confirmed the rest of the shell path. Playback started at 1920x1080, 30 fps, and the video rect was 620x840. A click on the quality picker followed by the 720p60 row reloaded mpv at 1280x720, 60 fps, and wrote `"quality": "720p60"` to settings. F11 produced an owner window rect of `-1080,-483,0,1437`, the full secondary display, and the video window took the same bounds. A mouse move showed the controls and shrank the video to `-1080,-483,0,1373`; after the idle timer it grew back. Esc restored the window to `-1088,458,8,1457` and the video to `-900,545,-280,1385`. These reads came from `GetWindowRect`, not a screenshot.

**Ad session pass.** A probe during a pge4 break found four `Amazon|...` segments on the normal `site` 1080p playlist. At the same moment, fresh `popout`, `mobile_web`, and `embed` sessions all returned 1080p playlists whose live tails were clean `live` segments. The `picture-by-picture` and `autoplay` lists were also clean, but only at 640x360. A later app run detected the break and switched to a fresh `popout` session at the same 720p60 variant in about 1.4 seconds. This is per-session routing, not a view of the ad-free edge; a channel-wide break can still exhaust every full-quality backup.

**Preview fallback.** The app now treats `picture-by-picture` as a last resort when every full-quality session is in the break. The network path is covered by an ignored live test: `zackrawrr` resolved at 1920x1080 and the preview at 640x360 with 14 clean segments. A later `pge4` break covered `popout`, `mobile_web`, `embed`, and the preview list at the same time, so the automatic switch into the preview was not observed. The app labels the lower resolution and keeps retrying the full-quality lists while the preview plays.

**Bottom bar overflow.** A busy chat could push the video-info strip below the window because the scrolling chat list had an automatic minimum height. The list now has a zero minimum height, the content row is constrained and clipped, and the bottom strip stays in the layout while messages accumulate. During a live ad-break run, repeated pixel samples at the expected bar row stayed inside the client area for 50 seconds.

**Window bottom.** The development window is sized from client bounds, so Windows' title bar and the taskbar pushed the client bottom below the work area. `anchor_window_bottom` now moves the frame after opening and on every bounds change so the client bottom equals the monitor work area. The client is not resized, so chat does not change the offset. A live run reported client `-1080,429,1080x960` (bottom 1389) and the last pixel row of the bar was the panel color, not white.

## Chat and 7TV

Chat is the cheapest part of the app: one IRC WebSocket, IRC line parsing, a bounded message list. A viewed channel also opens one 7TV EventAPI socket, and the resolver merges 7TV, FFZ and BTTV sets. The design cost is in rendering, not transport.

7TV adds three things:

- **Emote sets.** The channel set is one request, or two when the v3 user endpoint omits the inline set and the client needs the follow-up fetch; the global set is one. FFZ and BTTV add a request each, and the sets are cached per channel. A live run on a busy channel loaded 979 channel emotes and 45 global emotes without the split fetch, so the inline shape is the common one today.
- **Images.** Static WebP is easy. Animated WebP and GIF need a decoder and a frame clock per visible emote, which is where a busy channel can cost more CPU than the video. GPUI 0.2.2's image element animates a multi-frame `RenderImage` from its own per-element frame delays, which made duplicate emotes drift and a slow paint lose time. Chat therefore decodes GIFs with the `image` crate and paints the selected frame with `Window::paint_image` from one shared epoch. The cost on a busy channel is still unmeasured.
- **Cosmetics.** Badges, paints, and personal emotes all require a per-user 7TV lookup. On a channel with thousands of chatters that is a cache problem before it is a rendering problem. Keep them out of v1.

For live emote-set changes the app opens one EventAPI socket per viewed channel, marks the set stale on a dispatch and refetches it, so the old question about a second socket is closed.

The live run also delivered one tagged chat message from the anonymous IRC socket, which settles the justinfan question, and the 7TV sets arrived before the UI had to wait for `ROOMSTATE`. Animated and zero-width emote rendering was not seen in that run.

The rendering rule that keeps this cheap: resolve once per message into a list of text and emote fragments, cache the resolved URL per emote ID, and never do network work on the paint path. A missing set degrades to plain text.

Fullscreen is the layout question next to chat. The plan hides chat in fullscreen, along with the controls, and brings both back when the pointer moves.

## Video routes

| Route | Wins | Costs | Verdict |
| --- | --- | --- | --- |
| mpv video window (`--wid`) | Every codec, hardware decode, HLS, cache tuning, one process, JSON IPC | Separate HWND; GPUI cannot draw over it; focus and DPI need testing; URL crosses local IPC | v1 |
| alhazen-gpui | One surface, GPUI-native element, HLS live, Media Foundation, VA-API, NVDEC, audio clock | 0.7.3, about 200 downloads, young API, no ad-list switching, codec coverage depends on platform decoders | v5 experiment |
| libmpv render API | Same engine as v1, frames in-process | Needs GPU interop GPUI does not expose; per-frame readback and upload | Rejected for now |
| GStreamer (`gpui-video-player` 0.1.3) | Mature pipeline, plugins for everything | Plugin shipping on Windows, larger install, bindings churn | Rejected |
| WebView2 with Twitch embed | Works today, no private API | It is a browser again, ads included, defeats the point | Fallback only |

mpv licence: GPLv2 or later by default, with LGPL builds possible. Bundling the binary for personal use is fine. Distribution needs a licence review and a codec patent read, which is another reason not to ship this publicly.

The child-window overlay problem has three answers, in order of effort:

1. Reserve a strip at the bottom of the video area and fit the mpv window above it.
2. Use mpv's OSC inside the video window and style it with a config file.
3. Create a separate transparent, always-on-top window for overlays, positioned over the video.

Option 1 is the v1 answer. It puts the player bar inside the video rectangle without drawing over the child window. Option 3 is the polished answer if the app ever needs a floating control bar.

## alhazen, in more detail

`alhazen-gpui` 0.7.3 (2026-11-28) is a thin GPUI layer over `alhazen-core`, which is a real pipeline:

- HLS: playlists, segment fetching, a demuxer that plays them.
- Decoders: Media Foundation on Windows, VideoToolbox and AudioToolbox on macOS, NVDEC and VA-API on Linux, plus an FFmpeg CLI backend.
- Output: audio device, audio-driven clock, resampling, channel mixing.
- Conversion: YUV to BGRA with SIMD and a rayon pool, scaling before conversion.

That is more than a demo. It is also the only crate here that pairs a GPUI element with its own decoding pipeline, and its author has solved the exact `paint_surface` problem described above.

What it does not have: Twitch-specific playlist handling, the second-token ad-free path, a variant picker, or a story for long-running live streams. Those live in Spectate's core either way, so the experiment is genuinely just "swap the backend".

The risk is maturity, not capability. A 0.7.x crate with a few hundred downloads can change its API in a week. Pin the exact version, keep it behind the `VideoBackend` trait, and do not let it into the core.

## OBS capture

OBS's Game Capture source can hook Spectate in "Capture any fullscreen application" mode. The app marks its window so that mode skips it. The behavior is in `plugins/win-capture/game-capture.c` and the `graphics-hook` sources:

- `get_fullscreen_window` at OBS 32.1.2 takes `GetForegroundWindow()`, skips a window with both `WS_MAXIMIZE` and `WS_BORDER`, and then requires the window rect to equal `mi.rcMonitor` exactly. The source re-probes only while it is not already capturing (`game_capture_tick`), so an attached source keeps its window until it is deactivated. While Spectate is fullscreen, `win32::mark_obs_fullscreen` adds both bits before GPUI's deferred fullscreen task. That task drops `WS_CAPTION`, which also contains `WS_BORDER`, so it would strip the border; the window procedure for `WM_STYLECHANGING` edits the pending `styleNew` to keep both bits, so the applied fullscreen style is marked before GPUI's `SWP_FRAMECHANGED` reaches OBS. Leaving fullscreen queues a clear with `win32::request_obs_hint_clear`, and the same handler drops the bits from the pending style when GPUI restores the style saved on entering. It skips extended-style changes and keeps the clear queued through a style change that does not restore the caption bits. A quick re-entry before that task runs drops the queued clear. A window that was maximized before fullscreen keeps its `WS_MAXIMIZE` bit on exit. The check uses the monitor the window covers, not the primary monitor the OBS documentation names.
- The mark is a hint to OBS and also keeps the client area equal to the window while fullscreen. GPUI recalculates the frame when it enters fullscreen, which would draw a 1 px non-client frame and shrink the client area by 2 px. While the mark is active, the window procedure answers `WM_NCCALCSIZE` with 0, which keeps the whole window as the client, so no frame is drawn and the video fills the monitor. "Capture specific window" and "Capture foreground window with hotkey" do not read the style, so both still capture Spectate when the user asks for it. This depends on an internal OBS filter, so it is a shortcut; a later OBS release could remove it.
- `try_hook` hooks the window's process, and `is_blacklisted_exe` only excludes a fixed list (explorer, steam, chrome, firefox, discord). A viewer cannot join that list.
- The shared hook code never reads `GetWindowDisplayAffinity`, and neither does the D3D11, D3D12, or DXGI path (the D3D9, GL, and Vulkan backends were not checked), so the hint is what stops the automatic mode, not display affinity. `WDA_EXCLUDEFROMCAPTURE` would hide the window from Display Capture and from Window Capture's Windows Graphics Capture method, not from Game Capture.
- The DXGI hook captures the first swapchain that presents after it attaches. That is the shell's GPUI swapchain; mpv renders the video in its own process, so a Game Capture of Spectate has the shell and no video.

An app-side option was considered and rejected: a window 3 pixels larger than the monitor misses the 2 pixel comparison, at the cost of shifting every fullscreen layout by 3 pixels and drawing those pixels on a neighboring display.

To stream Spectate itself, use Display Capture: Window Capture's Windows Graphics Capture method shows the shell without the video, and the video window is missing from its picker as a tool window. Display Capture is the one OBS source that shows both windows.

## Prior art

GPUI video:

- `gpui-video-player` 0.1.3, a GStreamer-backed element.
- `alhazen-gpui` and `alhazen-core` 0.7.3.

Twitch clients in Rust:

- `kappastream`: TUI, uses `twitch-hls-client`.
- `StreamNook`: desktop player.
- `stream-gui-rs`: another GUI client.
- `twitch-hls-client`: a library that already handles token, usher, playlist, and ad skipping.

No GPUI Twitch client exists. The Rust clients above are worth reading for token and playlist handling, not for UI.

Worth reading before writing the token module: `twitch-hls-client`'s source. It is a second implementation of the same private protocol, which is useful for confirming fields that the extension treats as optional.

## Twitch access reality

- Helix has no endpoint that returns a playback URL. It covers metadata, chat settings, clips, and streams, not the HLS manifest.
- The developer agreement expects embedding Twitch's player. A third-party client is outside the documented path.
- Streamlink has used the same private GQL and usher flow for years. It now sends `Device-Id` and sometimes `Client-Integrity`, which is the trend line to watch.
- The playback token query currently works without integrity. That is the single assumption the whole project rests on.
- The `popout`, `mobile_web`, `embed`, and `picture-by-picture` player types are internal values. They are not documented, not stable, and their ad decisions can change per session.

This is a personal-use project. The risks are legal and operational, not technical, and the plan lists them rather than hiding them.

## Viewer identity

The first login decision came out of two probes.

- `GET https://id.twitch.tv/oauth2/validate` accepts a pasted website token and returns its client id, login, user id, scopes, and expiry. An invalid token returns 401, which the client maps to one `Unauthorized` error used to clear a saved login.
- Twitch's device code grant is the right way in for a desktop client. `POST https://id.twitch.tv/oauth2/device` with a public app client id and `scopes=user:read:follows chat:edit chat:read` returns a code for `twitch.tv/activate`; polling `/oauth2/token` needs no secret, and the token arrives with the scope already granted. The website `auth-token` route was a stopgap because this project had no registered app. It stays as a fallback, but it inherits whatever scopes that session carries, which is not reliable.
- Anonymous Helix with the website client id returns 401 even for a public `/helix/users?login=` lookup. Public avatars, join dates, partner state, and tags therefore come from the same GQL endpoint as metadata. The field names are `profileImageURL(width:)`, `roles { isPartner }`, and `stream { tags { localizedName } }`.
- The login flow uses that same public profile query for the viewer's display name and avatar, so it needs only validate and the follows endpoints. A failed login logs which step failed (token check or viewer profile) with the HTTP status and a capped response body; the token is never logged.

The access and refresh tokens are sealed with DPAPI rather than stored in settings. That keeps them out of the config file but ties the saved login to the Windows user and machine. The public app client id is not a secret; Spectate ships with its own, and a viewer's id in settings overrides it. The access token expires after four hours and the refresh token is single use, so every refresh rewrites the sealed file. The follows list stops at five pages; the sidebar draws every fetched channel in a scrolling column.

The unverified part is the pairing round trip against a real Twitch account and app. The parser and the polling states have unit tests, but no login has completed yet. The fallback path still shows a note when a pasted token lacks the scope, so a missing scope is visible rather than silent.

## What to borrow

From CoolCmd and the forks:

- The playback token query and its 15 minute cache.
- The usher parameter set, including `supported_codecs`.
- The ad predicate and the two-list switch.
- Variant selection by saved name with bitrate fallback.
- The stats overlay: resolution, codec, bitrate, buffer health, delay, dropped frames.
- The settings model: buffer size, start threshold, concurrent loads, per-channel quality.
- The UI feature list: sidebar, QHD and above, audio compressor, raid following, keyboard shortcuts.

From the MV3 port specifically:

- The module boundaries: playback, variants, twitch, loader, converter.
- The integrity retry shape, even if the Rust client never sends integrity.
- The fMP4 detection rules, for the day the backend supports it.

## What not to borrow

- The MPEG-TS to fMP4 remuxer. mpv does it.
- The MediaSource buffer manager. mpv does it.
- Ad impression and quartile reporting for skipped ads. It is false delivery data.
- Iframe-based chat and split streams. Native windows and one IRC client are simpler, and the native two-pane split shipped in 0.1.19.
- The Russian identifiers in the core. A fresh codebase should be readable.

## Ideas worth testing

These are the experiments that change the plan. Run them in order; each one can kill or reshape a decision.

**1. Anonymous playback end to end.** Resolve a token without cookies, build the usher URL, fetch the master, fetch one media playlist. Pass if all four steps work for five different channels, including one partner channel and one small channel. Fail means credentials move into v1.

**2. Playback token without integrity, over time.** Log the GQL response for 50 calls across a week. Pass if none return `failed integrity check`. Fail means the native path needs a WebView or a JavaScript runtime, which changes the project.

**3. Ad-free playlist without a viewer session.** Take a channel mid-break, request tokens for `popout`, `mobile_web`, and `embed` with no Authorization header, and fetch each media playlist. Pass if at least one full-quality tail is clean. A second pass can check whether `picture-by-picture` returns a clean 360p tail. Fail means ad handling requires a signed-in user.

**4. mpv embedding on Windows.** Spawn mpv with `--wid` against a GPUI HWND. Resize the window, drag it between monitors with different DPI, alt-tab, and enter borderless fullscreen on each monitor. Pass if the video tracks the layout without flicker and keyboard focus can be returned to GPUI after a click on the video. Fail means a separate window or a different backend. The embedding shipped.

**5. alhazen against a real Twitch URL.** Play a 1080p60 H.264 stream for an hour. Measure CPU against mpv, check A/V sync, and check memory growth. Pass if CPU is within 10% of mpv and sync holds. Anything worse makes it a toy, not a backend.

**6. Anonymous IRC.** Connect with a `justinfan` nick, request tags, join a busy channel, and parse 10 minutes of messages. Pass if tags, emotes, and badges arrive and the socket survives a reconnect. Fail means EventSub earlier than planned.

**7. Local playlist splicing.** Serve mpv a synthetic playlist that switches between two source lists with `#EXT-X-DISCONTINUITY` and a moving media sequence. Pass if mpv continues without a reload and audio stays in sync. Fail means the ad transition stays a reload, which is acceptable but not great. The proxy shipped, and 0.1.18 added a DVR window choice of 60, 180 or 300 seconds. 0.1.19 added a Live delay choice: Small, Normal and Large start 2, 4 or 8 seconds behind the live edge.

**8. 7TV in a busy chat.** Resolve the channel and global sets for a high-traffic channel, render 10 minutes of chat with animated and zero-width emotes, and check name collisions. Pass if the UI stays smooth, memory is bounded, and missing sets fall back to text. Fail means static emotes only, or a simpler resolver. The sets and the static path are verified; the 10 minute animated pass is not.

## Open research

- Does Twitch serve different variants based on the `supported_codecs` order, or only on the set?
- How does the `picture-by-picture` playlist behave for a channel with no ads configured? Does it return the same segments?
- Can the clean list be kept open across a whole session, removing the join cost entirely? The extension stops it after each break, possibly to avoid stale tokens.
- What does `#EXT-X-TWITCH-INFO`'s `BROADCAST-ID` change on? It could be a stable session key for the local proxy.
- Is there a documented EventSub path that delivers chat without a user token, for read-only?
- How often does the 7TV v3 user endpoint omit the inline emote set?
- GPUI 0.2.2 can animate multi-frame `RenderImage` values with their own delays; chat paints frames from a shared epoch instead, because the per-element clock drifted. The remaining question is the cost, not the capability.
- Does a normal website `auth-token` always include `user:read:follows`, or does Twitch vary the scopes by session? Pairing requests the scope explicitly, so only the fallback path depends on this. The code handles both.

## Sources

- SummaDiaboli/alternate-player-twitch: https://github.com/SummaDiaboli/alternate-player-twitch
- CoolCmd's extension on AMO: https://addons.mozilla.org/en-US/firefox/addon/twitch_5/
- traumvogel's fork: https://addons.mozilla.org/en-US/firefox/addon/alternate-player-for-twitch/
- GPUI crate: https://crates.io/crates/gpui
- gpui-component: https://crates.io/crates/gpui-component
- alhazen-gpui: https://docs.rs/alhazen-gpui
- alhazen-core: https://docs.rs/alhazen-core
- gpui-video-player: https://crates.io/crates/gpui-video-player
- 7TV API docs: https://7tv.app/api/docs
- 7TV EventAPI: https://github.com/SevenTV/EventAPI
- Twitch developer docs: https://dev.twitch.tv/docs/
- Twitch developer agreement: https://www.twitch.tv/p/en/legal/developer-agreement/
