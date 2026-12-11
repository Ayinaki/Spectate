# README truth pass, 2026-12-11

Scope: `README.md` on `origin/main` at `3871028` (release 0.1.19), checked against the code and `CHANGELOG.md`.

No file other than this report was changed. No build, test, lint, format or app launch was made. Every finding is from reading the files and from read-only `git` commands.

The README has 11 findings: 4 in the shortcut section, 1 in the settings reference, 1 in the performance section and 5 in the behaviour claims. The install, file path, build and version areas came back clean.

## Install, portable file names and version: clean

Every claim in this area matched the code and the packaging scripts.

- `0.1.19` matches `crates/app/Cargo.toml:3`, and the tag `v0.1.19` exists.
- `Spectate-Setup-0.1.19.exe` and `Spectate-Setup-0.1.19.exe.sha256` match `installer/spectate.iss` (`OutputBaseFilename=Spectate-Setup-{#AppVersion}`) and the `sha256sum` line in `scripts/package-windows.sh`.
- The per-user install, `%LOCALAPPDATA%\Programs\Spectate`, the included mpv, the unchecked desktop shortcut and Windows 10 as the minimum match `installer/spectate.iss`.
- `spectate-v0.1.19-windows-x86_64.zip`, `portable.txt` and the `config` folder match `.github/workflows/release.yml` and `resolve_config_dir` / `PORTABLE_DIR` in `crates/store/src/lib.rs:653-669`.
- The Files and data table matches `config_dir`, `settings_path`, the sealed `auth.bin` path in `crates/app/src/auth.rs:62`, the DPAPI calls in `crates/app/src/win32.rs:1809-1864`, the 4 MiB rotation and `spectate.log.1` in `crates/app/src/logging.rs`, and the 256 MiB emote cache cap in `crates/app/src/emote_cache.rs`.
- The update flow matches `crates/app/src/update.rs`: release builds check on launch, the installer is fetched over HTTPS and checked against a SHA-256 digest or the published `.sha256` file, and `install_update` (`crates/app/src/ui.rs:3609`) stops playback before it runs the installer.
- The build section matches `scripts/fetch-mpv.sh`, the `SEVEN_ZIP` and `SPECTATE_MPV` overrides, the seven workspace members in `Cargo.toml:3`, and the CI commands in `.github/workflows/ci.yml`.

One limit: I did not call the GitHub API to confirm that the live release page still carries the two assets. The names are supported by the packaging script and the release workflow, not by a live release check.

## Keyboard shortcuts

### 1. Line 122: "Tab ... from the shell, enter the followed list"

Claim: Tab moves into the followed list from the shell.

Code: this only happens when the viewer is signed in, has at least one followed channel, and no followed menu, VOD menu or quality drawer is open. In every other case Tab moves to the next control.

Proof: the Tab branch in `SpectateApp::on_global_key` (`crates/app/src/ui.rs:7318-7326`) and the step path in `SpectateApp::step_keyboard_focus` (`crates/app/src/ui.rs:6467`).

### 2. Line 125: "`Esc` | Clear a field ..."

Claim: Esc clears a field.

Code: in the channel field, Esc does not clear the field. It puts the saved channel name back, which can be a non-empty value. It also leaves fullscreen or fill, or closes the quality and Stats panels first.

Proof: the Escape arm in `SpectateApp::on_key_down` (`crates/app/src/ui.rs:6835-6836`) reads `self.settings.channel` and calls `set_channel_input(saved)`.

### 3. Line 55: "Esc leaves the field" in chat

Claim: Esc leaves the chat field.

Code: Esc clears the composed message first, then moves focus to the shell. A viewer who presses Esc to leave loses the draft. The app's own shortcut panel says "Clear the chat field and leave it".

Proof: `SpectateApp::on_chat_key` (`crates/app/src/ui.rs:15638`) calls `self.chat_composer.clear()` before focusing the shell; the panel row is in `crates/app/src/ui/shortcuts_panel.rs`.

### 4. Lines 81 and 130: the focused control takes Enter or Space

Claim: Space and K pause or resume (line 81), and Enter presses the control in focus (line 130).

Code: a focused player bar control accepts both Enter and Space. When a bar control has focus, Space presses that control instead of pausing. The panel row says `Enter / Space`; the README names only Enter.

Proof: `player_bar_keys::activates` (`crates/app/src/ui/player_bar_keys.rs:100`) and the focused-control branch in `SpectateApp::on_global_key` (`crates/app/src/ui.rs:7085-7100`).

The Keys settings page lists only the 14 rebindable actions, so the sentence on line 73 is true: it rebinds every row it shows. The fixed rows stay out of that page.

Shortcut rows verified as correct: `Space` / `K`, `M`, `Up`, `Down`, `Home`, `End`, `Left`, `Right`, `Shift+Left`, `Shift+Right`, `P`, `[`, `]`, `Ctrl+K` / `Ctrl+F`, `C`, `F3`, `Ctrl+P`, `F1`, `S`, `F11`, `F12` / `F`, `Shift+Tab`, `Shift+F10`, `Ctrl+A`, `Ctrl+C`, `Ctrl+X` and `Ctrl+V`.

## Settings reference

### 5. Line 133: the DVR window restarts playback only through the proxy

Claim: "A change to the local proxy, DVR window, or live delay restarts live playback."

Code: the local proxy and the live delay restart any live session. The DVR window restarts a live session only when the local proxy is running, because the proxy fixes its window at start. With the proxy off, a direct stream keeps playing and takes the new window on its next load. A VOD is left alone.

Proof: `SpectateApp::set_dvr_window` (`crates/app/src/ui.rs:18920-18943`), where the restart is guarded by `self.proxy.is_some() && self.session.is_some() && self.current_vod.is_none()`, and the comment that says a direct stream and a VOD take the next setting naturally. `set_live_delay` (`crates/app/src/ui.rs:18943`) restarts without that proxy guard.

Every other settings row matched: Remember channel quality, Hardware decode, Local proxy, the DVR values and cache sizes, the Live delay values, Reopen the last channel, Resume VODs, taskbar flash and notification, auto-next, Record watch history at 30 seconds, chat text 10 to 16 px with a default of 12, chat width 240 to 420 with a default of 300, timestamps off, command hiding on, bots, hidden logins, key reset, logout, export and import with `settings.json.bak`, the fields reset keeps, Version and Check for updates, the log folder, Copy diagnostics with 20 redacted lines, and log rotation at 4 MiB.

## Performance

### 6. Lines 204-221: the numbers match v0.1.17, the caveats do not

Claim: the performance section is carried over from 0.1.17.

Code and source: all six table rows match the v0.1.17 README exactly, character for character: CPU 11.8 and 36.0, CPU of all cores 0.74 and 2.25, memory 358 MB and 1469 MB, GPU 4.23% and 4.32%, GPU memory 204 MB and 134 MB, and the dropped frame row. The value check is clean.

The caveat bullets are not unchanged, which breaks the carry-over rule:

- The intro (line 204) drops "in the same place" and "alternating runs", and changes "five minutes measured per run" to "five minutes per run".
- The header changes "Browser (Vivaldi)" to "Vivaldi".
- The picture-area bullet (line 215) drops the measured sizes: Spectate 904x479, browser 1199x451 with black bars and about 802x451 of picture, and the note that both decode the same 1080p60.
- The process bullet (line 216) drops "The browser number includes chat rendering."
- The ad bullet (line 217) drops the note that no ad appeared in the checks, so a run with a break is not comparable.
- The dropped-frame bullet (line 218) changes `getVideoPlaybackQuality` to "its own counters", and the separate Spectate log caveat is gone: its Stats panel shows a drop counter, it was not captured mid-run, and the logs showed 0 playlist stalls, 0 warnings and 0 errors across the three Spectate runs.
- The closing line, "The browser column includes its own chat rendering, and Spectate strips ads", is gone.

Proof: compare `README.md:202-221` with `git show v0.1.17:README.md` lines 99-124. The six numeric rows are identical; the prose and bullets differ as listed.

## Behaviour claims

### 7. Line 46: the direct-path break can fall back to the 360p preview

Claim: "With it off, Spectate moves to a clean full-quality session for the break and returns when the stream is clean."

Code: with the proxy off, the app tries `popout`, `mobile_web` and `embed` first. If every full-quality session carries the same channel-wide break, it resolves and plays the clean `picture-by-picture` 360p preview instead, labels the lower quality, and keeps retrying the full-quality lists. It does not always move to a full-quality session.

Proof: `start_clean` in `crates/app/src/ui.rs:18015` and `handle_clean_resolve` in `crates/app/src/ui.rs:18172`, including the `clean preview session found` line at `18134`; `needs_clean_backup` and `break_return_url` at `crates/app/src/ui.rs:168-176`.

### 8. Line 197: the proxy retry has a three-failure cap

Claim: "The local proxy fails ... The next ad break starts the proxy again."

Code: a failed proxy is retried from the false-to-true edge of an ad break only while the retry budget remains. The budget is three failed starts per playback session. A working proxy restores it and a new session resets it. After three failures, the next break does not start the proxy.

Proof: `RETRY_LIMIT` and `ProxyRetry::can_retry` in `crates/app/src/ui/proxy_retry.rs:11-36`; the break edge gate in `crates/app/src/ui.rs:17908-17912`.

### 9. Line 39: Esc closes the search dropdown on the second press after a highlight

Claim: "Channel search opens a dropdown: Up and Down move, Enter watches, Esc closes."

Code: when a row is highlighted, the first Esc clears the highlight and keeps the query and the popup. A second Esc closes the dropdown. With no highlight, the first Esc closes it.

Proof: `SpectateApp::on_key_down` (`crates/app/src/ui.rs:6762-6773`) and the `Highlight::clear` contract in `crates/app/src/ui/channel_search_keys.rs:48-53`.

### 10. Line 45: the delay behind live is shown only with the proxy

Claim: "Stats (S) shows resolution, codec, bitrate, buffer, dropped frames, and the delay behind live."

Code: the other rows are always there. The delay is the `Edge` row of the proxy block, and `proxy_pane_rows` returns only `(header, "off")` when no proxy is running. With the proxy off, Stats has no delay row.

Proof: the Stats panel at `crates/app/src/ui.rs:23153-23205`; `proxy_pane_rows` at `crates/app/src/ui.rs:25912-25945`.

### 11. Line 50: split is not silent when no other channel is live

Claim: "Split does nothing when no other followed channel is live."

Code: it does not open a pane, but it sets the status line to "No second live channel is available." The action fails with a message rather than doing nothing.

Proof: `SpectateApp::open_split` in `crates/app/src/ui.rs:12670-12705`, with the status at `12691`.

The other behaviour claims were verified: pasted URL and `#name` reduction, Reopen the last channel and recovery, the 2K session-token rule, audio only hiding the video, split panes and their per-pane state, the second pane having no VOD or adaptive quality, chat badges and the three emote sources, the 200 and 2000 row limits, the follow pause count, the emote row, both chat scopes, the 500 character cap, 20 sends in 30 seconds, the local echo, the followed list and History at 30 seconds, taskbar flash and Windows notification, the 50 VOD history, Previous and Next VOD, the muted stretch in the seek preview, speed from 0.5x to 2x, the VOD resume prompt, read-only chat replay off by default, the DVR values, `Live 12s`, the one-window pause hold, the absence of clip management, the quick switcher sources and remote search, the settings pages, export and import, and the update flow stopping playback.

## Version numbers

The page quotes one version, `0.1.19`, at lines 6, 21, 22 and 25. It matches `crates/app/Cargo.toml:3` and the existing `v0.1.19` tag. No other release number appears in the page, so there is no stale shipped-in version to correct.

## Could not check

- The live GitHub release page and its assets. The filenames are supported by the packaging script and the release workflow, not by an API call.
- The visual claims: the purple favourite star, the dimmed offline row, the accent frame on the focused pane and the screenshot contents. The code paths exist, but no window was opened.
- The performance numbers themselves. They are a measurement from 10 December 2026, and I could only compare them with the v0.1.17 README, which the task asked for. I did not rerun the comparison.
