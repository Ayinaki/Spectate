# Three plans, 2026-12-12

The last missing piece of three partly shipped ideas: the followers-only and subs-only notes, the
stalled-window trigger, and the installer smoke read-back.

Status on 15 December 2026: ideas 1 and 2 are built; idea 3 is still open.

- Idea 1, room notes: `bda6aff` (`composer_hint` at `crates/app/src/ui.rs:30046`, test at `ui.rs:32740`).
- Idea 2, stalled-window trigger: `a91de8f` (`STALL` and `Cause::Stall` at `crates/app/src/adaptive.rs:34` and `:45`, tests at `:586` and `:623`).
- Idea 3, installer `--version`: still open. The `Read the install back` step in `.github/workflows/installer.yml` (lines 155 to 181) still compares `DisplayVersion` from the uninstall key (line 176) and never runs `spectate.exe --version`.

## Where this was read

The code below is from `origin/main` at `70386f6`. No file this plan cites changed on `origin/main`
after `70386f6`, so every line number still holds. The status lines are from
`87d770e` on `docs/feature-ideas-2026-12-11`; the copy of `docs/FEATURE_IDEAS_2026-12.md` on
`origin/main` has the "Next three" section but no status lines. No cargo command ran, no test ran, no
app or installer started.

## Idea 1: Followers-only and subs-only notes

### What ships today

`crates/chat/src/irc.rs` carries all four room modes. `RoomModes` (line 59) holds `emote_only`,
`slow_seconds`, `followers_only` and `subs_only`, and `RoomModes::apply` (line 68) changes only the
tags one `ROOMSTATE` line carried. `room_state_from_tags` (line 317) reads `emote-only`, `slow`,
`followers-only` and `subs-only`. `crates/chat/src/client.rs` sends `ChatEvent::RoomModes` for each
`ROOMSTATE`.

The app keeps that state in `SpectateApp::chat_modes`, through the `ChatEvent::RoomModes` arm in
`crates/app/src/ui.rs`. The composer uses it once: the empty placeholder at line 23400 names an
emote-only room and nothing else. `SpectateApp::chat_send_wait` (line 15670) drives the slow-mode
countdown. `rejected_send_notice` (line 26225) lists `msg_followersonly`, `msg_followersonly_followed`,
`msg_followersonly_zero` and `msg_subsonly`, so a refusal is shown as `Twitch: ...`.

Unverified: that Twitch sends `followers-only` and `subs-only` on the join `ROOMSTATE`, that it
sends only changed tags afterwards, and what the `followers-only` value means. The comment on
`RoomStateUpdate` says `-1` is off, `0` is any follower and a positive value is a minimum follow age
in minutes, but that is a project statement, not a capture. A recorded `ROOMSTATE` sequence from a
live join would confirm all three.

### What is missing

No note names a followers-only or subs-only room. A viewer sees the rule only after Twitch refuses a
send, even though `chat_modes` already holds both flags.

### The smallest change

Add one free function beside `rejected_send_notice` in `crates/app/src/ui.rs`:

```rust
fn composer_hint(modes: &RoomModes) -> &'static str
```

Return "Subs-only room" when `subs_only` is set, then "Followers-only room" when `followers_only` is
set, then "Emote-only room. Send an emote", then "Send a message". Replace the
`if self.chat_modes.emote_only` branch at line 23400 with a call to it.

The send path does not change: a viewer can still send and let Twitch judge the room, which is what
idea 1 asks for. A local block cannot work, because the client has no Twitch native emote list.

The follow age cannot appear in the note. `RoomStateUpdate::followers_only` is an `Option<bool>`
(line 92), so `room_state_from_tags` throws the minute value away at line 321. Showing "follow for 10
minutes" would widen that field, `RoomModes`, `apply` and three parser tests. Keep it out of this
change unless the owner wants the age.

### The test that would prove it

`a_room_mode_names_itself_in_the_composer`, in `mod tests` in `crates/app/src/ui.rs`, beside
`only_a_shown_notice_takes_the_composer_line` (line 28542). It asserts the four strings and the order
when subs-only and followers-only are both on.

Parser coverage already exists in `crates/chat/src/irc.rs`: `parses_roomstate_and_ping` (line 606),
`roomstate_followers_off_and_missing_tags` (line 630) and
`a_later_roomstate_only_changes_the_tags_it_carries` (line 644).

### What could break

The change is a string in a width-sensitive bar. Check the placeholder at the minimum window size and
at the compact chat width, on both chat backgrounds.

Check by hand: join a followers-only room and a subs-only room and confirm the note appears before
typing; send anyway and confirm the note and the `Twitch: ...` refusal agree; ask a mod to switch a
mode and confirm the note changes without a rejoin. A room can be both followers-only and subs-only,
so confirm the chosen order matches what viewers expect.

Unverified: that Twitch answers a followers-only send with `msg_followersonly` or one of the other
three ids in the list. A refused send in a test room would confirm it.

### Cost

2 to 3 hours, including a hand check in two live rooms. The helper, the call site and the unit test
are about an hour. The follow age would add 2 to 3 hours.

## Idea 10: Stalled-window trigger

### What ships today

`crates/app/src/adaptive.rs` steps quality down on frame drops. `AdaptiveQuality::sample` (line 86)
turns the change in mpv's summed drop counters over a 10 second window (`ASSESS`, line 13) into
`Step::Down` or `Step::Up`, with a 6 second warmup (line 20), a 30 second cooldown (line 24) and a 60
second clean streak before a step up (line 27).

`SpectateApp::adaptive_quality` (`crates/app/src/ui.rs:18687`) runs from the poll tick, sums
`stats.dropped_frames` and `stats.decoder_dropped_frames`, calls `sample`, finds the next rendition
with `quality_step_target` and applies it. The note is stored in `self.adaptive_note` as "stepped
down to {label}: dropped frames" and shown in Stats.

A frozen picture is detected, but only as a recovery trigger. `crates/player/src/mpv.rs` uses
`STALL_LIMIT_MS` (10 seconds, line 43) in `report_is_live` (line 311) and exposes it through
`Mpv::is_healthy`. The poll loop in `crates/app/src/ui.rs` notices `!mpv.is_healthy()` around line
14371, captures the hold frame, logs mpv's tail and calls `schedule_recovery`.

The position is already there: `BackendStats.time_pos` in `crates/player/src/lib.rs`, filled from
mpv's `time-pos` property.

### What is missing

`sample` never sees `time_pos`, so a decoder that stops advancing while mpv still answers its pipes
produces no new drops and no step. The app waits the full 10 seconds and reconnects, instead of
trying one rendition lower after a few seconds.

### The smallest change

In `crates/app/src/adaptive.rs`, `AdaptiveQuality::sample`:

- add `STALL: Duration = Duration::from_secs(6)`;
- add `last_pos: Option<f64>` and `pos_since: Duration`;
- take `position: Option<f64>`; when it has not changed for `STALL` after `WARMUP`, with no pin, no
  floor and no cooldown, clear the drop window, set the cooldown and return a step down;
- reset the anchor on any position change, in `reload` and in `reset`.

Return a cause with the step, `enum Cause { Drops, Stall }`, so the note stays true: "stepped down to
{label}: stalled picture". `SpectateApp::adaptive_quality` passes `stats.time_pos` and matches the
cause.

Six seconds is a choice. The recovery limit is 10 seconds, so a shorter stall step is the only way to
act before the reconnect. It must also be longer than a normal gap between position reports, which
the proxy fixture can show.

Unverified: that a stalled decoder keeps `time-pos` frozen while the drop counters stay flat. The
existing `smoke-stall` job (`docs/PLAN.md:430`) freezes the playlist, not the decoder. A live run or
a poll log would confirm the shape.

### The test that would prove it

`a_frozen_picture_steps_down_before_the_recovery` in `mod tests` in `crates/app/src/adaptive.rs`,
beside `Runner` (line 171). Feed one sample per second with a fixed position and zero drops, then
assert exactly one `Step::Down` after `WARMUP + STALL` and before 10 seconds, with `Cause::Stall`.

`a_moving_picture_is_not_a_stall` in the same module asserts no step while the position advances.

The pause guard lives in `adaptive_quality`, not in the engine, so keep a hand check for pause. A
pure pause helper would make it testable, but that is more code than the gap needs.

### What could break

A false step restarts the proxy and costs the viewer a few seconds, so the guards matter more than
the step. A pause, an ad break, a proxy reload, a rewind and a VOD that reaches its end all move or
freeze `time_pos` without a struggling decoder.

Check by hand: live with the proxy on and off; a real or fixture ad break; a 20 second pause and
resume; a live rewind, then a stall; a load that fails and retries.

Unverified: that a normal live segment gap never reaches six seconds. A poll log of `time-pos` at
the live edge would confirm the margin.

### Cost

4 to 6 hours. One to two on `adaptive.rs` and its tests, one on the call site and the note, and two
on a live pass with the proxy and the ad cases.

## Idea 8: Installer smoke reads `--version`

### What ships today

`spectate --version` works. `crates/app/src/cli.rs` maps `-V` and `--version` to `Parsed::Version`
(line 57), and `version_still_short_circuits_everything_after_it` (line 217) covers it.
`crates/app/src/main.rs` calls `cli::parse` at line 112, and `print_version` (line 51) prints
`spectate {CARGO_PKG_VERSION} ({os}-{arch}, {debug|release})` and returns before the log, settings and
the single-instance check. The version is `0.1.19` in `crates/app/Cargo.toml`, and
`scripts/package-windows.sh` (lines 14 to 17) refuses a `VERSION` that differs from it.

The installer smoke exists. `.github/workflows/installer.yml`, job `smoke`, installs the previous
release (step at line 54), installs the new build over it (line 120), then runs `Read the install
back` (line 155). That step checks `%LOCALAPPDATA%\Programs\Spectate\spectate.exe` and
`tools\mpv\mpv.exe`, reads `DisplayVersion` from
`HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{8F3C2A1E-6B7D-4C9A-9E21-5D4B7A0C3F62}_is1`
(line 173), compares it to the dispatch input and prints "install and registry read-back passed"
(line 181).

Unverified: that Inno Setup writes `DisplayVersion` under that key with the `_is1` suffix.
`installer/spectate.iss` sets `AppId` (line 12) and `AppVersion` (line 15), which is where the value
would come from, but only a real install or a passing smoke log proves the key. One dispatched run,
or an installer log from a previous run, would confirm it.

### What is missing

The read-back trusts the uninstall registry, not the executable. CI never runs the installed
`spectate.exe --version`, so a build that starts and reports the wrong version, or no version, still
passes.

### The smallest change

One file: `.github/workflows/installer.yml`, step `Read the install back` (line 155). Replace the
registry compare at lines 173 to 181 with a run of the installed exe:

```powershell
$out = Join-Path $env:RUNNER_TEMP 'version.txt'
$p = Start-Process -FilePath $exe -ArgumentList '--version' -Wait -PassThru `
  -NoNewWindow -RedirectStandardOutput $out
if ($p.ExitCode -ne 0) { throw "spectate --version exited $($p.ExitCode)" }
$line = (Get-Content $out -Raw).Trim()
if ($line -match '^spectate (\S+) ') {
  $found = $Matches[1]
} else {
  throw "unexpected version line: $line"
}
if ($found -ne $env:VERSION.TrimStart('v')) {
  throw "expected $($env:VERSION.TrimStart('v')), got: $found"
}
Write-Host "install and --version read-back passed: $line"
```

Use `Start-Process -RedirectStandardOutput` rather than `& $exe --version`, because the release
binary is a GUI subsystem program (`#![windows_subsystem = "windows"]` at the top of
`crates/app/src/main.rs`) and PowerShell does not reliably capture a GUI process's stdout.

Unverified: that the redirect is needed, and that it works. Running the installed exe both ways on
Windows would confirm it.

No Rust change is needed. Keep the registry read in `Install the previous release` (line 110): a
dispatch whose previous release predates 0.1.18 needs it.

Update the two places that describe the old check in the same change: the job comment at lines 41 to
43 and the `Installer / smoke` row in `docs/PLAN.md` (line 437).

### The test that would prove it

The CI step itself, renamed `Read --version back`, in `.github/workflows/installer.yml`. It asserts
the version token from the installed exe equals the dispatch input. The step is the test. Nothing is
needed in Rust, because `version_still_short_circuits_everything_after_it` already covers the flag.

### What could break

If PowerShell cannot capture the GUI process's stdout, the step fails for the wrong reason. Run the
installed exe with and without the redirect before merging.

The registry stanza also proved the uninstall entry exists. Dropping it loses that check. Keep a
`Test-Path` of the key if the entry matters.

Check by hand: one dispatched run of the Installer workflow for a version whose previous release is
published. It needs no GPU and takes about 15 minutes. Confirm the app is stopped before the read
(the step already stops `spectate`) and that `--version` answers while another copy runs, which it
should because it returns before the single-instance check.

Unverified: that the installer launches the app after a silent install, which is why the step stops
it. The workflow comment says so; the `[Run]` section of `installer/spectate.iss` or a smoke log
would confirm it.

### Cost

1 to 2 hours, plus one dispatch. The edit and the two doc lines are under 30 minutes; the rest is the
run and its log.

## Which first

Do idea 1 first. It is the smallest complete change: one helper, one call site and one unit test, in
code that already carries both flags. It also closes a gap a viewer meets in the first room they
join, before any live or CI setup is needed.

Suggested order: idea 1, then idea 8, then idea 10. The installer smoke is next because it is one
workflow step and one dispatch, with no product risk. The stalled-window trigger is last because it
needs a live pass with the proxy and ad cases, and a false step is visible to the viewer.
