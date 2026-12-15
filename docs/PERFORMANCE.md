# Performance

Measured numbers from this repository, with the command that produced each one and the date. Each section says what its numbers cover. The last section lists what none of them measure.

The live playback table comes from a Ryzen 7 7800X3D with an RTX 5070 on 10 December 2026. The chat, proxy and Chromium runs below were recorded on 14 and 15 December 2026 on the same CPU model; those logs name no GPU. Timings move a few percent between runs.

## Live playback against a browser

Date: 10 December 2026. Machine: Ryzen 7 7800X3D with an RTX 5070.

Command for the Spectate column: `powershell -NoProfile -ExecutionPolicy Bypass -File tools/perf/measure.ps1 -Channel <channel> -Seconds 300 -Output <file>`. The browser column was sampled with the same channel, rendition and window; the repo has no script for it.

Same live channel, 1080p60 rendition, 1280x720 window in the same place, five minutes per run, alternating runs, median of three runs each side.

| Measure | Spectate | Browser (Vivaldi) |
| --- | --- | --- |
| CPU, percent of one core | 11.8 [11.7 - 14.0] | 36.0 [29.4 - 37.3] |
| CPU, percent of all 16 cores | 0.74 [0.73 - 0.88] | 2.25 [1.84 - 2.33] |
| Memory, working set | 358 MB [357 - 364] | 1469 MB [1427 - 1473] |
| GPU, engine use summed | 4.23% [4.19 - 4.23] | 4.32% [4.24 - 4.33] |
| GPU, dedicated memory | 204 MB [201 - 218] | 134 MB [134 - 136] |
| Dropped frames per 5 min | not reported by Spectate | 1 [0 - 87] of 18,149 frames |

- Picture areas differ: Spectate paints 904x479, the browser 1199x451 with black bars (about 802x451 of picture). Both decode the same 1080p60 stream.
- Spectate is 2 processes and the browser is 10.
- No ad appeared in the checks, so a run with a break has no comparable number.
- The browser dropped-frame count comes from `getVideoPlaybackQuality`, not Twitch's overlay.
- GPU percent is per-engine use summed, not a share of the card.
- Spectate has no drop counter in its log. Its Stats panel shows one that was not captured mid-run, and the logs show 0 playlist stalls, 0 warnings and 0 errors across the three Spectate runs.
- The channel is live, so content differs between runs. Background load was equal, with OBS and Discord running.
- The browser column includes its own chat rendering, and Spectate strips ads.

## Chat stream, 10,000 mixed lines

Date: 15 December 2026.

Command: `cargo test --release -p spectate-app --bin spectate chat_column_stream_numbers -- --ignored --nocapture`.

Release build. The harness feeds 10,000 synthetic IRC lines in batches of 500 (one UI drain, because the mailbox holds 512). The mix covers plain text, native Twitch emotes, channel and global 7TV emotes, repeated emotes, links, mentions, replies, long lines, badges and colours. Live modes parse IRC lines on the socket thread. Replay modes pop parsed messages from a replay queue, so their parse time is 0.00 us/line.

| Stream | Before | After |
| --- | --- | --- |
| Live, pinned 200 rows | 88.6 ms, 8.86 us/line | 50.4 ms, 5.04 us/line |
| Live, reading 2,000 rows | 98.7 ms, 9.87 us/line | 49.4 ms, 4.94 us/line |
| Replay, pinned 200 rows | 59.3 ms, 5.93 us/line | 33.2 ms, 3.32 us/line |
| Replay, reading 2,000 rows | 66.2 ms, 6.62 us/line | 30.9 ms, 3.09 us/line |

Retained memory is 0.24 to 0.25 MB at 200 rows and 2.43 MB at 2,000 rows, unchanged by the list sync. The harness estimates 1,274 bytes per row at 2,000 rows, counting rows, fragments and image refs. Data prep for a 40 row visible page (no widget tree, layout or paint) measured 59.7 us per frame live pinned and 52.3 us live reading after the first change, and 65.3 and 51.0 us for replay pinned and reading after the second. The before runs measured 66.9 and 63.9 us live and 55.5 and 54.4 us replay. The two changes did not touch that path. In the live after run, unchanged phases were about 15% faster than the before run, so the totals are approximate. Retained memory did not move.

## List splice cost

Date: 15 December 2026.

Command: `cargo test --release -p spectate-app --bin spectate chat_column_stream_numbers -- --ignored --nocapture`.

Before the changes, every row moved the virtual list twice: one front trim at the cap and one append. After the live change (PR #288) and the replay change (PR #290), a drain applies one trim and one append. Numbers are microseconds per line from the `list-trim` and `list-append` phase columns of the same harness.

| Stream | Trim before | Append before | Total before | Trim after | Append after | Total after |
| --- | --- | --- | --- | --- | --- | --- |
| Live, pinned 200 rows | 1.67 | 1.33 | 3.00 | 0.00 | 0.02 | 0.02 |
| Live, reading 2,000 rows | 2.29 | 1.72 | 4.01 | 0.01 | 0.04 | 0.05 |
| Replay, pinned 200 rows | 1.45 | 1.23 | 2.68 | 0.01 | 0.02 | 0.03 |
| Replay, reading 2,000 rows | 1.85 | 1.48 | 3.33 | 0.01 | 0.05 | 0.06 |

A 500 row replay drain saved about 1.3 to 1.8 ms of list splices. Single row pushes, message removal and the seek reset keep their per-row splices.

## Chat at a busy channel rate

Date: 14 December 2026.

Commands: `cargo test --release -p spectate-app --bin spectate chat_ingest_cost -- --ignored --nocapture` measured 6,000 rows over 964 channel emote names and 132 global names, with an emote in about half the rows. The delivered rate was read from the `chat row` lines in `%APPDATA%\Spectate\spectate.log` for one 13-minute session, 06:07:20 to 06:20:29.

The plus rows are cumulative totals for the UI row path.

| Phase | Thread | us per row | Rows per second |
| --- | --- | --- | --- |
| IRC line parse (`parse_line`) | socket | 2.20 | 455,360 |
| Emote resolve (`resolve`) | UI | 0.61 | 1,637,912 |
| Resolve plus links and mention | UI | 0.75 | 1,327,962 |
| Resolve, links and mention plus formatted audit line | UI | 0.84 | 1,184,577 |
| Row store push and trim at the 2,000 limit | UI | 0.04 | 23,085,802 |
| Audit line file write, one append per row | UI | 5.14 | 194,553 |

On the UI row path, resolve is 73%, link and mention scans are 18%, formatting the audit line is 11%, and the row store is noise. Parse, the row path and the file write together cost 8.22 us per row, or 121,700 rows a second across both threads. At the delivered rate that is 62 us of each second, 0.0062%. At the 35 row peak it is 288 us a second. A 60 Hz frame lasts 16.6 ms, which could carry about 19,700 rows through the UI row path, or 2,019 rows with socket parse and the file write included.

The log write has alternatives on the same record: one `write` call a line costs 2.01 us, the log writer's formatter costs 5.14 us, and an 8 KiB buffer costs 0.20 us. Batching would save 4.94 us per row, or 37 us of each second at the delivered rate. It was not adopted because it would hold back the last lines before a crash and make the rotation size late by up to a buffer.

| Measure | Value |
| --- | --- |
| Delivered rows | 5,900 in 790 s: 7.5 rows/s, 450 rows/min |
| Busiest second | 35 rows, 4.7 times the average |
| Emotes | 3,002 occurrences, 0.51 per row; 2,034 rows with at least one emote |
| Queue between socket and UI | 512 events: 15 s at the peak rate, 68 s at the average |
| Burst on a real local websocket | 2,200 IRC lines in one frame: 1,692 dropped, 508 stored, ids m1692 to m2199 in order; one warn line; 200 rows left in the store after a reload at 32.114; 708 log lines for 508 distinct ids |
| Quiet path on the same connection | 20 rows at a walking rate, no drops |

Before the queue change, 600 rows into a bound of 512 delivered rows 0 to 511 and lost the newest 88. After it, rows 88 to 599 arrive and the oldest 88 are dropped. A control event takes the place of a queued row instead of being dropped.

## Proxy fault harness

Date: 15 December 2026.

Command: `cargo test -p spectate-proxy --test faults -- --nocapture`.

Debug build. The harness starts the real proxy with a fake upstream and reads the media playlist and segments over HTTP. The final suite has 13 cases.

| Case | Before | After |
| --- | --- | --- |
| Drop a segment once | 119 ms, 2 upstream attempts, 7 playlist calls | 119 ms, same attempts and calls |
| Empty segment once | 120 ms, 2 attempts, 7 calls | 119 ms, same attempts and calls |
| Truncated segment once | 120 ms, 2 attempts, 7 calls | 119 ms, same attempts and calls |
| HTTP 502 once | 120 ms, 2 attempts, 7 calls | 119 ms, same attempts and calls |
| Segments that keep failing | 502 after 2 attempts in 100 ms | 502 after 2 attempts in 119 ms |
| Drop an init section once | 502 `upstream fetch failed` | 101 ms, 2 init attempts, 7 playlist calls |
| Empty init section once | 502 `the upstream init section was empty` | 101 ms, 2 init attempts, 7 calls |
| Truncated init section once | 502 `upstream fetch failed` | 119 ms, 2 init attempts, 7 calls |
| Playlist with next part missing | Continued with 1 discontinuity, 8 segments, 9 playlist polls | Continued with 1 discontinuity, 8 segments, 8 polls |
| Part numbering reset mid-stream | Continued with 1 discontinuity, 5 polls | Continued with 1 discontinuity, 5 polls |
| Part numbering jumps forward | Continued with 1 discontinuity, 5 polls | Continued with 1 discontinuity, 5 polls |
| Empty normal playlist | Fatal `upstream: the normal playlist was empty` | Fatal `upstream: the normal playlist was empty` |
| Segment hangs for 3 s | Recovered in 3048 ms, 1 attempt; 73 playlist answers, worst 20 ms | Recovered in 3057 ms, 1 attempt; 73 playlist answers, worst 21 ms |

An earlier run of the same harness, before the retry and splice fixes landed, had 9 cases and 3 failures: HTTP 502 once reached the player as 502 after one attempt; a part numbering reset stopped the proxy with `the upstream playlist stopped advancing`; and an empty playlist was reported as an ad break. The six cases that passed were drop 125 ms, empty body 126 ms, truncated 123 ms, hang 3047 ms with the media playlist served in 50 ms, missing part 9 playlist polls, and forward jump 5 playlist polls. After the fixes the same 9 cases passed: 502 once 111 ms, drop 142 ms, empty 115 ms, truncated 106 ms, hang 3052 ms with the media playlist served in 15 ms, missing part 8 polls, forward jump 4 polls, numbering reset 4 polls, and the empty playlist fatal named the empty playlist.

The playlist answer times during the 3 second segment hang stayed under 25 ms in both the before and after runs. That poll loop was left alone.

## Proxy live passes

Date: 2 and 3 December 2026, recorded in `docs/PLAN.md`.

Command: `SPECTATE_PROBE_SECS=<seconds> cargo run -p spectate-proxy --example live-probe -- <channel>`. Runs use `--vo=null --ao=null`, a 6 MiB demuxer cache, no video and no audio.

| Pass | Resolve | First decoded frame | 60 s seek back | Ad break | Detection to clean | Stall inside break |
| --- | --- | --- | --- | --- | --- | --- |
| pgl, 8.0 Mbps | 270 ms | 1328 ms after cold spawn | 702 ms | Detected 429 s in, lasted 62,091 ms | 514 ms | Sampler off, not measured |
| pge4, 8.5 Mbps | 268 ms | 1495 ms after spawn | 602 ms, from 124.0 s to 64.0 s | Detected 591 s in, lasted 182,061 ms | 504 ms | Longest one 100 ms sample; 0 ms near the splice |
| Local generated HLS | not listed | 301 ms after the load command | 201 ms | Scripted break | No sampled stall | Longest gap between position updates 0 ms over the run, sampled every 100 ms |

The sampler wakes every 100 ms, so one 100 ms sample is its floor. Both live exit numbers are single runs on one channel, headless. An earlier live run measured 0.86 s to resolve after process start, 0.76 s more to `file-loaded`, and 1.62 s to the first 1920x1080 frame. The pgl second pass ran 2700 s without a break.

## Proxy memory and DVR windows

Date: 10 December 2026.

Command: none recorded. These are manual runs described in `evidence/dvr-cache-2026-12-10/RESULTS.md` and `evidence/dual-pane-proxy-2026-12-10/NOTES.md`.

DVR runs: `kaicenat` at 1080p60 for five minutes on the debug build, local proxy on, fresh config and proxy per run. Working set and private bytes are the Spectate process, not mpv.

| Window | Cap | Peak cache | Entries | Working set | Private | Fetches | Evictions | Seek reached | Fetch failures |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Short 60 s | 64 MiB, 36 entries | 62.6 MiB | 34 | 203.2 MiB | 273.4 MiB | 150 | 114 | 57.7 s | 0 |
| Normal 180 s | 192 MiB, 108 entries | 191.0 MiB | 106 | 313.0 MiB | 345.7 MiB | 151 | 42 | 179.6 s | 0 |
| Long 300 s | 320 MiB, 180 entries | 270.4 MiB | 147 | 396.3 MiB | 420.4 MiB | 149 | 0 | 299.6 s | 0 |

Short uses 110 MiB less working set and 72 MiB less private than Normal, and 193 MiB less working set and 147 MiB less private than Long. Cache peaks measured 1.84 MiB per body. The caps hold 34, 106 and 147 bodies, or 68, 212 and 294 seconds at two seconds per body. A restart from a live 180 second session to Long logged `media playlist waited for the first segments waited_ms=2919 status=200 fatal=false`, then `playback started` 2.9 s after the click.

Two live panes for ten minutes: KaiCenat in pane 1 and summit1g in pane 2, both 1080p60, each with its own proxy, pane 2 muted. 21 samples every 30 seconds, 15:27:54 to 15:37:54.

| Measure | Min | Avg | Max |
| --- | --- | --- | --- |
| App CPU, s per 30 s | 1.5 | 13.7 | 21.7 |
| Both mpv, s per 30 s | 2.4 | 3.1 | 3.9 |
| App working set, MB | 144 | 235 | 246 |
| Both mpv working set, MB | 385 | 562 | 595 |

The app used 46% of one core on average, both players 10%, about 56% together, or 3.5% of the 16 threads. App working set climbed from 144 MB to 246 MB in the first minutes and stayed between 238 and 246 MB. Both players stayed alive, and the log had no stop, recovery or proxy failure in the window. On the adbreak fixture, both panes dropped the two ads in the window and spliced with `ms=2000`; the fixture served 33 requests and `ad_requests=0`. Pane 1 dropped 4 ad segments and pane 2 dropped 3, because pane 2 started 270 ms later.

## Live edge probe

Date: 14 December 2026.

Command: `cargo run --release --bin stall-probe -- <channel> --seconds 150`, with `--quality 720p60` or `--start-index -3` when listed. All runs are 150 s through the normal proxy. `--vo=null --ao=null` means no picture and no sound. The probe reads the player every 100 ms and polls the upstream playlist once a second. The first 5 s are ignored, and a wait is a stopped playhead for 300 ms or more while unpaused.

| Channel | Rendition | Start | Segment | Publish mean (p95 / max) | Gap p05 / p50 | Buffer lowest / p50 | Waits | Verdict |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| summit1g | 1080p60 | -3 | 2.000 s | 1.98 s (2.09 / 2.17) | 1.73 / 3.22 s | 2.77 / 4.99 s | none | healthy |
| summit1g | 720p60 | -3 | 2.000 s | 1.97 s | 1.53 / 3.00 s | 1.64 / 4.80 s | none | healthy |
| summit1g | 1080p60 | -1 | 2.000 s | 1.99 s (2.10 / 2.12) | 0.00 / 1.17 s | 0.00 / 2.94 s | 1, 1.0 s at 9 s in, 0.0 s behind live | failed |
| pikabooirl | chunked (source) | -3 | 2.000 s | 2.03 s (2.12 / 3.09) | 2.00 / 3.48 s | 2.03 / 5.25 s | none | healthy |
| pikabooirl | 720p60 | -3 | 2.000 s | 2.04 s (2.11 / 3.11) | 0.65 / 2.25 s | 0.00 / 4.05 s | none | healthy |
| supertf | chunked (source) | -3 | 2.000 s | 2.00 s (2.10 / 3.08) | 1.77 / 3.15 s | 2.20 / 4.89 s | none | healthy |
| ironmouse | chunked (source) | -3 | 2.000 s | 2.01 s (2.10 / 2.13) | 0.65 / 2.03 s | 1.81 / 3.82 s | none | healthy |
| tfue | chunked (source) | -3 | 2.000 s | not usable, 60 s poll gap | 0.00 / 0.40 s | 0.00 / 2.07 s | 1, 1.7 s, in both runs | failed |

All five channels published 2.000 s segments, while their playlists advertised target durations of 5 or 6. Three runs of summit1g at -1: one waited 2.0 s, one kept a zero gap with a median buffer of 1.43 s, and the third waited 1.0 s at 9 s with the playhead at the edge. Two runs at -3 on summit1g gave buffer floors of 2.84 s and 2.77 s with no wait. The tfue run could not say where in the run its wait happened; the channel went offline before a third run.

## Chromium plain list, 10,000 lines

Date: 15 December 2026.

Command: `node tools/perf/chat-browser.mjs --lines 10000 --runs 3`. Test: `node --test tools/perf/chat-browser.test.mjs`.

Headless Chromium 1228 with `--disable-gpu`, window size 1280x720, on this machine (Ryzen 7 7800X3D). The script generates the same 10,000 mixed IRC lines as the Rust stream, parses tags, prefix, command, channel and text into row objects, inserts 10,000 plain `div` rows (author and text), forces one layout pass with `scrollHeight`, and reads the JS heap after garbage collection through the DevTools protocol.

| Run | Parse | Render | Total | Heap | Nodes |
| --- | --- | --- | --- | --- | --- |
| 1 | 19.80 ms | 101.20 ms | 121.00 ms | 4.03 MB (delta 3.62 MB) | 50,007 |
| 2 | 20.90 ms | 103.80 ms | 124.70 ms | 4.04 MB (delta 3.63 MB) | 50,007 |
| 3 | 17.60 ms | 97.80 ms | 115.40 ms | 4.03 MB (delta 3.62 MB) | 50,007 |
| Median | 19.80 ms | 101.20 ms | 121.00 ms | 4.03 MB (delta 3.62 MB) | 50,007 |

The median is 12.10 us per line and 380 bytes per row on a 3.62 MB heap delta. All 10,000 lines parsed and all 10,000 rows rendered; the list scroll height was 200,016 px.

What this covers: IRC envelope and tag parsing, DOM creation for all 10,000 rows, one forced layout, and JS heap after collection. It does not resolve emotes, fetch or decode emote images, split links, scan mentions, write a log line, keep a virtual list, or paint with a GPU. Spectate's 5.04 us/line live number covers the release Rust path through parse, filter, resolve, link and mention fields, fragment and image ref cache, row store trim and release, and one list sync. It keeps 200 rows pinned or 2,000 while reading, and does no layout or paint. The two cases do different work and are not an app-versus-site verdict.

## What is measured and what is not

- No live channel was used for the chat stream, list splice, chat rate, Chromium list or fault harness runs. The live playback table, the proxy live passes and the live edge probe are the only live-channel runs here.
- No GPU was used for the chat, fault harness, live edge probe or Chromium runs. The live playback table is the only measurement of GPU engine use and dedicated memory.
- No window paint was measured for chat rows. The visible page figure in the chat stream section is data prep only, with no widget tree, layout or paint. The Chromium case forces one headless layout with GPU disabled; it does not measure a painted frame on screen.
- The chat runs measure the row path, list state, queue and log write. They do not measure how a busy channel feels on screen, scroll follow, emote image decode or animation in a window.
- The fault harness uses a fake upstream over loopback. The 3 s hang, the 100 ms retry and the answer times are not measurements of the live Twitch CDN.
- The browser column in the live playback table is Vivaldi on one channel with its own chat rendering. Spectate strips ads. No ad appeared in either side's checks.
- The Chromium case is a plain list on synthetic lines. It is not a Twitch website run, a browser video player run, or a virtualised chat list.
- Timings move a few percent between runs. Where a before and after run differed in unchanged phases, the section says so. None of these numbers promise a result on another machine, network or longer session.
