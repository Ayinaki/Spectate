# One proxy per pane

Branch `feat/dual-pane-proxy` on `origin/main` at `834b457`, debug build with
`SPECTATE_HLS_PROXY=1`. Target directory on C: because D: had 1.4 GB free.

## What changed

- The second pane starts its own `Proxy` with the settings both panes share,
  including the DVR window setting. Each proxy binds its own loopback port. Log
  lines carry `pane=1` or `pane=2` and the port, so the two are told apart.
- A quality change in the second pane starts a new proxy for the new rendition,
  and a channel change does the same. A proxy that gives up leaves that pane on
  the rendition it resolved, the way the primary pane falls back.
- Closing the split stops the second pane's proxy and logs it. The first pane's
  proxy is a separate instance and keeps running.
- Each pane measures its own live edge through its own proxy, so the `Live Ns`
  label and the `-10s` step come back for pane 2 and follow the focused pane.
  A pane whose proxy is down shows the label with no number.

## Break in each pane, seek, close

Fixture: `spectate-fixture` with `SPECTATE_FIXTURE_MODE=adbreak` on
`127.0.0.1:9111`. It serves one break, from ten to twenty seconds after the
fixture starts, so the app starts right after the fixture.

Both proxies start and take different ports:

```
15:21:40 local HLS proxy started channel=fixture port=Some(13860) pane=1
15:21:40 local HLS proxy started channel=fixture port=Some(13865) pane=2
```

Both proxies detect the break on their own, and the app logs the second pane's
state:

```
15:24:48 spectate_proxy::server: ad break detected; opening fresh sessions
15:24:48 spectate_proxy::server: ad break detected; opening fresh sessions
15:24:48 spectate::ui: second pane proxy break channel=fixture in_break=true pane=2
15:24:50 spectate::ui: stepped back in the DVR window pane="2" behind_seconds=10.0
15:24:55 spectate::ui: second pane proxy closed channel=fixture port=Some(3472) pane=2
15:24:55 spectate::ui: second pane closed channel=fixture
15:24:58 spectate_proxy::server: ad break over
```

Screenshots:

- `01-break-both.png`: both panes playing the clean fixture stream during the
  break, both at 00:00:09. Pane 2 has the focus and its `-10s` control. The
  break itself is in the log lines above; the status line sits at the window's
  bottom edge and is cut off in the capture.
- `02-pane2-seek.png`: after the step back. Pane 1 is at 00:00:11, pane 2 is at
  00:00:02 with `Live 12s`. Pane 1 kept playing.
- `03-closed.png`: after the close. One full width video, `Split` in the player
  bar, no pane chip in the chat header. The first pane's proxy logged the break
  ending three seconds later, so it was still running.
- `04-primary-seek.png` and `05-pane1-restart.png`: the reverse direction. Pane 1
  takes a `-10s` step (`stepped back in the DVR window pane="1"`) and pane 2
  keeps playing through it at its own edge.

The fixture reuses twelve segments and their timestamps restart every 24
seconds, so at each break end both players lose their audio timestamps and the
freeze probe recovers both panes, one after the other. That is the fixture, not
the app: the first pane recovers the same way on its own.

## Ten minutes, two live panes, pane 2 muted

KaiCenat in the first pane, summit1g in the second, both at 1080p60, each with
its own proxy:

```
15:27:30 local HLS proxy started channel=kaicenat variant=1080p60 port=Some(1643) pane=1
15:27:30 local HLS proxy started channel=summit1g variant=1080p60 port=Some(1650) pane=2
```

Sampled every 30 seconds from 15:27:54 to 15:37:54, 21 samples, `sample-live.csv`:

| measure | min | avg | max |
| --- | --- | --- | --- |
| app CPU, s per 30 s | 1.5 | 13.7 | 21.7 |
| both mpv, s per 30 s | 2.4 | 3.1 | 3.9 |
| app working set, MB | 144 | 235 | 246 |
| both mpv working set, MB | 385 | 562 | 595 |

The app used 46% of one core on average, both players 10%, about 56% together,
or 3.5% of the 16 threads on the Ryzen 7 7800X3D. The app working set climbs
from 144 MB to 246 MB in the first minutes and then stays between 238 and 246.
Both players were alive at every sample, and the log has no stop, recovery, or
proxy failure between launch and 15:37:54.

`07-live-muted.png` and `08-live-end.png` are the start and the end of that run.

## Still missing in pane 2

- No adaptive quality, so the pane stays on the rendition it was started with.
- No VOD.
- No per-pane proxy statistics or status row; the Stats panel still shows the
  first pane's numbers.
- A pane's proxy restarts with the pane, so a backoff retry pays a fresh
  resolve and a fresh proxy start.
