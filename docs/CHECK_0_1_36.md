# Check, 0.1.36

Update on 15 December 2026: `12a9985` makes a Live press land on the Live delay margin (2, 4 or 8 seconds), and `ccc5f2f` adds the hold near the edge. Steps 1 to 3 still check the edge on current `main`, but the old one-segment settle from 0.1.34 no longer describes it.

Build: 0.1.36, from `main`. These are the live-only changes since 0.1.27 that no test can settle: the settle one segment deeper at the live edge (0.1.34), the fixed slot in the LIVE readout (0.1.33), and the two emote warm changes (0.1.35, 0.1.36). Run the steps in this order. Each one names what good looks like and what a fault looks like. The whole pass is about ten minutes.

Before you start:

- Use a busy channel, so chat moves and the edge is under load: xqc, kaicenat or jynxzi.
- Use the normal window, with sound on. The status line is hidden in fullscreen.
- The log is `%APPDATA%\Spectate\spectate.log`. With `portable.txt` next to the exe it is `config\spectate.log` there instead. The default level is `info`, so the lines below appear.
- Settings, Playback, "DECODE AND DELIVERY", "Live delay" has three values: `Small` (About 2 s), `Normal` (About 4 s) and `Large` (About 8 s). Changing it reloads the stream, so change it, wait for the picture, then read.

## 1. Small: no stop at the edge after a jump

1. Set Live delay to `Small`, About 2 s, and wait for the live picture.
2. Click the `Live` control once. This reloads or seeks to the Live delay margin.
3. Watch the picture for 30 seconds without touching anything. Then search the log for `playback waited on the demuxer end`.

Correct: the picture keeps running. A jump of about 2 seconds is right, and a hitch shorter than half a second is the player's own reload. The log has no wait line, or one under 0.4 seconds, which is not written at all.

Wrong: the picture freezes for about 2 seconds at a segment boundary, usually within the first ten seconds after the click, then carries on by itself. The log then has `playback waited on the demuxer end for 2.0 s, 0.0 s behind live` or a similar line under one second behind live. That is the stop 0.1.34 fixes: the playhead had no runway.

A wait line several seconds behind live is not this fault. It is the player catching up after a segment arrived late, and the picture usually holds.

## 2. Normal: the same, with 4 seconds of margin

1. Set Live delay to `Normal`, About 4 s, and wait for the live picture.
2. Click `Live` once, then watch for 30 seconds.
3. Search the log for the same wait line.

Correct: the picture keeps running, no wait line, or a line with the gap behind live at 2 seconds or more.

Wrong: the same 2 second freeze at the edge, with a wait line under 1 second behind live.

## 3. Large: 8 seconds of margin

1. Set Live delay to `Large`, About 8 s, and wait for the live picture.
2. Click `Live` once, then watch for 30 seconds.
3. Search the log for the same wait line.

Correct: the picture keeps running. This setting holds the most runway, so a stop here is the strongest sign that the margin and hold are not holding.

Wrong: a freeze of about 2 seconds, or the status line reading `Returning to live...` and a fresh tune.

Note: the delay setting is the only thing that differs across steps 1 to 3. If Small is clean and Large stops, the settle is not adding the segment the build claims. If all three stop, look at the channel before the build.

## 4. The LIVE readout does not move the buttons beside it

1. On a live stream at the edge, the readout at the end of the player bar reads `LIVE` with no number.
2. Click `-10s` twice. The readout reads `LIVE -10s`, then `LIVE -20s`, and the number grows.
3. Click `+10s` once, watch the number shrink, then click `Live` so the number clears.
4. Watch the `Sleep`, `Fullscreen` and `Fill` controls through all of that, and the right edge of the bar.

Correct: the number sits in its own 34 px slot. The three controls stay exactly where they are while the number appears, grows, shrinks and clears. The bar's right edge does not move.

Wrong: `Sleep`, `Fullscreen` or `Fill` shift left or right by a few pixels when the number appears or clears, or the readout jumps to a new place. A readout that changes width is the fault 0.1.33 fixed.

Log: nothing. This one is only your eyes, because a pixel shift writes no line.

## 5. The peek at the player bar controls

1. With the pointer away from the bar, wait about 3 seconds. The bar should leave.
2. Move the pointer about 200 px across the video and stop. Do not click.
3. Rest the pointer on one control for 5 seconds, then move it off the bar for 3 seconds.

Correct: the bar slides in on the first movement, stays while the pointer is on a control, and slides out about 2.5 seconds after the pointer stops on the video. The picture does not change size and is not cut off at the bottom.

Wrong: the bar needs a click, appears and disappears in a flicker, hides while the pointer is on it, or the video jumps when the bar leaves.

Note: the bar hides itself only when the video fills the window, in `Fill` or fullscreen. In the normal layout the bar stays. This step is the one to run after a window resize and after a quality switch, because those are the moments the bar's height is recomputed.

## 6. Emote images: repeats against first sight

1. Open a busy channel you already watched today, so the disk cache has its emotes.
2. Watch the chat for 2 minutes. Then open the picker with `:` and scroll it once.
3. Count the items in `%APPDATA%\Spectate\emote-cache` in Explorer, with the folder's status bar, before and after.

Correct: an emote you saw earlier in this session draws its image at once. An emote seen for the first time shows its name for the length of its download, then its image. Look at the same emote again 30 seconds later and it draws at once, with no name. The folder grew by well under a hundred files in those minutes.

Wrong: an emote you watched 30 seconds ago shows its name again, a name stays for several seconds on a repeat, or the same emote draws as a name on every message. That is a cache miss, not a slow download.

Numbers from this machine: the folder holds 1769 images, 94.4 MiB, and 135 were written in the last day. A repeat that shows a name again with no new file in the folder is the fault.

## 7. The failed playback line, forced on

There is no live failure to wait for. Force it: a debug build with `SPECTATE_FORCE_PLAYER_STOP` set starts the player and then retires it as if it had failed, so the failure line and the Retry button appear at once. A release build ignores the variable, so this cannot happen in an installed build.

1. From the repo, in PowerShell:

   ```powershell
   $env:SPECTATE_FORCE_PLAYER_STOP = "1"
   cargo run --bin spectate
   ```

2. Play any channel and watch the channel bar for five seconds, then read the log for `could not start mpv`.

Correct: the bar shows `The video player did not start. Retry the stream. Retrying in Ns.` with a `Retry` button, and the log has `could not start mpv error=could not start mpv: forced by SPECTATE_FORCE_PLAYER_STOP`, then `playback recovery attempt` with `delay_seconds`. Press `Retry`: the button reads `Trying...` and then the line comes back with another wait.

Wrong: no line appears, the line has no Retry button, the button does nothing when it says `Retry`, or the text is cut to a fragment.

Unforced version: cut the network for about a minute while live. The same line appears after the retry ladder, and the fullscreen row shows it along the bottom edge. The forced run is the quick check; the network cut is the one that proves the real path.

Status on 14 December: the forced run was made on this machine with the local fixture channel, and the log showed the forced line and `playback recovery attempt channel=fixture attempt=1 delay_seconds=1`. The text on screen comes from that same notice. The bar itself has not been read back on screen for this page.

## Two numbers this page cannot give

**Twitch's own channel emotes and your sub emotes.** Both are Helix reads and need your signed-in token. `%APPDATA%\Spectate\auth.bin` is sealed with Windows DPAPI for your account, so this page does not read your login and these two counts are unchecked here. They are the two small groups: the 7TV channel set is the one that runs to about a thousand names.

**What a real session draws.** From the log of a 13 minute run on a busy channel: 5900 chat rows, 3002 emote occurrences, and 2034 rows with at least one emote in them. That is about 230 emote occurrences a minute, and about 460 rows a minute. The closest live check is step 6: the folder count before and after.

## Left out on purpose

- The four changes here are the ones with no test that can prove them. The 0.1.31 chat trim count and the tool measurements have their own numbers and are not repeated.
- A stop under half a second writes no log line by design, so step 1 to 3 cannot judge a hitch that small. Your eyes are the only record.
