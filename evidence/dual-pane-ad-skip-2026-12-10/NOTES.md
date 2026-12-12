# The break reaches both panes and neither player fetches an ad

Branch `feat/dual-pane-ads` on `origin/main` at `90df0c9`, debug build with
`SPECTATE_HLS_PROXY=1`, target directory on C: as `C:/tmp/ads-target`.

## Why the earlier run showed the splice without proof of the skip

The earlier round logged `ad break detected` and then `clean playback spliced`
and stopped there. Those two lines are the whole break path, in that order: the
proxy notices that the normal window ends in ad segments, opens clean sessions,
and splices the clean list when the first one answers. The second line is not a
sign that the break was missed, and it replaced nothing.

Two things were missing, and one of them was timing:

- The adbreak fixture serves one break, from tick 5 to tick 9 of its own clock,
  which is 10 to 20 seconds after the fixture process starts. A run that starts
  the app after that window sees content only, and a run that starts the app
  inside the window sees ads on its first poll. The earlier run started the app
  before the break and then a second fixture came up under the running app, so
  the break arrived on a proxy that had been playing content for minutes. The
  pane's resolve and the splice path did not differ between the panes: both
  proxies run the same code on their own port.
- Nothing counted the ad segments that were in the window, and the fixture did
  not say what it was asked for. A skip with no counter is a claim, not a
  measurement.

This round adds both: the proxy counts and logs the ad segments it drops from
the normal window, and the fixture logs every request it serves.

## Both panes, started inside the break

Fixture `SPECTATE_FIXTURE_MODE=adbreak` on `127.0.0.1:9315`, app started 15
seconds after it so the first poll lands in the ad window, `SPECTATE_SPLIT=1`.

```
16:53:11 local HLS proxy started channel=fixture port=Some(10885) pane=1
16:53:11 local HLS proxy started channel=fixture port=Some(10890) pane=2
16:53:12 ad segments dropped from the normal window ads=2 total=2
16:53:12 ad break detected; opening fresh sessions ads=2 window_segments=2
16:53:12 ad segments dropped from the normal window ads=2 total=2
16:53:12 ad break detected; opening fresh sessions ads=2 window_segments=2
16:53:13 ad segments dropped from the normal window ads=1 total=3
16:53:14 clean playback spliced ms=2000
16:53:14 ad segments dropped from the normal window ads=1 total=3
16:53:14 clean playback spliced ms=2000
16:53:15 ad segments dropped from the normal window ads=1 total=4
16:53:16 ad break over
16:53:17 ad break over
```

Both proxies see a window that holds two segments and both of them are ads, both
splice, and both end the break. Pane 1 drops four ad segments and pane 2 drops
three, because pane 2's proxy starts 270 ms later and one ad tick had already
passed the sequence it observed.

The fixture served 33 requests and not one of them names an ad segment:

```
requests=33 ad_requests=0
```

`01-break-both.png` is both panes playing after the splice. `02-stats-both.png`
is the Stats panel with both panes live, and its two blocks show the two ports
from the log, `Proxy 1 port 10885`, `Proxy 2 port 10890`, with `Ads dropped 4` and
`Ads dropped 3`.

## Pane 1 alone, same conditions

Fixture on `127.0.0.1:9316`, app started 15 seconds after it, no split:

```
16:54:01 local HLS proxy started channel=fixture port=Some(11014) pane=1
16:54:02 ad segments dropped from the normal window ads=2 total=2
16:54:02 ad break detected; opening fresh sessions ads=2 window_segments=2
16:54:03 ad segments dropped from the normal window ads=1 total=3
16:54:04 clean playback spliced ms=2000
16:54:05 ad segments dropped from the normal window ads=1 total=4
16:54:07 ad break over
```

```
requests=18 ad_requests=0
```

The single pane drops the same four ad segments, with the same detection line
and the same splice. `03-single-break.png` and `04-stats-single.png` show it,
and the Stats panel has one block because there is one pane.

## What the change adds

- `Splicer::observe` returns how many ad segments it moved the cursor over, and
  the proxy adds them to `ProxyStatus::ads_skipped` and `ProxyMetrics`
  (`ads_skipped`, plus `cache_entries`, `cache_bytes`, and `evictions` for the
  panel).
- The proxy logs `ad segments dropped from the normal window` with `ads` and the
  running `total`, and `ad break detected` now carries `ads` and
  `window_segments`.
- `crates/proxy/tests/ad_skip.rs` drives a fake upstream whose normal playlist
  ends in four ad segments and records every URL it is asked for. It fails
  unless the break is detected, at least four ad segments are counted, no
  upstream URL and no rendered playlist contains an ad segment, and the body
  the client gets is the clean session's.
- The fixture prints `fixture request <method> <path> <status>` for every
  request, so a run can assert zero ad fetches from outside the proxy.
- The Stats panel shows one block per pane: `Proxy 1 port N`, then Edge,
  Entries, Cache, Fetches, Evictions, and Ads dropped, and the same for
  `Proxy 2` when a split is open.

## What stays unverified

- The run is the adbreak fixture, not Twitch. It shows the counted skip on the
  fixture timeline; a live break still relies on the earlier live evidence for
  the same log line, without the new counter.
- Pane 2 has no adaptive quality, so its proxy is not restarted by a rendition
  change in this run.
- The fixture loops its twelve segments every 24 seconds, so both players lose
  audio timestamps after the break end and recover. That is the fixture.
