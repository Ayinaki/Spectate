# Release checklist

## Version

1. Choose the next number: the patch after the last release for a fix, or a minor bump for a feature set. The tag is `v` plus the number, for example `v0.1.20`.
   Check: every tag in `git tag --list` has the form `v0.1.N`, so the new tag keeps the run going.

2. Set `version` in `crates/app/Cargo.toml`, line 3 at 0.1.19. This is the only file a release edits to change the number. `installer/spectate.iss` takes `AppVersion` from a wrapper that `scripts/package-windows.sh` writes, and falls back to `0.0.0` without it.
   Check: `grep -n '^version' crates/app/Cargo.toml` prints the new number, and the number matches the tag with the leading `v` removed.

3. Update `Cargo.lock` by running a cargo command that resolves the workspace, for example `cargo check`. The `spectate-app` entry carries the number at line 4982 today. The release build uses `--locked`, so a stale lock stops the workflow.
   Check: `grep -n -A1 'name = "spectate-app"' Cargo.lock` shows the new number.

4. Replace the four old version strings in `README.md` with the new number: the tag link on line 6, the installer name on line 21, the `certutil` line on line 22 and the portable zip name on line 25.
   Check: `grep -n '<old number>' README.md` prints nothing.

## Changelog

5. Replace the `## Unreleased` heading with `## <version> - <date>`, the day of the release, and keep its `###` area headings and one bullet per change. 0.1.19 uses Playback and ads, Sidebar, Chat, Window and controls, Settings, Under the hood. 0.1.18 adds Reliability. A version that a feature pull request bumped without a heading folds into this section, so a build nobody can download never keeps a heading.
   Check: `grep -n '^## ' CHANGELOG.md | head -3` lists the new version, then the previous released version, then the one before it.

6. Write the entry as the release notes, because the same text goes on the release page. State each change as a viewer sees it, with the numbers the release measured.
   Check: the new entry has no empty section, no placeholder and no unmeasured figure.

## Branch and pull request

7. Branch from an up-to-date `main`: `git switch -c release/0.1.20` after `git fetch origin` and a switch to `main` at `origin/main`.
   Check: `git log --oneline -1` matches `git rev-parse --short origin/main`.

8. Commit the four files: `git add crates/app/Cargo.toml Cargo.lock README.md CHANGELOG.md`, then `git commit`, then `git push -u origin release/0.1.20`.
   Check: `git show --stat --oneline HEAD` lists exactly those four files.

9. Open the pull request to `main` and wait for every job. `check` is the only required check, and the branch protection is strict, so the branch must be up to date with `main`. `clippy-release` runs the same workspace with release settings because a debug build drops code. `smoke`, `smoke-end`, `smoke-chat`, `smoke-stall`, `smoke-stall-long` and `proxy` run beside them.
   Check: `gh pr checks <number>` lists all eight jobs as pass, with none pending or failed.

10. Merge as one merge commit: `gh pr merge <number> --merge`.
    Check: `gh pr view <number> --json state,mergeCommit` says `MERGED`, and `git log --oneline -1 origin/main` reads `Merge pull request #N from Ayinaki/release/0.1.20`.

## Tag

11. Fetch and confirm that the merge commit's run on `main` passed.
    Check: `gh run list --branch main --limit 1` shows success for that commit.

12. Create an annotated tag on the commit being released: `git tag -a v0.1.20 -m "Spectate 0.1.20"`. For 0.1.19 this was the merge commit of the release branch, `3b7b478`. For 0.1.18 it was a feature merge, so the tag follows the commit that holds the release, not the branch name.
    Check: `git cat-file -t v0.1.20` prints `tag`, and `git cat-file -p v0.1.20` shows `tag v0.1.20`, the message `Spectate 0.1.20` and that commit's id.

13. Push the tag: `git push origin v0.1.20`.
    Check: `git ls-remote --tags origin v0.1.20` returns the tag, and `gh run list --workflow release.yml --limit 1` shows a run on `v0.1.20` that started within the minute.

## What the release builds

14. The Release workflow starts on the tag push, or by hand through `workflow_dispatch` with the tag input. It installs Inno Setup with `choco install innosetup`, runs `cargo build --locked --release -p spectate-app`, runs `scripts/package-windows.sh`, and packs the portable zip.
    Check: the run's Build, Bundle and Release steps are green; the 0.1.19 run took 9 minutes 5 seconds.

15. The workflow publishes three assets. 0.1.19 produced `Spectate-Setup-0.1.19.exe` at 44,567,278 bytes, `Spectate-Setup-0.1.19.exe.sha256` at 92 bytes and `spectate-v0.1.19-windows-x86_64.zip` at 57,835,165 bytes. The zip holds `spectate.exe`, `tools/mpv`, `portable.txt` and `README.txt`.
    Check: `gh release view v0.1.20 --json assets` lists those three names with the new version, and the zip name carries the whole tag.

## Checksums

16. `scripts/package-windows.sh` makes the installer checksum with `sha256sum` in `dist`, and writes one line: the 64-character hash, two spaces, then `Spectate-Setup-<version>.exe`. The workflow uploads it as `Spectate-Setup-*.exe.sha256`. No checksum is made for the zip.
    Check: download the exe and its `.sha256` into one folder, then run `sha256sum -c Spectate-Setup-<version>.exe.sha256`; it prints OK.

## Release notes

17. Replace the release body with the changelog section for this version: from the first `###` after `## <version> - <date>` up to the next `##`. Save that text to a file and run `gh release edit v0.1.20 --notes-file notes.md`. The workflow creates the release with `--generate-notes`, so the generated body has to be replaced this way.
    Check: `gh release view v0.1.20 --json body` starts with `###` and matches the section; the title stays `Spectate v0.1.20` and there is no `Full Changelog` line.

## After publication

18. Confirm the release is public and final.
    Check: `gh release view v0.1.20 --json isDraft,isPrerelease,publishedAt` shows `false`, `false` and a publish time.

19. Install the release and check that the installer runs. Download the setup exe, run it, and let the last page start the app. It installs per user to `%LOCALAPPDATA%\Programs\Spectate` and asks for no administrator rights.
    Check: the app opens, `spectate.exe --version` prints the new number, and Settings shows `Version v0.1.20`.

20. Check that the app plays. Start a live channel and confirm the picture and chat arrive.
    Check: the video plays and `%APPDATA%\Spectate\spectate.log` has a `spectate starting` line with `version=<new number>`.

21. Check the portable zip. Unpack it, run `spectate.exe`, and look for `portable.txt` beside it and a `config` folder after the first run.
    Check: the app starts with no install, and settings and logs land in `config`.

## What not to do

22. Do not force-push `main` or a tag. Branch protection on `main` rejects force pushes and deletion, and a moved tag needs a force push.
    Check: every push above runs without `--force`.

23. Do not move, re-tag or delete a published version. Cut the next patch number instead.
    Check: `git tag --list` holds one tag per version.

24. Do not replace an asset on a published release by hand. A second run of the workflow uploads with `gh release upload --clobber`, which overwrites the assets, so re-run only when a rebuild is wanted. `gh release edit` is for the notes alone.
    Check: `gh release view v0.1.20 --json assets` shows one asset of each name, with the sizes above.
