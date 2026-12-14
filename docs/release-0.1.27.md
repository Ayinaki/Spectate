# Release 0.1.27

State when this was written: `main` at `36370c8`, `crates/app/Cargo.toml` and
`Cargo.lock` at 0.1.27, no tag yet, last published release v0.1.22. Read
`docs/RELEASE_CHECKLIST.md` for the general order.

No release blocker. Pull request #250 merged while this branch was open and
bumped the tree to 0.1.28. No build shipped under that number, so the release
stays 0.1.27: this branch sets the manifest and the lock back to 0.1.27 and
carries #250's two changes in the notes. Do not merge another version bump
before the tag.

## Notes

```markdown
### Playback

- A live load now starts one segment deeper than the Live delay margin, so the picture no longer stops at the edge while the next part of the stream arrives. Small keeps about 2 seconds of runway, Normal about 4 and Large about 8, and the measured delay and the jump to live are unchanged. Measured on a live channel: a load on the margin alone held 0 seconds of buffer and stopped for about 2 seconds, and one segment deeper held 1.1 to 2.6 seconds and did not stop.
- The Live control keeps its width while its delay number changes. The seconds sit in a reserved slot, so the buttons and the volume slider beside it stay where they are.
- A press on Live stops the Live delay before the newest segment: 2 seconds on Small, 4 on Normal, and 8 on Large. A player that reports no seek range stepped the whole gap and landed on the newest segment.
- The live seek rail measures from the live edge over the DVR window, so a new segment no longer moves the handle. A press holds its place until the release, and no seek happens while the pointer is down.

### Chat

- The emote picker is a wrapping grid instead of one scrolling row. It lists the emotes picked most recently first, then the channel's 7TV, FFZ and BTTV emotes, then the channel's own Twitch emotes, then your own emotes and the ones from your subs. Arrow keys move, Enter picks, Escape closes, and the hovered or selected name shows under the grid.
- Picker images arrive sooner. The picker's first page starts loading when a channel opens, so a warm cache has the grid ready before the picker opens. Twitch emote images stay on disk between sessions, a failed image retries four times with growing waits, and a grid cell shows its name only after its image has failed.
- An empty sub emote section now explains itself instead of staying blank. A token saved before the emote scope gets one line and a Sign in again action, a failed read gets one line and Retry, and a channel with no sub emotes stays quiet.
- A failed chat connect and a dropped connection now read in full above the composer for 12 seconds, like a refused send. They used to stay in the header's short label, where they were cut to a fragment.
- Tab lands on the chat composer itself instead of an unpainted handle, and the Emotes control is a Tab stop that opens the picker with Enter or Space.
- With the emote picker open, Tab enters the grid on its first cell. The arrows walk the cells, Enter picks, Shift+Tab returns to the draft, and Escape closes the row and puts the keyboard back where it came from.
- Chat rows keep their identity from the message store, so a trim, an edit or a delete above cannot move focus or the selection to a different message.
- With the picker open on an empty grid, Enter runs the notice action, Sign in again or Retry, instead of sending the draft.
- The selected picker cell draws a 2px bottom bar as well as its accent border, so the selection does not rest on colour alone, and the chat search close control says Close instead of x.
- The outline on a secondary button now clears 3:1 against the selected fill it can sit on.
```

These lines are the `0.1.27` section of `CHANGELOG.md`, and the same text goes on
the release page.

0.1.23 to 0.1.26 were version bumps from single feature pull requests and no
build shipped under them. 0.1.27 is the first build since v0.1.22, so its notes
carry every change merged on 14 December, #250 included.

## Publish

One move, from a clean `main`:

```sh
git fetch origin
git switch main
git pull --ff-only
git tag -a v0.1.27 -m "Spectate 0.1.27"
git push origin v0.1.27
```

The tag starts the Release workflow: it installs Inno Setup, runs
`cargo build --locked --release -p spectate-app`, runs
`scripts/package-windows.sh` and packs the portable zip. Watch it and read the
assets:

```sh
gh run list --workflow release.yml --limit 1
gh release view v0.1.27 --json assets
```

Then replace the generated notes with the section above:

```sh
awk '/^## 0\.1\.27 /{f=1;next} /^## /{f=0} f' CHANGELOG.md | sed '/./,$!d' > notes.md
gh release edit v0.1.27 --notes-file notes.md
gh release view v0.1.27 --json body | head -c 200
```

The body must start with `### Playback`, the title must stay `Spectate v0.1.27`,
and there must be no `Full Changelog` line.

## Artefacts

| Asset | Size |
| --- | --- |
| `Spectate-Setup-0.1.27.exe` | about 44.6 MB. v0.1.22 was 44,572,874 bytes. |
| `Spectate-Setup-0.1.27.exe.sha256` | 92 bytes: the hash, two spaces, the file name. |
| `spectate-v0.1.27-windows-x86_64.zip` | about 57.8 MB. v0.1.22 was 57,840,495 bytes. |

The zip holds `spectate.exe`, `tools/mpv`, `portable.txt` and `README.txt`. The
workflow names it from `RELEASE_TAG`, so the `v` belongs in the zip name and not
in the installer name. Both patterns in the workflow still match:
`dist/Spectate-Setup-*.exe`, `dist/Spectate-Setup-*.exe.sha256`, `dist/*.zip`.

The sizes above are the v0.1.22 figures and a guide only. Read the real ones from
the run before you write anything down.

The local installer was not built here: Inno Setup is not installed on this
machine, so `scripts/package-windows.sh` stops at the `ISCC` check. CI builds it.

Checksum check, in one folder with both files:

```sh
sha256sum -c Spectate-Setup-0.1.27.exe.sha256
```

## Only he can do

1. Run `Spectate-Setup-0.1.27.exe`. Look for: no administrator prompt, install
   under `%LOCALAPPDATA%\Programs\Spectate`, and the last page starts the app.
2. Open Settings, Diagnostics. Look at the Version row: it must read `v0.1.27`.
   Run `spectate.exe --version` and check `spectate starting` in
   `%APPDATA%\Spectate\spectate.log` names version 0.1.27.
3. Start a live channel. Look for: picture and chat arrive, and the Live control
   sits still while the delay number changes.
4. Press Emotes. Look for: the wrapping grid, the recent emotes first, arrows
   move, Enter picks, and the name shows under the grid. Tab from the draft must
   enter the grid on its first cell and Shift+Tab must come back. No display run
   was done on this grid before release.
5. With a pairing login, open the picker's sub emote section. Look for: your own
   emotes and your sub emotes, or the one line and Sign in again for a token
   saved before the emote scope.
6. Unpack `spectate-v0.1.27-windows-x86_64.zip` and run `spectate.exe`. Look for:
   `portable.txt` beside it and a `config` folder after the first run.
7. Press Live while behind the delay. Look for: it lands 2, 4 or 8 seconds behind
   the newest segment by the Live delay setting, not on the newest segment.

## Not covered by the local checks

`cargo test` does not paint the app. The grid, the focus marks, the contrast
changes and the installer were not seen running. The emote grid, the picker
keyboard path and the sub emote line are the parts to look at first.
