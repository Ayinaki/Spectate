# Spectate

<img src="assets/LOGO@2x.png" alt="Spectate" width="96">

Spectate is a Windows app that plays a live Twitch channel in its own window, with chat beside it. Video runs through mpv and chat arrives over Twitch's IRC socket, so a stream opens without a browser, without a web view, and without the rest of the Twitch site.

## Screenshots

<img src="docs/images/spectate-home.png" alt="Spectate's home view with the chat column open" width="100%">

*The home view: channel search, the chat column, and the account row.*

<img src="docs/images/spectate-streamer.png" alt="Spectate watching Jynxzi with the chat column open" width="100%">

*Watching a streamer: the live video, the chat column, the followed-channel sidebar, and the channel bar.*

## Download and install

Spectate is a Windows x86_64 build and needs Windows 10 or newer. Get it from the [releases page](https://github.com/Ayinaki/Spectate/releases/latest).

1. Download `Spectate-Setup-0.1.17.exe`.
2. Check it against `Spectate-Setup-0.1.17.exe.sha256` from the same release. In a Command Prompt in the download folder, run `certutil -hashfile Spectate-Setup-0.1.17.exe SHA256` and compare the two lines.
3. Run the installer.

The installer is per user and asks for no administrator rights. It installs to `%LOCALAPPDATA%\Programs\Spectate`, includes mpv, and offers a desktop shortcut that is off by default. Remove the app from Windows Settings, Apps, Installed apps.

There is also a portable copy: `spectate-v0.1.17-windows-x86_64.zip`. Unpack it and run `spectate.exe`; the folder holds a `portable.txt`, which keeps settings, logs, and history in `config` there instead of `%APPDATA%`.

Release builds check the latest release on launch and show an update button in the top bar when a newer installer exists. The installer downloads over HTTPS, is checked against the release SHA-256, and runs after playback stops.

The build is unsigned, so Windows may show a SmartScreen warning.

## What it does

### Watch a channel

Type a login into the top bar and press Enter; a pasted Twitch URL or a `#` channel is reduced to the login. Channel search opens a dropdown under the field and stays above the video: Up and Down move, Enter watches the selected channel, Esc closes it.

Turn on Reopen the last channel and Spectate opens the channel you watched last when it starts, when that channel is live. A channel that has gone offline is named in the status line; one that no longer exists is dropped, once.

The window remembers its size, place, and maximized state, on the monitor it was mostly on. A saved place that no longer matches a monitor, after unplugging one for example, opens the window centred on the primary monitor. The window stays hidden until the first frame is painted, so you see the splash rather than an empty window.

Playback recovers on its own after sleep or a network drop.

### Pick a quality

The channel bar has a quality control once a channel resolves. Auto picks a rendition; a fixed choice stays on that rendition until you change it. A VOD quality switch keeps its playhead and stays paused if it was paused.

Audio only is a rendition in that menu. Picking it hides the video window; picking a video rendition brings the window back.

Spectate remembers the quality you last picked on a channel and starts there next time, unless you turn Remember channel quality off in settings. If a rendition drops frames for several seconds, Spectate steps down one rendition and names the step in Stats.

Stats (S) shows resolution, codec, bitrate, buffer, dropped frames, and the delay behind live.

2K (1440p) renditions appear when the streamer offers them and you are signed in with a Twitch session token. Twitch does not list 2K to anonymous players.

### Watch two channels at once

P or the player bar's Split button opens a second pane on the right half. The panes split the video area evenly with a fixed divider, so the focused pane never grows at the other's cost. Click a pane to focus it: the accent frame, the quality control, the volume slider, the transport keys, and the chat column all follow that pane.

Each pane keeps its own channel, quality, volume, and mute, saved per channel the same way the single view saves them. Type a login or pick a followed channel while the second pane has the focus and that pane changes channel. The channel bar under the video follows the focus too, with that pane's name, badges, title, and uptime. Each pane runs its own local HLS proxy on its own loopback port, so an ad break in either pane is spliced the same way and the DVR window setting applies to both. Closing the split stops the second pane's proxy and leaves the first pane's running. Each pane measures its own live edge, so the Live label and the DVR steps follow the focused pane. The second pane still has no adaptive quality and no VOD. A pane that stops, freezes, or never starts goes back on the same retry ladder as the first pane: one, two, five, ten, then thirty seconds. Go live restarts it when it has the focus.

### Read and send chat

Chat shows badges, colours, native Twitch emotes, and the 7TV, FFZ, and BTTV channel and global sets. Rest on a 7TV emote and a card opens with the emote's image, name, and uploader. Native Twitch emotes have no card. Click a name in a chat row to open a person card with Open channel, Copy name, Reply, and Hide @login.

The list keeps the newest 200 messages. Scroll up and the follow pauses behind a pill that counts the new messages; scroll back down or press the return button to follow again.

Right-click a message to copy the message or the username. A link in a message opens in your browser when you click it. Your own messages carry the same stripe as a highlighted row, and a line that names your login in full draws it in the accent colour.

Chat replay on a VOD is read-only and off by default.

Sending needs a login with both chat scopes. Enter sends, Esc leaves the field, and a message is trimmed to one line and capped at 500 characters. Spectate echoes your message straight away because Twitch does not echo it on the sending connection, allows 20 sends in 30 seconds, and removes the echo with Twitch's reason if a message is rejected.

### Follow people

Sign in with a pairing code and the sidebar lists the channels you follow, with avatars, live state, game, and viewers. Offline channels are dimmed; clicking one opens its VODs instead of a stream.

A followed channel that goes live while Spectate is in the background or minimised raises a Windows notification with its game and viewers; click it to bring Spectate forward and play the channel. The switch sits beside the taskbar flash in settings.

Right-click a followed channel for Add to favourites, Remove from favourites, and Open VODs. Favourites sort above the other channels in their group and wear a star in the brand purple.

The History list above the followed channels scrolls through every kept entry, its filter box narrows the list by channel name ignoring case, and the small x on a row drops that one entry.

### Watch a VOD

The History button opens the last 50 VODs you started, and the channel bar's VODs button opens that channel's archive. Previous VOD and Next VOD step through the open archive.

The seek bar shows a preview frame while you rest the pointer on it, and names the whole muted stretch under the pointer. Speed runs from 0.5x to 2x. Reopening a VOD asks whether to continue from the saved position when Resume VODs is on.

### Sleep timer

The player bar's Sleep button pauses playback after 15, 30, 60, or 90 minutes, and the button shows the minutes left. Off cancels it. The stream stays connected while it is paused, pausing by hand does not cancel the timer, and a channel switch does. A restart clears it.

### Fullscreen

F11 is borderless fullscreen, F12 is a windowed fill, and Esc leaves either. In fullscreen the player bar's Chat toggle shows chat as a right column.

### Keys

F1 opens this list in the app, and Esc closes it. The same list is drawn from one table in the code, and this section is checked against it.

Settings > Keys rebinds pause, mute, volume up and down, chat, stats, fullscreen, fill, split, the quick switcher, the person card, the chat search, and the previous and next live channel keys. Click a chord, press the new one, and Reset keys puts every chord back. F1 shows the chords you have now; this section lists the shipped chords, because the check against the table reads them.

Playback: Space or K pauses and resumes. Up and Down change the volume by 5. M mutes. Home and End, with the volume control focused, drop the volume to 0 or raise it to 100.

Seek, on a VOD: Left and Right seek 10 seconds, and Shift+Left and Shift+Right seek 60.

Chat: C shows or hides the chat column. Ctrl+P opens the person card for the newest message. F3 searches the buffer: matching is on message text and login, without case, and the count sits beside the box; Enter or a click on a result jumps to that row, and Esc closes the search. In the chat field, Enter sends, Esc clears the line and leaves the field, and Ctrl+V pastes.

Channel: in the channel field, Enter watches the typed channel, Ctrl+A selects the whole field, Ctrl+C copies the selection or the clicked chat message, Ctrl+X cuts, Ctrl+V pastes, and Esc clears the search highlight and then closes the results. Up and Down move through the search results, or through the followed list while it has the keyboard. Ctrl+K or Ctrl+F opens the quick switcher over the saved channel, the followed channels, an open channel's VODs, and the watch history; type to filter, and when nothing local matches it searches all of Twitch for channels, live ones first; Up and Down move the highlight, Enter plays the row, and Esc closes it without changing anything.

Followed list: Tab hands the keyboard to it, Up and Down move, Enter watches the row or opens its VODs, Shift+F10 opens the row's menu, and Esc returns to the app. `[` and `]` move to the previous and next followed channel that is live, in the sidebar's order, and wrap at the ends.

Window: F11 is borderless fullscreen, F12 or F fills the window, P splits the video into two panes or closes the second one, S opens Stats, and Esc leaves fullscreen or fill or closes an open panel. Tab and Shift+Tab move the keyboard between controls, and Enter or Space presses the control in focus.

### Skip the ad break

Release builds play live video through a local proxy by default. The proxy splices clean segments through an ad break and keeps a short DVR window, so the break costs no reload; once the window is seekable the player bar adds `-10s` and `+10s` buttons, the Live label shows the measured delay behind the edge, and the seek rail seeks inside the window mpv reports. A live stream can step back inside that window, and a very long rewind stops at the oldest point the window holds.

With the proxy off, Spectate moves to one clean full-quality session for each break and returns to the original playlist when it is clean again. If every full-quality session is in the break, it shows a labelled 360p preview and keeps retrying.

## Performance

These numbers come from one machine on 10 December 2026: the same live channel, the same 1080p60 rendition, the same 1280x720 window in the same place, five minutes measured per run, alternating runs, medians of three runs each side, on a Ryzen 7 7800X3D with an RTX 5070.

`tools/perf/measure.ps1` repeats the Spectate side of the table: a release build in a 1280x720 window, the first 30 seconds of playback discarded, then five minutes of samples. Run it once for each of the three runs:

```
powershell -NoProfile -ExecutionPolicy Bypass -File tools/perf/measure.ps1 -Channel <login> -Seconds 300 -Output perf.csv
```

| | Spectate | Browser (Vivaldi) |
|---|---|---|
| CPU, percent of one core | 11.8 [11.7 - 14.0] | 36.0 [29.4 - 37.3] |
| CPU, percent of all 16 cores | 0.74 [0.73 - 0.88] | 2.25 [1.84 - 2.33] |
| Memory, working set | 358 MB [357 - 364] | 1469 MB [1427 - 1473] |
| GPU, engine use summed | 4.23% [4.19 - 4.23] | 4.32% [4.24 - 4.33] |
| GPU, dedicated memory | 204 MB [201 - 218] | 134 MB [134 - 136] |
| Dropped frames per 5 min | not reported by Spectate | 1 [0 - 87] of 18,149 frames |

- Picture areas differ: Spectate paints 904x479 inside the window, the browser video is 1199x451
  with black bars, about 802x451 of picture. Both decode the same 1080p60.
- Spectate is 2 processes, the browser 10. The browser number includes chat rendering.
- Spectate strips ads, the browser plays them. No ad appeared in the checks, so these runs are
  clean, but a run with an ad break is not comparable.
- The browser dropped-frame number comes from getVideoPlaybackQuality, not Twitch's overlay.
- GPU percent is per-engine use summed, not a share of the card.
- Spectate has no drop counter in its log; its Stats panel shows one, not captured mid-run. Logs
  show 0 playlist stalls, 0 warnings, 0 errors across the three Spectate runs.
- Content differs between windows because the station is live.
- Background load equal in all runs (OBS, Discord still running).

The browser column includes its own chat rendering, and Spectate strips ads.

## Settings worth knowing

Open the settings sheet from the sidebar's account button. It has four sections: Account, Playback, Chat, and Diagnostics.

### Signing in

Playback is anonymous. A login gives you followed channels, the account row, and chat sending.

The pairing login uses Twitch's device code grant. You create one app at https://dev.twitch.tv/console/apps, set the client type to Public, set the category to Application Integration, set the redirect URL to `http://localhost`, and paste the Client ID into the login panel. That id is public. Spectate shows a short code, you enter it at https://www.twitch.tv/activate, and the app asks for `user:read:follows`, `chat:read`, and `chat:edit`. There is no client secret in the build or on disk.

The tokens are sealed with Windows DPAPI in `%APPDATA%\Spectate\auth.bin`, never written to `settings.json` or the log. The access token lasts about four hours and Spectate refreshes the pair. Logging out deletes the file.

### The Session token option

The second tab takes a pasted Twitch website session token. It is the only way to get 2K (1440p), because Twitch does not list those renditions to anonymous or pairing sessions.

The token is not a Spectate login. It is the whole signed-in session for your Twitch account, and it works outside this app. Anyone who holds it can act as your account. Treat it like your password. You can end it from any device: change your Twitch password, or sign out of the browser you copied it from. Spectate seals it on this PC, sends it only to Twitch, and asks once before it saves a new token.

The followed channel list usually stops working with it, because the token often lacks the permission that list needs. Chat may work until the token expires, and Spectate cannot refresh it, so you paste a new one. The pairing login is the path for followed channels and chat; it refreshes itself and stops at 1080p.

Use the pairing code unless you need 2K. It is on the first tab, and the app offers it again in the confirmation and in the Account settings.

### Playback

Remember channel quality keeps each channel on the quality you last picked there. Off starts every channel on Auto.

Hardware decode uses the graphics card for decoding; off uses the CPU.

Local proxy runs live video through the local copy described above. Changing it restarts live playback.

DVR window sets how far back live playback can go: Short 60 seconds, Normal 180, or Long 300. Each choice has a segment cache sized for its window: 64 MiB and 36 segments for Short, 192 MiB and 108 segments for Normal, and 320 MiB and 180 segments for Long. A 1080p60 segment measured about 1.84 MiB and two seconds, so a 60, 180, or 300 second window needs about 30, 90, or 150 bodies. In five minute runs Short peaked at 62.6 MiB of cache and 203 MiB of app working set, Normal at 191 MiB and 313 MiB, and Long at 270 MiB and 396 MiB. Seeks reached 57.7, 179.6, and 299.6 seconds back. Long had no evictions and no fetch failures. Short uses the least memory; Long holds the whole window. Changing it restarts live playback.

Reopen the last channel and Resume VODs control what happens at launch and when a VOD reopens.

Record watch history adds a channel to the sidebar's History list once it plays for 30 seconds, with the time and how long it played; turning it off stops new entries and keeps the ones already there.

Move to the next live channel when a stream ends hands playback to the next live channel in the followed list, in its own order, when the channel you watch goes offline. It fills only the pane whose channel just ended: it stays put if you paused or switched channel in the last few seconds, if you picked another channel, or if no other followed channel is live, and with a split open it never replaces the channel in the other pane.

### Chat

Chat sets the text size, the width of the chat column, and whether each live message carries its send time. Filters hide commands, Twitch's bot badge and common bots, and logins you list; the header counts what they hid in the last minute.

### Account and Diagnostics

Account holds the login, Switch account, Log out, Export settings, Import settings, and Reset settings. Import checks the file the same way a launch does, lists every field it replaces, asks first, and keeps the old file as `settings.json.bak`. Reset asks first, then puts every setting back to the shipped default and keeps your login, channels, favourites, per-channel quality and volume, watch history, saved VOD positions, and window.

Diagnostics shows the version, checks for updates, and opens the folder that holds the log and the settings file.

Settings, the log, and the sealed login live in `%APPDATA%\Spectate`. With `portable.txt` beside `spectate.exe`, they live in `config` next to the exe instead.

## How it is built

- GPUI 0.2.2 draws the shell and the chrome.
- mpv plays the video in its own window, so a decoder crash cannot take the UI with it.
- `spectate-twitch` owns tokens, playlist selection, ad handling, and session state.
- `spectate-chat` owns the IRC socket, parsing, and the native, 7TV, FFZ, and BTTV emote resolver.
- `spectate-proxy` is the local HLS proxy: splicer, master rewrite, and loopback server.
- `spectate-store` owns settings, channel history, and the sealed login.
- `spectate-player` is the renderer boundary. The core never imports mpv types, and the player never parses HLS.

## Build from source

You need Windows, Git, Rust stable from https://rustup.rs, and 7-Zip. The mpv download also uses `curl` and `sha256sum`, which Git Bash provides.

```
git clone https://github.com/Ayinaki/Spectate.git
cd Spectate
bash scripts/fetch-mpv.sh
cargo run -p spectate-app
```

`scripts/fetch-mpv.sh` downloads one pinned mpv build into `tools/mpv` and checks its SHA-256 before unpacking it. Set `SEVEN_ZIP` if 7-Zip is not on `PATH`, or point `SPECTATE_MPV` at another `mpv.exe`. `scripts/run.sh` builds the app and opens the window on the bottom half of the second monitor.

A debug build opens on that second monitor without taking focus. Set `SPECTATE_WINDOW_PLACEMENT=saved` for a normal window. `RUST_LOG=spectate=debug` sets the log filter. `SPECTATE_FIXTURE_URL` plays a local live playlist and skips the Twitch resolve; `cargo run -p spectate-fixture` serves one for the CI smoke job. `SPECTATE_FAKE_MENTION=<login>` adds one chat row from that login that mentions the signed-in viewer, and `SPECTATE_FAKE_TOAST=<login>` pushes one live card for that login. Both act on the first live chat message, only in a debug build, and only when the variable is set, so a check can reach the mention tint and the card without waiting for a real one. `SPECTATE_FAKE_LIVE_TOAST=<login>` marks a followed channel live after startup and runs the normal notice path, and `SPECTATE_FAKE_TOAST_CLICK=<login>` feeds the same click path when the machine drops toasts. `SPECTATE_TOAST_APP_ID` points a debug run at a registered shortcut's app id when it is not the release one. `SPECTATE_FAKE_LOGIN_TOKEN=<value>` opens the Session token panel with that value and then the confirmation, for checking the warning in a debug build; the value is never logged or saved.

CI runs these on Windows for every push and pull request:

```
cargo fmt --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

To build the installer, install Inno Setup 6.3 or newer and run:

```
VERSION=0.1.17 bash scripts/package-windows.sh
```

The version must match `crates/app/Cargo.toml`. The installer and its `.sha256` land in `dist/`. Set `ISCC` if Inno Setup is not in a default location.

## Licence and problems

This repository has no licence file yet. Under the default copyright rules that means you may read the code, but you have no permission to copy, change, or redistribute it. Open an issue if you want to use it for something. The icon set in `assets/icons` carries its own `LICENSE` file.

Report a problem on the [issues page](https://github.com/Ayinaki/Spectate/issues). These details save a round trip:

- the version from the settings sheet's Diagnostics section, or the release name
- your Windows version
- what you did just before the problem, and what you expected
- the log at `%APPDATA%\Spectate\spectate.log`

Never post a playback token, an auth token, or a session token. Spectate keeps them out of the log, and an issue is public.
