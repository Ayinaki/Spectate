# DVR cache measurements, 2026-12-10

All runs use `kaicenat` at 1080p60 for five minutes on the debug build, with the
local proxy on. Each run is a fresh config and a fresh proxy. Working set and
private bytes are the Spectate process, not mpv. Fetches are cache misses during
live playback, before the seek. Seek reached is the distance from the live edge
to the earliest position mpv reached after an absolute seek to 1.

| Window | Cap | Peak cache | Entries | Working set | Private | Fetches | Evictions | Seek reached | Fetch failures |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Short 60 s | 64 MiB, 36 entries | 62.6 MiB (65,672,554 B) | 34 | 203.2 MiB (213,045,248 B) | 273.4 MiB (286,711,808 B) | 150 | 114 | 57.7 s | 0 |
| Normal 180 s | 192 MiB, 108 entries | 191.0 MiB (200,228,029 B) | 106 | 313.0 MiB (328,183,808 B) | 345.7 MiB (362,500,096 B) | 151 | 42 | 179.6 s | 0 |
| Long 300 s | 320 MiB, 180 entries | 270.4 MiB (283,523,325 B) | 147 | 396.3 MiB (415,576,064 B) | 420.4 MiB (440,803,328 B) | 149 | 0 | 299.6 s | 0 |

Short uses 110 MiB less working set and 72 MiB less private than Normal, and
193 MiB less working set and 147 MiB less private than Long. The cache saving is
not only a smaller reported number.

Short and Normal still evict. Their caps hold 34 and 106 bodies, which is 68 and
212 seconds at two seconds per body, more than their 60 and 180 second windows.
The evicted bodies are older than the window. Long holds 147 bodies, 294 seconds,
inside its 320 MiB cap, so it evicts nothing and the seek to 299.6 seconds does
not refetch an evicted body. The Short seek is 2.3 seconds short of 60 because
the first usable time-pos sample came after playback resumed and advanced.

## Why these caps

The live stream serves two second segments. Cache peaks measured 1.84 MiB per
body. A 60, 180, or 300 second window needs about 30, 90, or 150 bodies.

The first plan used 24, 64, and 96 MiB. A 24 MiB trial kept 13 bodies, 26 seconds,
and evicted 104 bodies in four minutes. It cannot hold a 60 second window. The
same arithmetic gives 66 seconds for 64 MiB and 100 seconds for 96 MiB, so those
caps also cannot hold 180 or 300 seconds. The shipped caps are 64, 192, and
320 MiB, with 36, 108, and 180 entry limits. They hold 68, 212, and 360 seconds,
which gives each window headroom and makes Long eviction free for the full run.

## Restart check

A live 180 second session was playing. A real mouse click on the Long card
produced this log sequence:

```
15:13:59.998156 spectate::ui: playback session starting channel=kaicenat variant=1080p60 ...
15:13:59.998644 spectate_proxy::server: local HLS proxy started window_seconds=300 index=0
15:13:59.998662 spectate::ui: local HLS proxy started channel=kaicenat variant=1080p60
15:14:02.999805 spectate_proxy::server: media playlist waited for the first segments waited_ms=2919 status=200 fatal=false
15:14:03.528369 spectate::ui: playback started channel="kaicenat" ... 1920x1080 ...
```

There is one proxy start for 300 seconds and one playback start after the click.
The log has one `playback started` for the initial 180 second session and one for
the new 300 second session. It has no `playback stopped` line on this path, no
fatal, and no second restart. The screenshot shows Long selected and the player
bar back on `-10s` once the new proxy is ready. It was taken before the measured
memory cost was added under each choice.

## Discarded run

The first 180 second run ended with a 160 second duration and the playhead 66
seconds behind live. The app log showed no playlist request for over four
seconds. That run is not in the table. The table uses the repeat run, which
stayed at the live edge and reached 180 seconds on the seek.

## Files

- `01-dvr-long-selected.png`: the settings sheet after the click, with Long selected.
