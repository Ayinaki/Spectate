# DVR cap guard and signed-out run

Date: 2026-12-10.
Branch: `test/dvr-cap-guard`.

## Cap guard test

`the_dvr_cache_cap_holds_every_window` checks all three choices against both the
byte cap and the entry cap.

The test uses 1,930,000 bytes for a two second body. The live 1080p60 stream on
`kaicenat` averaged 1.84 MiB per two second segment. The value is rounded up so
a cap cannot pass on a lucky sample.

Result: `cargo test -p spectate-proxy the_dvr_cache_cap_holds_every_window`
passed, 1 test, 0 failed.

## Settings row, signed out

The app ran from a fresh portable profile. The Twitch login was signed out.

`01-dvr-costs.png` shows the three choices:

- Short: about 60 s back, 213 MB in use, 64 MiB cache.
- Normal: about 180 s back, 328 MB in use, 192 MiB cache.
- Long: about 300 s back, 415 MB in use, 320 MiB cache.

## Click to restart

Live playback started with the 180 second window. A real mouse click on Long
started a new session with `window_seconds=300`. `02-long-restart.png` shows
Long selected and all three cost lines.

`restart.log` has the two session starts. The second starts the proxy at 300
seconds and reaches `playback started` about 3.5 seconds later. There is no
`playback stopped` line and no fatal line.
