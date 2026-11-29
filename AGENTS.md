# AGENTS.md

Spectate is a Rust and GPUI desktop Twitch viewer. This folder is the project, not scratch space.

## Read first

`docs/PLAN.md` is the source of truth for scope, architecture, and milestones. `docs/PROTOCOL.md` has the Twitch and 7TV wire details. `docs/RESEARCH.md` has the reasoning and the spikes. If a decision changes, update the docs in the same change.

## Window placement

The user works on the primary monitor. Any development run that opens a window, including the app, UI spikes, and screenshot passes, must place it on the bottom half of the secondary monitor: full width, half height, anchored to the bottom edge. Do not cover the primary monitor, and do not steal focus unless the run needs input.

Use the display bounds at runtime, never hard-coded pixels. GPUI exposes the display list through `cx.displays()` and the primary through `cx.primary_display()`. In gpui 0.2.2 a display reports its full rectangle through `bounds()`; there is no `visible_bounds()`, so on a single-display machine the bottom half can sit under the taskbar. GPUI also places the frame at the requested origin and then offsets the client by the title bar height, so the visible client sits one bar height lower than the midpoint. Pick the non-primary display and open the window with:

- origin: the display's x, and its y plus half its height
- size: full width, half height

Pass both `window_bounds: Some(WindowBounds::Windowed(bounds))` and `display_id: Some(display.id())` in `WindowOptions`. If only one display exists, use its bottom half. Apply the same placement to every window the dev run opens.

Make it automatic, as a debug-build default or an env override such as `SPECTATE_WINDOW_PLACEMENT=secondary-bottom`. Do not move or resize the user's other windows, and do not persist this placement into release settings.

## Checks

Once the workspace exists, run `cargo fmt --check`, `cargo clippy --workspace -- -D warnings`, and the focused tests for the code touched. Protocol and emote parsers get unit tests with recorded payloads. Do not run the full suite for a one-line change.

## Rules

- `rustfmt` and clippy clean from the first commit.
- No `unsafe` outside the Windows platform layer. The mpv child window needs one small `WS_EX_NOACTIVATE` call; keep it there.
- Never log, print, or persist playback tokens or auth cookies.
- Keep playlist and emote logic pure and testable, as the plan describes.
