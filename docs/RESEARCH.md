# Research notes

What was inspected, what the options cost, and what to test before committing.

## How this was gathered

- Extracted CoolCmd's Firefox build `twitch_5-2026.6.21.xpi` and read `player.js`, `worker.js`, `gqltoken.js`, `background.js`, and `player.html`.
- Read SummaDiaboli's Chrome port from `main`, where the player core is split into 3,749 lines across `src/player` and `src/entries`.
- Checked crates.io and docs.rs for GPUI and the video crates on 2026-11-29.
- Read the 7TV API v3 docs and the EventAPI subscription syntax on 2026-11-29.
- Compared the two extension builds to see which parts of the pipeline are stable and which are moving.

Except for the M1 playback spike below, this is source reading and documentation, so every claim is either a line in a file or a published version number.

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

The split-stream doc is useful as a warning: multi-stream is a layout problem, not a second decoder. A native app gets it for free by creating a second mpv instance.

## GPUI today

GPUI is the UI framework behind Zed. It is published as `gpui` 0.2.2, last updated 2026-10-30. It is pre-1.0 and the API moves.

On Windows it renders through DirectX 11. A GPUI `Window` implements `raw-window-handle::HasWindowHandle`, so the HWND is reachable for embedding. That is the hook the mpv route depends on.

`Window::toggle_fullscreen()` exists and is expected to give a borderless window on Windows, which is what the plan wants; confirm the platform behavior in the M1 spike. The child HWND is a separate window, so it can take keyboard focus when clicked. The app sets `WS_EX_NOACTIVATE` on mpv's child after spawn and reads the style back; the live run reported `no_activate=true`. Every command still goes through IPC.

The limitation that shapes the design: GPUI has no way to import an external GPU texture. Its surface path (`paint_surface`) takes 8-bit BGRA pixel buffers, is macOS-oriented, and draws with a fixed BT.601 matrix. On the wgpu backends there is no zero-copy video path. A video frame therefore has to be converted and uploaded through the CPU, at roughly 8.3 MB per 1080p frame, or 500 MB/s at 60 fps.

`gpui-component` 0.11.0 provides the usual widget set, but it depends on `gpui-pre` 0.3.14 rather than `gpui` 0.2.2, so it cannot be mixed with the published GPUI. M0 uses plain GPUI elements and a small hand-rolled single-line input. Revisit the widget set when the dependency lines up.

The practical reading: GPUI is a good shell and a bad video surface. Build the shell in it and put the video somewhere else until an integration crate earns its place.

## M1 playback spike

The backend and the embedding were tested on 2026-11-29 against a live channel.

**Pinned build.** mpv `v0.42.0-38-gbcde6b93c`, shinchiro release `20261111`, archive `mpv-x86_64-20261111-git-bcde6b93cc.7z`, SHA-256 `f259b5fd4b5c395617c948a4fadcdf55bba1c5282fb7c13e88626b3f71072baf`. `scripts/fetch-mpv.sh` downloads and verifies it into `tools/mpv`, which is gitignored. The extracted binary reports FFmpeg `N-128766-gcd4e96eb3`.

**Flag drift.** `--no-focus-on-open` no longer exists in this build. mpv exits with `Option --focus-on-open was removed: Replaced by --focus-on`. The replacement is `--focus-on=never`.

**Headless probe.** `cargo run -p spectate-player --example probe -- ohnepixel` resolved 1080p60 at 8042 kbps and played live HLS with `--vo=null --ao=null`. mpv reported 1920x1080, H.264, 59.94 fps, a 4.9 second demuxer cache, and volume 100. This proves the pipe protocol, load, and stats without a window.

**Embedded run.** The app resolved the same channel, spawned mpv with `--wid`, and found the child by class `mpv`. It set `WS_EX_NOACTIVATE` (readback true) and fitted the child to 1080x872 at y=60 in a 1080x960 client, leaving the 60px top bar and 28px status bar visible. mpv again reported 1920x1080 at 59.94 fps. A graceful window close removed both the app and its mpv process.

The layout was checked from the reported rectangle, not from a screenshot. Click focus, DPI changes, and fullscreen are still unverified.

## Chat and 7TV

Chat is the cheapest part of the app: one WebSocket, IRC line parsing, a bounded message list. The design cost is in rendering, not transport.

7TV adds three things:

- **Emote sets.** One request for the channel, one for the global set, cached per channel. The v3 user endpoint can omit the inline set, so the client needs the follow-up fetch.
- **Images.** Static WebP is easy. Animated WebP and GIF need a decoder and a frame clock per visible emote, which is where a busy channel can cost more CPU than the video. GPUI's image element handles static formats; animated support needs checking, and the fallback is to decode frames in the chat crate and paint them as textures.
- **Cosmetics.** Badges, paints, and personal emotes all require a per-user 7TV lookup. On a channel with thousands of chatters that is a cache problem before it is a rendering problem. Keep them out of v1.

The rendering rule that keeps this cheap: resolve once per message into a list of text and emote fragments, cache the resolved URL per emote ID, and never do network work on the paint path. A missing set degrades to plain text.

Fullscreen is the layout question next to chat. The plan hides chat in fullscreen, along with the controls, and brings both back when the pointer moves.

## Video routes

| Route | Wins | Costs | Verdict |
| --- | --- | --- | --- |
| mpv child window (`--wid`) | Every codec, hardware decode, HLS, cache tuning, one process, JSON IPC | Separate HWND; GPUI cannot draw over it; focus and DPI need testing; URL crosses local IPC | v1 |
| alhazen-gpui | One surface, GPUI-native element, HLS live, Media Foundation, VA-API, NVDEC, audio clock | 0.7.3, about 200 downloads, young API, no ad-list switching, codec coverage depends on platform decoders | v5 experiment |
| libmpv render API | Same engine as v1, frames in-process | Needs GPU interop GPUI does not expose; per-frame readback and upload | Rejected for now |
| GStreamer (`gpui-video-player` 0.1.3) | Mature pipeline, plugins for everything | Plugin shipping on Windows, larger install, bindings churn | Rejected |
| WebView2 with Twitch embed | Works today, no private API | It is a browser again, ads included, defeats the point | Fallback only |

mpv licence: GPLv2 or later by default, with LGPL builds possible. Bundling the binary for personal use is fine. Distribution needs a licence review and a codec patent read, which is another reason not to ship this publicly.

The child-window overlay problem has three answers, in order of effort:

1. Put the controls in a strip outside the video rectangle.
2. Use mpv's OSC inside the video window and style it with a config file.
3. Create a separate transparent, always-on-top window for overlays, positioned over the video.

Option 1 is the v1 answer. Option 3 is the polished answer if the app ever needs a floating control bar.

## alhazen, in more detail

`alhazen-gpui` 0.7.3 (2026-11-28) is a thin GPUI layer over `alhazen-core`, which is a real pipeline:

- HLS: playlists, segment fetching, a demuxer that plays them.
- Decoders: Media Foundation on Windows, VideoToolbox and AudioToolbox on macOS, NVDEC and VA-API on Linux, plus an FFmpeg CLI backend.
- Output: audio device, audio-driven clock, resampling, channel mixing.
- Conversion: YUV to BGRA with SIMD and a rayon pool, scaling before conversion.

That is more than a demo. It is also the only crate here that pairs a GPUI element with its own decoding pipeline, and its author has solved the exact `paint_surface` problem described above.

What it does not have: Twitch-specific playlist handling, the second-token ad-free path, a variant picker, or a story for long-running live streams. Those live in Spectate's core either way, so the experiment is genuinely just "swap the backend".

The risk is maturity, not capability. A 0.7.x crate with a few hundred downloads can change its API in a week. Pin the exact version, keep it behind the `VideoBackend` trait, and do not let it into the core.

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
- The ad-free `picture-by-picture` player type is an internal value. It is not documented, not stable, and may require a viewer session.

This is a personal-use project. The risks are legal and operational, not technical, and the plan lists them rather than hiding them.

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
- Iframe-based chat and split streams. Native windows and one IRC client are simpler.
- The Russian identifiers in the core. A fresh codebase should be readable.

## Ideas worth testing

These are the experiments that change the plan. Run them in order; each one can kill or reshape a decision.

**1. Anonymous playback end to end.** Resolve a token without cookies, build the usher URL, fetch the master, fetch one media playlist. Pass if all four steps work for five different channels, including one partner channel and one small channel. Fail means credentials move into v1.

**2. Playback token without integrity, over time.** Log the GQL response for 50 calls across a week. Pass if none return `failed integrity check`. Fail means the native path needs a WebView or a JavaScript runtime, which changes the project.

**3. Ad-free playlist without a viewer session.** Take a channel mid-break, request a token with `playerType: "picture-by-picture"` and no Authorization header, and fetch the media playlist. Pass if it returns segments and none of the last three is an ad. Fail means ad handling requires a signed-in user.

**4. mpv embedding on Windows.** Spawn mpv with `--wid` against a GPUI HWND. Resize the window, drag it between monitors with different DPI, alt-tab, and enter borderless fullscreen on each monitor. Pass if the video tracks the layout without flicker and keyboard focus can be returned to GPUI after a click on the video. Fail means a separate window or a different backend.

**5. alhazen against a real Twitch URL.** Play a 1080p60 H.264 stream for an hour. Measure CPU against mpv, check A/V sync, and check memory growth. Pass if CPU is within 10% of mpv and sync holds. Anything worse makes it a toy, not a backend.

**6. Anonymous IRC.** Connect with a `justinfan` nick, request tags, join a busy channel, and parse 10 minutes of messages. Pass if tags, emotes, and badges arrive and the socket survives a reconnect. Fail means EventSub earlier than planned.

**7. Local playlist splicing.** Serve mpv a synthetic playlist that switches between two source lists with `#EXT-X-DISCONTINUITY` and a moving media sequence. Pass if mpv continues without a reload and audio stays in sync. Fail means the ad transition stays a reload, which is acceptable but not great.

**8. 7TV in a busy chat.** Resolve the channel and global sets for a high-traffic channel, render 10 minutes of chat with animated and zero-width emotes, and check name collisions. Pass if the UI stays smooth, memory is bounded, and missing sets fall back to text. Fail means static emotes only, or a simpler resolver.

## Open research

- Does Twitch serve different variants based on the `supported_codecs` order, or only on the set?
- How does the `picture-by-picture` playlist behave for a channel with no ads configured? Does it return the same segments?
- Can the clean list be kept open across a whole session, removing the join cost entirely? The extension stops it after each break, possibly to avoid stale tokens.
- What does `#EXT-X-TWITCH-INFO`'s `BROADCAST-ID` change on? It could be a stable session key for the local proxy.
- Is there a documented EventSub path that delivers chat without a user token, for read-only?
- How often does the 7TV v3 user endpoint omit the inline emote set?
- Does GPUI decode animated WebP or GIF today, or does the chat crate need its own frame decoder?
- Is the 7TV EventAPI worth a second socket for emote-set changes, or is refetch on join enough?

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
