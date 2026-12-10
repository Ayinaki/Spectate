# Performance measurement

`measure.ps1` turns the README performance table into a command you can run
again. It launches Spectate on one live channel, waits for playback, throws
away the first 30 seconds, then samples for the time you ask for.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools/perf/measure.ps1 `
    -Channel xqc -Seconds 60 -Output perf-xqc.csv
```

Arguments:

- `-Channel`: a Twitch login, with or without a leading `#`.
- `-Seconds`: sample time after the 30 second warm-up.
- `-Output`: the CSV path. One row per sample.
- `-AppPath`: optional. Defaults to `target\release\spectate.exe`, then the
  installed copy, then `target\debug\spectate.exe` with a warning that debug
  numbers are not comparable.
- `-MpvPath`: optional. Defaults to `SPECTATE_MPV`, then `tools\mpv\mpv.exe`
  beside the app or the repo.

## What it records

Each sample has: process CPU time, CPU as percent of one core and of all cores,
working set, private bytes, summed GPU engine utilisation, dedicated GPU
memory, and a dropped frame column.

The GPU numbers come from the Windows performance counters `GPU Engine` and
`GPU Process Memory`, filtered to the Spectate process tree, so mpv is
included. GPU percent is engine use summed, the same measure the README uses,
not a share of the card. If a counter is missing, the script prints one warning
and leaves that column empty. It does not fail.

Dropped frames are not in the app's log; only the Stats panel shows them. The
column stays empty and the summary says so. The script reads a
`dropped_frames=` field if the log ever starts carrying one.

## What it prints

- The exact command, including the environment variables, and the app version.
- The sum shape of the README table, with median and min and max:

```
| CPU, percent of one core | 11.8 [11.7 - 14.0] |
| Memory, working set | 358 [357 - 364] MB |
```

The summary goes to the console and to `<output>.summary.txt`.

## What it changes, and puts back

The app has no channel command line option. It autoplays `settings.json`'s
`channel` when `SPECTATE_AUTOPLAY` is set. The script writes the requested
channel and a 1280x720 window into `settings.json`, then restores the original
file byte for byte after it stops the app. If the app is already running the
script refuses to start, because a second instance would exit on its own.

The window is placed at 1280x720 at the bottom of the secondary display, so a
run does not cover the primary monitor. The summary records the placed size.

Requirements: Windows PowerShell 5.1, a Spectate release build, and mpv in
`tools\mpv` or `SPECTATE_MPV`. No admin rights, no installs, no WizTree.

## A comparable run

Keep the channel, output size, and machine load the same between runs. The
README numbers use one live channel, a 1280x720 window, five minutes of samples
per run, and the median of three runs. A 60 second run is enough to check that
the script works; it is not enough to publish a number.
