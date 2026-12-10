# Two panes: bar follows focus, recovery, close, and a ten minute run

Build: `feature/dual-pane` after `79d2cf4`, debug build. Target directory on C:
because D: had 3.9 GB free.

## Run isolation

The binary was copied to `spectate-dual.exe`, so another test that runs
`taskkill /IM spectate.exe` cannot match it. It ran with
`SPECTATE_INSTANCE_SUFFIX=dual`, which takes a private mutex and a private
APPDATA folder, so another Spectate cannot block it. My clicks are posted with
`PostMessage` to my own window handle, so they reach only my window.

This did not stop global input from other lanes on the machine: during the work
a stray F12 put my window into fill mode twice, and a Settings sheet opened on
its own once. Both were undone and the affected tests were redone.

## Channel bar follows the focus

`03-muted.png`: the second pane has the focus, the chat header says `Pane 2`, and
the bar under the video reads KaiCenat, PARTNER, LIVE, the stream title, and
`15h 05m uptime`. Before the fix the same bar showed PGL's name, badges, and
uptime.

The bar reads the focused pane's own metadata and profile, which the second pane
now fetches when it starts. The profile answer also loads the avatar. Tags and
the title row follow too. Ad break and VOD labels stay with pane 1, which is the
only pane that has them.

## Close control

`02-closed.png`: one full width video after the close, the player bar reads
`Split`, the chat header drops the pane chip, and the channel field reads `pgl`.

The close was made by clicking the player bar's `Single` control, not a key.

- Window count before the click: 3 (main window, two 383x722 video windows).
- Window count after: 2 (main window, one 780x728 video window at full width).
- Log: `14:09:43 second pane closed channel=kaicenat`.
- Log: no `playback session starting channel=pgl` after 14:09:43, so the
  primary was not restarted. The last one is 14:02:28, at launch.

## Pane 2 recovery

The pane now uses the primary's ladder: a stop, a frozen player, and a load that
never reaches FileLoaded all go back on 1, 2, 5, 10, then 30 seconds. The ladder
resets on FileLoaded and survives a restart, so a pane that keeps failing backs
off. A failed resolve keeps the pane open and retries instead of closing it.

Not exercised live in this run: no pane 2 failure happened in the ten minutes.
The code path is covered by the log lines `second pane recovery attempt` and the
existing `RecoveryBackoff` tests.

## Ten minutes with one pane muted

`04-ten-minute.png` at the end: PGL playing in the left pane, KaiCenat playing
in the right pane with the focus and 0% volume, `Second pane` still running.

Sampled every 30 seconds from 14:11:14 to 14:21:15, 21 samples, `sample.csv`:

| measure | min | avg | max |
| --- | --- | --- | --- |
| app CPU, s per 30 s | 9.7 | 17.9 | 24.3 |
| both mpv, s per 30 s | 2.2 | 3.1 | 4.0 |
| app working set, MB | 105 | 116 | 126 |
| both mpv working set, MB | 527 | 610 | 625 |

The app used 60% of one core on average, the two players 10% of one core, so
about 70% of one core together, or 4.4% of the 16 threads on the Ryzen 7 7800X3D.
Peak was 28.3 s per 30 s, or 94% of one core. Memory was about 116 MB for the app
and 610 MB for both players, 726 MB in total.

Both players were alive at every sample (`mpv_count` is 2 in all 21 rows), and
the log has no stop, recovery, or close line between 14:11 and 14:21.

The run used the build from this branch except the last tweak, which hides the
`Live 16s` number while the second pane has the focus because that pane keeps no
live edge. That tweak removes a label and adds no per frame work.

## Still missing in pane 2

- No ad handling. KaiCenat's commercial break showed as a Twitch slate in the
  right pane while pane 1 kept its stream.
- No VOD playback, so the VODs button under a focused second pane still opens
  pane 1's archive.
- No adaptive quality and no quality memory beyond the pick it was started with.
- No proxy, so no DVR window and no ad free path.
- No sleep or network wake recovery, only the stop and load ladder.
