# Feature menu, December 2026

A menu, not a plan. Nothing below is started.

Written against the tree as it stands today: 0.1.3 shipped, the post-0.1.3 removals merged, no
open issues, and no TODO or FIXME markers (the one `shortcut:` comment in `crates/app/src/win32.rs:989`
is a deliberate OBS fullscreen filter, not a stub). Every idea below cites the code or doc line it
comes from, and everything a docs audit already marked shipped or stale is left out.

## Where the project stands

One window, mpv in its own native window, and four crates doing the work: `spectate-twitch` for tokens,
playlists, and ad switching, `spectate-chat` for IRC, emote resolution, and the send queue,
`spectate-app` for the shell, and `spectate-store` for settings. The pieces a viewer touches most are
in place: playback, quality switching, fullscreen, live and VOD chat, 7TV, ad-session switching, VODs,
history, followed channels, pairing login, and the updater.

Three weak spots carry most of this menu:

- `crates/app/src/ui.rs` is 13,153 lines and owns chat, playback, auth, settings, history, and every
  popup. Each small feature lands in the same file.
- The docs describe a few behaviors the code does not yet produce (`docs/PROTOCOL.md:449` says
  `ROOMSTATE` carries emote-only mode; `crates/chat/src/irc.rs:82-88` reads only the room id).
- Release support is thin: the log is append-only with no cap (`crates/app/src/logging.rs:11`), the
  executable has no `--version` (`crates/app/src/main.rs:23` parses no arguments), and an update check
  only runs at launch (`crates/app/src/ui.rs:1546`).

Stale or settled, so not proposed here: audio-only and FFZ/BTTV shipped; channel search shipped;
the HLS proxy is on in release by default (`crates/store/src/lib.rs:139`, `!cfg!(debug_assertions)`);
chat events (`CLEARCHAT`, `CLEARMSG`, `USERNOTICE`) stay unimplemented and are already the subject of
`BRAINSTORM.md` item 9; the open add-channel box width bug stays a bug rather than an idea.

## Ideas

Each entry: what it is, where it plugs in, effort (S, M, L), impact, and why now.

### 1. Room-mode aware composer

- What: read emote-only, slow, and followers-only from `ROOMSTATE` and use them in the composer:
  a countdown for slow mode, a note for followers-only and subs-only, and the room's emote-only
  flag on the input hint. Emote-only text stays sendable. Twitch judges that room, and its
  `msg_emoteonly` notice answers a text message, which the app already shows on `chat_status`.
  A local block cannot replace the notice: the client carries no Twitch native global or channel
  emote list, so the loaded 7TV, BTTV, and FFZ sets read a code like `Kappa` as text and the
  composer would refuse a message Twitch accepts.
- Where: `crates/chat/src/irc.rs:82-88` parses `ROOMSTATE` for `room-id` only while
  `docs/PROTOCOL.md:449` claims emote-only mode is parsed. The send path behind
  `crates/app/src/ui.rs:10074` and `crates/chat/src/compose.rs` carries no mode state.
- Effort S. Impact Med.
- Why now: the docs and the parser disagree, and a viewer learns the room rules only after a
  rejection lands on `chat_status` (`crates/app/src/ui.rs:6143`).

### 2. Slow-mode countdown in the composer

- What: turn a slow-mode rejection into a countdown on the send control.
- Where: `crates/chat/src/irc.rs:307` already parses the `msg_slowmode` notice text, and
  `SendBudget::ready` (`crates/chat/src/limit.rs:5-38`) already knows when the next send fits. The
  composer uses neither for slow mode.
- Effort S. Impact Low.
- Why now: the local budget exists and the UI ignores it, so the viewer guesses twice: once at the
  slow-mode wall and once at the 20-per-30-second wall.

### 3. 7TV live set changes

- What: subscribe to the 7TV EventAPI and swap a channel's set when an emote is added or removed
  mid-stream, without a rejoin.
- Where: `crates/app/src/ui.rs:6132` starts the 7TV fetch once per room id via `start_seven_tv`, and
  `crates/chat/src/seven_tv.rs:113-153` fetches with a backoff. `docs/PLAN.md` lists the EventAPI as
  v3 work for exactly this case.
- Effort M. Impact Med.
- Why now: the set is read at join only, so a new emote renders as plain text until the viewer
  changes channel.

### 4. Author colour contrast clamp

- What: keep a low-contrast Twitch author colour readable on the chat background.
- Where: the colour tag is copied straight through in `crates/chat/src/irc.rs` (`message_from_tags`),
  `crates/app/src/chat_style.rs` contains no colour logic, and `crates/app/src/ui.rs:6906`
  (`render_chat_row`) paints whatever arrived.
- Effort S. Impact Med.
- Why now: Twitch supplies any hex, so a near-black or near-white name disappears on one of the two
  chat backgrounds with no fallback.

### 5. Stream uptime in the top bar

- What: show how long the stream has run beside the viewer count.
- Where: `crates/twitch/src/metadata.rs:12` asks GQL for `viewersCount` only and maps it at
  `metadata.rs:71-72`; the top bar renders that count. Twitch's stream object also carries a start
  time, which the query does not request.
- Effort S. Impact Low.
- Why now: a viewer count alone cannot tell a viewer who just joined a 10 minute stream from one who
  joined hour six.

### 6. Keyboard access for the followed sidebar

- What: focusable followed rows, Enter to watch, and a row menu reachable from the keyboard.
- Where: the shell tracks only three focus handles (`crates/app/src/ui.rs:8891` channel field, 10074
  chat composer, 11072 global keys), so the sidebar is mouse-only URL. Favourites sit behind a
  right-click per the README.
- Effort M. Impact Med.
- Why now: the sidebar is the main navigation surface and the only one a keyboard cannot reach, while
  the channel field and the composer already prove the pattern.

### 7. Log rotation with a size cap

- What: cap `spectate.log` and keep one previous file.
- Where: `crates/app/src/logging.rs:11` opens the file with `append(true)` and never checks its size.
- Effort S. Impact Med.
- Why now: each playback start writes a line with resolution, fps, codec, and bitrate
  (`crates/app/src/ui.rs:6038-6045`), and nothing prunes the file.

### 8. `spectate --version` and an installer smoke job

- What: print the build version from the executable, then let CI install over the previous release on
  a `windows-latest` runner and read the version back.
- Where: `crates/app/src/main.rs:23` parses no arguments, and `scripts/package-windows.sh` plus the
  Installer workflow have no smoke step.
- Effort S. Impact Med.
- Why now: no install or upgrade pass is recorded, and a version flag is the smallest thing CI can
  assert without a GPU. A runner has none, so playback there only covers the software decode path.

### 9. Manual "Check for updates" in settings

- What: a button that runs the check on demand, so a release viewer does not relaunch to look.
- Where: `crates/app/src/ui.rs:1546` spawns `update::check` once at launch, and the
  `Available`, `Downloading`, `Failed` states (`ui.rs:320-322`) plus `crates/app/src/update.rs::check`
  are already reusable.
- Effort S. Impact Med.
- Why now: the top-bar button only appears once an update is found, and a launch check that failed
  leaves no way to retry short of restarting.

### 10. Adaptive quality step-down

- What: drop one rendition when frame drops or a stalled window pass a threshold, and note the switch
  in Stats.
- Where: playback stats already carry `dropped_frames` and `decoder_dropped_frames`
  (`crates/player/src/lib.rs:21-22`, `crates/player/src/mpv.rs:391-392`), and Stats sums them
  (`crates/app/src/ui.rs:9893`). Nothing acts on the number. The quality picker and
  `crates/twitch/src/variant.rs` choose renditions.
- Effort M. Impact High.
- Why now: the data to decide already exists and is only displayed, so a struggling decoder means
  stutter or a manual switch during a live edge the viewer cannot pause.

### 11. A DVR window in the local proxy

- What: keep a 30 to 60 second window so live can seek back and rewind.
- Where: `crates/proxy/src/splice.rs` and `crates/proxy/src/server.rs` already splice and serve a
  playlist, and the proxy is the release default (`crates/store/src/lib.rs:139`). `docs/PLAN.md` M4
  records that the proxy has no window, and the player bar only shows the `-10s` button once a window
  is seekable.
- Effort L. Impact High.
- Why now: the window is the missing piece between the proxy that already ships and a live stream a
  viewer can rewind.

### 12. Settings export and import

- What: write `settings.json` to a path the viewer picks, and read it back through the existing
  validation.
- Where: `crates/store/src/lib.rs:239` and 252 already load, sanitize, and save; there is no export
  path in the settings UI.
- Effort S. Impact Med.
- Why now: moving to another machine or recovering from a hand edit means finding
  `%APPDATA%\Spectate` manually, and `sanitize` already makes an imported file safe.

### 13. Portable mode

- What: keep settings beside the executable when a marker file sits next to it, so the portable zip
  carries its own config.
- Where: `crates/store/src/lib.rs::config_dir` joins `APPDATA` (falling back to the current
  directory), and the release still offers the portable zip.
- Effort S. Impact Med.
- Why now: the portable build writes into the machine profile, which is the one thing a portable user
  is avoiding.

### 14. Clear all watch history

- What: one action that empties the history list.
- Where: the panel offers `Remove from watch history` per row (`crates/app/src/ui.rs:4266`), opened
  by `toggle_vod_history` (`ui.rs:3936`). There is no clear-all.
- Effort S. Impact Low.
- Why now: the list holds 50 entries, so clearing it is 50 right-clicks today.

### 15. Recent channel searches

- What: remember the last few channel searches under the field.
- Where: `crates/twitch/src/search.rs` returns hits and `crates/app/src/ui.rs:2961` sanitizes the
  input, but Esc clears the field and the list is gone.
- Effort S. Impact Low.
- Why now: search is the discovery path, and every visit retypes the same login.

### 16. Reset a channel to global settings

- What: drop one channel's saved quality, volume, and mute.
- Where: `crates/store/src/lib.rs::ChannelPrefs` and `channel_prefs` hold the overrides, and the
  sidebar menu offers favourites and Open VODs only.
- Effort S. Impact Low.
- Why now: an override is easy to set and only removable by editing `settings.json`, which is the file
  the project tells users not to touch.

### 17. Shortcuts for the panels

- What: keys for the chat column, Stats, and the sidebar, beside the transport keys.
- Where: `crates/app/src/shortcuts.rs` maps transport keys only, the Chat, Fill, and Stats controls are
  buttons per the README, and the global key handler already exists at `crates/app/src/ui.rs:11076`
  with nothing to route.
- Effort S. Impact Med.
- Why now: the handler, the states, and the buttons are all in place, so this is wiring rather than a
  new surface.

## Workstreams

Six groups, each small enough for one focused chat.

### W1. Chat room modes (ideas 1, 2)

Order: 1, then 2.
Done when: slow mode shows a countdown instead of a rejection, and the composer names the room's
other modes without blocking a send Twitch would accept.

### W2. Chat fidelity (ideas 4, 3)

Order: 4, then 3.
Done when: every author name stays readable on both chat backgrounds, and a 7TV set change mid-stream
renders without a channel switch.

### W3. Keyboard and live awareness (ideas 5, 6, 17)

Order: 5, 6, 17.
Done when: the top bar says how long the stream has run, and a viewer can drive the sidebar, chat
column, and Stats from the keyboard without a mouse.

### W4. Support and diagnostics (ideas 7, 9, 8)

Order: 7, then 9, then 8.
Done when: the log cannot grow without bound, a release viewer can check for updates on demand, and CI
installs over the previous release and reads `--version` back.

### W5. Playback resilience (ideas 10, 11)

Order: 10, then 11.
Done when: a degrading stream steps down one rendition with a note in Stats, and live has a seekable
window and rewind.

### W6. Settings and history (ideas 12, 13, 16, 14)

Order: 12, 13, 16, 14.
Done when: settings move between machines whole, the portable zip keeps its own config, a channel
returns to global preferences, and history clears in one action.

## Starting point

W1, idea 1. It is the smallest change in the menu, it closes a disagreement between
`docs/PROTOCOL.md:449` and `crates/chat/src/irc.rs:82-88`, and it shows a viewer the room's modes
before Twitch has to answer a send.

If support matters more than chat this week, W4 idea 7 is a single-file change in
`crates/app/src/logging.rs`.

## What this menu leaves out on purpose

A tray app, themes beyond dark and system, a plugin system, a mobile app, directory browsing, a VOD
library, clips, and moderation tools, all of which `docs/PLAN.md` lists as Never or Probably not. The
multi-stream grid and the alhazen experiment stay in `BRAINSTORM.md` items 18 and 19 as moonshots, and
the `ui.rs` split stays item 11 there: both are larger than one chat's worth of change and both are
already recorded.
