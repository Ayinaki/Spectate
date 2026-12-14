# Release 0.1.45

State: shipped. The tag `v0.1.45` sits on `c46c53b`, which is `main`. Release run
`49384427338` finished green and published the release with the changelog notes.
`crates/app/Cargo.toml` and `Cargo.lock` both read 0.1.45, and the last published
release before this one was v0.1.27. Read `docs/RELEASE_CHECKLIST.md` for the
general order.

0.1.28 to 0.1.44 were version bumps from single feature pull requests and no
build shipped under them. 0.1.45 is the first build since v0.1.27, so its notes
carry every change merged since, folded into one section. A viewer on 0.1.27 gets
one What's new card that names everything the installer brings.

The section also carries one fix made for this build: the update dialog's notes
are capped at 420 px, so a long set of notes made the card taller than a 480 px
window and put Continue past the bottom edge. The card now stops at the window
height and the notes scroll inside it. The `smoke-dialog` job proves it: it reads
the rect the dialog logs and fails when the rect is outside the client. On this
run it logged `Continue rect 596,429 115x30; client from 48,41` in a 480 tall
window, and `the press became a click: the dialog settled on Start`.

## Notes

These lines are the `0.1.45` section of `CHANGELOG.md`, and they are the release
page body.

```markdown
This is the first build since 0.1.27. No build shipped under 0.1.28 to 0.1.44, so their changes are in this section.

### Updates

- The update dialog now fits a short window. The notes scroll inside the card, so the title and the answer row stay on screen and Continue can be pressed with the window only 480 pixels tall. Before, a long set of notes pushed the answer row past the window's bottom edge, where it could not be seen or clicked.
- The first start on a new build shows a What's new panel with the newest changelog section and the older ones under it, scrolled in one card. It reads the changelog compiled into the exe, so it needs no network and no extra file. Escape, Enter, or Close puts it away, the version is then remembered, and it does not return until the next build. The card sits in the chat column and opens that column when it is closed, so the picture and playback are never covered.
- The update dialog now shows the sections of the shipped changelog between the running build and the one on offer, not the release body fetched over the network, so it says what the download will bring and needs no network read for the notes. Continue to update starts the download as before, Cancel and Escape close it and change nothing, and an offered build with no section of its own says so. The start-up card and this dialog share one renderer for the notes.

### Playback

- A click on Live, and a forward step that passes the edge, now settle one segment deeper than the Live delay, the same runway a stream load starts with, so a segment that arrives late has room instead of stopping the picture.
- The LIVE readout at the end of the player bar keeps its width as the delay number appears and clears, so the Sleep, fullscreen and fill buttons beside it stay where they are.
- A wait on the demuxer end now leaves one line in `spectate.log` with how long it lasted and how far behind live the playhead was, so a stall seen in a session is a record and needs no probe run.

### Chat

- Emote images warm when a channel opens, for the global 7TV, FFZ and BTTV sets as well as the channel's own, so an emote from a global set usually draws its image on the first sight instead of its name. They warm in the order the viewer uses them: the images already on disk first, then the channel's own set, then the global set. A busy channel's set holds about a thousand names, so a name-order budget spent itself on emotes nobody typed.
- A burst of chat that outruns the wall now drops the oldest queued rows instead of the newest, so a slow frame does not cost the messages that just arrived. The queue stays at 512 events, a control event is never dropped, and the log gets one warn line for a drop episode instead of one per frame that still finds the queue full.
- Stats has a Chat row that counts the older rows a scrollback trim dropped, so a long read shows what the 2,000 row cap takes. Measured at 10,000 and 50,000 messages: 3.61 MB retained, about 1.9 KB per row.

### Under the hood

- CI has a smoke job that draws the update dialog at 1280x720 and at 640x480 and the What's new card at 640x480, then fails when the notes are missing, the answer row is missing, Escape no longer closes the dialog, the lower-right band is blank, or anything reaches the download path. It now presses Continue for real: it waits until the dialog is drawn over the start-up splash, presses the rect the dialog logged at the size the dialog drew it, and fails unless the dialog settles on Start and nothing downloads. The 640x480 picture of the card is taken after the card scrolls to its end, so the oldest section sits in the picture the job keeps.
- A debug run can open the update dialog at launch on a made-up offer one version up (`SPECTATE_UPDATE_PROMPT=1`), log where the What's new card opens and where it ends (`SPECTATE_NOTES_PROBE=1`), log the rect of the Continue button once per open, or retire the player as if it had failed to start (`SPECTATE_FORCE_PLAYER_STOP=1`). A release build ignores all of them, and the offer cannot download.
- `cargo run --release --bin stall-probe -- <channel>` measures the live edge through the real proxy: segment length, how often a segment is published, the gap to the playable end, the buffer it holds, every wait over 300 ms with its place in the run, and one verdict line. It runs with no picture and no sound, so it measures the demuxer and not the window.
- `crates/chat/tests/mailbox_burst.rs` drives the real connection, worker and parser over a local websocket, so a burst that overflows the queue is covered without a window or an account. It prints the audit line three ways: one write call, the formatter the log writer uses, and an 8 KiB buffer.
- The audit in [docs/AUDIT_CHAT_RATE_2026-12-14.md](AUDIT_CHAT_RATE_2026-12-14.md) records the app run behind these numbers: 2200 rows in one frame, 1692 dropped, 508 kept in order.
```

## Publish

Done on 14 December 2026, from `main` at `c46c53b`:

```sh
git tag -a v0.1.45 c46c53b -m "Spectate 0.1.45"
git push origin v0.1.45
```

The tag started the Release workflow, run `49384427338`. All steps passed: Inno
Setup, `cargo build --locked --release -p spectate-app`, `scripts/package-windows.sh`,
the portable zip, and the release upload.

The generated notes were then replaced with the `0.1.45` section of
`CHANGELOG.md`:

```sh
awk '/^## 0\.1\.45 /{f=1;next} /^## /{f=0} f' CHANGELOG.md | sed '/./,$!d' > notes.md
gh release edit v0.1.45 --notes-file notes.md
```

Checked after the edit: the body matches the section, there is no
`Full Changelog` line, the title is `Spectate v0.1.45`, and the release is not a
draft or a prerelease.

## Artefacts

Read from the published release, not estimated:

| Asset | Size |
| --- | --- |
| `Spectate-Setup-0.1.45.exe` | 44,613,569 bytes (44.6 MB). v0.1.27 was 44,601,556 bytes. |
| `Spectate-Setup-0.1.45.exe.sha256` | 92 bytes |
| `spectate-v0.1.45-windows-x86_64.zip` | 57,898,088 bytes (57.9 MB). v0.1.27 was 57,887,572 bytes. |

The name, the three assets and the workflow are the same shape as v0.1.27.

The sha256 file holds one line: the hash, a space, a `*`, and the installer name,
which is how `sha256sum` writes a binary mode hash. That line is
`dc73fc2738614e1ca76850d552c20e92538576099eac94c9f0879ba08e0e88a8 *Spectate-Setup-0.1.45.exe`.

Checksum check, in one folder with both files:

```sh
sha256sum -c Spectate-Setup-0.1.45.exe.sha256
```

It printed `Spectate-Setup-0.1.45.exe: OK`.

The local installer was not built here: Inno Setup is not installed on this
machine, so `scripts/package-windows.sh` stops at the ISCC check. CI builds it.

## Only he can do

1. Run `Spectate-Setup-0.1.45.exe`. Look for: no administrator prompt, install
   under `%LOCALAPPDATA%\Programs\Spectate`, and the last page starts the app.
2. On the first start, look at the What's new card in the chat column. It must
   name Spectate 0.1.45 and scroll through the older sections. Escape, Enter or
   Close puts it away, and it must not come back on the next start.
3. Open Settings, Diagnostics. The Version row must read `v0.1.45`. Run
   `spectate.exe --version` and check that `spectate starting` in
   `%APPDATA%\Spectate\spectate.log` names version 0.1.45.
4. Shrink the window to about 1024x480 before the next update, so the dialog's
   notes scroll and the answer row stays on screen. This is the case the smoke job
   now covers, and the one no local run of this build was seen in.
5. Press Update when 0.1.46 is offered. Look for: the dialog lists the sections
   between the two builds, Cancel and Escape change nothing, and Continue starts
   the download.
6. Start a live channel. Look for picture and chat, and press Live to check that
   the picture settles one segment behind the edge rather than stopping.
7. Unpack `spectate-v0.1.45-windows-x86_64.zip` and run `spectate.exe` from the
   folder inside it. Look for `portable.txt` in that folder, and a `config`
   folder beside it after the first run.

## Not covered by the local checks

Nothing in this build was seen running here. The installer, the What's new card,
the update dialog and the live edge were not looked at on this machine: a second
instance of the app was already open, and the dev run did not start. CI proved the
build, the installer, the zip, the uploads and the checksum, and its smoke job drew
the dialog and the card and pressed Continue. The card's Close row at 640x480 and
the live edge after the new settle point are the parts to look at first.
