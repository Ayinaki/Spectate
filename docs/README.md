# Spectate documentation

The dated records below describe the state on their own date and may not match `main` today.

## Getting started

- [README.md](../README.md): the live front page, with install steps, a quick start, the keyboard shortcut and settings tables, the files and data paths, troubleshooting, the performance numbers and the build steps.
- [PERFORMANCE.md](PERFORMANCE.md): the live page of measured numbers, with the command and date for each run: live playback against a browser, the 10,000 line chat stream, list splice cost, chat at a busy channel rate, proxy fault and playlist timings, proxy live passes and memory, the live edge probe, and a headless Chromium plain list case, plus what none of them measure.
- [CHANGELOG.md](../CHANGELOG.md): the live release record, newest first, with one section per release.
- [release-0.1.45.md](release-0.1.45.md): the 0.1.45 release notes, the tag and publish commands, the three asset names and sizes, the checksum, and the checks only the owner can do in an installed build.
- [release-0.1.27.md](release-0.1.27.md): the 0.1.27 release notes, the tag and publish commands, the three asset names, and the checks only the owner can do in an installed build.
- [TROUBLESHOOTING.md](TROUBLESHOOTING.md): the live guide to the failures a viewer can meet, from a frozen picture and missing emotes to a 502 from the local proxy and a window that does not open, with what each one means and what to do next.

## Design

- [PLAN.md](PLAN.md): the live project plan, with the product scope, the nine design decisions, the crate layout and the M0 to M4 milestones.
- [BACKLOG.md](BACKLOG.md): the live backlog, with the current state of each 11 December row, the commit and code line for each fix, the open code and docs work, and the checks that need a real window.
- [PROTOCOL.md](PROTOCOL.md): the live wire reference for Twitch playback, covering the playback access token, the usher, the media playlist, the ad break, VOD playback and the local proxy, as observed from the browser clients on 29 November 2026.
- [RESEARCH.md](RESEARCH.md): the research notes from 29 November 2026 behind the player, recording what the two browser extensions do, what each video route costs, and what to test before a change; they are a dated record, and the decisions that followed live in `PLAN.md`.
- [session-extraction.md](session-extraction.md): a design proposal to move one channel's playback lifecycle out of `ui.rs` into a `session.rs` module, with the boundary, the shapes and the move order written out; step 1 moved `PlaybackSession` and the break helpers to `crates/app/src/session.rs`, and steps 2 to 4 are still a plan.

## Features

- [BRAINSTORM.md](../BRAINSTORM.md): a dated record from 5 December 2026, a menu of 17 ranked follow-ups and two moonshots after release 0.1.3, each with its effort, impact and first slice; many have shipped since.
- [FEATURE_IDEAS_2026-12.md](FEATURE_IDEAS_2026-12.md): a dated record from 11 December 2026, a menu of 17 ideas in six workstreams, each with its effort, impact, code location and a status line checked against 0.1.19, with the status lines updated on 17 December 2026.

## Plans

- [PLANS_2026-12-11.md](PLANS_2026-12-11.md): a dated record from 11 December 2026, a plan for six backlog items with the cause and the proof for each, read from `origin/main` at `3871028`; all six are built, with the fixing commits listed in the file.
- [PLAN_GRAY_SCREEN_2026-12-12.md](PLAN_GRAY_SCREEN_2026-12-12.md): a dated record from 12 December 2026, a plan for the six places the picture can go flat during a restart, a failed proxy path or a quality switch, with the smallest fix and a named test for each; the video host class, second-pane host rule, and proxy retries are built, while the GPUI still steps and step 8's non-fatal live-end notice are open.
- [PLANS_NEXT_THREE_2026-12-12.md](PLANS_NEXT_THREE_2026-12-12.md): a dated record from 12 December 2026, a plan for the last missing piece of three partly shipped ideas, the followers-only and subs-only notes, the stalled-window trigger and the installer smoke read-back, read from `origin/main` at `70386f6`; all three are built (`bda6aff`, `a91de8f`, `4a6f33c`).

## Records

- [DOCS_TRUTH_2026-12-11.md](DOCS_TRUTH_2026-12-11.md): a dated check from 11 December 2026 of `PLAN.md`, `PROTOCOL.md` and `RESEARCH.md` against the code at release 0.1.19, with 55 findings and their proof.
- [README_TRUTH_2026-12-11.md](README_TRUTH_2026-12-11.md): a dated check from 11 December 2026 of the root README against the code and the changelog, with 11 corrections and their proof.
- [AUDIT_CHAT_RATE_2026-12-14.md](AUDIT_CHAT_RATE_2026-12-14.md): a dated record from 14 December 2026, what one chat row costs on a 964 name channel set, 0.92 microseconds for the row path against 7.5 rows a second delivered, the 512 event queue that bounds the socket thread, and the change that keeps the newest rows when it overflows.
- [CHECK_0_1_36.md](CHECK_0_1_36.md): a ten minute pass from 14 December 2026 on a busy live channel for the four changes between 0.1.27 and 0.1.36 that no test can settle, with the live edge at each delay setting, the LIVE readout slot, the emote image repeats and the player bar peek; each step says what good and what a fault looks like, and it names the debug variable that forces the failed playback line.
- [HAND_CHECK_0_1_19.md](HAND_CHECK_0_1_19.md): a dated record, the hand check list for build 0.1.19, with eight numbered groups for a live seek, the step buttons, a long pause, an ad break, a chat quote, the chat error row, the failure line in fullscreen and the rail handle, the failed-connect gap that 0.1.27 closed, and none of the checks tried yet.
- [manual-check-2026-12-09.md](manual-check-2026-12-09.md): a dated checklist from 9 December 2026, 20 steps in five groups for login, keys and focus, sleep and network, launch, and quality and chat, written against that day's build.
- [STALL_PROBE_2026-12-14.md](STALL_PROBE_2026-12-14.md): a dated record from 14 December 2026, seven 150 second runs through the proxy on four live channels at two renditions, with the tool that measures them, the table, and what the segment length says about the runway behind the live edge.
- [a11y/gpui-path.md](a11y/gpui-path.md): a dated study from 9 December 2026 on giving Spectate a screen reader, comparing a gpui upgrade that carries accesskit with a Windows provider on the existing window, with line numbers tied to `d9c0808`.
- [a11y/fixes-2026-12-14.md](a11y/fixes-2026-12-14.md): a dated record from 14 December 2026, nine findings with their severity and disposition, and the five keyboard, focus, contrast and naming fixes that shipped.
- [a11y/provider-plan.md](a11y/provider-plan.md): a build plan from 14 December 2026 for the Windows provider the last item needs, with the objects to offer, the order to build them so a wrong table cannot hang a reader, the Narrator steps that prove each one, and what no test here can show; nothing in it is built.

## Evidence

- [evidence/dual-pane-2026-12-10/](../evidence/dual-pane-2026-12-10/): a dated record from 10 December 2026, screenshots and notes from the first two-pane live run, showing pane focus, the per-pane quality drawer and mute.
- [evidence/dual-pane-ad-skip-2026-12-10/](../evidence/dual-pane-ad-skip-2026-12-10/): a dated record from 10 December 2026, screenshots and a request log that show an ad break skipped in both panes and in one pane on the fixture.
- [evidence/dual-pane-followup-2026-12-10/](../evidence/dual-pane-followup-2026-12-10/): a dated record from 10 December 2026, screenshots and a ten-minute sample table for the channel bar, the split close control and pane 2 recovery.
- [evidence/dual-pane-proxy-2026-12-10/](../evidence/dual-pane-proxy-2026-12-10/): a dated record from 10 December 2026, screenshots, notes and a sample table for one proxy per pane during an ad break and a ten-minute live run.
- [evidence/dvr-cache-2026-12-10/](../evidence/dvr-cache-2026-12-10/): a dated record from 10 December 2026, five-minute measurements for the three DVR windows, with the cache size each one needs.
- [evidence/dvr-cap-guard-2026-12-10/](../evidence/dvr-cap-guard-2026-12-10/): a dated record from 10 December 2026, a passing cap test and a signed-out screenshot run for the DVR window choice.
- [evidence/soak-2026-12-09/](../evidence/soak-2026-12-09/): a dated record from 9 December 2026, a 101-minute driven soak with its sample table and the verdict that memory does not leak.
- [images/](images/): the two live screenshots, the home view and a stream, that the root README shows.
