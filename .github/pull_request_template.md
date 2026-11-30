## What changed

<!-- What behavior changed, and why. One or two sentences. -->

## Checks

CI runs these on every PR:

- `cargo fmt --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`

Before requesting review:

- [ ] Tried the changed flow in a debug build.
- [ ] Ran the focused tests for the touched parser or store code.
- [ ] Updated `docs/PLAN.md`, `docs/PROTOCOL.md`, or `docs/RESEARCH.md` if a decision or wire detail changed.
- [ ] Confirmed no playback token, auth cookie, or client secret is logged or committed.

## Notes

<!-- Open checks, screenshots, or anything the reviewer should know. -->
