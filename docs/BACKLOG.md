# Spectate backlog

Current state of the work from the 11 December report, plus the checks that need
a real window. Fixed items keep the commit that fixed them and the file and line
that holds the behaviour. Open items say what is left.

## 1. The DVR rail handle jumps backward as new parts arrive

Fixed by `e57e8bd` and `ca96c6c`.

The rail measures the gap to the edge over a fixed span: `live_edge::span` at
`crates/app/src/live_edge.rs:116`, `position_at` at `:127`, and `fraction` at
`:136`. The span comes from the proxy window, not from the moving seekable range.
A drag follows the pointer, keeps the press span, and seeks only on release
(`crates/app/src/ui.rs:21750`, `:21758`, and the rail handlers in
`render_player_bar`).

Tests: `a_new_segment_does_not_move_the_handle` (`live_edge.rs:551`),
`a_held_press_does_not_move_when_the_window_slides` (`:571`), and
`a_live_seek_drag_follows_the_pointer_and_keeps_its_span` (`ui.rs:34287`).

The old report: the thumb was placed from `fraction` over mpv's moving seekable
range, so a new segment lowered the fraction in one frame. When `live_edge::window`
rejected a reading, the rail fell back to `position / duration`, a different
mapping.

Still needs a real window: the rail under a real pointer. See section 4.

## 2. The partly done ideas

### 2.1 Followers-only and subs-only chat notes

Fixed by `bda6aff`.

`composer_hint` at `crates/app/src/ui.rs:30102` names a subs-only room, then a
followers-only room, then an emote-only room, then the plain prompt. Test:
`a_room_mode_names_itself_in_the_composer` at `ui.rs:32882`.

The old report: the app read `followers_only` and `subs_only` but only the
emote-only note appeared before a send, and a follow age was dropped on the way in.

### 2.2 A stalled-window trigger

Fixed by `a91de8f`.

`AdaptiveQuality::sample` in `crates/app/src/adaptive.rs` now takes the playhead
and steps down after `STALL` (`adaptive.rs:34`), with `Cause::Stall` at `:45`.
The UI passes `time_pos` and names the step in Stats (`crates/app/src/ui.rs:21303`).

Tests: `a_frozen_picture_steps_down_before_the_recovery` (`adaptive.rs:586`) and
`a_moving_picture_is_not_a_stall` (`:623`).

The old report: the step read frame drops only, so a frozen picture reached the
player's recovery path without lowering quality.

Still needs a real window: the live adaptive quality step. See section 4.

### 2.3 Installer smoke read-back

Fixed by `4a6f33c`.

The `Read --version back` step at `.github/workflows/installer.yml:155` runs the
installed `spectate.exe --version` and compares its first word with the workflow
input, instead of reading `DisplayVersion` from the uninstall key.

### 2.4 Emote picker grid, search, favourites, and keyboard access

Fixed by `049b56f`, `c239341`, and `5fd2880`. The picker was the old backlog
item 4, "The emote picker should be a grid, in his order", and its fixed entry
was dropped when the backlog was rewritten.

The picker is a wrapping grid with recent picks first, then the channel's 7TV
set, its Twitch emotes, and the viewer's own and sub emotes (`emote_picker` in
`crates/chat/src/emote_picker.rs`). It has a search field, a source rail,
persisted favourites, loading and retry cells, and a 512-cell budget shared
across the sections. Keyboard access opens it into the search field, traps Tab
between the field and the grid, keeps the selected cell visible, inserts with
Enter, and closes with Escape (`crates/app/src/ui/picker_keys.rs`). Proof and
the remaining screen-reader gap are in `docs/a11y/fixes-2026-12-14.md`
findings 6, 7, 9, and 10.

## 3. Open code and docs work

These items are documented and can be done without a real window. The checks
that need one are in section 4.

- Grey screen removal (`docs/PLAN_GRAY_SCREEN_2026-12-12.md`): steps 2, 3, 4, 5,
  6, 7, and 8 are built. The video host class has no system brush (`a0f85f8`,
  PR #298), the second pane hides its host until its first frame (`ecd0a11`),
  the proxy retries a failed segment fetch once (`9292563`) and an init section
  once (`c7f5b0d`), and the non-fatal live end sets a reconnect notice with
  Retry (`5774384`, PR #301). Steps 4, 5, and 7 are built (`6e9ad47`,
  PR #302): the held frame is a GPUI still drawn while the host is hidden, kept
  across a restart or channel switch and cleared on a terminal stop, captured
  before a quality switch, and refreshed on the first `PlaybackRestart` after
  each `FileLoaded`. Step 7's ignored real-mpv test
  `a_segment_failure_keeps_the_last_frame` is in `crates/player/tests/last_frame.rs`
  and runs headlessly with the pinned mpv and ffmpeg. Step 1 needs a window
  capture. The still paint and the notice in fullscreen still need a window run.
- Session extraction (`docs/session-extraction.md`): steps 1 to 4 are built.
  Step 1 (`77c0c77`, PR #299) moved `PlaybackSession`, `QualityChips`, and the
  break helpers to `crates/app/src/session.rs`. Steps 2 to 4 added
  `SessionEvent`, `SessionAction`, and `PlaybackSession::apply` there, moved
  the recovery clock and ladder out of `SpectateApp`, and made a proxy stop a
  session event that drops the proxy and returns to the direct break state.
- Screen reader provider (`docs/a11y/provider-plan.md`): step 0 is built;
  steps 1 to 7 are open. Step 0 is the pure description tree in
  `crates/app/src/a11y.rs` (built in `render` from the same visibility rules as
  the paint, published as a versioned snapshot, with unit tests for ids, roles,
  names, values, versioning, and one node per focus stop). Steps 1 to 7 need
  the provider adapter, a live Narrator or NVDA check, and the open decision on
  the second `windows` major.
- Recent channel searches (`docs/FEATURE_IDEAS_2026-12.md` idea 15): built
  (`457e744`, PR #303). Settings keeps six recent queries and the search popup
  lists them when the channel field is empty. The popup rows and keyboard flow
  still need a window run.

## 4. Checks that need a real window

No code change can close these. Each needs one run on Ayin's machine.

- Fullscreen failed-playback line and Retry: force the stop with `SPECTATE_FORCE_PLAYER_STOP`, or cut the network while live, then read the bar in fullscreen. Proves it when the bar shows `The video player did not start. Retry the stream. Retrying in Ns.` with a `Retry` button that reads `Trying...` on press. Steps in `docs/CHECK_0_1_36.md` step 7.
- Live delay runway and adaptive quality step: jump to live at Small, Normal and Large, and freeze the picture. Proves it when the picture does not stop at the edge, the log has no demuxer wait under 0.4 seconds, and Stats shows `stepped down to <quality>: stalled picture` before the reconnect. Steps in `docs/CHECK_0_1_36.md` steps 1 to 3.
- Drag rail under a real pointer: press the rail, drag across the window while new segments arrive, and release. Proves it when the handle follows the pointer without jumping, keeps its span during the drag, and seeks once on release.
- Emote images over a real 7TV channel: open a busy channel with 7TV emotes, watch chat, open the picker, and look at images seen before and images seen for the first time. Proves it when repeats draw at once, new emotes show a loading cell and then their image, and `%APPDATA%\Spectate\emote-cache` grows by well under a hundred files in two minutes. Steps in `docs/CHECK_0_1_36.md` step 6.
- Grey-screen still and reconnect notice: switch quality and channel while live, then force a non-fatal live end in fullscreen. Proves it when the last frame stays on the surface instead of black during the reload, and the reconnect notice with Retry is readable over the video in fullscreen. Steps 4, 5, 7, and 8 are built (`6e9ad47`, PR #302; `5774384`, PR #301); none of these has been seen in a window. The real-mpv last-frame screenshot after a segment failure is covered by the ignored `a_segment_failure_keeps_the_last_frame` test.
- Recent channel searches: clear the channel field and click it or press Ctrl+L, choose a recent query, then pick a result. Proves it when recent rows show only with an empty field and existing history, Enter or a click returns the query to the field and searches, and choosing a result moves that query to the top (`457e744`, PR #303).

## 5. Other checks that still need eyes

- The eight hand checks in `docs/HAND_CHECK_0_1_19.md`: a seek while live and a quality switch while rewound, the step buttons, a long live pause then Live, an ad break with the proxy on, a reply quote, the chat error row, the failure line in fullscreen, and the rail handle.
- The grey screen questions in `docs/PLAN_GRAY_SCREEN_2026-12-12.md`, which that page lists as unsettled without a run, with a suggested order that starts with no product change.
- The five lines the changelog records as unverified: a pairing login, the login card keyboard, Copy diagnostics, F1 over a live stream, and a panic in a release build.
- The status lines in `docs/PLAN.md`: chat sending and its local echo, the 20 sends in 30 seconds, the pairing login against a real account, and the three-channel run, monitor movement and token-expiry recovery.

Each check is its own test. Record the result in the document that holds the steps, and open an item here for anything that fails.
