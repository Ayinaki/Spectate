# Hand check, 0.1.19

Build: release 0.1.19, commit `70386f6`. Every check below was shipped in that build and has not been tried in the running app.

Log: `%APPDATA%\Spectate\spectate.log`. With `portable.txt` next to the exe it is `config\spectate.log` there instead. The default level is `info`, so `warn` and `info` lines appear and `debug` lines need `RUST_LOG=debug`. The file caps at 4 MiB and keeps the previous run as `spectate.log.1`.

The status line and the failure line in the channel bar are hidden in fullscreen, so run every check that reads a status line in the normal window. The live step buttons, the rail seek and the rail handle need "Local proxy" on: Settings, "Playback", "DECODE AND DELIVERY", "Local proxy". Without it the bar has no live step buttons and mpv gets no seek range.

## 1. Seek while live, and the quality switch while rewound

Seek while live:

1. Play a live channel with "Local proxy" on and wait until the player bar shows `-10s` and `+10s`. Before that it shows `DVR`, which does the same thing.
2. Point at the video so the bar is on screen, then click the seek rail along the top of the bar, about a third of the way from its left end.
3. Read the channel bar and the two labels on the right of the bar.

Correct: the picture jumps back, the status line reads `Playing behind live.`, the Live control changes from `Live` to `Live Ns` with the measured gap, and the right-hand label changes from `LIVE` to `LIVE -Ns`.

Wrong: the status reads `Could not seek in the DVR window.`, or the Live control still reads `Live` while the picture is behind the newest part.

Log: no line for a rail seek that works. A failed seek logs `could not seek inside the live window` at `warn`. The gap number is the evidence, and only your eyes can call the picture right.

Quality switch while rewound:

1. Step back with `-10s` four or five times, until the Live control reads `Live 40s` or more.
2. Click the quality control, whose label is the playing rendition (`1080p60`, `720p`, `Source`, `Audio`), or `Quality` when none is known.
3. Pick a lower rendition from the drawer that starts with `Best available`, and press Enter or click it.
4. Wait for the picture to come back.

Correct: the picture returns at about the same point behind the edge, not at the edge, the status line reads `Playing behind live.`, and the log has `quality switch restored the rewind` with `behind_seconds` and `target`.

Wrong: the picture returns at the live edge with the Live control at `Live` and no rewind, or the status reads `Could not keep the rewind after the quality switch.`

Log: `quality switch restored the rewind` with `behind_seconds`, `target` and `clamped` separates the two. A gap older than the new window is correct behaviour: the status then reads `The new quality cannot rewind this far. Started at the oldest point it has.` and the same log line has `clamped=true`. A player that reports no window at all logs `quality switch kept no window to seek inside` and stays at the edge.

## 2. The +10s button and the other step buttons

1. On live with the proxy seekable, click `-10s` once. Then click `+10s` once.
2. Click `-10s` until the button stops moving the picture.
3. Click `+10s` until the picture is back at the edge.
4. Open a VOD and click `-10`, then `+10`. Then press Left, Right, Shift+Left and Shift+Right.
5. Back on live, press Tab until a step button has focus, then press Enter, then Space on the same button.

Correct: each live press moves about 10 seconds, the status line reads `Playing behind live.`, and the gap on the Live control changes by about 10; the oldest point gives `This is the oldest point you can rewind to.`; a forward press that reaches the edge gives `Back at the live edge.` and the control reads `Live`.

Wrong: a press does nothing, the gap changes by much more or less than 10 seconds, a forward press leaves a gap behind, or Left and Right move a live stream.

Log: `stepped back in the DVR window` with `behind_seconds` fires only on the fallback path where mpv reports no range, so a measured step back logs nothing. `could not step back in the proxy window` at `warn` means the step failed. Enter and Space act only on the focused control, so a press that does nothing with focus elsewhere is correct.

Note: Left and Right are VOD only by design. The shortcuts panel says exactly `Seek 10 seconds back or forward, on a VOD`, and Shift makes that 60 seconds. A live stream that ignores them is correct.

## 3. A long live pause, then pressing Live again

1. Set Settings, "Playback", "DECODE AND DELIVERY", "Live delay" to `Large`, sublabel `About 8 s`, and wait for the live picture to come back.
2. Pause with Space or with the pause button, and leave it paused for about 20 seconds.
3. Read the Live control: it reads `Live` while paused, because the delay number is hidden.
4. Click the Live control. Then press play.
5. If you want the long case too, pause again for longer than the DVR window (`Short` is 60 seconds) and watch what the app does on its own.

Correct: the paused frame moves forward toward the edge, the status line reads `Back at the live edge.`, playback stays paused, and after play the Live control reads `Live` while the picture sits about the chosen margin behind the newest part.

Wrong: the click does nothing, the stream reloads (status `Returning to live...` and a fresh tune), or sound returns on the click while the pause button still shows paused.

Log: no line for a jump that works. `could not seek to the live edge; reloading` at `warn` means the app gave up on the seek and reloaded. Nothing in the code says whether the click should also resume playback, so only your eyes can settle that part.

A pause that outlasts the DVR window ends by itself: the status reads `Paused past the DVR window. Back at the live edge.` and the log has `the paused window passed; returning to the live edge`. That is the designed end of a long pause, not a lost pause.

## 4. An ad break with the proxy on: the retry should keep the pause

With "Local proxy" on and the proxy running, the proxy takes the break itself and the app's retry does not run. The retry runs when the stream is direct and "Local proxy" is still on, which happens after a proxy stop. Both parts are below.

Proxy running, break arrives while paused:

1. Play a live channel with "Local proxy" on and wait until the bar shows `-10s` and `+10s`.
2. Pause, then wait for an ad break. Watch the picture and the pause button through it.
3. Keep the app open until the break ends.

Correct: the same paused frame stays on screen, the pause button still shows paused, the app does not reload, and the log has `ad break detected; opening fresh sessions` and later `ad break over`.

Wrong: the picture restarts or moves, sound returns, or the bar shows play while you never pressed play.

Log: `ad break detected; opening fresh sessions` and `ad break over` are the proxy's own lines. No log line records the kept pause, so the frame and the pause button are the evidence.

Retry path, pause kept across the reload:

1. Keep "Local proxy" on and let the proxy stop, or press `Use the direct path` when the failure line offers it (text `The ad-free path stopped. Use the direct stream to keep watching.`).
2. Confirm playback is now direct: the bar has no `-10s` and `+10s`.
3. Pause, and wait for the next ad break.
4. Watch the picture, the pause button and the status line through the reload.

Correct: the log has `local HLS proxy retried during an ad break` and `local HLS proxy started`, and playback comes back paused on the same frame.

Wrong: playback comes back playing, or the retried proxy plays from the live edge with sound while the bar shows pause.

Log: `local HLS proxy retried during an ad break` marks the retry. `local HLS proxy failed; streaming directly` with the bar note `The local proxy did not start ({err}); streaming directly.` means the retry did not get a proxy. A break is not on a timer you can set, so this part may need a long wait.

## 5. A reply quote in chat

1. Open a busy channel and wait for a message that answers another one.
2. Look at the line directly above that message row, and at the row underneath it.

Correct: one dim, slightly smaller line above the message, in the form `Name: parent text`, the parent text cut at 80 characters and ending `...`, and the message itself below it with its own name and colour.

Wrong: the line sits under the message, it shows on messages that are not replies, it shows the parent's emote as an image, or it wraps to a second line.

Log: none for a reply quote. Only your eyes can settle it. A VOD replay row and your own local echo never carry a quote, so a missing line there is correct.

## 6. The chat error row

1. Signed in, play a channel and wait for the header label to read `Chat offline`.
2. Type a message in the composer and press Enter.
3. Watch the strip just above the composer, and the composer itself, for about 12 seconds.

Correct: a muted small row above the composer with the whole text `Message not sent. Chat is offline and reconnecting.`, at most two lines, gone after about 12 seconds, with the composer where it was.

Wrong: no row appears, the whole text is not readable, the composer is pushed down, or the row stays on screen.

Log: `chat disconnected` is `debug`, so it is absent at the default level, and a failed send logs nothing at all. The row is the only evidence for this case.

Two other statuses open the same row: a Twitch refusal sets `Twitch: <reason>` (send twice quickly in a slow-mode room), and a dropped socket with a queued send sets `1 message not sent. Reconnecting now.` Those write no log line either.

Note: `Chat disconnected. Reconnecting now.` and `Chat did not connect. Retrying in 5s.` do not open the row, by code. `CHANGELOG.md` says a failed connect "shows its whole text", so the failed connect is the one case where the changelog and the code disagree. Note what you see rather than guessing.

## 7. The failure line in fullscreen

1. Play a live channel, then press F11 (the shortcuts panel calls it `Borderless fullscreen`), or click `Fullscreen` on the bar.
2. Move the pointer away and wait for the bar to fade, about 2.5 seconds.
3. Cut the network for about a minute, then restore it.
4. Read the bottom edge of the video while the retries run, and again when they stop.

Correct: a line along the bottom edge in a bar of its own, which does not fade with the player bar: the cause, then ` Retrying in Ns.` while a retry waits, and a `Retry` button; while a retry runs the button reads `Trying...` and does nothing.

Wrong: the line only appears once the bar fades in, the line fades out with the bar, the button does nothing when it says `Retry`, or the text is cut to a fragment.

Log: `the player stopped reporting; recovering` and `live stream ended; reconnecting` with `attempt` show the retries, and `live stream did not come back; stopping the reconnect` comes before the final line `The stream did not start after several tries. Retry the stream.` No log line says whether the row itself was drawn.

The row shows only when the channel bar is off screen. In the normal window the same text and the same action sit in the channel bar, so compare the two.

## 8. The rail handle: it should not jump backward as stream parts arrive

1. Play live with "Local proxy" on and stay at the edge, where the Live control is muted `Live`.
2. Point at the bar so it stays on screen and keep the pointer still.
3. Watch the handle on the seek rail for 30 seconds, and the gap on the Live control at the same time.

Correct: the handle stays near the right end and moves right in small steps, or holds still, and never jumps left.

Wrong: the handle jumps left in a step every few seconds, or jumps to the far left when a segment lands.

Log: no log line covers the handle. If it jumps, read the Live control at that moment: a gap that jumps at the same time means the reported timeline moved, not the drawing.

A paused or rewound stream moves the handle slowly left by design, because the reported window grows while the playhead stands still. Judge this check at the edge.

## Left out because the code does not describe the result

- The second pane's quality switch while rewound: `apply_second_quality` reloads the pane at its own edge, and nothing says what that pane should show.
- Whether a click on Live while paused should also resume playback: `jump_to_live` only seeks.
- Whether a rail click on live while paused should keep the pause: the seek never touches the pause, but no comment or test states the intended result.
- What the paused proxy break should look like beyond the splice: the pause is held only by the player never being reloaded, and no line names it.
- A failed chat connect and a plain disconnect: this is the gap in the section below.

## Known gap: a failed chat connect opens no row

`CHANGELOG.md` says a refused send, a failed connect, a Twitch refusal or a dropped connection "shows its whole text on two lines for 12 seconds" above the composer, and `docs/PLAN.md` describes the same row. The code does it for two of the four: a refused or dropped send, whose status contains `not sent`, and a Twitch refusal, whose status starts with `Twitch: `.

A failed connect and a plain disconnect never open the row. `chat_notice::is_fault` looks for the prefixes `Chat unavailable: `, `Twitch: ` and `Reconnecting: `, or for the phrase `not sent`. The shell writes `Chat did not connect. Retrying in {}s.` and `Chat disconnected. Reconnecting now.`, and neither string matches a prefix.

The connect failure used to read `Chat unavailable: {err}. Retrying in {}s.`, and that string was replaced by `Chat did not connect. Retrying in {}s.` two days before the classifier was written. The classifier kept the old prefix, so two of its three prefixes point at text nothing produces. Its own doc comment names a refused connect as one of the causes the row is for.

That makes this a code gap, not a wording error: the changelog and the plan describe the intended row, and `is_fault` misses the strings the shell sets. No code changed here. Until it does, both statuses stay in the header's 70 px label, where they are cut to a fragment, and the row above the composer stays down.
