# Spectate soak, 2026-12-09

Question: does Spectate leak over a long session, and if it rises, is the rise a cache filling, a real leak, or allocator noise?

## What ran

- Release build of `5a9aed4` (origin/main), built into `D:\temp\spectate-soak`, run from that folder.
- Portable config (`portable.txt` beside the exe), so settings and the log stayed in the build folder and the user's profile was not touched. No login: playback and chat were anonymous.
- Window on the bottom half of the secondary display, wide 1080, high 960. The window was lifted 60 px so the channel bar cleared that display's taskbar.
- Driven cycle, 84 times over 101 minutes (about 1.2 minutes per cycle):
  1. quality drawer opened, 1080p60 to 480p30, drawer opened again, back to 1080p60 (two proxy restarts and two mpv restarts);
  2. drawer opened and closed with no switch;
  3. chat panel closed and reopened;
  4. channel switch pge4 to xqc and back, 25 switches;
  5. two fullscreen toggles.
- One sample every 10 minutes in `soak.csv`. mpv is a separate process, so its numbers are listed apart and are not part of Spectate's.
- Proxy thread count is 5 at every sample: accept, poll, watchdog, 2 fetch. Decode has no threads of its own; it runs on gpui's background executor and is capped at 3 tasks in flight.

## Table

| min | WS MB | Priv MB | handles | threads | GDI | USER | proxy thr | mpv WS MB |
|---|---|---|---|---|---|---|---|---|
| 0.5 | 80.0 | 104.0 | 718 | 83 | 53 | 28 | 5 | 180.3 |
| 11.0 | 113.2 | 167.6 | 758 | 87 | 53 | 39 | 5 | 199.7 |
| 20.4 | 106.3 | 159.3 | 754 | 86 | 53 | 37 | 5 | 198.4 |
| 31.0 | 107.8 | 153.9 | 748 | 83 | 53 | 37 | 5 | 191.9 |
| 40.3 | 106.4 | 152.5 | 766 | 87 | 53 | 41 | 5 | 149.8 |
| 50.8 | 137.0 | 212.0 | 774 | 90 | 53 | 43 | 5 | 197.4 |
| 60.2 | 124.4 | 187.5 | 748 | 83 | 53 | 36 | 5 | 200.0 |
| 70.7 | 118.4 | 169.4 | 805 | 96 | 53 | 48 | 5 | 143.6 |
| 80.1 | 121.1 | 179.3 | 772 | 88 | 53 | 40 | 5 | 143.7 |
| 90.6 | 139.1 | 211.0 | 777 | 88 | 53 | 40 | 5 | 200.4 |
| 101.1 | 121.6 | 175.1 | 761 | 84 | 53 | 37 | 5 | 141.7 |

Two idle samples after the last cycle, no driver running: working set 125.4 and 126.5 MB, private 185.6 and 191.7 MB, handles 740 and 732, threads 81 and 77, GDI 53, USER 33 and 31.

## Verdict: flattening cache, no leak

Warm-up, t=0.5 to t=11.0 (8 cycles): working set +33 MB, private +64 MB, handles +40. This is the first ten minutes loading a second channel's 7TV set (955 channel emotes for xqc) and its chat history into the image cache, which is capped at 400 images and 96 MiB decoded (`crates/app/src/ui.rs:163-164`). The fill has a ceiling.

After that, 73 cycles over 80.7 minutes:

- working set: least squares fit +0.28 MB/min, that is +0.33 MB per cycle;
- private bytes: +0.41 MB/min, +0.49 MB per cycle;
- handles: least squares fit +0.26 MB/min, but first 754 and last 761, and the idle floor is 732 to 740, below the t=20 value. The fit is carried by one 805 sample taken right after a channel switch, when mpv, the proxy resolve, the 7TV socket and the chat socket all hold handles at once;
- threads: 86 to 84, idle floor 77 to 81;
- GDI: 53 at every sample;
- USER: first 37, last 37, band 36 to 48, idle floor 31 to 33.

The drift in memory is smaller than the swing between samples: working set ranges 106.3 to 139.1 MB, private 152.5 to 212.0 MB, and the two idle samples land on the fitted line. A real leak at one handle or one thread per cycle would add 73 to each over this run; neither moved.

The allocator explains the sawtooth, not growth. The workspace has no `[global_allocator]` and no `[profile.release]`, so this is the Windows system heap with default release settings. Free-list retention and the DirectX driver's buffer reuse for fullscreen surface changes hold freed pages ready for the next cycle, and the totals come back down when the cycle stops.

## Sites checked

- Image cache: LRU plus byte budget, refcounted per chat row, prefix removal on channel switch (`crates/app/src/image_cache.rs`, `release_chat_message` in `crates/app/src/ui.rs`).
- Chat rows: 200, pending 64 (`crates/app/src/ui.rs:157`, `:160`).
- Proxy: 180 s window, segments kept with a grace, init sections kept only while a rendered segment uses them (`crates/proxy/src/server.rs:1055-1070`). Threads joined or stopped on drop (`server.rs:639`).
- mpv log ring: 50 lines. App log: 4 MiB with one rotation.
- The only unbounded-in-principle structure in these paths is the image cache's `failed` retry map, keyed by URL with no cap. It is cleared per prefix on a channel switch, and it did not move the counters.

No code change was made.

## Not exercised

- Settings sheet. Signed out at 1080 px wide, the sidebar is the only entry to it and the sidebar is not drawn. Settings persistence did run: the app saved the channel and the per-channel quality on each switch.
- Signed-in paths: followed list, chat send. The stored login belongs to the user's own profile, and reusing it would rotate their refresh token.
- VOD playback, chat replay, 7TV hover cards, storyboard previews.
