# Troubleshooting Spectate

## Playback shows a still picture or nothing and never starts

What you see: the video area stays on the app background and the status line says `Tuning <channel>...`. Or the video shows one frame from an earlier attempt and never moves. A failure line names the cause and offers one action: `Retry`, `Open in browser`, `Use the direct path`, or `Sign in again`. In fullscreen and windowed fill, that line sits on the bottom edge of the video.

What it means:

- The video is a separate window run by mpv. Until mpv loads its first frame there is nothing to show, so the app background stands in.
- A held still frame is the last picture mpv wrote before it stopped. The app keeps it so the video area does not blink while it reconnects.
- The app starts `tools\mpv\mpv.exe` beside `spectate.exe`. A missing or blocked player file gives `The video player did not start. Retry the stream.` The same line appears when no first frame arrives on a live stream within 15 seconds, or when the player exits at once. Only the log names the raw cause.
- `The stream did not start after several tries. Retry the stream.` means five live attempts in a row failed, or a VOD never loaded.
- `Could not show the video. Restart Spectate.` means the app could not create the video window.
- `Twitch marks this stream as mature. Open it on Twitch to watch.` means the age gate is in the way, and Spectate cannot pass it.

What to do:

1. Press `Retry` on the failure line.
2. If the line says `Could not show the video. Restart Spectate.`, close Spectate and start it again.
3. If the line offers `Open in browser`, use it to check that the channel is live on Twitch.
4. If the line says the network could not reach Twitch, wait for your connection and press `Retry`.
5. If the message names the player, reinstall Spectate, or add `tools\mpv` back to your copy.
6. Open Settings, Diagnostics, press `Open log folder`, and read the last lines. `could not start mpv` confirms the player file did not run.

## Playback stalls while the stream is still live, and the player looks frozen

What you see: the picture freezes on one frame, the sound stops, and the status line says `The player stopped.` with a wait such as `Retrying in 5s.` The numbers in Stats stop moving. A `DVR failed` chip can appear in the player bar.

What it means: the app watches mpv. When the playback position does not move for 10 seconds while the stream is not paused, or a command gets no answer within 2 seconds, the app treats the player as stopped and starts a reconnect. The frozen picture is deliberate: it is the last frame, held over the gap. Recovery is automatic and runs at 1, 2, 5, 10, and then 30 second steps. A stream that dies at once does not reset that ladder. Five failed starts stop the retry and leave the failure line up.

What to do:

1. Wait for `Reconnecting...`. The app starts it without help.
2. If the line offers `Retry`, press it to skip the remaining wait.
3. If the picture is behind live, press the `Live` control to return to the live edge. It reads `Live 12s` when it is behind.
4. If one channel freezes again and again, open Settings, Playback and turn `Hardware decode` off. The running player takes the change.
5. If that does not help, pick a lower quality from the channel bar.
6. Read the log for `the player stopped reporting; recovering` and for the `mpv log` lines just above it.

## Chat loads but emotes show as text

What you see: messages arrive, but words such as `KEKW` stay plain text. Some emotes in the same message show as pictures. Or every emote on the channel stays text.

What it means:

- The sets are loaded per channel, from 7TV, BTTV, and FFZ. An emote that is not in those sets cannot render, and stays text for good. Personal emotes from a BTTV account and emotes from another channel are the usual cases.
- While an image downloads, the emote name shows in small text in the emote's space. That is a placeholder, not a fault. A failed image download retries once at once, then waits five minutes.
- A failed set download shows nothing in the window. Only the log records it: `could not load 7TV channel emotes`, `could not load channel emotes` with the label `FFZ channel` or `BTTV channel`, or `could not load global emotes`.
- The 7TV channel set retries after 60 seconds. A failed BTTV or FFZ set waits until the channel is opened again.

What to do:

1. Wait a minute. The 7TV channel set retries on its own.
2. Click another channel in the sidebar, then click the original channel again. All three sets load again.
3. Open Settings, Diagnostics and press `Open log folder`.
4. Search the log for `could not load`. If those lines are there, the fault is at 7TV, BTTV, or FFZ, or in your connection.
5. If only one emote stays text while the rest show, it is probably not in the channel set, and it will not render.

## The followed channel list is empty, or the app asks for a sign-in again

What you see: the sidebar has no channels and says `Followed channels need the full login` and `This login cannot read your follows, so the list stays empty. Use a pairing code to grant access.`, with a `Use a pairing code` button. Or it says `No followed channels yet. Follow some on Twitch to see them here.` Or the app says `Twitch session expired. Log in again.` or `Twitch session expired. Paste a new session token.` A playback failure line can offer `Sign in again`.

What it means:

- The list has no local copy. It is fetched from Twitch at launch and refreshed, so an empty list means the fetch did not run or was refused.
- A pairing login always carries the `user:read:follows` scope. A session token pasted from a browser often does not, and then the list stays empty even though chat still works.
- A refresh token that Twitch rejects ends the login, and the app asks for a new sign-in. A network or server failure keeps the saved login and retries by itself.
- `Could not load your followed channels. Spectate retries on its own.` is a fetch failure, not a logout.

What to do:

1. Open Settings, Account.
2. Press `Log in with Twitch`, or `Use a pairing code` when the sidebar offers it.
3. Approve the code on twitch.tv/activate and return to Spectate.
4. If the login came from a pasted session token, press `Log out`, then log in again with a pairing code.
5. If the line says the app retries on its own, wait. Nothing else is needed.

## The local proxy is on and a channel fails with 502 or 503

What you see: the player bar shows `DVR failed`, the status line starts with `DVR off:`, and the failure line says `The ad-free path stopped. Use the direct stream to keep watching.` with a `Use the direct path` button. The numbers 502 and 503 appear in the log, as `proxy response not ok` with `status=502` or `status=503`, not in the window.

What it means: the local proxy is a small server on 127.0.0.1 that serves a splice of the live stream to the player, which gives the rewind window and the clean ad switch.

- `502` means the proxy could not fetch a piece of the stream from Twitch, or the start of the stream was shorter than the byte range Twitch named in the playlist.
- `503` means the proxy had nothing to serve yet. It waits about 9 seconds for the first segments, then answers so the player fails the load instead of hanging. Too many open proxy connections also produce a 503.
- A 502 on one segment does not stop the proxy. A fatal stop, such as `no clean stream during the ad break`, does, and the app falls back to the direct stream.

What to do:

1. Wait a few seconds. Playback moves to the direct stream on its own.
2. Press `Use the direct path` if the failure line offers it.
3. Press `Retry` if the picture does not come back.
4. Open Settings, Playback and turn `Local proxy` off if this happens at every ad break. Live playback restarts. You lose the rewind window and the clean ad switch.
5. Search the log for `local HLS proxy stopped; streaming directly`. A proxy that fails is tried again at the next ad break, up to three failed starts in a session.

## The split view says it cannot find another live channel

What you see: pressing `Split` leaves one pane and sets the status line to `No second live channel is available.` The button reads `Single` while a second pane is open.

What it means: the second pane opens on the first live followed channel that is not the one playing. It needs a login with followed channels, and at least one other followed channel live at that moment. The second pane is live only. A VOD never opens in it.

What to do:

1. Press `Split` again once another followed channel is live.
2. If the sidebar is empty, sign in first: Settings, Account, `Log in with Twitch`.
3. A channel marked `VODs` in the sidebar is offline and cannot fill the pane.
4. Press `Single` to close the second pane.

Two pane behaviours look like faults but are not. The second pane pauses when the primary stops and resumes after the primary shows its first picture again. A pause you set yourself stays. Volume, mute, and the transport keys act on the pane you last clicked.

## The app starts with no window

What you see: nothing appears, or the window is on a monitor you are not looking at. Spectate has no tray icon. Closing its window quits the app.

What it means:

- A second launch does not open a second window. It shows a box that says `Spectate is already running. Switch to the open window.` and exits. It does not raise the first window for you.
- If the window cannot be created, the app logs `could not open window` and quits. It does not keep running in the background.
- A saved window position is restored only when at least 160 by 60 pixels of it sit on a monitor you still have. Otherwise the window opens centred on the primary monitor.
- The launch splash covers the shell while the first follow refresh runs. A slow refresh keeps it up longer.

What to do:

1. Look at the taskbar and press Alt+Tab. The first window is usually there.
2. Close the extra copy if you see the `Spectate is already running.` box.
3. Press Win+Left or Win+Right to pull the window onto the screen you are using.
4. If no window appears at all, open `%APPDATA%\Spectate\spectate.log` and search for `could not open window`.
5. If that line is there, restart your PC and start Spectate again. If it repeats, keep the log.

## A setting changed but playback did not restart

What you see: you turn on `Local proxy`, or change `DVR window` or `Live delay`, and the picture, the `DVR off` chip, or the rewind range stay the same. Or an import finishes and the app still plays as before.

What it means:

- Three settings restart live playback themselves: `Local proxy`, `DVR window`, and `Live delay`. They do nothing to a VOD.
- `Hardware decode` applies to the player that is already running. It changes which chip decodes the video, so the picture usually looks the same. Turn it off only to test a freeze or a stutter.
- Quality picked from the channel bar reloads the player at once.
- Settings a running player owns wait for the next stream. The `Import settings` confirm names them, in a group that applies after the next stream.

What to do:

1. If a VOD is playing, open a live channel for the change to take effect.
2. Click the channel again in the sidebar, or type its name in the channel field and press Enter, to start a new live session.
3. Read the `Import settings` confirm again and check which fields it puts after the next stream.
4. Search the log for `could not change hardware decoding` if the switch did not take.

## Where the log file is, how big it grows, and what the lines mean

The log is `%APPDATA%\Spectate\spectate.log`. With `portable.txt` beside `spectate.exe` it is `config\spectate.log` in that folder instead. Settings, Diagnostics shows the full path in the `Log file` row, and `Open log folder` opens the folder that holds it.

At 4 MiB the file rotates to `spectate.log.1`, which the next rotation replaces. It uses at most about 8 MiB on disk. The `Log rotation` row in Diagnostics states this. The default level is `info`, which keeps starts, failures, and warnings.

Each line holds the time, the level, the module, and the message, then any fields:

```
2026-12-11T20:14:02.511134Z  INFO spectate::ui: playback started channel="tarik" width=Some(1920) height=Some(1080)
```

The lines worth reading:

- `spectate starting version=...`: the build that is running. Check this before you report anything.
- `playback started channel=...`: mpv loaded a first frame. Playback is healthy at this point.
- `the player stopped reporting; recovering`: mpv went quiet and the app started its reconnect. Warning level.
- `could not start mpv`: the player file did not run, or it exited at once.
- `local HLS proxy stopped; streaming directly`: the proxy stopped and the direct stream took over.
- `panic: ... at ...`: the app crashed. The next lines are the frames nearest the crash.

The log never holds playback tokens or login cookies. Settings, Diagnostics, `Copy diagnostics` copies the build, system, playback facts, and the last 20 log lines with secrets redacted.

## Where settings are stored, and what to do after a bad import

Settings are in `%APPDATA%\Spectate\settings.json`. Beside them:

- `settings.json.bak`: the copy written before an import, and where a file that will not parse is moved at launch.
- `settings.json.tmp`: a write in progress. Safe to delete while Spectate is closed.
- `auth.bin`: the login, sealed with Windows DPAPI. `Log out` deletes it.
- `emote-cache\`: 7TV emote images, capped at 256 MiB.

With `portable.txt` beside `spectate.exe`, all of these live in `config\` in that folder. Settings, Diagnostics shows the settings path in the `Settings file` row.

A bad import is safe. The app answers `Could not import <path>. The file is not valid Spectate settings.` and leaves the current settings untouched. A valid import asks first, lists the fields it replaces, and copies the current file to `settings.json.bak` before it writes. The success line says `Imported <path>. The previous settings are at <copy>.`

A settings file that will not parse at launch is moved aside and the app starts on defaults, with `settings unreadable; moved the file aside and starting with defaults` in the log. The login in `auth.bin` is not touched.

What to do after a bad import:

1. Check the message under the Account row. If it says the file is not valid, nothing changed and you can stop here.
2. Close Spectate.
3. Open `%APPDATA%\Spectate` with `Open log folder` from Diagnostics, or by hand.
4. Copy `settings.json.bak` over `settings.json`, and confirm the replace.
5. Start Spectate. The settings from before the import are back.
6. If there is no `.bak`, delete `settings.json`. Spectate starts on defaults and keeps your login.
