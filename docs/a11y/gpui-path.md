# Accessibility: a gpui upgrade or a Windows provider

Written 2026-12-09 against `origin/main` at `d9c0808`. Line numbers refer to that commit. Nothing in this study was built or run. Counts come from the tree. Ranges marked estimate say what they are based on.

## What a screen reader gets today

- gpui is pinned at `=0.2.2` (`crates/app/Cargo.toml:11`). `Cargo.lock` has no `accesskit` package of any version.
- The shell window procedure is `guard_window_proc` (`crates/app/src/win32.rs:292`), installed by `install_move_timer_guard` (`win32.rs:231`). It handles `WM_NCCALCSIZE`, `WM_STYLECHANGING`, `WM_ENTERSIZEMOVE`, `WM_EXITSIZEMOVE`, `WM_MOVE`, `WM_PAINT`, `WM_TIMER`, `WM_DPICHANGED`, `WM_SIZE` (`win32.rs:302`). It does not handle `WM_GETOBJECT`. Unknown messages go to GPUI's own procedure through `call_previous` (`win32.rs:325`).
- The video surface is a second top-level window, `create_video_window` (`win32.rs:696`), created `WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | SS_BLACKRECT` with `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT` (`win32.rs:707`). mpv receives that handle through `--wid` (`crates/player/src/mpv.rs:171`).
- Windows therefore sees two top-level windows, and neither answers `UiaRootObjectId`. Each falls back to the default window provider: one node, no children.

The information a reader needs is never built. This is not a paint bug.

## 1. Upstream: no released gpui carries accesskit

| Source | Version and date | Shape | accesskit on Windows |
| --- | --- | --- | --- |
| crates.io `gpui` | 0.2.2, 2025-10-22 | Published crate. 7 versions total, newest is 0.2.2. | No |
| Zed `main` after PR #56065 | Merged 2026-05-27, merge commit `1d029c5` | Git dependency on `zed-industries/zed` | Yes |
| `gpui-pre` | 0.3.15 | Weekly snapshot of Zed `main` (`zed@a36d485`), published by Jason Lee (huacnlee), not by Zed. 16 versions. | Yes |
| `gpui-ce` | 0.3.0, 2026-10-20 | Community fork with its own crate names | Yes |

`gpui` on crates.io is frozen at 0.2.2. There is no released first-party version after it, so "upgrade gpui" means a git dependency or a third-party snapshot, not a version bump.

What the accesskit work actually is:

- PR #56065 changed gpui only, not Zed's components. The Windows side is in `crates/gpui_windows/src/events.rs`, which maps `WM_GETOBJECT => self.handle_wm_getobject(wparam, lparam)`, and in `crates/gpui_windows/src/window.rs`, where `a11y_init` creates `accesskit_windows::Adapter::new(hwnd, is_focused, action_handler)`.
- gpui-pre 0.3.15 depends on accesskit 0.25.2. Its Windows crate depends on `accesskit_windows` 0.34.0 and `windows` 0.62.2.
- The API for a painted widget is `div().id("...").role(Role::Button)`. A node reaches the tree only when it has a global element id and a role. `.on_click` also registers an `AccessibleAction::Click` handler. Other actions use `.on_a11y_action(AccessibleAction::Increment, ...)`.

Known Windows defect in that tree: a 2026-05-28 comment on PR #56065 reports that NVDA and Narrator need the window to lose and regain focus before the controls appear. JAWS sees them at once.

### API delta between 0.2.2 and gpui-pre 0.3.15

Checked against docs.rs for `gpui-pre` 0.3.15, not from release notes:

- Startup: `Application::new()` (`crates/app/src/ui.rs:328`) becomes `gpui_platform::application()`. This adds a second crate, `gpui_platform`. On `main` the framework is split into `gpui`, `gpui_platform`, `gpui_windows`, `gpui_macos`, `gpui_linux`.
- `Window::paint_image` gains an `image_bounds` parameter, takes `Arc<RenderImage>`, and returns `Result<()>`. Two call sites: `ui.rs:1311` and `ui.rs:9198`.
- `WindowOptions` grows from 14 to 20 fields. `window_bounds`, `titlebar`, `focus`, `display_id` and `window_min_size` all survive, and the struct is built with `..Default::default()` (`ui.rs:353`).
- `TitlebarOptions.appears_transparent` survives.
- `Window::toggle_fullscreen` survives. `toggle_simple_fullscreen` is added for macOS.
- `App::open_window`, `App::displays` and `App::primary_display` survive. The display type is now `Rc<dyn PlatformDisplay>`.

Not checked: `List`, `UniformList`, `FocusHandle`, `WindowControlArea`, the `canvas` paint closure signature, `Display::bounds`, and the minimum Rust version. The project declares no `rust-version`, so that gate has to be read from the target version's manifest.

## 2. The port: how much code moves

`spectate-app` is the only crate with a gpui dependency. The other five have none. A version move is one line in `crates/app/Cargo.toml`.

Counts in `crates/app/src`, which is 28,011 lines across 27 files:

| Item | Count |
| --- | --- |
| Files importing gpui | 7 |
| `ui.rs` lines | 20,279 |
| `div()` | 402 |
| `.child(` | 611 |
| `.children(` | 7 |
| `impl Render for` | 7 |
| Custom `Element` or `IntoElement` impls | 0 |
| `cx.open_window` | 7 |
| `WindowControlArea` | 6 |
| `toggle_fullscreen` | 10 |
| `on_click` | 97 |
| `on_mouse_down` | 16 |
| `on_key_down` | 5 |
| `on_action`, `KeyBinding`, `actions!` | 0 |
| gpui text input, `EntityInputHandler` | 0 |
| `canvas(` | 4 |
| `window.paint_image` | 2 |
| `track_focus` | 25 |
| `FocusHandle` | 21 |
| `SharedString` | 219 |
| `cx.notify()` | 200 |
| `cx.spawn` | 38 |
| Unique string element ids | 104 |

That shape is good news for a port. There is no custom `Element`, no action system, and no gpui text input. The 402 `div()` and 611 `.child(` calls are unchanged in name at 0.3.15, so most of the pass is a compile, not a rewrite.

The three hardest points are not in that list. They are in the Win32 layer:

1. `MOVE_LOOP_TIMER_ID: usize = 1` (`win32.rs:198`) hard-codes GPUI's internal move-loop timer id, and the guard subclasses GPUI's window (`win32.rs:231`, procedure at `win32.rs:292`, chain through `call_previous` at `win32.rs:325`). If the new version changes the id, the drag guard silently stops working. If it changes the window class or the procedure, the subclass can break the shell. Neither case is visible to the compiler. Only a live caption drag shows it.
2. `create_video_window` (`win32.rs:696`) rests on the assumption in the module doc (`win32.rs:1`): GPUI draws through DirectComposition on a window without a redirection bitmap, so a child HWND is not composited, so mpv needs its own top-level window. GPUI `main` has a `gpui_wgpu` crate. If the Windows renderer changes, that assumption can become false, and the workaround becomes either unnecessary or wrong. Reading the source cannot settle it; a run can.
3. The two `window.paint_image` calls (`ui.rs:1311`, `ui.rs:9198`) sit inside `canvas` closures because animated emotes need one shared frame clock (`docs/PLAN.md`, decision 7). They are the only place the app depends on a low-level paint signature. Both change.

Others worth naming: the fullscreen style mark (`win32.rs:306`) relies on GPUI dropping `WS_CAPTION` in a particular order, and `--wid` embedding assumes GPUI never paints over the video window.

## 3. The blockers

**mpv does not change.** Spectate creates the video window (`win32.rs:696`), not gpui. Neither an accesskit build of gpui nor a bump changes that. The video host stays a second top-level window and stays outside the shell's UIA fragment, because a fragment can only contain child windows.

Two things follow. The video host has to answer `WM_GETOBJECT` itself, or the default proxy describes it as a pane named from its window text, with nothing under it. mpv's own child window (class `mpv`) has no `WM_GETOBJECT` case and falls through to `DefWindowProcW`, so it gets the default proxy for its class.

Hiding either window through the message is not an option. A server that returns zero is still reported: MSAA supplies a proxied object for a window without an `IAccessible`, and UIA still builds the window element from the handle. Only a provider that leaves a node out of its fragment removes it, so the video window keeps its own element until it publishes one.

**A gpui upgrade does not fix the video window.** It fixes the shell only. Anyone who expects the upgrade to make the whole app accessible is counting one window twice.

**The custom widgets are where the two paths differ.** Player bar (`render_player_bar`, `ui.rs:10527`, 8 icon buttons), quality drawer (`quality_chip_list`, `ui.rs:10774`), chat list (`list` at `ui.rs:14284`, `ListState::new(0, ListAlignment::Bottom, px(320.0))` at `ui.rs:2091`), seek (`id("player-seek")`, `ui.rs:11465`), settings sliders (`settings_slider`, `ui.rs:16893`), and four hand-drawn text fields.

- With gpui accesskit, each of these gains an id, a role, a label, a value and an action handler. Bounds come from layout, and focus comes from the existing 25 `track_focus` sites. That is the half of the work the upgrade deletes.
- With a provider, the same labels are needed, and every control also needs its rectangle.
- The chat list is the only place identity is missing. `render_chat_row` (`ui.rs:9794`) renders by index, and `trim_chat_to` (`ui.rs:9551`) shifts every index when the deque drops its oldest message. A provider has to key rows on the message id (`remove_chat_message` already takes one, `ui.rs:9465`) or the reader will follow the wrong row after a trim.
- The quality chips build their focus handles during paint (`ui.rs:4501`, `ui.rs:10798`). Chip identity has to come from the rendition id, not the handle.

## 4. A provider on the existing window

Three variants, in increasing order of cost.

**A. Hand-written COM on `windows` 0.57.** The feature `Win32_UI_Accessibility` is not enabled yet (`crates/app/Cargo.toml:27`). It provides `IRawElementProviderSimple`, the fragment interfaces, `UiaReturnRawElementProvider`, `UiaHostProviderFromHwnd`, `UiaRaiseAutomationEvent` and `UiaRaiseStructureChangedEvent`, and `windows::core::implement` for the vtable. No new dependency. Roughly six interfaces and fifty methods, plus `VARIANT` conversion, runtime ids, and the Invoke, RangeValue, Toggle, Text and Scroll patterns. Nothing is announced until the root, fragments and navigation all work, so the first useful state is late.

**B. `accesskit_windows` on its own, without gpui.** `Adapter::new(hwnd, focused, action_handler)`, then `handle_wm_getobject` from `guard_window_proc`, `update_if_active(|| tree_update)` once per frame, and `events.raise()` for focus and property changes. The crate calls `UiaReturnRawElementProvider` and derives focus, selection and text-changed events from the node diff. This is the same architecture gpui adopted; it is used here without the framework. Cost: one crate and a second `windows` major (0.62) next to the app's 0.57. `Adapter::new` must not run inside `WM_GETOBJECT`; it belongs next to the `hwnd` lookup at `ui.rs:372`.

**C. gpui upgrade.** Section 2.

What any provider needs from the app:

- A description of the interface that survives a frame. It has to be emitted inside `SpectateApp::render` (`ui.rs:12687`), in the same branches that build the widgets. A second pass in another file would re-implement every visibility rule the render already encodes: the breakpoints in `crates/app/src/layout.rs`, `chat_available`, `quality_drawer_height` (`ui.rs:2602`), and the controls, fill, chat and settings animations. That is the drift.
- A snapshot published once per frame, for example into `Mutex<Arc<Frame>>` on `SpectateApp`, read by the provider. No event when the version did not change.
- Rectangles. This is the expensive part. gpui 0.2.2 exposes a laid-out rectangle to app code only through a `canvas` closure. The app uses that trick twice today: volume at `ui.rs:16601` and the settings slider at `ui.rs:16900`. Every control that must answer `BoundingRectangle`, `ElementProviderFromPoint` or a focus highlight needs its own measuring closure, about 70 of them, and each one is a place that can drift when layout changes.
- Focus already exists as `FocusHandle`s. The provider needs a focus-changed event and a mapping from handle to node id.
- Actions. `AccessibleAction::Click` maps to the existing `on_click` bodies, and RangeValue to the same fraction maths the sliders use (`apply_settings_slider`, `ui.rs:16881`). Requests may arrive on another thread and must be queued into gpui's executor.

## 5. Time and risk

Estimates for one developer who knows this code. Basis is the counts above. They are not measurements.

| | gpui upgrade | `accesskit_windows` on the existing HWND | hand-written COM |
| --- | --- | --- | --- |
| First announced control | After the port compiles and the shell renders | About a week: adapter, root, first few nodes | Late: not until fragment navigation works |
| New code | About 150 to 250 lines of labels and roles | About 500 to 950 lines: 150 to 300 glue, 150 to 250 nodes, 200 to 400 bounds | Provider path plus 1,200 to 1,800 lines of COM |
| Estimate | 2 to 3 weeks, plus an unknown tail | About 3 weeks, incremental | 4 to 5 weeks |
| What breaks while it runs | The app does not build. Borderless chrome, snap, caption drag, fullscreen style and video z-order all need a live re-check, and the causes are not compiler errors. | Nothing. New code plus one case in the window proc. | Nothing, same as the middle column. |
| What the user loses during the work | Nightly builds from that branch stop. If the work stops halfway, there is no shippable app on it, and the fixes cannot be released in slices. | Nothing. The branch is additive and can merge control by control. | Nothing. |
| Halfway state | No tree, and a ported app that needs re-verification. | A tree with some controls named. Every later control is additive. | A tree that might not navigate yet. |
| Permanent cost | Labels live in the render, next to the widgets. | A second description of the interface in the render, plus a second `windows` major in the lock file. | Two truths in two files, and every new control must be written twice. |

Both provider variants carry the same bounds problem, which is roughly a third of their cost and the part most likely to drift. The upgrade deletes that problem and replaces it with re-verifying `win32.rs` (2,293 lines, two window procedures, 72 `#[cfg(windows)]` items) against a renderer and event loop that changed.

## What this study did not settle

- Whether `gpui-pre` 0.3.15 on Windows still renders through DirectComposition without a redirection bitmap, and whether a child HWND would composite. That decides whether the separate video window is still necessary.
- Whether `List`, `UniformList`, `canvas` and `WindowControlArea` kept their signatures. They were not checked.
- Whether the NVDA and Narrator focus defect from PR #56065 is fixed in 0.3.15.
- How any of this reads in a real reader. No screen reader was run against Spectate.

## Answer

The cheapest path is `accesskit_windows` on the existing HWND: about 500 to 950 new lines and about 3 weeks, with no broken build and a shippable app at every step, at the price of one extra crate and a permanent second description of the interface. The gpui upgrade is smaller in new code (150 to 250 lines) and deletes the per-control bounds work, but it only exists as a third-party weekly snapshot or a git pin, it crosses a crate split and a renderer change, and its cost is concentrated in re-verifying `win32.rs` where a silent break costs the app its video or its chrome. The hand-written COM provider costs 1,200 to 1,800 lines more than the adapter route and delays the first announced control, so it only makes sense if a second `windows` major in the lock file is unacceptable.

## Sources

- crates.io `gpui`: https://crates.io/crates/gpui (0.2.2, 2025-10-22, 7 versions, no accesskit dependency)
- Zed PR #56065, "gpui: Accesskit support": https://github.com/zed-industries/zed/pull/56065
- Zed `gpui_windows` window procedure: https://github.com/zed-industries/zed/blob/main/crates/gpui_windows/src/events.rs
- `gpui-pre` 0.3.15: https://crates.io/crates/gpui-pre and https://docs.rs/gpui-pre/0.3.15/gpui/
- gpui accessibility guide: https://docs.rs/gpui-pre/0.3.15/gpui/_accessibility/index.html
- `accesskit_windows` adapter: https://docs.rs/accesskit_windows/latest/accesskit_windows/struct.Adapter.html
- `WM_GETOBJECT`: https://learn.microsoft.com/en-us/windows/win32/winauto/wm-getobject
- UI Automation server-side provider interfaces: https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-serversideprovider
