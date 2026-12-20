<h1 align="center">Spectate</h1>

<p align="center">
  <img src="assets/LOGO@2x.png" alt="Spectate" width="96"><br>
  Spectate is a native Windows Twitch viewer: live channels and VODs, chat, and the channels you follow in one window, with no browser.<br>
  <a href="https://github.com/Ayinaki/Spectate/releases/latest">Download</a> | <a href="https://github.com/Ayinaki/Spectate/releases/tag/v0.1.50">Latest release</a> | <a href="docs/PLAN.md">Documentation</a><br>
  Contents: <a href="#download-and-install">Download</a> | <a href="#quick-start">Quick start</a> | <a href="#what-it-does">Features</a> | <a href="#keyboard-shortcuts">Keys</a> | <a href="#settings-reference">Settings</a> | <a href="#files-and-data">Files</a> | <a href="#troubleshooting">Troubleshooting</a> | <a href="#performance">Performance</a> | <a href="#build-from-source">Build</a> | <a href="#documentation">Docs</a>
</p>

## Screenshots
<p align="center">
  <img src="docs/images/spectate-home.png" alt="Spectate's home view with the chat column open" width="100%"><br>
  <em>The home view: channel search, the chat column, and the account row.</em><br><br>
  <img src="docs/images/spectate-streamer.png" alt="Spectate watching Jynxzi with the chat column open" width="100%"><br>
  <em>Watching a streamer: the live video, the chat column, the followed-channel sidebar, and the channel bar.</em>
</p>

## Download and install
Spectate needs Windows 10 or newer on x86_64.

1. Download `Spectate-Setup-0.1.50.exe` from the [latest release](https://github.com/Ayinaki/Spectate/releases/latest).
2. Compare it with `Spectate-Setup-0.1.50.exe.sha256` from the same release. In Command Prompt, in the download folder, run `certutil -hashfile Spectate-Setup-0.1.50.exe SHA256`. The two hashes must match.
3. Run the installer. It is per user, asks for no administrator rights, installs to `%LOCALAPPDATA%\Programs\Spectate`, and includes mpv. The desktop shortcut is off by default.

The portable copy is `spectate-v0.1.50-windows-x86_64.zip`. Unpack it and run `spectate.exe`. The folder holds `portable.txt`, which keeps settings, logs, and history in `config` beside the executable instead of `%APPDATA%`.

The build is unsigned, so SmartScreen may warn. Choose More info, then Run anyway. Release builds check the latest release on launch and show an update button when a newer installer exists. The installer is downloaded over HTTPS and checked against the release SHA-256. Starting the update stops playback and then runs the installer.

## Quick start
1. Start Spectate.
2. Type a Twitch login in the top bar and press Enter. A pasted Twitch URL or `#name` is reduced to the login. Playback needs no account.
3. For followed channels and chat sending, open Settings, Account, Log in with Twitch. Pairing code is the default: enter the code at https://www.twitch.tv/activate. Spectate uses its own Twitch app id; to use your own app instead, create a Public app with the Application Integration category and the redirect URL `http://localhost` at https://dev.twitch.tv/console/apps and set `twitch_client_id` to its Client ID in `settings.json`.
4. Press C for the chat column. Enter sends once a chat-scoped login is active.
5. Press F1 for the shortcut list. Settings holds playback, chat, key, account, and update controls.

## What it does

### Watch a channel
- `V` toggles the mini player: the video fills the window and stays above other applications, with no top bar, sidebar, chat, channel bar or player bar. A slim bar at the top holds an Exit mini button, and `V` or `Esc` returns to the normal window from anywhere. The player bar also has a Mini button. The mode is not saved.
- Type a login and press Enter; a pasted Twitch URL or `#name` is reduced to the login. Channel search opens a dropdown: Up and Down move, Enter watches, Esc clears a highlight, or closes the dropdown when none is set.
- On the full-width channel bar, Copy link copies the focused channel's page, or the VOD's page while a VOD plays, and Open on Twitch opens the same link in the default browser. The compact bar leaves them out to keep the other actions in view.
- With Reopen the last channel on, the last watched channel starts when it is live, and playback recovers after sleep or a network drop.

### Quality and audio
- The channel bar's quality control offers Best available or a fixed rendition, and a VOD switch keeps its playhead and pause state. Remember channel quality starts each channel on the quality last picked there.
- 2K (1440p) needs a pasted session token; Twitch does not list it to anonymous or pairing sessions.
- Audio only hides the video window. Stats (S) shows resolution, codec, bitrate, buffer and dropped frames; the delay behind live appears when the local proxy is running.
- With the local proxy on, clean segments are spliced through an ad break. With it off, Spectate moves to a clean full-quality session for the break, or a labelled 360p preview when every session carries the break, and returns when the stream is clean.

### Two channels at once
- P or the player bar's Split button opens a second pane on the right half. Click a pane to focus it; the accent frame, quality, volume, transport keys, and chat follow that pane.
- Each pane keeps its own channel, quality, volume, mute, and loopback proxy. Split reports an error when no other followed channel is live, and the second pane has no VOD or adaptive quality.

### Chat
- Chat shows badges, colours, native Twitch emotes, and the 7TV, FFZ, and BTTV sets. Rest on a 7TV emote for its card, click a name for the person card, and use right-click to copy a message or username.
- Chat keeps the newest 200 messages at the bottom, and up to 2000 while you scroll up or pause. Scrolling up pauses the follow with a count of new messages.
- Typing a colon or pressing Emotes opens a matching emote row. Sending needs a login with both chat scopes: Enter sends, Esc closes the emote row or clears the draft and leaves the field, and a message is capped at 500 characters. Spectate echoes it at once and allows 20 sends in 30 seconds.

### Followed channels
- A pairing login lists followed channels with avatar, live state, game, and viewers. Offline channels sit under a fold-out Offline header, are dimmed, and a click opens their VODs.
- The sidebar search box filters the list as you type. Enter opens the first match and Esc clears the text. On the collapsed rail, Find expands the sidebar and starts the search, and resting on a rail avatar shows the channel name and viewer count.
- The star button on a row pins or unpins the channel at the top of the list, and the order is saved in `settings.json` like the other settings. Right-click also offers pinning and Open VODs, and History lists channels watched for 30 seconds or more. A live channel can flash the taskbar or raise a Windows notification.

### VODs and DVR
- History shows the last 50 started VODs; the channel bar's VODs button opens an archive, and Previous VOD and Next VOD step through it. Seek previews name the muted stretch under the pointer, and speed runs from 0.5x to 2x.
- Reopening a VOD asks to continue when Resume VODs is on. Chat replay is read-only and off by default. With the local proxy on, the DVR window allows 60, 180, or 300 seconds back. The Live label shows the delay, for example `Live 12s`, and a pause holds the window for one DVR window.

### Clips and the quick switcher
- Clip management is not supported. Ctrl+K or Ctrl+F opens the quick switcher over the saved channel, followed channels, an open archive, and watch history. Type to filter; when nothing local matches, it searches Twitch. Enter plays the row and Esc closes it.

### Top bar and empty states
- The top bar names where you are (Home, Live with the channel, VOD, VODs, History, Settings and its section) and shows the connection state: Live, Connecting, Paused, Reconnecting, VOD, Offline, or Stopped. Its controls keep one order, and the update and account slots keep a fixed width so a number or a label change never moves them.
- Empty and broken states use one plain line and one action: nothing followed (Find channels), offline channel (Open on Twitch), chat not connected (Reconnect), stream ended (Open VODs), no VODs for the channel (Open on Twitch), and a failed image (Retry on VOD thumbnails and the hover preview).

### Settings and updates
- The settings sheet opens from the sidebar's account button; its pages are Account, Playback, Profiles, Chat, Keys, and Diagnostics. Settings survive restarts, including sidebar state, per-channel quality and volume, saved VOD positions, and the window. Export settings and Import settings move the file to another PC.
- Profiles shows a day-by-day activity chart with a tooltip on each day, the total watch time for each streamer sorted highest first, and a Show all toggle for the full list. Watch time counts only real playback, not a paused or stalled window. Tracking is on by default; the same page has the switch to turn it off, says when tracking is off, and clears the stats after a confirm. A fresh profile sees a four-step tour with Skip on every step; Profiles has Show the tour again.
- Release builds check for updates on launch, and the dialog shows what the new build changes before anything downloads. Starting an update stops playback, then runs the installer; Cancel or Escape changes nothing.
- The first start on a new build opens a What's new card beside the chat with that build's changes and the older ones under them. Escape, Enter, or Close puts it away, and it does not return for that build.

## Keyboard shortcuts
Press F1 for this list in the app. Settings, Keys rebinds the shortcuts it lists; the channel and chat field keys stay fixed.

### Keys

#### Playback

| Key | Action |
| --- | --- |
| `Space` / `K` | Pause or resume. |
| `M` | Mute or unmute. |
| `Up` | Volume up by 5. |
| `Down` | Volume down by 5. |
| `Home` | Volume to 0 with the volume control focused. |
| `End` | Volume to 100 with the volume control focused. |
| `Left` | Seek 10 seconds back on a VOD. |
| `Right` | Seek 10 seconds forward on a VOD. |
| `Shift+Left` | Seek 60 seconds back on a VOD. |
| `Shift+Right` | Seek 60 seconds forward on a VOD. |

#### Panes and channels

| Key | Action |
| --- | --- |
| `P` | Split the video into two panes, or close the second. |
| `[` | Previous live followed channel. |
| `]` | Next live followed channel. |
| `Ctrl+K` / `Ctrl+F` | Open the quick switcher. |

#### Chat

| Key | Action |
| --- | --- |
| `C` | Show or hide the chat column. |
| `F3` | Search the chat buffer. |
| `Ctrl+P` | Open the person card for the newest message. |

#### Window

| Key | Action |
| --- | --- |
| `F1` | Show or hide the shortcut list. |
| `S` | Open Stats. |
| `F11` | Borderless fullscreen. |
| `F12` / `F` | Windowed fill. |
| `V` | Mini player: always-on-top video only. |

#### Navigation

| Key | Action |
| --- | --- |
| `Tab` | Move between controls; with follows and no menu or quality drawer open, enter the followed list. |
| `Shift+Tab` | Move to the previous control. |
| `Shift+F10` | Open the followed row's menu. |
| `Up` / `Down` | Move through the search results and the followed list, including the Offline fold header. |
| `Esc` | Restore the saved channel, close a panel, leave fullscreen, fill or the mini player, or leave the followed list and return focus to the player. |
| `Ctrl+L` | Focus the channel search and select its text. |
| `Ctrl+A` | Select the whole channel field. |
| `Ctrl+C` | Copy the selection or the clicked chat message. |
| `Ctrl+X` | Cut the selection. |
| `Ctrl+V` | Paste into the channel or chat field. |
| `Enter` | Send in the chat field, watch the typed channel, open the highlighted followed row, or press the focused control. On the Offline header, Enter or Space opens or closes the fold. Space also presses a focused player bar control. |

## Settings reference
A change to the local proxy or live delay restarts live playback; the DVR window restarts it only when the local proxy is running.

### Playback

| Setting | What it does |
| --- | --- |
| Remember channel quality | Starts each channel on the quality last picked there. Off picks the best rendition each time. |
| Hardware decode | Uses the graphics card to decode video. Off uses the CPU. |
| Local proxy | Runs live video through a local copy with the DVR window and ad splicing. |
| DVR window | Short 60 s, Normal 180 s (default), Long 300 s. Cache sizes are 64, 192, and 320 MiB. |
| Live delay | Small 2 s, Normal 4 s (default), Large 8 s behind the live edge. A load and a jump to live land on the same margin. |
| Reopen the last channel and Resume VODs | Starts the last watched channel when it is live; asks whether to continue a VOD from its saved position. |
| Flash the taskbar and Windows notification | Alerts for a followed channel going live while the window is in the background; the notification shows the channel, game, and viewers. |
| Move to the next live channel and Record watch history | Plays the next live followed channel when the current one goes offline; adds a channel to History after 30 seconds. |
| Global mute hotkey | Mute or unmute the focused player with Ctrl+Alt+M while Spectate is in the background. Off by default. The status line says when another app owns the chord. |

### Profiles

| Setting | What it does |
| --- | --- |
| Watch tracking | Counts watch time per day and per streamer in `settings.json`. Off records nothing new and keeps existing totals. |
| Clear watch stats | Removes the activity chart and every streamer total. Watch history and saved VOD positions stay. |
| Show the tour again | Replays the four-step first-launch tour. Skip or Finish ends it for good. |

### Chat

| Setting | What it does |
| --- | --- |
| Chat text size and Chat panel width | Text is 10 to 16 px (default 12); the column is 240 to 420 px (default 300). |
| Timestamps | Shows the send time in front of each live message. |
| Command messages and Bots | Hides `!` commands (on by default), Twitch's Chat Bot badge, and common bots. |
| Logins and Logins to hide | Hides the listed logins, separated by commas. |

### Keys

| Setting | What it does |
| --- | --- |
| Shortcut rows | Click a chord, then press a new one. |
| Reset keys | Restores the shipped chords. |

### Account

| Setting | What it does |
| --- | --- |
| Log in with Twitch, Switch account, Log out | Manages the pairing login. Logging out deletes the sealed token. |
| Export settings and Import settings | Moves the settings file. Import asks first and keeps `settings.json.bak`. |
| Reset settings | Restores shipped defaults. Keeps the login, channels, channel and emote favourites, per-channel quality and volume, history, VOD positions, and window. |

### Diagnostics

| Setting | What it does |
| --- | --- |
| Version and Check for updates | Shows the build and asks GitHub for the newest release. Release builds check on launch too. |
| Log file and Open log folder | Shows the log path and opens the folder that holds it. |
| Copy diagnostics | Copies the build, system, playback facts, and the last 20 log lines with secrets redacted. |
| Log rotation and Settings file | Rotates the log at 4 MiB and keeps `spectate.log.1`; shows the settings path. |

## Files and data

| Path | Contents |
| --- | --- |
| `%APPDATA%\Spectate\settings.json` | Settings, channel and emote favourites, watch history, watch stats, and saved VOD positions. |
| `%APPDATA%\Spectate\auth.bin` | Login tokens, sealed with Windows DPAPI. Logging out deletes it. |
| `%APPDATA%\Spectate\spectate.log` | Current log. It rotates at 4 MiB to `spectate.log.1`. |
| `%APPDATA%\Spectate\emote-cache\` | 7TV emote images, capped at 256 MiB. |
| `config\` beside `spectate.exe` | Portable data, when `portable.txt` is in the same folder. |

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| Black screen while a stream loads | The video area shows the app background until the first frame. If no frame arrives, use Retry, Use the direct path, or Open in browser on the failure line. |
| A stream fails to open | The failure line names the cause and offers Retry, Open in browser, Use the direct path, or Sign in again. |
| The local proxy fails | The player bar shows `DVR failed` and playback uses the direct stream. The next ad break starts the proxy again, up to three failed starts per playback session. |
| No 2K (1440p) | Twitch lists 2K only to a website session. Paste a session token under Session token. A pairing login stops at 1080p. |
| SmartScreen blocks the installer | The build is unsigned. Choose More info, then Run anyway. |
| Twitch login expired | If Twitch rejects the refresh, sign in again with a pairing code. A network or server failure keeps the saved login and retries. A pasted session token cannot refresh; paste a new one. |

## Performance

These numbers come from one machine on 10 December 2026: the same live channel, the same 1080p60 rendition, the same 1280x720 window in the same place, five minutes measured per run, alternating runs, medians of three runs each side, on a Ryzen 7 7800X3D with an RTX 5070.

| | Spectate | Browser (Vivaldi) |
| --- | --- | --- |
| CPU, percent of one core | 11.8 [11.7 - 14.0] | 36.0 [29.4 - 37.3] |
| CPU, percent of all 16 cores | 0.74 [0.73 - 0.88] | 2.25 [1.84 - 2.33] |
| Memory, working set | 358 MB [357 - 364] | 1469 MB [1427 - 1473] |
| GPU, engine use summed | 4.23% [4.19 - 4.23] | 4.32% [4.24 - 4.33] |
| GPU, dedicated memory | 204 MB [201 - 218] | 134 MB [134 - 136] |
| Dropped frames per 5 min | not reported by Spectate | 1 [0 - 87] of 18,149 frames |

- Picture areas differ: Spectate paints 904x479, the browser 1199x451 with black bars (about 802x451 of picture); both decode the same 1080p60.
- Spectate is 2 processes and the browser is 10.
- No ad appeared in the checks, so a run with a break is not comparable.
- The browser dropped-frame number comes from getVideoPlaybackQuality, not Twitch's overlay.
- GPU percent is per-engine use summed, not a share of the card.
- Spectate has no drop counter in its log; its Stats panel shows one that was not captured mid-run, and the logs show 0 playlist stalls, 0 warnings and 0 errors across the three Spectate runs.
- Content differs between runs because the channel is live.
- Background load was equal, with OBS and Discord running.

The browser column includes its own chat rendering, and Spectate strips ads.

The chat, proxy and Chromium measurements, with their commands and dates, are in [docs/PERFORMANCE.md](docs/PERFORMANCE.md).

## Build from source
You need Windows, Git, Rust 1.89 from https://rustup.rs, and 7-Zip. `scripts/fetch-mpv.sh` downloads the pinned mpv build into `tools/mpv` and checks its SHA-256.

```
git clone https://github.com/Ayinaki/Spectate.git
cd Spectate
bash scripts/fetch-mpv.sh
cargo run -p spectate-app
```

Set `SEVEN_ZIP` if 7-Zip is not on `PATH`, or `SPECTATE_MPV` to another `mpv.exe`. The workspace has seven crates: `crates/app` (GPUI shell, app state, and the sealed login), `crates/twitch` (tokens, playlists, and ads), `crates/chat` (IRC and emotes), `crates/proxy` (local HLS proxy), `crates/store` (settings and paths), `crates/player` (renderer boundary), and `crates/fixture` (local HLS source for debug runs and CI).

Run `cargo fmt --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace`. CI runs them on Windows for every push and pull request.

## Documentation

| File | Contents |
| --- | --- |
| `docs/PLAN.md` | Scope, architecture, milestones, and risks. |
| `docs/PROTOCOL.md` | The Twitch playback pipeline and port notes. |
| `docs/RESEARCH.md` | What was inspected, the options, and the spikes. |
| `docs/PERFORMANCE.md` | Measured chat, proxy, browser and playback numbers, with commands and dates. |
| `docs/FEATURE_IDEAS_2026-12.md` | Proposed features and their costs. |
| `CHANGELOG.md` | What changed in each build. |
