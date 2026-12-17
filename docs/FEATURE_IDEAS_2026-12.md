# Feature menu, December 2026

A menu, not a plan. Status checked on 2026-12-11 against 0.1.19 and updated on 2026-12-17 for the
backlog rows since fixed. Each idea keeps its original text and cost; a status line says what shipped.

Written against 0.1.3 and checked against 0.1.19 on 2026-12-11. Every idea below cites the code or
doc line it came from. The changelog starts at 0.1.17 and does not name every older feature, so
"by 0.1.17" means the code is present in tag `v0.1.17`. For a shipped or partly shipped idea, the
Where and Why now describe the tree before the work landed; the status line is the current state.

## Where the project stands

One window, mpv in its own native window, and seven crates doing the work: `spectate-twitch` for
tokens, playlists, and ad switching, `spectate-chat` for IRC, emote resolution, and the send queue,
`spectate-app` for the shell, `spectate-store` for settings, `spectate-proxy` for the local HLS
proxy, `spectate-player` for the mpv boundary, and `spectate-fixture` for local test streams. The
pieces a viewer touches most are in place: playback, quality switching, fullscreen, live and VOD
chat, 7TV, ad-session switching, VODs, history, followed channels, pairing login, and the updater.

Three weak spots framed the original menu. Two are closed and one remains:

- `crates/app/src/ui.rs` is 32,865 lines and owns chat, playback, auth, settings, history, and every
  popup. Each small feature still lands in the same file.
- The parser now reads the `ROOMSTATE` modes, and `docs/PROTOCOL.md` matches it.
- The log rotates at 4 MiB, the executable has `--version`, and Diagnostics has a manual Check for
  updates.

Stale or settled, so not proposed here: audio-only and FFZ/BTTV shipped; channel search shipped;
the HLS proxy is on in release by default (`crates/store/src/lib.rs:379`, `!cfg!(debug_assertions)`);
chat events (`CLEARCHAT`, `CLEARMSG`, `USERNOTICE`) now ship; the open add-channel box width bug stays
a bug rather than an idea.

## Ideas

Each entry: what it is, where it plugs in, effort (S, M, L), impact, and why now.

### 1. Room-mode aware composer

- Status on 2026-12-15: shipped. Room modes, the emote-only hint, the slow-mode countdown, and the
  followers-only and subs-only notes are in (`bda6aff`). Proof: `RoomModes` in `crates/chat/src/irc.rs`,
  `composer_hint` at `crates/app/src/ui.rs:30102`, and its test at `ui.rs:32882`.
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

- Status: shipped by 0.1.17. The wait appears as seconds beside Send and gates the send. Proof:
  `send_wait` and `SpectateApp::chat_send_wait` in `crates/app/src/ui.rs`; 0.1.19 records that a
  refusal clears the slow-mode hold.
- What: turn a slow-mode rejection into a countdown on the send control.
- Where: `crates/chat/src/irc.rs:307` already parses the `msg_slowmode` notice text, and
  `SendBudget::ready` (`crates/chat/src/limit.rs:5-38`) already knows when the next send fits. The
  composer uses neither for slow mode.
- Effort S. Impact Low.
- Why now: the local budget exists and the UI ignores it, so the viewer guesses twice: once at the
  slow-mode wall and once at the 20-per-30-second wall.

### 3. 7TV live set changes

- Status: shipped by 0.1.17. Proof: `SevenTvEvents::watch` in `crates/chat/src/seven_tv_events.rs`;
  the app subscribes at `crates/app/src/ui.rs:16874` and refetches on a dispatch.
- What: subscribe to the 7TV EventAPI and swap a channel's set when an emote is added or removed
  mid-stream, without a rejoin.
- Where: `crates/app/src/ui.rs:6132` starts the 7TV fetch once per room id via `start_seven_tv`, and
  `crates/chat/src/seven_tv.rs:113-153` fetches with a backoff. `docs/PLAN.md` lists the EventAPI as
  v3 work for exactly this case.
- Effort M. Impact Med.
- Why now: the set is read at join only, so a new emote renders as plain text until the viewer
  changes channel.

### 4. Author colour contrast clamp

- Status: shipped by 0.1.17. Proof: `chat_style::author_color` in `crates/app/src/chat_style.rs`
  lifts a colour until it clears the contrast floor.
- What: keep a low-contrast Twitch author colour readable on the chat background.
- Where: the colour tag is copied straight through in `crates/chat/src/irc.rs` (`message_from_tags`),
  `crates/app/src/chat_style.rs` contains no colour logic, and `crates/app/src/ui.rs:6906`
  (`render_chat_row`) paints whatever arrived.
- Effort S. Impact Med.
- Why now: Twitch supplies any hex, so a near-black or near-white name disappears on one of the two
  chat backgrounds with no fallback.

### 5. Stream uptime in the top bar

- Status: shipped in 0.1.18, beside the viewers in the channel bar rather than the top bar. Proof:
  `SpectateApp::focused_uptime_label` in `crates/app/src/ui.rs` and `started_at` in
  `crates/twitch/src/metadata.rs`.
- What: show how long the stream has run beside the viewer count.
- Where: `crates/twitch/src/metadata.rs:12` asks GQL for `viewersCount` only and maps it at
  `metadata.rs:71-72`; the top bar renders that count. Twitch's stream object also carries a start
  time, which the query does not request.
- Effort S. Impact Low.
- Why now: a viewer count alone cannot tell a viewer who just joined a 10 minute stream from one who
  joined hour six.

### 6. Keyboard access for the followed sidebar

- Status: shipped by 0.1.18. Tab reached the list in 0.1.17, Enter watches, Shift+F10 opens the
  row menu, and `[` and `]` step live channels in 0.1.18. Proof: `SpectateApp::on_follow_key`,
  `step_keyboard_focus`, and the Tab and Shift+F10 rows in `crates/app/src/ui/shortcuts_panel.rs`.
- What: focusable followed rows, Enter to watch, and a row menu reachable from the keyboard.
- Where: the shell tracks only three focus handles (`crates/app/src/ui.rs:8891` channel field, 10074
  chat composer, 11072 global keys), so the sidebar is mouse-only URL. Favourites sit behind a
  right-click per the README.
- Effort M. Impact Med.
- Why now: the sidebar is the main navigation surface and the only one a keyboard cannot reach, while
  the channel field and the composer already prove the pattern.

### 7. Log rotation with a size cap

- Status: shipped by 0.1.17. The log rotates at 4 MiB to `spectate.log.1`. Proof: `MAX_LOG_BYTES`
  and `RotatingFile::rotate_when_full` in `crates/app/src/logging.rs`.
- What: cap `spectate.log` and keep one previous file.
- Where: `crates/app/src/logging.rs:11` opens the file with `append(true)` and never checks its size.
- Effort S. Impact Med.
- Why now: each playback start writes a line with resolution, fps, codec, and bitrate
  (`crates/app/src/ui.rs:6038-6045`), and nothing prunes the file.

### 8. `spectate --version` and an installer smoke job

- Status on 2026-12-17: shipped. `spectate --version` ships by 0.1.18, and the installer smoke's
  `Read --version back` step at `.github/workflows/installer.yml:155` runs the installed
  `spectate.exe --version` and compares its first word with the workflow input (`4a6f33c`, 0.1.47).
  Proof: `crates/app/src/cli.rs` and `.github/workflows/installer.yml`.
- What: print the build version from the executable, then let CI install over the previous release on
  a `windows-latest` runner and read the version back.
- Where: `crates/app/src/main.rs:23` parses no arguments, and `scripts/package-windows.sh` plus the
  Installer workflow have no smoke step.
- Effort S. Impact Med.
- Why now: no install or upgrade pass is recorded, and a version flag is the smallest thing CI can
  assert without a GPU. A runner has none, so playback there only covers the software decode path.

### 9. Manual "Check for updates" in settings

- Status: shipped by 0.1.17. Settings, Diagnostics has Check for updates, which calls
  `SpectateApp::check_for_updates` in `crates/app/src/ui.rs`.
- What: a button that runs the check on demand, so a release viewer does not relaunch to look.
- Where: `crates/app/src/ui.rs:1546` spawns `update::check` once at launch, and the
  `Available`, `Downloading`, `Failed` states (`ui.rs:320-322`) plus `crates/app/src/update.rs::check`
  are already reusable.
- Effort S. Impact Med.
- Why now: the top-bar button only appears once an update is found, and a launch check that failed
  leaves no way to retry short of restarting.

### 10. Adaptive quality step-down

- Status on 2026-12-15: shipped. The adaptive step reads frame drops and a stalled playhead
  (`a91de8f`): `STALL` at `crates/app/src/adaptive.rs:34`, `Cause::Stall` at `:45`, the decision at
  `ui.rs:21303`, and tests at `adaptive.rs:586` and `:623`.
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

- Status: shipped in 0.1.18. The DVR window offers 60, 180 and 300 seconds, and the segment cache
  follows it. Proof: `DVR_WINDOW_SECONDS` in `crates/store/src/lib.rs`, `SpectateApp::set_dvr_window`,
  and `segment_cache_entries` in `crates/proxy/src/server.rs`.
- What: keep a 30 to 60 second window so live can seek back and rewind.
- Where: `crates/proxy/src/splice.rs` and `crates/proxy/src/server.rs` already splice and serve a
  playlist, and the proxy is the release default (`crates/store/src/lib.rs:139`). `docs/PLAN.md` M4
  records that the proxy has no window, and the player bar only shows the `-10s` button once a window
  is seekable.
- Effort L. Impact High.
- Why now: the window is the missing piece between the proxy that already ships and a live stream a
  viewer can rewind.

### 12. Settings export and import

- Status: shipped by 0.1.17. Account has Export settings and Import settings, the import is
  validated, and `settings.json.bak` is kept. 0.1.19 added the full import confirm. Proof:
  `SpectateApp::export_settings` and `apply_import` in `crates/app/src/ui.rs`.
- What: write `settings.json` to a path the viewer picks, and read it back through the existing
  validation.
- Where: `crates/store/src/lib.rs:239` and 252 already load, sanitize, and save; there is no export
  path in the settings UI.
- Effort S. Impact Med.
- Why now: moving to another machine or recovering from a hand edit means finding
  `%APPDATA%\Spectate` manually, and `sanitize` already makes an imported file safe.

### 13. Portable mode

- Status: shipped by 0.1.17. A `portable.txt` beside the executable keeps settings, logs and history
  in `config`. Proof: `PORTABLE_MARKER` and `resolve_config_dir` in `crates/store/src/lib.rs`.
- What: keep settings beside the executable when a marker file sits next to it, so the portable zip
  carries its own config.
- Where: `crates/store/src/lib.rs::config_dir` joins `APPDATA` (falling back to the current
  directory), and the release still offers the portable zip.
- Effort S. Impact Med.
- Why now: the portable build writes into the machine profile, which is the one thing a portable user
  is avoiding.

### 14. Clear all watch history

- Status: shipped by 0.1.17 for the VOD history; the channel History list and its Clear followed in
  0.1.18. Proof: `SpectateApp::request_clear_history` and `apply_clear_history`, and the
  `clear-vod-history` control in `crates/app/src/ui.rs`.
- What: one action that empties the history list.
- Where: the panel offers `Remove from watch history` per row (`crates/app/src/ui.rs:4266`), opened
  by `toggle_vod_history` (`ui.rs:3936`). There is no clear-all.
- Effort S. Impact Low.
- Why now: the list holds 50 entries, so clearing it is 50 right-clicks today.

### 15. Recent channel searches

- Status on 2026-12-17: built (`457e744`, PR #303). `Settings::recent_searches` keeps up to six queries, newest first, and the search popup lists them when the channel field is empty. Choosing a result records its query; Enter or a click on a recent row puts it back in the field and searches again. The popup rows and keyboard flow still need a window check.
- What: remember the last few channel searches under the field.
- Where: `crates/twitch/src/search.rs` returns hits and `crates/app/src/ui.rs:2961` sanitizes the
  input, but Esc clears the field and the list is gone.
- Effort S. Impact Low.
- Why now: search is the discovery path, and every visit retypes the same login.

### 16. Reset a channel to global settings

- Status: shipped by 0.1.17. The followed row menu has Reset to global settings, which calls
  `SpectateApp::reset_channel_prefs` in `crates/app/src/ui.rs`.
- What: drop one channel's saved quality, volume, and mute.
- Where: `crates/store/src/lib.rs::ChannelPrefs` and `channel_prefs` hold the overrides, and the
  sidebar menu offers favourites and Open VODs only.
- Effort S. Impact Low.
- Why now: an override is easy to set and only removable by editing `settings.json`, which is the file
  the project tells users not to touch.

### 17. Shortcuts for the panels

- Status: shipped by 0.1.18. C toggles chat, S opens Stats, P splits, and F11 and F12 handle
  fullscreen and fill; 0.1.18 added the F1 panel. Tab, Enter, Shift+F10, `[` and `]` drive the
  sidebar. Proof: `Action::Chat`, `Action::Stats`, `Action::Fill` and `Action::Split` in
  `crates/app/src/ui/keymap.rs`, and `SpectateApp::on_follow_key` for the sidebar.
- What: keys for the chat column, Stats, and the sidebar, beside the transport keys.
- Where: `crates/app/src/shortcuts.rs` maps transport keys only, the Chat, Fill, and Stats controls are
  buttons per the README, and the global key handler already exists at `crates/app/src/ui.rs:11076`
  with nothing to route.
- Effort S. Impact Med.
- Why now: the handler, the states, and the buttons are all in place, so this is wiring rather than a
  new surface.

## Workstreams

Six groups, each small enough for one focused chat. These groups keep the original order; the
status line on each idea says what remains.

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

All three items in "Next three" are built: the room notes (`bda6aff`), the stalled-window trigger
(`a91de8f`), and the installer `--version` read-back (`4a6f33c`). Idea 15, recent channel searches,
is built too (`457e744`, PR #303). No idea in this menu is open.

## What this menu leaves out on purpose

A tray app, themes beyond dark and system, a plugin system, a mobile app, directory browsing, a VOD
library, clips, and moderation tools, all of which `docs/PLAN.md` lists as Never or Probably not. The
multi-stream grid and the alhazen experiment stay in `BRAINSTORM.md` items 18 and 19 as moonshots, and
the `ui.rs` split stays item 11 there: both are larger than one chat's worth of change and both are
already recorded.

## Next three

No `plans/spectate-backlog.md` exists in this branch, so this order comes from the code and the
statuses above. All three are built as of 17 December 2026.

1. Idea 1: add the followers-only and subs-only notes. The parser already carries both flags, so the
   composer only needs a note that shows the room rule before a rejection.
2. Idea 10: add the stalled-window trigger to adaptive quality. It is the one High impact gap, and
   the step-down, the cooldown and the Stats note already ship.
3. Idea 8: call `spectate --version` from the installer smoke. The flag ships, the smoke already
   installs over the previous release, and only the read-back remains.
