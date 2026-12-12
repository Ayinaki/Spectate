# Spectate backlog

The open work, in the order it should be done, with the cause in the code and the test that would prove a fix.

## 1. A failed chat connect and a dropped connection open no row

`chat_notice::is_fault` (`crates/app/src/chat_notice.rs`) opens the notice row for a status with the prefix `Chat unavailable: `, `Twitch: ` or `Reconnecting: `, or for any status that contains `not sent`. The shell writes none of those first three words for a connect failure: `SpectateApp::start_chat` sets `Chat did not connect. Retrying in {}s.` and the `ChatEvent::Disconnected` arm of `SpectateApp::poll_background` sets `Chat disconnected. Reconnecting now.`, so both stay in the header's short label. The two unused prefixes are left over from earlier wording. A refused send, a Twitch refusal and a dropped send do open the row, through `not sent` and through `Twitch: `.

**Fix:** match the two strings the shell writes today, by adding them to `FAULT_PREFIXES` and dropping the two that are never written, or by writing one of the existing prefixes in the shell. Keep `not sent`.

**Test:** `every_real_status_is_classified` in `crates/app/src/chat_notice.rs` should carry the exact shell strings, and a `Notice::follow` test should show the row opening for `Chat did not connect. Retrying in 5s.` and for `Chat disconnected. Reconnecting now.`, then closing after `LINGER`.

## 2. Clicking Live returns to the newest segment, not the chosen Live delay

The click reaches `SpectateApp::jump_to_live` (`crates/app/src/ui.rs`), which takes its margin from `LiveDelay::edge_margin_seconds` and seeks to `live_edge::target`. That target is `live_edge::edge`, which is `range.end - margin` (`crates/app/src/live_edge.rs`). A stream start aims differently: `playback_options` sets `live_start_index` from `LiveDelay::start_index`, a count of segments, which reaches mpv as `--demuxer-lavf-o=live_start_index` (`crates/player/src/mpv.rs`). One value is seconds and the other is segments, so the two agree only on 2 second segments. Nothing on the measured path seeks to the newest segment, so the cause of what he sees is not settled by the code: mpv's `range.end` may sit at the newest playable point rather than at the live edge, or the click may be taking the fallback that calls `go_live`. A live run with Stats open, logging `range.start`, `range.end`, `time_pos` and the seek target, would decide it.

**Fix:** make one value the source for both the load and the click, so a click lands where a load lands, for example by deriving the seek margin from the start index and the measured segment length.

**Test:** a `live_edge` test that `target` lands `end - margin` for Small, Normal and Large, and a store test that a load offset and a click target agree for 2, 4 and 6 second segments.

## 3. The DVR rail handle jumps backward as new parts arrive

The thumb is placed from `live_edge::fraction`, which is `(position - start) / (end - start)` (`crates/app/src/live_edge.rs`), in `SpectateApp::render_player_bar` (`crates/app/src/ui.rs`). The `start` and `end` are mpv's seekable range, and the proxy keeps the playlist to the DVR window by pruning it in `Splicer::append` (`crates/proxy/src/splice.rs`), so both ends of that range move forward as the stream grows. With a playhead that holds still, a range that steps forward lowers the fraction in one frame, and playback then walks it back up. When `live_edge::window` rejects a reading, the rail falls back to `position / duration`, which is a different mapping.

**Fix:** measure the gap to the edge over a fixed span, such as the proxy window the app already mirrors in `update_proxy`, instead of a position inside a moving span.

**Test:** a `live_edge` test beside `fraction` with a fixed playhead and a range shifted forward by one segment, asserting the fraction does not fall.

Whether mpv moves both ends of the range in the same update is not established from the code. A short log of the range each tick would settle it.

## 4. The emote picker should be a grid, in his order

The picker is `SpectateApp::emote_picker_row` (`crates/app/src/ui.rs`), a `flex` strip with `overflow_x_scroll`, fed by `emote_picker_matches` from `seven_tv_channel` and then `seven_tv_global` through `emote_ranked` (`crates/chat/src/emote_picker.rs`). The channel set there is already a merge of 7TV, FFZ and BTTV, because `start_seven_tv` stores `merge_sets(&ffz, &bttv, &seven)`. His own channel emotes have no source in the tree: `SevenTv` offers `channel_set` and `global_set` only, and nothing looks up a set by his login. His sub emotes have no source either: `LOGIN_SCOPES` (`crates/twitch/src/device.rs`) holds no emote scope, and no code calls a Helix emote endpoint. No recently used list exists; the nearest saved list is `ChatFilters::logins` on `Settings` (`crates/store/src/lib.rs`).

**Fix:** three parts. A wrapping grid in `emote_picker_row`, with the groups in his order. A section order in `emote_picker_matches`: the channel 7TV set, then his own channel emotes, then his sub emotes, then the recent row. New fetching for the two extra sets, and a small capped list of recent names on `Settings`, written in `pick_emote`.

**Test:** an `emote_ranked` test that the groups come out in that order and that a recent name does not repeat, a store test that the recent list survives save and load, and, for the grid, a test over a small layout function moved into `crates/chat/src/emote_picker.rs`, because `emote_picker_row` needs a window.

## 5. The partly done ideas

### 5.1 Followers-only and subs-only chat notes

`RoomModes` (`crates/chat/src/irc.rs`) already carries `followers_only` and `subs_only`, and `room_state_from_tags` fills them from each `ROOMSTATE`. The app keeps them in `chat_modes` and uses them in one place only: the composer's emote-only note at `crates/app/src/ui.rs:23400`. A refusal does name the case, through `rejected_send_notice`, but the viewer learns nothing before a send. The follow age is dropped on the way in: `RoomStateUpdate::followers_only` is an `Option<bool>`, so a minimum follow age cannot appear without widening that field.

**Fix:** one `composer_hint(&RoomModes)` beside `rejected_send_notice`, naming a subs-only room, then a followers-only room, then the emote-only note, then the plain prompt.

**Test:** a `composer_hint` test for the four cases and for the order when both flags are set. The parser side is covered already by the `roomstate` tests in `crates/chat/src/irc.rs`.

### 5.2 A stalled-window trigger

The adaptive quality step reads frame drops only: `AdaptiveQuality::sample` (`crates/app/src/adaptive.rs`) sums the drop counters over `ASSESS` and steps on that. A picture that freezes is caught later and only as a recovery trigger, by `STALL_LIMIT_MS` in `crates/player/src/mpv.rs` through `Mpv::is_healthy`, which the poll loop uses to schedule recovery. So a decoder that holds one frame steps nothing down while the recovery is being armed.

**Fix:** give `sample` the playhead, step down when `time_pos` has not moved for a short window, and record the cause on the step, as a `Cause` beside the drop count.

**Test:** `a_frozen_picture_steps_down_before_the_recovery` in `crates/app/src/adaptive.rs`, one sample per second at a fixed position with no drops, expecting one step down before the recovery limit, and `a_moving_picture_is_not_a_stall`.

### 5.3 The installer check reads the app's own `--version`

`--version` works with no window: `crates/app/src/cli.rs` maps it to `Parsed::Version`, and `main.rs` prints the version and returns before the log, the settings and the single-instance check. The installer workflow does not use it. The `Read the install back` step in `.github/workflows/installer.yml` reads `DisplayVersion` from the uninstall key and compares that with the version input, so a build that reports something else, or nothing, still passes.

**Fix:** in that step, run the installed `spectate.exe --version` and compare its first word with the version input. The release binary is a GUI subsystem program, so the run needs a redirect to capture the text.

**Test:** the step itself, renamed for what it now checks. `version_still_short_circuits_everything_after_it` in `crates/app/src/cli.rs` already covers the flag.

## 6. The items that need his eyes

These have no cause to fix. The code path exists and the result is unknown until it runs, so each one is a check rather than a change. The steps are already written.

- The eight hand checks in `docs/HAND_CHECK_0_1_19.md`: a seek while live and a quality switch while rewound, the step buttons, a long live pause then Live, an ad break with the proxy on, a reply quote, the chat error row, the failure line in fullscreen, and the rail handle.
- The grey screen questions in `docs/PLAN_GRAY_SCREEN_2026-12-12.md`, which that page lists as unsettled without a run, with a suggested order that starts with no product change.
- The five lines the changelog records as unverified: a pairing login, the login card keyboard, Copy diagnostics, F1 over a live stream, and a panic in a release build.
- The status lines in `docs/PLAN.md`: chat sending and its local echo, the 20 sends in 30 seconds, the pairing login against a real account, and the three-channel run, monitor movement and token-expiry recovery.

**Test:** each check is its own test. Record the result in the document that holds the steps, and open an item here for anything that fails.
