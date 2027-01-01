# Spectate architecture

Where each crate sits, and the route a stream and a chat message take through it.

## 1. Crates and dependency direction

- `spectate-app` (`crates/app/src/main.rs`): the GPUI shell, the app state, the windows and the settings sheet, and the wiring between the other crates. It is the only shipping binary, `spectate`.
- `spectate-twitch` (`crates/twitch/src/lib.rs`): the private endpoint calls for login, playback token, usher and playlists, the HLS parsers in `playlist.rs`, and VODs, storyboards and channel search.
- `spectate-chat` (`crates/chat/src/lib.rs`): the IRC socket and line parsers, the 7TV, FFZ and BTTV sets, and the emote resolver.
- `spectate-player` (`crates/player/src/lib.rs`): the mpv child process behind the `VideoBackend` trait, its JSON command and event protocol in `protocol.rs`, and the speed steps.
- `spectate-proxy` (`crates/proxy/src/lib.rs`): the loopback HLS server, the ad splice and the segment cache.
- `spectate-store` (`crates/store/src/lib.rs`): `Settings`, its defaults and caps, the config paths, and load and save.
- `spectate-fixture` (`crates/fixture/src/main.rs`): a local live HLS source for the debug fixture mode and CI.

```
app -> chat, player, proxy, store, twitch
proxy -> twitch
chat, player, store, twitch, fixture -> no workspace crate
```

Nothing depends on `app`. HLS parsing lives in `spectate-twitch` (`parse_master` and `parse_media` in `crates/twitch/src/playlist.rs`), so the player is handed URLs and never playlists. `crates/player/Cargo.toml` lists `spectate-twitch` only as a dev-dependency, and `crates/proxy/Cargo.toml` lists `spectate-player` the same way, so neither can be linked the wrong way in a normal build. The app holds the `VideoBackend` trait but also names `Mpv` and `MpvOptions` directly in `crates/app/src/ui.rs`, so that boundary is a convention there, not a type wall.

## 2. The path a stream takes

1. Input. `SpectateApp::commit` hands the field text to `normalize_channel` (`crates/twitch/src/channel.rs`), which reduces a URL, `#name` or a plain name to a login.
2. Route. `SpectateApp::watch_channel` sends the login to `watch_primary` for the first pane or to `start_second_pane` for a split.
3. Resolve, off the UI thread. `SpectateApp::start_resolve_with_fallback` spawns `Client::resolve_quality` (`crates/twitch/src/client.rs`). Inside that call: `Client::playback_token`, then `usher_url` (`crates/twitch/src/usher.rs`) and the master playlist, then `pick_variant` (`crates/twitch/src/variant.rs`).
4. Session. `SpectateApp::begin_session` stores a `PlaybackSession` and, for a live stream with the setting on, calls `start_hls_proxy`. The first URL is then the proxy master, or the variant itself with the proxy off.
5. Player start. `SpectateApp::start_playback` creates the host window with `ensure_video_window`, which calls `create_video_window` in `crates/app/src/win32.rs`, and builds the arguments in `playback_options`.
6. mpv. `Mpv::spawn_cancellable` (`crates/player/src/mpv.rs`) starts the process with `MpvOptions::args`, which carries `--wid`, `--hwdec` and the live start index. The first load goes through the `VideoBackend::load` method.
7. Picture. `protocol::parse_line` (`crates/player/src/protocol.rs`) reads mpv's JSON. `Event::PlaybackRestart` reaches `SpectateApp::show_video_first_frame`, which sets `video_started` and shows the host window. A restored stream's first frame waits while the launch splash is up, and the frame that drops the splash shows it.
8. Sound. mpv owns the audio device, and the app only sends values: `SpectateApp::set_volume` calls `VideoBackend::set_volume`, and `apply_audio_only` hides the host window for the Audio rendition.
9. Quality. `SpectateApp::select_quality` calls `apply_quality`, which cancels a resolve in flight, rebuilds the proxy for the new rendition, and reloads through `load_url`.
10. Recovery. `SpectateApp::live_end` reloads the same proxy playlist first, then resolves again with a fresh token. `arm_load_watchdog` and the backoff in `finish_playback_start` cover a player that never starts.

```
commit -> watch_channel -> resolve (twitch crate, worker thread) -> begin_session
       -> start_hls_proxy? -> start_playback -> mpv spawn -> first frame -> host window
```

The app owns stages 1, 2, 4, 5, 7, 9 and 10, the twitch crate owns 3, and the player crate owns 6 and 8.

## 3. The path a chat message takes

1. Socket. `ChatConnection::connect` (`crates/chat/src/client.rs`) starts one worker thread per channel (`run`), which calls `connect_once`: register, read with a timeout, answer `PING`, and reconnect on the 1, 2, 4, 8, 16, 30 second ladder in `reconnect_delay`.
2. Parse. `parse_line` (`crates/chat/src/irc.rs`) turns each frame into a `ParsedLine`. The worker maps those into `ChatEvent` values on a bounded channel, so a slow UI drops chat lines rather than blocking the socket.
3. Collect. The app pump, `SpectateApp::poll_background`, drains the channel, and `push_filtered_chat_message` applies `chat_filters::hide_reason` before anything is cached.
4. Resolve. `cache_chat_message` calls `spectate_chat::resolve` (`crates/chat/src/emotes.rs`), which keeps the native Twitch ranges and splits the rest into words, with the channel set winning over the global set. `merge_sets` in the same file merges 7TV, FFZ and BTTV, and the later set wins a name clash.
5. Sets. `start_seven_tv` fetches and merges the three sources off the UI thread, and a 7TV EventAPI update re-merges the stored sets.
6. Images. `prefetch_emote_images` queues up to 256 keys (`PREFETCH_EMOTES`): the emotes already in the disk cache first, newest use first, then the channel, Twitch, and sub sets in picker order, then the global set. A stored image warms with a decode and no request, and a busy channel's set holds about a thousand names, so name order alone would spend the cap on emotes nobody typed. Visible rows queue through `ensure_image`, and `load_requested_images` starts `IMAGE_LOADS` three at a time. `ImageCache` (`crates/app/src/image_cache.rs`) holds `IMAGE_CACHE_LIMIT` 400 images and `IMAGE_CACHE_BYTES` 96 MiB. A 7TV or Twitch emote image also goes to `emote_cache` on disk under `%APPDATA%\Spectate\emote-cache`, capped at `MAX_DIR_BYTES` 256 MiB, and the folder drops its oldest files on the first write of each run. A failed download retries at once, then after 1, 4, and 16 seconds, and then waits `IMAGE_RETRY_AFTER`, 300 seconds. Re-measure the cold and warm path with `cargo test --release -p spectate-app --bin spectate emote_images_cold_and_warm -- --ignored --nocapture`; it needs the network and prints the set fetch, the first page, and the full grid.
7. Row. `push_chat_row` keeps `CHAT_LIMIT` 200 rows at the bottom and `CHAT_SCROLLBACK_LIMIT` 2000 while scrolled up or paused, then trims back through `chat_keep_limit`. The oldest rows go first. A return to the bottom trims to 200, so the extra scrollback leaves then, and a scrollback trim counts its rows in Stats as `Chat: N older rows dropped`. Each row batch, in the live poll drain, the VOD replay drain, and the channel history restore, wraps its rows in `begin_chat_list_sync` and `sync_chat_list`: the first records the list count, `trim_chat_to` records the trims, and the second moves the virtual list once at the end, so a burst costs one trim splice and one append splice instead of two per row. `render_chat_row` paints only the visible rows plus overdraw. Re-measure with `cargo test --release -p spectate-app --bin spectate chat_column_stream_numbers -- --ignored --nocapture`; it feeds 10,000 lines in batches of 500 through parse, filter, resolve, row store and list sync for live and replay-shaped streams, and prints time per batch, retained bytes, phase times, and the visible page's data prep. `eight_hours_of_chat_numbers` remains for the longer memory and append pass.
8. Animation. One app clock, `chat_epoch`, sets the phase of every emote. `FrameTiming::frame_at` (`crates/app/src/image_cache.rs`) picks the frame, and `schedule_emote_frame` wakes the shell at the next emote deadline rather than every display frame.
9. History. `ChatHistory` (`crates/app/src/chat_history.rs`) keeps `ROWS` 200 rows for each of the `CHANNELS` 10 most recent channels, in memory only.

```
socket thread -> ChatEvent channel -> app pump -> filter -> resolve -> row -> paint
                                               \-> image queue -> memory cache
                                                              \-> emote-cache on disk
```

## 4. The DVR window and live delay

- `Settings::dvr_window` (`crates/store/src/lib.rs`) is one of `DVR_WINDOW_SECONDS` 60, 180 or 300, with `DEFAULT_DVR_WINDOW` 180.
- `Settings::live_delay` is a `LiveDelay` of `Small`, `Normal` or `Large`, with `start_index` of -2, -3 or -5 and `edge_margin_seconds` of 2, 4 or 8, in the same file. The start index counts from the playlist tail, one segment past the margin, so a load lands the margin before the playable edge mpv reports. A jump to live settles on the same margin.
- The window belongs to the proxy. `ProxyConfig.window` is fixed when the proxy starts, and `Splicer::append` prunes the playlist back to it. `Splicer::hold` (`crates/proxy/src/splice.rs`) stops the prune while a live pause is held, and the proxy clamps the value with `WINDOW_MIN` and `WINDOW_MAX`. `segment_cache_entries` and `segment_cache_bytes` (`crates/proxy/src/server.rs`) size the segment cache from the same window.
- The position belongs to mpv. The app keeps no live playhead of its own: `VideoBackend::stats` returns `time_pos` and the seekable range mpv reports, and `live_edge::window` (`crates/app/src/live_edge.rs`) turns that into the usable range with the margin from the delay choice.
- The Live control and its accessibility label read the focused pane’s delay through `live_control_delay`. The control shows the connection state and reserves space for the gap behind live.
- A pause calls `SpectateApp::note_live_pause`, which holds the proxy window and records the moment. `pause_hold::hold_outcome` (`crates/app/src/pause_hold.rs`) says whether to keep the hold or return to the edge, and `resume_past_window` says so in the status line.
- `set_dvr_window` restarts live playback only when a proxy is running, because the window is fixed at proxy start. `set_live_delay` restarts any live session, because the value becomes the mpv argument `--demuxer-lavf-o=live_start_index`.
- The user changes two rows in Settings, Playback, drawn by `settings_playback`: `DVR window` (Short, Normal, Long) and `Live delay` (Small, Normal, Large).

## 5. The local proxy

- The `Local proxy` setting is `Settings::hls_proxy`, on by default in a release build and off in a debug build unless `SPECTATE_HLS_PROXY=1` sets it. `start_hls_proxy` runs after a resolve, after a quality switch and at an ad-break retry, and a split pane gets its own instance through `start_second_proxy_with`.
- `Proxy::start` (`crates/proxy/src/server.rs`) binds port 0, so the OS picks the port, and mpv only ever sees the loopback master URL.
- `route` in the same file serves `/{token}/master.m3u8`, `/{token}/v/{index}/live.m3u8`, `/{token}/seg/{id}` and `/{token}/init/{id}`, with 403 for a wrong token, 404 for an unknown path and 405 for any other method.
- A segment request reaches `segment`, which serves the body from the cache when it has it, fetches it upstream when it does not, and stores what it fetched. An ad segment never arrives: `Splicer::observe` (`crates/proxy/src/splice.rs`) counts it, drops it and returns the count to the proxy status.
- A splice writes `#EXT-X-DISCONTINUITY` and a `#EXT-X-PROGRAM-DATE-TIME` at the window start and after the splice. A 401 or 403 makes the proxy re-read the media playlist once and retry by path, at most once per `SEGMENT_REFRESH_INTERVAL`.
- Status travels as `ProxyStatus` and `ProxyMetrics`, both cheap to read. `SpectateApp::update_proxy` polls them from the app pump, once per pane.
- A poll that makes no progress for `POLL_DEAD` ends the proxy through `set_fatal`. `update_proxy` then drops the proxy, starts the direct stream and sets the note that the player bar shows as `DVR failed` and that Stats shows as a DVR row. A restart is allowed only from the start of an ad break, up to `RETRY_LIMIT` three failed starts in a session (`crates/app/src/ui/proxy_retry.rs`).

## 6. Threads and timers

The UI thread runs one pump and a set of timers:

- `SpectateApp::poll_background` runs from a `cx.spawn` loop with a 250 ms timer, and it drains the mpv events, the chat events and the video-window fit.
- A second loop ticks every 500 ms for the uptime label and repaints only when the label changes.
- Settings are flushed by `flush_settings_if_idle` after `SETTINGS_SAVE_DELAY`, 500 ms.
- `start_follow_refresh` runs every 60 seconds, including when the window is inactive or the sidebar is hidden.
- `start_metadata_refresh` runs every 60 seconds and stops after `METADATA_IDLE_TICKS` idle ticks.
- `PROBE_INTERVAL`, 3 seconds, paces the wake probe in `crates/app/src/wake.rs`.
- `crates/app/src/adaptive.rs` sets its own clocks in `ASSESS`, `WARMUP`, `COOLDOWN` and `STEP_UP_STABLE`.

Work that runs off the UI thread:

- One chat worker thread per channel (`run` in `crates/chat/src/client.rs`), with results on a bounded channel.
- One 7TV EventAPI thread in `crates/chat/src/seven_tv_events.rs`.
- Two mpv threads, one reading events and one writing commands (`crates/player/src/mpv.rs`).
- The proxy's accept loop, poll loop, watchdog and one thread per accepted connection (`crates/proxy/src/server.rs`).
- Image download and decode on the background executor, `IMAGE_LOADS` at a time.
- The Windows helpers in `crates/app/src/win32.rs`: the file dialog thread with COM initialised, `open-url`, and the video refresh.

```
chat thread ---+
mpv reader  ---+--> channels --> 250 ms pump --> app state --> paint
proxy poll  ---+
```

## 7. Where state lives

- `SpectateApp` (`crates/app/src/ui.rs`) is the one app struct. It owns `settings`, the mpv handle, `PlaybackSession`, `SecondPane`, `VodReplay`, the status and failure lines, and the focus handles.
- `Settings` (`crates/store/src/lib.rs`) owns everything that survives a restart: channel and window, volume and mute, hardware decode, the proxy switch, DVR window, live delay, per-channel quality and volume, favourites, watch history, VOD positions and the rebindable keys.
- `store::save` writes `settings.json` at `settings_path()` under `config_dir()`, 500 ms after the last change through `persist_settings`. An import copies the old file to `settings.json.bak` first.
- Login tokens are not in that file. They are sealed with DPAPI in `auth.bin` (`crates/app/src/auth.rs`).
- At launch, `crates/app/src/main.rs` calls `spectate_store::load` after the single-instance check and before the window opens.
- In memory only: the chat rows for ten channels, the proxy window and splice position, the adaptive quality window, and the toast stack.

## 8. Three places you are most likely to change

1. `crates/app/src/ui.rs`, the wiring. Every control action, pane rule and status line meets here, which is why it is the largest file in the workspace at 32,865 lines. The key and focus rules have already moved into `crates/app/src/ui/`, so new input code belongs there.
2. `crates/proxy/src/splice.rs`, the ad splice and the window. Twitch marks a break in the media playlist, and a change to that marking lands in `Splicer::observe`, `Splicer::render` and the tests beside them.
3. `crates/twitch/src/client.rs` with `crates/twitch/src/playlist.rs`, the private endpoints and the tags. A change to the player types, the token query or a playlist tag starts here, and `docs/PROTOCOL.md` records the shape it should keep.
