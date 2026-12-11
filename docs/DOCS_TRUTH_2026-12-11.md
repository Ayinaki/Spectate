# Docs truth pass, 2026-12-11

Scope: `docs/PLAN.md`, `docs/PROTOCOL.md` and `docs/RESEARCH.md`, checked against the code on `origin/main` at `3871028` (release 0.1.19) and against `CHANGELOG.md`.

The local checkout was 666 commits behind `origin/main`, so every line number and code path below comes from the worktree at `.worktrees/docs-truth`, created from `origin/main`. A stale checkout would have produced false findings.

No build, test, lint, format or app run was made for this report. Every finding is from reading the files and from read-only `git` commands.

The DVR window, live delay, split view, emote picker, chat search and reply quotes are checked against 0.1.17 to 0.1.19. The emote picker is already described in `PLAN.md` line 81 and is correct there. The other five are not described, or are still described as future work.

Findings: 26 in `PLAN.md`, 18 in `PROTOCOL.md`, 11 in `RESEARCH.md`.

## docs/PLAN.md

### 1. Line 4: stream metadata is not in the top bar

Claim: "M0 to M4 are in the tree: anonymous playback, top-bar stream metadata".

Code: the top bar draws the brand, the channel field, the update button, the account row, History, Watch and the window buttons. It draws no title, game or viewer count. The channel bar draws the avatar, display name, partner pill, title, game, join date, tags and viewers. `PLAN.md` line 44 already describes the channel bar as the place where the stream's identity lives, so the status line contradicts the body.

Proof: the top bar block in `SpectateApp::render`, `crates/app/src/ui.rs:21839-21960`; the channel bar block at `crates/app/src/ui.rs:22632-22998`.

### 2. Line 27: the v2 scope row is shipped

Claim: "Channel search, low-latency mode, audio-only" are v2 work.

Code: channel search opens its own window through `SpectateApp::open_channel_search_window` (`crates/app/src/ui.rs:5963`) and uses `Client::search_channels` (`crates/twitch/src/client.rs:136`). Audio only is the Audio rendition, applied by `SpectateApp::apply_audio_only` (`crates/app/src/ui.rs:11617`). The delay choice is `LiveDelay` (`crates/store/src/lib.rs:47`) with the Live delay row in Playback settings.

Proof: the three functions above, plus `LiveDelay` and its `start_index` in `crates/store/src/lib.rs:47-66`.

### 3. Line 28: the v3 scope row is shipped

Claim: "short DVR window" is v3 work.

Code: the DVR window is a Playback setting with 60, 180 and 300 seconds, default 180. The proxy sizes its segment cache from the window.

Proof: `DVR_WINDOW_SECONDS` and `DEFAULT_DVR_WINDOW` in `crates/store/src/lib.rs:39-40`; `segment_cache_entries` and `segment_cache_bytes` in `crates/proxy/src/server.rs:65-83`.

### 4. Lines 29, 342 and 408: split view is still listed as future work

Claim: v4 is "Multi-stream grid, per-stream audio", M5 is a "Multi-stream grid with two mpv video windows and per-window volume", and Later lists "Multi-stream grid with independent audio".

Code: a two-pane split ships. It has its own channel, quality, transport focus, volume, proxy and pane rectangle. A wider grid and a chat target picker do not ship, so those parts of the roadmap remain true.

Proof: `SecondPane` (`crates/app/src/ui.rs:997`), `SpectateApp::open_split` (`crates/app/src/ui.rs:12670`), `SpectateApp::start_second_pane` (`crates/app/src/ui.rs:12731`), `split_insets` (`crates/app/src/layout.rs:87`).

### 5. Line 32: the only watch history described is the VOD history

Claim: "The top bar's History button opens the watch history: the last 50 VODs that actually started".

Code: there is also a channel History list, folded above the followed channels, for each channel watched for 30 seconds or more. It keeps the newest 200 entries in `settings.json`, has a filter box, a per-row remove and a Clear action, and Settings, Playback has a Record watch history switch.

Proof: `Settings::watch_history` and `MAX_WATCH_HISTORY` (`crates/store/src/lib.rs:103`, `313`); `SpectateApp::history_section` (`crates/app/src/ui.rs:7903`); `WATCH_RECORD_MIN` (`crates/app/src/ui.rs:106`).

### 6. Line 42: the video hides in more cases than minimise

Claim: the video window "hides only while the owning window is minimized".

Code: `SpectateApp::show_video` also refuses to show while Settings, the login panel, the shortcuts panel or the quick switcher is open, and audio only hides the video. Those covers are deliberate, because the video sits above the GPUI window.

Proof: `SpectateApp::show_video` (`crates/app/src/ui.rs:13770-13805`) and `apply_audio_only` calling `show_video(!audio_only)` (`crates/app/src/ui.rs:11628`).

### 7. Lines 89 and 405: FFZ and BTTV are shipped, not future

Claim: "FFZ and BTTV can follow behind the same resolver" (line 89), and Later lists "FFZ and BTTV emotes through the same resolver" (line 405).

Code: both sources are implemented and merged with 7TV. `merge_sets` takes three sets and prefers channel names, then 7TV, then the other sources.

Proof: `crates/chat/src/bttv.rs`, `crates/chat/src/ffz.rs`, and `merge_sets` in `crates/chat/src/emotes.rs:78`.

### 8. Line 110: the control strip is 76px, not 64px

Claim: "while the controls are visible the video rect shrinks by the 64px control strip".

Code: `PLAYER_BAR_HEIGHT` is 76.0 and every layout path subtracts it. The same document says the player bar is 76px at line 42. The 64px figure is left over from the first live run, which is recorded as history in `RESEARCH.md:63`.

Proof: `PLAYER_BAR_HEIGHT` (`crates/app/src/ui.rs:94`), used at `crates/app/src/ui.rs:7716` and `11202`.

### 9. Line 166: the crate list and "One binary" are incomplete

Claim: the workspace has app, twitch, player, chat, store and proxy, and "One binary: `spectate`".

Code: `crates/fixture` is a seventh workspace member and builds the `spectate-fixture` binary. The shipped product is still one binary, but the workspace is not.

Proof: workspace members in `Cargo.toml:3`; `[package] name = "spectate-fixture"` in `crates/fixture/Cargo.toml`; `crates/fixture/src/main.rs`.

### 10. Lines 171-190: the key types do not exist

Claim: the key types are `StreamSession`, `Variant` and `SessionState`.

Code: there is no `StreamSession` or `SessionState` in the tree. The app uses `PlaybackSession`. `Variant` exists in `spectate-twitch`. The five-method `VideoBackend` sketch is also short: the trait now has speed, hardware decode, audio only, seek and relative seek.

Proof: `PlaybackSession` (`crates/app/src/ui.rs:693`); `VideoBackend` (`crates/player/src/lib.rs:41-72`).

### 11. Lines 239-241: the mpv command line is stale

Claim: the spawn line ends at `--cache=yes --demuxer-max-bytes=64MiB --network-timeout=10`.

Code: the player also passes `--title`, `--keepaspect-window=no`, `--auto-window-resize=no`, `--stream-lavf-o=reconnect=1,reconnect_streamed=1`, `--demuxer-lavf-o=live_start_index`, `--msg-level`, `--hwdec` and `--keep-open=yes --keep-open-pause=yes`. The keep-open pair is the behaviour the M4 section relies on for the held frame.

Proof: `MpvOptions::args` (`crates/player/src/mpv.rs:136-194`).

### 12. Line 285: the settings sheet has a Keys section

Claim: "Account, Playback, Chat, and Diagnostics sections".

Code: there are five sections. `Keys` sits between Chat and Diagnostics and also backs the F1 shortcuts panel.

Proof: `SettingsSection::ALL` (`crates/app/src/ui.rs:1083-1097`).

### 13. Line 291: Stats is no longer one fixed overlay

Claim: M3 delivers a "Stats overlay".

Code: Stats draws in the chat column, in the archive column when that replaces chat, or as a card over the video when neither has room. The card has its own toggle and closes with Escape. In a split, Stats shows one proxy block per pane.

Proof: `stats_placement` in `crates/app/src/layout.rs` (above `split_insets`), and the 0.1.19 changelog entries at `CHANGELOG.md:20` and `CHANGELOG.md:66`.

### 14. Line 299: the proxy states and the live controls are incomplete

Claim: "The player bar shows whether the proxy is off, waiting, starting, or ready, and adds a -10s step once the window is seekable."

Code: the chip also shows `DVR failed` when a proxy cannot start. Live has a Live control that shows the gap to the edge, back and forward 10 second steps, and a rail that seeks on click or drag. The single backward step is not the whole control.

Proof: `DVR failed` handling in `crates/app/src/ui.rs:19683`; `STEP_SECONDS` in `crates/app/src/live_edge.rs:22`; `DVR failed` and the three-start limit in `CHANGELOG.md:17`.

### 15. Line 301: segment bodies are cached

Claim: "A bounded LRU keyed by upstream URL and range keeps repeated init requests from refetching; segment bodies are not cached."

Code: segment bodies are cached in a bounded LRU with per-window entry and byte caps. This directly contradicts line 299 of the same document, which gives those caps, and the 0.1.18 changelog.

Proof: `SegmentCache` (`crates/proxy/src/server.rs:697`), `SegmentCache::insert` (`crates/proxy/src/server.rs:728`), caps at `crates/proxy/src/server.rs:55-83`; `CHANGELOG.md:109`.

### 16. Line 397: audio-only is not backlog

Claim: Later lists "Audio-only mode".

Code: audio only ships as the Audio rendition. Picking it sets the mpv audio-only property and hides the video; picking a video rendition brings the window back.

Proof: `SpectateApp::apply_audio_only` (`crates/app/src/ui.rs:11617-11628`); `VideoBackend::set_audio_only` (`crates/player/src/lib.rs:56-62`).

### 17. Line 411: the latency slider shipped, with a different mechanism

Claim: Later lists "Latency slider backed by mpv cache settings".

Code: Settings, Playback has a Live delay choice: Small, Normal (default) and Large, with 2, 4 and 8 second margins. It is implemented with `--demuxer-lavf-o=live_start_index`, not by changing the cache size.

Proof: `LiveDelay` and `start_index` (`crates/store/src/lib.rs:47-66`); the live start index in `MpvOptions::args` (`crates/player/src/mpv.rs:158-166`); `CHANGELOG.md:11`.

### 18. Line 95: the emote cache description is incomplete

Claim: the cache is 400 images and 96 MiB, and "a failed download retries after five minutes".

Code: the memory cache caps are right. Since 0.1.19 the channel set also prefetches its first 64 images and keeps downloads on disk in `%APPDATA%\Spectate\emote-cache` under a 256 MiB cap. A decoder-rejected disk copy is retried at once; a network failure waits 300 seconds, and that 300 second window is the second attempt, not the first.

Proof: `PREFETCH_EMOTES` (`crates/app/src/ui.rs:248`); `IMAGE_RETRY_AFTER` (`crates/app/src/ui.rs:172`); `ImageCache::retry_failure` (`crates/app/src/image_cache.rs:213`); `crates/app/src/emote_cache.rs`; `CHANGELOG.md:37`.

### 19. Line 81: chat search is missing

Claim: the chat section describes transport, the emote picker, the error row and the row caps, but not search.

Code: chat search ships with its own focus handle, query, hit list and selection. `open_chat_search` reads the rows the chat still holds, including the 2000-row scrollback.

Proof: fields at `crates/app/src/ui.rs:1573-1579`; `SpectateApp::open_chat_search` (`crates/app/src/ui.rs:10041`); rules in `crates/app/src/chat_search.rs`; `CHANGELOG.md:32`.

### 20. Line 81: reply quotes are missing

Claim: the chat section never mentions replies.

Code: a reply carries `ReplyContext`, and the row draws one dim line with the parent's name and the parent's body cut to 80 characters.

Proof: `ReplyContext` (`crates/chat/src/lib.rs:35-37`); `REPLY_QUOTE_CHARS` and `reply_quote` use (`crates/app/src/ui.rs:230`, `17352`); `CHANGELOG.md:31`.

### 21. Line 81: chat filters are missing

Claim: the chat section never mentions hiding commands, bots or logins.

Code: hide commands, hide bots and hidden logins are wired through `chat_filters::hide_reason` and the Chat settings switches.

Proof: `crates/app/src/chat_filters.rs:38`; settings switches at `crates/app/src/ui.rs:18830` and `18838`; `DEFAULT_CHAT_HIDE_COMMANDS` (`crates/store/src/lib.rs:34`).

### 22. Line 32: the VOD resume prompt is missing

Claim: clicking a VOD row resumes it; there is no mention of a prompt.

Code: reopening a VOD with a saved position asks whether to continue or start over. The first 10 seconds count as the start and the last 30 as finished, and a Resume VODs switch turns the question off.

Proof: `crates/app/src/resume.rs`; `VOD_RESUME_LEADING_SECONDS` and `VOD_RESUME_TRAILING_SECONDS` (`crates/app/src/ui.rs:317-318`); `CHANGELOG.md:139`.

### 23. Lines 4 and 166: the command line flags are missing

Claim: the plan never mentions command line options.

Code: `spectate --channel <login>`, `--window-size <width>x<height>`, `--stats`, `--help` and `--version` exist. Each changes one run only and never writes settings.

Proof: `HELP` and `Launch` in `crates/app/src/cli.rs:9-31`; `CHANGELOG.md:88`.

### 24. Line 417: notifications are partly stale

Claim: the toast is described, but the same list still says a tray app, a notification centre, or notifications while Spectate is focused are "Probably not".

Code: the out-of-focus toast exists as described, and a taskbar flash exists too. Live cards also stack in the corner for a followed channel going live, up to three, each waiting 8 seconds. The flash and the cards are not described.

Proof: `DEFAULT_FLASH_LIVE_FOLLOWS` and `DEFAULT_NOTIFY_LIVE_TOASTS` (`crates/store/src/lib.rs:90-96`); `flash_taskbar_button` (`crates/app/src/win32.rs:995`); `CHANGELOG.md:84-85`.

### 25. Line 81: the person card is missing

Claim: the chat section describes rows and the emote picker, not the person card.

Code: clicking a name opens a card with avatar, display name, badges and viewer role, plus Open channel, Copy name, Reply and Hide @login.

Proof: `crates/app/src/person_card.rs`; `PersonCard` wiring in `crates/app/src/ui.rs`; `CHANGELOG.md:79`.

### 26. Line 4: the F1 shortcuts panel is missing

Claim: the status line and the feature list never mention a shortcuts panel.

Code: F1 opens a panel grouped by where each key works, Esc or F1 closes it, and the video steps aside while it is open.

Proof: F1 handling in `crates/app/src/ui.rs` (search `f1`), panel definition in `crates/app/src/shortcuts.rs`; `CHANGELOG.md:86`.

## docs/PROTOCOL.md

### 1. Line 7: the coverage list and "sends nothing except the requests below" are no longer true

Claim: coverage is the IRC reader, the 7TV set and image path, metadata and identity, and "It sends nothing except the requests below".

Code: the app also fetches FFZ and BTTV sets, runs anonymous channel search, and looks up a 7TV emote's owner. None of those requests appears in the file, so the exhaustive sentence is false.

Proof: `merge_sets` (`crates/chat/src/emotes.rs:78`); `crates/chat/src/bttv.rs:11`; `crates/chat/src/ffz.rs:12`; `Client::search_channels` (`crates/twitch/src/client.rs:136`); `SevenTv::emote_owner` (`crates/chat/src/seven_tv.rs:70`).

### 2. Line 20: the parser tag list overstates what is parsed

Claim: the parser handles `#EXT-X-MEDIA`, `#EXT-X-DISCONTINUITY-SEQUENCE`, `#EXT-X-DATERANGE`, `#EXT-X-TWITCH-INFO` and `#EXT-X-TWITCH-LIVE-SEQUENCE`.

Code: `parse_master` handles only `#EXT-X-STREAM-INF` and skips every other tag. `parse_media` ignores DATERANGE, discontinuity sequence and both Twitch tags through its catch-all arm. It does handle `#EXT-X-CUE-OUT` and `#EXT-X-CUE-IN`, which the list omits.

Proof: `parse_master` (`crates/twitch/src/playlist.rs:88-120`); `parse_media` (`crates/twitch/src/playlist.rs:132-206`), CUE handling at `188`.

### 3. Lines 54 and 63: the device grant asks for three scopes

Claim: both the device request and the token poll send `scopes=user%3Aread%3Afollows`, and the app "asks for `user:read:follows` up front".

Code: pairing asks for `user:read:follows`, `chat:edit` and `chat:read`.

Proof: `LOGIN_SCOPES` (`crates/twitch/src/device.rs:17`), used by `device_request` (`:84`) and `device_token_request` (`:89`).

### 4. Line 404: the proxy is on by default in release builds

Claim: "`spectate-proxy` ... is enabled in debug builds with `SPECTATE_HLS_PROXY=1`".

Code: the default is `!cfg!(debug_assertions)`, so a release build turns the proxy on and a debug build leaves it off unless `SPECTATE_HLS_PROXY=1` or the setting turns it on. The plan and the changelog already say this correctly.

Proof: `hls_proxy: !cfg!(debug_assertions)` in the settings default (`crates/store/src/lib.rs:379`).

### 5. Line 411: the segment route can serve from cache

Claim: `GET /{token}/seg/{id}` serves "One segment body, fetched from the upstream CDN".

Code: segment bodies are held in a bounded per-window cache, so a repeat request can be served locally without an upstream fetch. The 0.1.18 changelog records the cache.

Proof: `segment_cache_entries` and `segment_cache_bytes` (`crates/proxy/src/server.rs:65-83`); `SegmentCache` (`crates/proxy/src/server.rs:697`); `CHANGELOG.md:109`.

### 6. Line 426: the rolling window is a setting with three choices

Claim: "The rolling window defaults to 180 seconds."

Code: the default is still 180, but the window is a Playback setting with Short 60, Normal 180 and Long 300, clamped between 30 and 300. Changing it restarts live playback. The Live delay setting also changes where playback starts inside the window. Neither setting is described.

Proof: `DVR_WINDOW_SECONDS` and `DEFAULT_DVR_WINDOW` (`crates/store/src/lib.rs:39-40`); `WINDOW_MIN` and `WINDOW_MAX` (`crates/proxy/src/splice.rs:19-22`); `CHANGELOG.md:61`.

### 7. Line 428: a 401 or 403 segment is retried

Claim: "A 404 from a segment is not retried." That sentence is true, but it is the only retry rule given.

Code: a segment rejected with 401 or 403 makes the proxy re-read the media playlist once and retry the segment by path, at most once every 30 seconds.

Proof: `SEGMENT_REFRESH_INTERVAL` (`crates/proxy/src/server.rs:148`), used by the auth-status path at `crates/proxy/src/server.rs:536`; `CHANGELOG.md:101`.

### 8. Line 451: `CLEARMSG` is parsed

Claim: "`CLEARCHAT` covers a `/clear` and a timeout, `ROOMSTATE` covers the room modes, and `USERNOTICE` covers a raid, a sub, a resub, a gift, and an announcement."

Code: `CLEARMSG` is parsed too, with `target-msg-id`, so a moderator-deleted message can be removed. It is not in the list.

Proof: `ParsedLine::ClearMessage` and the `"CLEARMSG"` arm (`crates/chat/src/irc.rs:146-206`).

### 9. Line 471: an empty host does not skip the emote

Claim: "A missing or empty `id`, `name`, or host skips that emote instead of failing the whole set."

Code: an empty `data.host.url` does not skip the emote. `to_emote` falls back to `https://cdn.7tv.app/emote/{id}`. Only a missing id, name, data block or file name drops the emote.

Proof: `to_emote` (`crates/chat/src/seven_tv.rs:215-233`), the empty-host branch at `:228`.

### 10. Line 476: chat rows prefer the 1x GIF, not 2x

Claim: "Pick static WebP for still emotes and an animated GIF for animated ones, preferring 2x for the chat rows."

Code: a chat row takes the 1x GIF when the set has one, then any GIF, then a 2x static file. The 2x GIF is the hover card's first choice. The smaller chat file cuts download size and decoded frames.

Proof: `pick_file` (`crates/chat/src/seven_tv.rs:271`); `pick_card_file` (`:313`); the test `an_animated_chat_prefers_the_smallest_gif` in the same file.

### 11. Line 486: animated chat images do not go through GPUI's `RenderImage` element

Claim: images are "decoded with the `image` crate into multi-frame `gpui::RenderImage` values".

Code: the image is still decoded into frames, but chat does not use GPUI's `img`. It computes one frame from a shared chat epoch and paints it with `Window::paint_image`, because GPUI's per-element clock made duplicate emotes drift and a slow paint lost time. The same paragraph says "2x GIF for animated ones", which is also wrong for chat rows.

Proof: `window.paint_image` in the chat paint path (`crates/app/src/ui.rs:2250`); `schedule_emote_frame` and the chat epoch in `crates/app/src/ui.rs:17291-17298`; `FrameTiming::frame_at` (`crates/app/src/image_cache.rs:363`).

### 12. Line 486: a failed image is not failed for the session

Claim: "a failed image stays failed for the session and the emote name is drawn instead."

Code: a failed download is retried after 300 seconds. A decoder-rejected disk copy is retried at once. The plan already describes the five-minute retry.

Proof: `IMAGE_RETRY_AFTER` (`crates/app/src/ui.rs:172`); `ImageCache::retry_failure` (`crates/app/src/image_cache.rs:213`); the retry check at `crates/app/src/image_cache.rs:107-111`.

### 13. Line 486: the image cache caps are incomplete

Claim: "The cache is capped at 400 images."

Code: the memory cache also has a 96 MiB budget and three decodes in flight. Since 0.1.19 there is a 256 MiB disk cache and a 64-image prefetch of the channel set.

Proof: `IMAGE_CACHE_LIMIT`, `IMAGE_CACHE_BYTES`, `IMAGE_LOADS` and `PREFETCH_EMOTES` (`crates/app/src/ui.rs:231-248`); `MAX_DIR_BYTES` (`crates/app/src/emote_cache.rs:17`).

### 14. Line 490: metadata is drawn in the channel bar

Claim: "The app shows the display name, live or offline state, title, game, and viewer count in the top bar."

Code: those facts are drawn in the channel bar under the top bar. The top bar holds the brand, channel field, account, History, Watch and window buttons.

Proof: channel bar block (`crates/app/src/ui.rs:22632-22998`); top bar block (`crates/app/src/ui.rs:21839-21960`).

### 15. Line 488: the channel search request is missing

Claim: the Metadata section gives the anonymous profile query and nothing for search.

Code: the top bar's channel search sends an anonymous GQL request with a persisted operation name and hash, a 40-character query cap and 10 results.

Proof: `crates/twitch/src/search.rs:13-65`; `Client::search_channels` (`crates/twitch/src/client.rs:136`).

### 16. Line 462: the 7TV owner lookup is missing

Claim: the 7TV section gives the set and global endpoints, not the owner lookup.

Code: the hover card's uploader name comes from `GET https://7tv.io/v3/emotes/{id}`, because the set endpoints carry `owner: null`.

Proof: `SevenTv::emote_owner` and `parse_emote_owner` (`crates/chat/src/seven_tv.rs:70-193`); the fetch in `crates/app/src/ui.rs:11310-11324`.

### 17. Lines 404-426: the proxy section assumes one playback

Claim: the section describes one loopback server, one token and one quality change starting a new proxy.

Code: a split runs one proxy per pane on its own port, and a second-pane quality change restarts only that pane's proxy. The protocol facts are correct for a single pane; the scope is not.

Proof: `SecondPane` and the second proxy (`crates/app/src/ui.rs:997-1057`); `CHANGELOG.md:41-44`.

### 18. Lines 308-323: the storyboard fetch has a host check

Claim: the section describes the storyboard info file and sheets as URLs the app reads, with no restriction.

Code: the client refuses an info URL or sheet URL that is not on a Twitch media host, so a compromised response cannot point the fetcher at a LAN address.

Proof: `Client::vod_storyboard` (`crates/twitch/src/client.rs:346-358`); `is_twitch_media_url` (`crates/twitch/src/storyboard.rs:19`).

## docs/RESEARCH.md

### 1. Line 45: fullscreen is no longer an open question

Claim: "`Window::toggle_fullscreen()` exists and is expected to give a borderless window on Windows ... confirm the platform behavior in the M1 spike."

Code: fullscreen shipped and was checked live. F11 and Esc work, the window carries the OBS-visible style, and F12 adds windowed fill. The plan records the live pass.

Proof: `SpectateApp::toggle_fullscreen` (`crates/app/src/ui.rs:4647`); `mark_obs_fullscreen` (`crates/app/src/win32.rs:1567`); `PLAN.md:103-112`.

### 2. Line 63: the old shell rectangle is superseded

Claim: the embedded run sat "inside the 180px sidebar, 56px top bar, 280px chat, and 64px info strip shell".

Code: the current shell is a 220px sidebar, a 300px chat column and a 76px player bar. The 56px top bar is still right. The sentence is a dated live-run record, so it may be history rather than a current claim; the numbers no longer describe the app.

Proof: `shell_layout` and constants (`crates/app/src/layout.rs:4-58`); `DEFAULT_CHAT_WIDTH` (`crates/store/src/lib.rs:30`); `PLAYER_BAR_HEIGHT` (`crates/app/src/ui.rs:94`).

### 3. Line 89: chat is no longer one WebSocket

Claim: "Chat is the cheapest part of the app: one WebSocket, IRC line parsing, a bounded message list."

Code: chat still uses one IRC socket, but a busy channel also opens one 7TV EventAPI socket per viewed channel. Chat now merges 7TV, FFZ and BTTV sets.

Proof: `crates/chat/src/seven_tv_events.rs`; `merge_sets` (`crates/chat/src/emotes.rs:78`).

### 4. Line 93: emote loading is no longer one request per source

Claim: "One request for the channel, one for the global set, cached per channel."

Code: the channel set can need the split fetch, the global set is one request, and FFZ and BTTV add their own requests. The EventAPI socket adds one more connection.

Proof: `merge_sets` (`crates/chat/src/emotes.rs:78`); `crates/chat/src/bttv.rs`; `crates/chat/src/ffz.rs`; `crates/chat/src/seven_tv_events.rs`.

### 5. Line 94: GPUI's image element does not animate chat emotes

Claim: "GPUI 0.2.2's image element animates a multi-frame `RenderImage` from its own frame delays, so the app decodes GIFs with the `image` crate and hands GPUI the frames."

Code: that capability exists, but the app does not use it for chat. A shared epoch selects the frame and `Window::paint_image` draws it, so duplicate emotes stay in step and a slow paint skips a frame instead of slowing the animation. The plan says this at line 99.

Proof: `window.paint_image` (`crates/app/src/ui.rs:2250`); `schedule_emote_frame` (`crates/app/src/ui.rs:17291`); `FrameTiming::frame_at` (`crates/app/src/image_cache.rs:363`).

### 6. Line 113: the distribution sentence conflicts with the release channel

Claim: "Distribution needs a licence review and a codec patent read, which is another reason not to ship this publicly."

Code: the project ships signed installers and portable zips that include mpv, and updates from GitHub releases. I cannot tell whether the sentence meant "do not distribute the app" or "do not distribute an mpv build". The first reading is out of date; the second still needs a licence decision.

Proof: `README.md:20-27`; `installer/spectate.iss`; the v0.1.19 tag and `CHANGELOG.md:7`.

### 7. Line 185: the device grant asks for three scopes

Claim: the device request uses "`scopes=user:read:follows`".

Code: pairing asks for `user:read:follows`, `chat:edit` and `chat:read`.

Proof: `LOGIN_SCOPES` (`crates/twitch/src/device.rs:17`).

### 8. Line 197: the playback token cache is not in Spectate

Claim: "What to borrow ... The playback token query and its 15 minute cache."

Code: I found no token cache or TTL in `spectate-twitch`. Every resolve calls the playback token query again. This is absence evidence, so a cache under another name would not have been seen.

Proof: `Client::playback_token` and `resolve_quality` (`crates/twitch/src/client.rs:307-314`, `436-456`); no timer in `crates/twitch/src/token.rs`.

### 9. Line 216: split streams are no longer only a warning

Claim: "What not to borrow ... Iframe-based chat and split streams. Native windows and one IRC client are simpler."

Code: the iframe advice still holds, but a native two-pane split ships, with its own channel, quality, volume and proxy. The bullet reads as if split viewing is not done.

Proof: `SpectateApp::open_split` (`crates/app/src/ui.rs:12670`); `split_insets` (`crates/app/src/layout.rs:87`); `README.md:47-50`; `CHANGELOG.md:41`.

### 10. Line 248: the EventAPI question is answered

Claim: the open questions include "Is the 7TV EventAPI worth a second socket for emote-set changes, or is refetch on join enough?"

Code: the app opens one EventAPI socket per viewed channel, marks the set stale on a dispatch and refetches it.

Proof: `crates/chat/src/seven_tv_events.rs`; `SevenTvEvents::watch`.

### 11. The 0.1.17 to 0.1.19 features are absent

Claim: the research notes describe the shell, chat, ads and identity, and stop before the recent feature work.

Code: the file never mentions the DVR window, the Live delay setting, the split view, the emote picker, chat search, reply quotes, chat filters, the person card, the F1 panel, CLI flags or VOD resume. Most are research-adjacent only, but the split and the DVR window both change earlier conclusions in this file.

Proof: `CHANGELOG.md:11`, `30-32`, `41`, `61`, `79`, `86-88`, `139`.

## CHANGELOG.md sweep

The changelog is the source for the release claims above. The 0.1.17 to 0.1.19 entries that contradict or complete the docs:

| Changelog line | Entry | Doc that is now wrong or incomplete |
| --- | --- | --- |
| 11 | Live delay choice, Small, Normal and Large | `PLAN.md:411`, `PROTOCOL.md:426`, `RESEARCH.md` has no mention |
| 30 | Emote picker opens on `:` or Emotes | `PLAN.md:81` is correct; `PROTOCOL.md` and `RESEARCH.md` omit it |
| 31 | Reply quote cut to 80 characters | `PROTOCOL.md:452` says "a short cut" with no size; `PLAN.md` omits replies |
| 32 | Chat keeps 2000 rows and search reads them | `PLAN.md:81` omits search; `PROTOCOL.md` omits search |
| 41 | Split view, per-pane focus and proxy | `PLAN.md:29`, `342`, `408` still call it future |
| 61 | DVR window 60, 180, 300 | `PLAN.md:28` calls it future; `PROTOCOL.md:426` calls it fixed at 180 |
| 79 | Person card | `PLAN.md` and `RESEARCH.md` omit it |
| 84 | Taskbar flash for a live follow | `PLAN.md:417` describes the toast only |
| 86 | F1 shortcuts panel | `PLAN.md` omits it |
| 88 | CLI flags | `PLAN.md` and `PROTOCOL.md` omit them |
| 109 | Segment bodies are cached | `PLAN.md:301` says they are not; `PROTOCOL.md:411` says every request goes upstream |
| 139 | VOD resume prompt | `PLAN.md:32` omits it |

One changelog wording point: `CHANGELOG.md:37` says "A failed download retries once at once". The code retries a decoder-rejected disk copy at once, but a network failure waits 300 seconds. The sentence reads like a general retry rule.

Version and toolchain agree: `crates/app/Cargo.toml:3` is 0.1.19, matching `CHANGELOG.md:7`, and Rust 1.89 at `CHANGELOG.md:107` matches `rust-version = "1.89"`.

## Claims checked and still true

- PLAN: the responsive breakpoints, the 76px player bar, the DVR cache budgets, the chat queues and 20 sends in 30 seconds, the emote caps (400 images, 96 MiB, 3 decodes, 128 waiting, 8 MiB download, 1024px, 1024 frames, 32 MiB decoded), adaptive quality timings, VOD history of 50 and archive list of 100, the four second replay refetch, speed steps, chat history of 10 channels and 200 rows, the five-page follows cap, the 500ms settings save, and the default window of 1600x900.
- PLAN line 81: the emote picker description matches the code, including Enter, click, Escape and the fragment replacement.
- PROTOCOL: the device code flow mechanics, refresh rotation, validate, follows paging, the anonymous profile query, the playback token query and player types, usher parameters, VOD comment paging, storyboard tile maths, the proxy token shape, the 403/404 rules, eight segment slots, the ten second request head and 408, the chat reconnect ladder, the 500-character cap, reply tag parsing, raid and sub notices, and the zero-width bit.
- RESEARCH: the mpv pin and SHA match `scripts/fetch-mpv.sh`; GPUI is still 0.2.2; 7TV badges, paints and personal emotes are still not shipped; the pairing round trip is still unverified; alhazen remains an experiment.

## Could not decide

- `RESEARCH.md:63` is a dated live-run record. Its 180/280/64 numbers may be meant as history. I can only say they no longer describe the shell.
- `RESEARCH.md:113` may mean "do not ship the app" or "do not ship an mpv build". The first is out of date; the second is a licence question for the owner.
- `PLAN.md:411` may be the same idea as the shipped Live delay under an older name. The control shape and the mechanism differ, so I flagged it rather than declaring it a duplicate.
- "Multi-stream grid" in the v4 and M5 lines may mean three or more panes. The two-pane split ships; a wider grid does not.
- `PROTOCOL.md:20` says "handles" for tags the parser merely tolerates. If "handles" means "does not crash on", the list is defensible; if it means "parses", it is wrong.
- `RESEARCH.md:197` is absence evidence. I found no 15 minute playback token cache, but a cache under another name would not have appeared in the search.
- Chat sending and the pairing login are still recorded as not checked live. The 0.1.17 to 0.1.19 changelogs do not add a live send or a completed pairing, so I cannot call those status lines stale.
