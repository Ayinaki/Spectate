# The live edge, measured

A dated record from 14 December 2026, read from `main` at `2f5fd4e`.

## The question

A live stream sometimes stops at the edge while the next part arrives. Before the Live delay change the app started the load on the margin itself, which is where the player has no runway left, and a stop of about two seconds followed. That was measured once with a temporary probe and then deleted, so a second report had no way to check itself.

This record keeps the measurement. It describes the tool that takes it, the numbers from five live channels, and what the runs say about the runway behind the edge.

## The tool

    cargo run --release --bin stall-probe -- <channel> --seconds 150

- `--quality 720p60` picks a rendition. Without it the probe takes the channel's best, which is the `chunked` rendition on a 1080p source.
- `--start-index -1` starts the load on an older edge, which is how a change to the Live delay is compared before it ships.
- The pinned mpv comes from `SPECTATE_MPV`, or `tools/mpv/mpv.exe`.

It resolves the channel the way the app does, starts the real proxy, and plays the proxy's playlist with mpv under `--vo=null --ao=null`. It reads the player every 100 ms and polls the upstream media playlist once a second. A real run prints:

    stall-probe: summit1g 1080p60 at 8042 kbps, start index -1, 150 s, no video or audio
    segments: 2.000 s each, target 6 s, 14 in the window
    publish: 43 advances, mean 1.99 s, p95 2.10 s, max 2.12 s (1 poll gaps over 10 s skipped)
    gap to the playable end: p05 0.00 s, p50 1.17 s, p95 2.55 s (1396 samples after a 5 s warmup)
    buffer held: lowest 0.00 s, p50 2.94 s, p95 4.42 s
    waits: 1, 1.0 s in total, longest 1.0 s
      1.0 s at 9 s into the run, 0.0 s behind live
    verdict: failed: 1 waits, 1.0 s in total, longest 1.0 s, buffer floor 0.0 s

Notes on the numbers:

- The first five seconds of a run are ignored, because a load fills its buffer then and a low number from that stretch is the start of playback and not the edge.
- A poll that failed for more than ten seconds is not counted as a late segment.
- A wait needs a live distance to count, so a stop before the player reports a range is the load, not the edge.
- The lowest buffer is printed but the verdict reads the median. One dip to zero at a discontinuity is not a stop.

## Runs

All runs are 150 seconds through the normal proxy. The gap is `range end - time_pos` from the player, the buffer is the demuxer's own cache duration, and a wait is a stopped playhead for 300 ms or more while unpaused. An asterisk marks a run from the earlier build, which ignored 2 seconds instead of 5, so its buffer floor could only be the same or lower.

| channel | rendition | start | segment | publish mean (p95 / max) | gap p05 / p50 | buffer lowest / p50 | waits | verdict |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| summit1g | 1080p60 | -3 | 2.000 s | 1.98 s (2.09 / 2.17) | 1.73 / 3.22 s | 2.77 / 4.99 s | none | healthy |
| summit1g | 720p60 | -3 | 2.000 s | 1.97 s\* | 1.53 / 3.00 s | 1.64 / 4.80 s | none | healthy |
| summit1g | 1080p60 | -1 | 2.000 s | 1.99 s (2.10 / 2.12) | 0.00 / 1.17 s | 0.00 / 2.94 s | 1, 1.0 s at 9 s in, 0.0 s behind live | failed |
| pikabooirl | chunked (source) | -3 | 2.000 s | 2.03 s\* (2.12 / 3.09) | 2.00 / 3.48 s | 2.03 / 5.25 s | none | healthy |
| pikabooirl | 720p60 | -3 | 2.000 s | 2.04 s (2.11 / 3.11) | 0.65 / 2.25 s | 0.00 / 4.05 s | none | healthy |
| supertf | chunked (source) | -3 | 2.000 s | 2.00 s (2.10 / 3.08) | 1.77 / 3.15 s | 2.20 / 4.89 s | none | healthy |
| ironmouse | chunked (source) | -3 | 2.000 s | 2.01 s\* (2.10 / 2.13) | 0.65 / 2.03 s | 1.81 / 3.82 s | none | healthy |
| tfue | chunked (source) | -3 | 2.000 s | not usable (60 s poll gap) | 0.00 / 0.40 s | 0.00 / 2.07 s | 1, 1.7 s, in both runs\* | failed |

Two runs of `summit1g` at start index -3 gave a buffer floor of 2.84 s and 2.77 s with no wait. Two runs of `tfue` gave the same 1.7 s wait. One run of `summit1g` at -1, before the final build, waited 2.0 s; a second -1 run did not wait but kept a zero gap and a median buffer of 1.43 s; the third, on the final build, waited 1.0 s at 9 seconds into the run with the playhead exactly at the edge.

## What the runs say

**Every channel published 2.000 second segments.** Five channels, both the source and the 720p60 rendition where both were taken. None of them used 3 to 6 second segments, so this sample cannot say what a longer segment does to the runway. It does show that a Twitch live playlist advertises `#EXT-X-TARGETDURATION` 5 or 6 while it publishes 2 s segments, which is why advertising a 1 s target to the demuxer was a waste of time: the playlist already says 6, and the demuxer still reloads once per segment.

**The new start index holds.** At -3 no run waited, on four of the five channels, and the buffer never fell to zero for long: the lowest value was 2.2 to 2.8 s on three of them, 1.6 s at 720p, and 1.8 s on the fourth. The gap to the playable end stayed at 1.5 to 2.0 s at p05, so the playhead never reached the end of the range.

**The old start index still sits on the edge, and the tool names the stop.** Three runs at -1 on the same channel as the healthy -3 runs. Two of them stopped, once for 2.0 s and once for 1.0 s at 9 seconds into the run with 0.0 s behind live. The third did not stop, but its gap was 0.00 s at both p05 and p50 and its buffer lowest was 0.00 s: it played for two and a half minutes with nothing in hand. That is the difference the change made: a stop at -1 is a matter of the next segment arriving on time, and at -3 it is not.

**One channel emptied its buffer without a stop.** `pikabooirl` at 720p60 reported a lowest buffer of 0.00 s once and a median of 4.05 s, with no wait. A single sample at zero is a discontinuity or a reload, not a stall, and the verdict reads the median for that reason.

**`tfue` waited in both runs, 1.7 s each.** Its gap was 0 at p05 and its median buffer was 2.07 s, so the playhead sat at the edge for part of the run even at -3. The two runs were from the earlier build, which printed only the total, so this record cannot say where in the run it happened. The channel went offline before a third run on the final build.

## How to read a verdict

- `healthy`: no wait, and the median buffer was above 0.5 s.
- `thin`: no wait, but the median buffer was at or under 0.5 s. The next late segment is a stall.
- `failed`: at least one wait over 300 ms, with the count, the total, the longest and the lowest buffer.
- `no data`: the player reported no position, so the run says nothing.
- `unclear`: no wait, but the player reported no buffer at all.

## What this does not prove

- Sound and picture. Every run uses `--vo=null --ao=null`, so nothing shows and nothing plays. The audio gap a viewer hears is not measured here.
- A real session. The probe starts one stream with no window, no chat, no second pane and no ad handling in the app.
- Long runs. 150 seconds covers about 75 segments. A stop at the hour mark is not in this table.
- Other networks. Every run was on one machine and one connection, and the `tfue` wait may belong to that connection rather than the channel.
- Segment lengths other than 2 s. None were found, so the runway rule for a 4 or 6 second segment is unmeasured.
