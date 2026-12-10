# Two panes, one window: live check

Build: `feature/dual-pane` on base `871f4a4`. Debug binary from
`CARGO_TARGET_DIR=/c/tmp/spectate-dual-target` because D: had 5.9 GB free.

Run:

```
SPECTATE_SPLIT=1 SPECTATE_SECOND_CHANNEL=kaicenat spectate.exe --channel pgl
```

Two live channels: PGL (primary pane) and kaicenat (second pane). Both panes play
at once. Pane 2 streams the direct playlist, so the proxy and the DVR stay with
pane 1 and nothing fights over the proxy port. One process, so the single
instance lock is untouched.

## Screenshots

- `01-two-panes.png`: split view, pane 2 focused, pane 2 muted. Left pane PGL,
  right pane kaicenat. Chat header shows `Pane 2`. Channel bar pill reads
  `480p30`, the quality pane 2 last picked.
- `02-pane2-quality-drawer.png`: drawer open while pane 2 has the focus. The
  chips are pane 2's own list (`1080p60`, `720p60`, `480p30` selected, `360p30`,
  `160p30`, `Audio`), with no Best available row because pane 2 has no adaptive
  quality.
- `03-pane2-unmuted.png` / `04-pane2-muted.png`: the player bar mute control on
  the focused pane. 100% then 0%, pane 1 keeps its own volume.
- `05-pane1-quality.png`: pane 1 switched to 480p30 from its own drawer, the
  second pane untouched.
- `06-pane2-quality.png`: pane 2 switched to 480p30 through its drawer.

## Log lines

```
13:01:13 second pane opening channel=kaicenat
13:01:14 second pane session starting channel=kaicenat variant=1080p60 video=262488 pane=2
13:01:14 second pane playing channel=kaicenat pane=2
13:01:42 pane focused pane="1" channel=pgl
13:01:44 pane focused pane="2" channel=kaicenat
12:55:36 playback started channel="pgl" width=Some(640) height=Some(360) fps=Some(29.97)
13:03:33 second pane switching quality channel=kaicenat variant=480p30 pane=2
13:03:34 second pane playing channel=kaicenat pane=2
12:46:37 second pane closed channel=xqc
```

The quality switch on pane 1 restarts only the primary player, and the quality
switch on pane 2 restarts only the second player. The `pane focused` lines come
from clicks on each video surface, and each click moves the chat to that pane.

## Not captured

The close control on a clean run. Two later attempts clicked the neighbouring
`Fill` control instead of `Single`, and both runs were then killed from outside
this session (another Spectate build on the same machine runs
`taskkill /IM spectate.exe`), which ended the log before the click landed. What
the log does show is the close path itself: `second pane closed channel=xqc`
after a failed resolve destroys the pane and the primary keeps playing.

## Known gaps in pane 2

- No ad switching and no adaptive quality. Pane 2 stays on the rendition picked
  for it.
- No VOD playback, no proxy, no DVR, no sleep/wake recovery.
- It resolves again every 10 s after a stop, so a dead pane comes back on a
  fresh live edge.
- The channel bar under the video still describes pane 1 (name, badges, uptime).
  Pane 2's channel shows in the channel field and in the chat header.
