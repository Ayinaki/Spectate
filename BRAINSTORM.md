# Spectate: follow-ups after 0.1.3

Last updated: 2026-12-05.

This is a menu, not a plan. Nothing below is started.

## Where the project stands

Spectate is a native Windows Twitch viewer in Rust and GPUI. mpv plays the video in its own window, `spectate-twitch` owns tokens, playlists, and ad switching, `spectate-chat` owns IRC and the native plus 7TV emote resolver, `spectate-app` owns the shell, and `spectate-store` owns settings and sealed tokens.

0.1.3 shipped the chat composer, per-channel audio, VOD speed, and the chat text-scale slider, and it pruned features that did not earn their space: the replay activity strip, the nearby message preview, chat copy, Moment bookmarks, click-to-seek replay times, and density tiers. After 0.1.3, PR #11 removed the per-message VOD chat timestamps and merged as `482da8f`. The post-0.1.3 removals, including the chat timestamps, are still in the published 0.1.3 installer; they reach users with the next release.

The weak spots that showed up in this work:

- No recorded install or update pass exists; the build is unsigned; and the v0.1.3 tag sat before its merge, which produced notes for the previous release.
- `crates/app/src/ui.rs` is 12,265 lines and owns chat, playback, auth, settings, and every popup, so each removal in this session touched one large file.
- Seven live checks in the README are still open. The open-checks item takes them one at a time.

Ranking basis: value to the shipped product now. The release path comes first because a broken installer or a wrong release record reaches every user, then user-facing gaps, then maintenance work, then polish and far bets. Effort is S (one focused change), M (a few coupled changes), or L (a new subsystem or a broad refactor).

There are no open issues and no TODO or FIXME markers in the tree, so this list comes from the docs, the code, and this session.

## Ranked follow-ups

### 1. Installer and updater smoke test, with a `--version` flag (new)

- What: prove a clean install, an in-place upgrade, and version reporting on Windows.
- Where: `crates/app/src/main.rs` has no argument parsing, so add `spectate.exe --version`. The installer workflow can then run the installer silently on a `windows-latest` runner and read the version back.
- Effort M. Impact High.
- Why now: no recorded install or update pass exists, and 0.1.3 shipped without one. The updater is the path every future release depends on.
- First slice: land the flag first, then the job that installs, upgrades over the previous release, and confirms settings survive. A runner has no GPU, so playback there only proves the software decode path; keep a real install and playback as a manual check.

### 2. Sign the installer and verify the signature before running it (new)

- What: give the executable an Authenticode signature and refuse an installer whose publisher does not match.
- Where: `scripts/package-windows.sh` signs in CI, `crates/app/src/win32.rs` checks the signature with `WinVerifyTrust` behind a safe wrapper, and `update.rs` calls that wrapper before `launch()`.
- Effort M. Impact High.
- Why now: the README warns that Windows may show a SmartScreen prompt, and the updater checks SHA-256 from the same release metadata. That catches a corrupted download, not a tampered release. A publisher check closes that gap.
- First slice: sign in CI through an OSS signing service or a certificate the project owns, then verify the signature and publisher in the updater. The certificate is an external cost, so this needs a decision before code.

### 3. Tag releases from merged main with a script (new)

- What: create the release tag after the release PR merges, on the merge commit that `main` now points at.
- Where: `.github/workflows/release.yml` generates notes with `--generate-notes` on a tag push, and no release script or checklist exists. A small `scripts/tag-release.sh` should fetch, require a clean `main`, and create the annotated tag at `origin/main`'s tip.
- Effort S. Impact High for every release.
- Why now: the v0.1.3 tag sat on `c0ffae2`, the release commit before the PR #10 merge `7e610b3`, so `--generate-notes` described 0.1.2 and PR #9. A reachability check would have passed; the tag itself has to be the merge commit.
- First slice: the script plus `docs/RELEASING.md` with the merge-then-tag order. The new script owns tag placement, `scripts/package-windows.sh` owns the version equality check the workflow calls, and the workflow needs no guard.

### 4. FFZ and BTTV emotes through the existing resolver (planned, not discussed)

- What: third-party emote sources beside Twitch native and 7TV.
- Where: `crates/chat/src/emotes.rs` and `seven_tv.rs`. The resolver is already pure and source-tagged, and `docs/PLAN.md` lists FFZ and BTTV as a later follow-on behind the same resolver.
- Effort M. Impact High for chat fidelity.
- Why now: channels that lean on FFZ or BTTV currently show their emotes as plain text, which looks broken next to 7TV channels that resolve.
- First slice: one source with a bounded per-channel fetch, the same image cache, the same frame clock, and plain text on failure.

### 5. Followed-channel filter in the sidebar (new)

- What: a local filter field above the followed rows.
- Where: the followed list in `ui.rs`; the fetch stops after five pages of 100 follows and renders them in one scrolling column.
- Effort S. Impact High for anyone with many follows.
- Why now: finding a followed channel today means scrolling. The channel field takes a login, a URL, or `#name`, and none of them narrow the list.
- First slice: match the typed text against the login and display name, keep it local and unpersisted, and clear it on Esc.

### 6. Turn the local proxy on for release builds, then add the short DVR window (v3)

- What: two changes. First, serve the spliced playlist from `spectate-proxy` in release builds. Second, add a 30 to 60 second window for live seek back and rewind.
- Where: `crates/proxy`, the debug-only `SPECTATE_HLS_PROXY=1` switch, and the v3 scope row.
- Effort M for the toggle, L with the window. Impact High.
- Why now: two live passes caught real breaks through the proxy. The later pass measured a single 100 ms stall sample, and a 60 second seek back resumed, but release builds still stream directly. Every break still reloads the player, live has no seek control, and there is no rewind. Pause already works; the window adds a stable resume, a seek back, and a rewind.
- First slice: ship the proxy behind a setting in release builds and run one real break and one seek. Add the window after that is boring.

### 7. Audio-only and the background-listening set (v2 and Near backlog)

- What: audio-only playback, a mini player, the stream title in the taskbar, and a global mute hotkey.
- Where: the mpv video window and the player bar. mpv can drop video at runtime, so the video window can hide while chat stays.
- Effort M. Impact Med-High.
- Why now: this is the cheapest reason to leave the app running all day, and the backlog already lists all four pieces.
- First slice: an audio-only toggle that hides the video window and keeps the bar and chat; the mini player and taskbar title follow.

### 8. Channel search from the top bar (v2)

- What: search Twitch channels by name, not only by a known login.
- Where: the channel field and the public GQL search, using the anonymous web client id.
- Effort M. Impact Med-High.
- Why now: the field accepts a login, a Twitch URL, or `#channel` and nothing else. A new viewer has no discovery path short of the followed sidebar.
- First slice: a debounced public search and a short dropdown of results. Enter still watches the chosen login, and this stays search, not directory browsing.

### 9. Chat control events: timeouts, deleted messages, and raids (new)

- What: remove a timed-out user's messages, remove a deleted message, and render raids, subs, and announcements.
- Where: `crates/chat/src/irc.rs` handles `PRIVMSG`, `NOTICE`, `ROOMSTATE`, `PING`, and reconnect only. `CLEARCHAT` and `USERNOTICE` are documented in `docs/PROTOCOL.md` but never handled, and `CLEARMSG` is handled nowhere and not documented either. PLAN lists raid following under Later, and it needs this parsing first.
- Effort M. Impact Med.
- Why now: a timed-out or deleted message stays on screen until the queue trims it, and a raid, sub, or announcement never appears at all.
- First slice: `CLEARCHAT` and `CLEARMSG` removal by user and message id, then `USERNOTICE` lines for raids, subs, and announcements.

### 10. Run the open verification passes

- What: the seven checks the README still lists: one real chat send, the pairing login against a real Twitch account, a full player-bar pass, a long session with breaks, monitor-to-monitor DPI movement, a busy animated-emote pass, and refresh recovery.
- Where: no code change expected until something fails, then fix what does. Chat send is `spectate-chat`; the rest is the app.
- Effort S each, and the busy-emote pass can grow to M if frame pacing is off. Impact Med.
- Why now: these are the failures a real user hits first, on a multi-monitor desk, a long evening, or a chat-heavy channel. They stay unverified release after release.
- First slice: one pass per sitting, with the result written into `docs/PLAN.md`, and a fix only for what breaks.

### 11. Split `ui.rs` into modules

- What: move chat, playback, settings, and sidebar code out of one file.
- Where: `crates/app/src/ui.rs`, 12,265 lines today.
- Effort L. Impact High for maintenance.
- Why now: the chat scale slider, the slider gap fix, and two chat removals all landed in this one file, and the audits named it twice. Smaller modules make review and tests possible.
- First slice: move the chat surfaces (list, row, composer, replay, highlight) into `ui/chat.rs` with no behavior change, one module per PR.

### 12. Crash log, panic hook, and a single-instance guard (new)

- What: write a panic to `spectate.log` and keep a second instance from clobbering settings.
- Where: `crates/app/src/main.rs` and `logging.rs`. A search found no panic hook and no single-instance guard.
- Effort S. Impact Med.
- Why now: release builds have no console, so an unhandled panic closes the app with no message, and `logging.rs` installs no hook, so nothing reaches `spectate.log`. Two instances share `settings.json` and both start mpv, so the last writer wins.
- First slice: a panic hook that logs the message and location, plus a named mutex that focuses the running window instead of starting a second one.

### 13. Emote autocomplete in the composer (new)

- What: suggest cached emote names while typing.
- Where: `crates/chat/src/compose.rs` and the composer UI.
- Effort M. Impact Med.
- Why now: sending a 7TV emote means typing its exact name. A suggestion list is the expected chat affordance, and the resolver already knows every name it can send.
- First slice: match the last word against the cached names and show a short list. Tab or Enter completes, and nothing is fetched while typing.

### 14. Golden-image check for the shell (new)

- What: catch visual regressions the pure layout tests cannot see.
- Where: `crates/app/src/layout.rs` has numeric tests at 640x480, 900x600, and 1280x720. Render the same sizes offscreen, diff against a baseline, and fail above a small pixel threshold.
- Effort M. Impact Med.
- Why now: the 5px slider-to-Stats gap reached the running app because the layout tests check numbers, not pixels. A screenshot baseline would have caught it in CI.
- First slice: prove GPUI can render a window offscreen headless, then start with one size and one baseline.

### 15. 7TV badges, paints, and personal emotes (v3)

- What: per-user 7TV decoration and personal emotes.
- Where: `crates/chat/src/seven_tv.rs`.
- Effort L. Impact Med.
- Why now: PLAN v3 lists them, and the stated risk is per-user lookups multiplying on large channels.
- First slice: personal emotes first, keyed by user id with a cache cap, then badges, then paints.

### 16. Latency slider and low-latency mode (v2 and Later backlog)

- What: choose the live edge instead of only pressing Go live.
- Where: mpv cache properties and the stats panel, which shows buffer and speed but no delay row.
- Effort M. Impact Med.
- Why now: the only latency control is Go live, which jumps to the newest edge. There is no way to trade a little delay for fewer stalls.
- First slice: a saved cache target that restarts the playlist at the chosen edge, plus a delay row in the stats panel.

### 17. Watch-history thumbnails (new)

- What: show a preview image on each history row.
- Where: the VOD history entry already stores `thumbnail_url` in `crates/store/src/lib.rs`, so this is a render and cache job. Storyboards use a separate `seekPreviewsURL`.
- Effort S. Impact Low-Med.
- Why now: history rows are text only, so a list of 50 titles is hard to scan.
- First slice: render the stored thumbnail through the image cache.

## Moonshots

### 18. Multi-stream grid (v4)

- What: two or more streams side by side with independent audio and a chat target picker.
- Where: PLAN v4 and the M5 spike that names two mpv video windows with per-window volume.
- Effort L. Impact High for esports viewers.
- Why now: the mpv window layer already supports one managed video window per player, so a second is closer than a new backend. This is still a new layout, a new audio model, and a new chat target.
- First slice: two windows with independent mute and volume, no chat picker, measured for CPU and A/V sync.

### 19. Paint the video inside the shell (alhazen experiment)

- What: make the video a texture in the GPUI window, so controls can overlay it instead of shrinking it.
- Where: the M5 alhazen spike and the player backend boundary.
- Effort L. Impact High if it works, uncertain if it does not.
- Why now: the reserved 64px control strip and the separate video window are the cost of mpv's `--wid` path. A single window would remove the z-order workaround and the fullscreen trade-offs.
- First slice: measure a 1080p60 BGRA upload path, which the plan puts at about 500 MB/s of copying, before any UI work.

## Kept out on purpose

These conflict with the plan or were already rejected: a tray app and a notification centre, themes beyond dark and system, a plugin system, a mobile app, directory browsing, a VOD library, clips management, and moderation tools. `docs/PLAN.md` lists them as Never or Probably not. A shared project-owned Client ID is not proposed either: it contradicts the per-viewer app decision in `docs/PLAN.md` and carries policy and rate-limit risk.

## What would change this list

- A real in-place update failure moves the installer and updater work above everything else.
- A Twitch endpoint change, like the private playback query or the ad-free player type, makes the direct path work the priority and pushes features down.
- A busy-channel emote pass that shows frame drops moves the performance question above autocomplete and decoration.
