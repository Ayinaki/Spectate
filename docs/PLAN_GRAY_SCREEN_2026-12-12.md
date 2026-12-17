# Grey screen removal plan

Facts read from `origin/main` at `dfc250d` on 11 December 2026. Every line number below is from that tree. No code, build, test, lint or format command ran for this plan.

Status on 17 December 2026: steps 2 and 3 are built (`a0f85f8`, PR #298; `ecd0a11`), and step 6 is built (`9292563` for a failed segment fetch, `c7f5b0d` for an init section). Step 8 is built (`5774384`, PR #301): a non-fatal live end sets `failure::reconnecting`, so the notice draws over the video in fullscreen too. Steps 4, 5, and 7 are built (`6e9ad47`, PR #302): the held frame is kept as a GPUI still on the surface while the host is hidden, survives a restart or channel switch and clears on a terminal stop, is captured before a quality switch, and refreshes on the first `PlaybackRestart` after each `FileLoaded`. Step 7's ignored real-mpv test `a_segment_failure_keeps_the_last_frame` is in `crates/player/tests/last_frame.rs`; it runs headlessly with the pinned mpv and ffmpeg. Step 1 still needs a window capture. The still paint and the fullscreen notice still need a window run.

The owner calls the defect a grey screen. In this tree the flat colour is near-black, not the Windows button-face grey. The literal system grey was removed earlier by subclassing the video host and painting it. This plan treats any flat, frameless picture during a gap as the same defect, whether it is the system grey, the host panel, or the GPUI surface.

## The two surfaces

The GPUI video surface is black. `ui.rs` (`crates/app/src/ui.rs`), fn `render`, builds `video_surface` at line 22546 with `.bg(rgb(0x000000))` at line 22554, inside `video_area` with a second black fill at line 22583. The surface also carries the placeholder text: the channel name, then `Starting playback...` while `video_ready` is false (lines 22485 to 22500).

The native host is near-black. `win32.rs` (`crates/app/src/win32.rs`) defines `VIDEO_BACKGROUND` as `0x000E_0E10` at line 512. `paint_client` at line 592 fills the client with that colour when it has no frame, and stretches a held frame when it has one. `paint_held` at line 637 reads the global held frame. `video_window_proc` at line 653 answers `WM_ERASEBKGND` and `WM_PAINT`.

The host class is still `STATIC` with `SS_BLACKRECT`. `create_video_window` at line 753 creates the window, then installs `video_window_proc` with `SetWindowLongPtrW`. Until that hook is in place, the class brush can paint the system grey. The window is created with zero size, so the window may never paint before the hook. This is reasoned from the code, not seen.

## Summary

| Site | Anchor | Current result |
| --- | --- | --- |
| Surface clear or fill | `win32.rs` `paint_client`, `clear_video_frame`; `ui.rs` `render` | Near-black panel, or black GPUI surface with placeholder text |
| Before the first frame | `ui.rs` `start_playback`, `show_video_first_frame` | Host hidden, black surface and `Starting playback...` |
| Restart of the player | `ui.rs` `stop_playback`, `start_playback`; `mpv.rs` `Drop` | Held frame captured, then hidden by the reload; cleared on a switch |
| Proxied path fails | `proxy/src/server.rs` `media`, `segment`, `init` | Freeze, then flat surface; message only on the fatal proxy path |
| Quality switch | `ui.rs` `apply_quality`, `load_url`, `load_second_pane` | Host hidden, no still; second pane keeps a host with no frame |
| Segment cannot be read | `proxy/src/server.rs` `segment`; `ui.rs` `capture_hold_frame` | Freeze, then panel if the screenshot arrives too late |

## 1. The surface clear and background fill

### Where it happens

`win32.rs`, fn `paint_client` (line 592) fills the client with `VIDEO_BACKGROUND` (line 512). `paint_held` (line 637) chooses the held frame or that fill. `video_window_proc` (line 653) calls `paint_held` on `WM_ERASEBKGND` and `WM_PAINT`. `clear_video_frame` (line 736) drops the global frame and repaints the fill. `create_video_window` (line 753) still uses the `STATIC` class with `SS_BLACKRECT`.

`ui.rs`, fn `render`, paints `video_surface` black at line 22554 and `video_area` black at line 22583.

### What the viewer sees now

The near-black panel `0x0E0E10` when the host is visible and no frame is held. The black GPUI surface when the host is hidden. If a paint reaches the class brush before the subclass hook on first show, the viewer sees the Windows button-face grey. That last case is unverified.

### Smallest change

Register a dedicated video host class with a null background brush instead of `STATIC` and `SS_BLACKRECT`, then keep `video_window_proc` as the only painter. This removes the class brush entirely rather than racing the hook. It is one small block in `win32.rs` and does not change any other window.

### Test

`the_video_host_class_has_no_system_brush` in `crates/app/src/win32.rs`, `mod tests`. It creates the host, reads `GCLP_HBRBACKGROUND`, and asserts zero. Mark it `#[ignore]` because it needs a window and a message pump. The existing `the_paint_path_fills_the_panel_and_stretches_a_held_frame` at line 2394 stays as the pixel check.

## 2. The frame before the first frame arrives

### Where it happens

`ui.rs`, fn `start_playback` (line 13440) clears `video_ready` and `video_started`, then calls `show_video(false)`. `show_video` (line 13770) refuses to show the host while `video_started` is false. `show_video_first_frame` (line 13750) is the only path that shows it, and it runs on `Event::PlaybackRestart` (line 14747) or on the first moving `time-pos` (line 14805).

`ui.rs`, fn `render`, chooses the placeholder line at lines 22485 to 22500. A watching channel with `video_ready` false gets `Starting playback...`.

### What the viewer sees now

A black video area with the channel name and `Starting playback...`. On a cold start there is no last frame to show. On a channel switch there may be a held frame, but `stop_playback` has already cleared it at line 13642, so the viewer gets the same black surface.

### Smallest change

Keep a decoded still in the app and paint it on `video_surface` while the host is hidden. The still is not shown under the host, because mpv's child window covers it. Add one optional image field, fill it from the existing capture before the previous player is retired, draw it with `img` and `ObjectFit::Contain` at line 22546, and drop it on `PlaybackRestart`. For a cold start with no still, keep the placeholder and make the second line name the channel, for example `Starting <channel>...`. The current `Starting playback...` is already a short message, so the cold-start half is a copy change, not new behaviour.

### Test

`the_surface_names_the_channel_before_the_first_frame` in `crates/app/src/ui.rs`, `mod tests`. Extract the placeholder choice into a pure function `surface_message(watching, paused, ready, channel)` and assert the four states. The still itself needs a running app, because it depends on the native child window and GPUI z-order.

## 3. A restart of the player

### Where it happens

`ui.rs`, fn `stop_playback` (line 13594) takes `self.mpv`, retires it on the background pool, and calls `win32::clear_video_frame` at line 13642. `retire_mpv` drops the player, and `mpv.rs` `impl Drop for Mpv` (line 546) kills the child and waits. `start_playback` then hides the host again and starts a new mpv.

`ui.rs`, fn `live_end` (line 14004) is the reconnect path. It calls `capture_hold_frame` at line 14044, then `reload_in_place` at line 13863, which loads the same proxy playlist and hides the host again.

### What the viewer sees now

On a live end that takes the full resolve, the host can stay up with mpv's last frame, or the captured PNG, while the app resolves. On the in-place reload, `capture_hold_frame` runs at line 14044, then `reload_in_place` calls `show_video(false)` at line 13889, so the held frame is painted and immediately hidden. The viewer sees the black GPUI surface and the placeholder. On a channel switch, `watch_primary` calls `stop_playback`, which hides the host and then clears the frame at line 13642, so the pixels are gone as well.

### Smallest change

Keep the held frame, and show it on the GPUI surface while the host is hidden. The capture is invisible today because every reload hides the host at line 13889. Split the clear in `stop_playback` so the pixels survive a restart or switch, and clear them only for a terminal stop such as the offline path, window close, or an explicit stop with no next load. A boolean argument on `stop_playback` touches the call sites at lines 3637, 8254, 8346, 13910, 14024, 14355 and 14387. A separate `stop_for_restart` wrapper that calls the same body and skips the clear keeps those seven call sites unchanged. The display half is the still from section 2.

### Test

`a_stop_that_starts_again_keeps_the_held_frame` in `crates/app/src/ui.rs`, `mod tests`. Extract `clear_hold_on_stop(replacing: bool) -> bool` and assert both values. The visual result still needs the app.

## 4. A proxied path that fails

### Where it happens

`crates/proxy/src/server.rs`, fn `media` (line 1680). When the splicer has nothing, it waits for the first segments and then returns `Response::text(503, "no stream yet")` at line 1726.

`crates/proxy/src/server.rs`, fn `segment` (line 1761). An empty upstream body returns 502 at line 1828. An upstream read error returns 502 at line 1842. A 403 refreshes the playlist once and retries once, then returns 502.

`crates/proxy/src/server.rs`, fn `init` (line 1847). An empty body, a failed fetch, or a short init range returns 502 at lines 1889, 1899 and 1915.

`Response::text` (line 1560) sends `text/plain; charset=utf-8` with `Connection: close`. mpv's HLS demuxer cannot use that body as media.

`ui.rs`, fn `update_proxy` (line 12531). A fatal proxy status drops the proxy, calls `start_playback` on the direct URL at line 12567, and sets a `failure` notice. A segment 502 that does not make the proxy fatal does not take this path.

### What the viewer sees now

A freeze while mpv retries the connection, then `end-file`. If the proxy is still healthy, `live_end` captures a frame if it can and reloads the same playlist. The reload hides the host at line 13889, so the capture is not seen. The status line says `Reloading...` or `Reconnecting...`, but `self.failure` stays `None`, so there is no failure row. The channel bar is outside the video area, and the failure row is only drawn when `fill_progress() < 1.0` (`render_player_failure`, line 19160, check at line 19165), so in fullscreen or windowed fill the viewer can see a flat surface with no text. On a fatal proxy the failure row names the proxy and playback falls back to the direct URL.

### Smallest change

Retry the segment once in `segment` (line 1761) for a transport error or an empty body, with a short pause, before returning 502. This covers a transient local or upstream read without a new state machine. On the app side, set a short failure notice on the first non-fatal live end, so the failure row is drawn over the surface even in fullscreen. Reuse `failure::stream_did_not_start` only if its wording fits; otherwise add one small notice with the channel name and `Reconnecting...`.

### Test

`a_failed_segment_is_retried_once_before_the_502` in `crates/proxy/src/server.rs`, `mod tests`. Use a fake upstream that fails once and then returns bytes. Assert one 200, two upstream calls, and no playlist refresh. A second test, `a_segment_that_fails_twice_returns_502`, keeps the error path covered.

## 5. A quality switch

### Where it happens

`ui.rs`, fn `apply_quality` (line 18418). After the session and variant update, it starts a new proxy at line 18518 and calls `load_url` at line 18525.

`ui.rs`, fn `load_url` (line 13673). `Mpv::load` (line 499 in `crates/player/src/mpv.rs`) sends `loadfile ... replace` (`crates/player/src/protocol.rs`, line 69). `load_url` then sets `video_started` and `video_ready` false and calls `show_video(false)`. It does not call `capture_hold_frame`.

`ui.rs`, fn `host_change` (line 28451). `Event::FileLoaded` maps to `Hide` at line 28453. `Event::PlaybackRestart` maps to `Show` at line 28454. `PlaybackRestart` shows the host and clears the held frame at lines 14747 to 14752.

The second pane has its own path. `apply_second_quality` (line 13157) calls `load_second_pane` (line 13009). That function retires the pane's mpv at line 13035 but does not hide `pane.video`. `poll_second_pane` calls `show_second_first_frame` on `Event::FileLoaded` at line 13362, before the first frame. The held frame in `win32.rs` is one global, so a frame captured for the primary can be painted into the second pane's host.

### What the viewer sees now

Primary pane: the host hides on the new `FileLoaded`, and the viewer sees the black GPUI surface with the channel name and `Starting playback...` until the new `PlaybackRestart`. The status line says `Switching to <quality>...`, outside the video area.

Second pane: the host stays visible while mpv is replaced and its child is destroyed, so the viewer sees the near-black panel, or the primary's held frame, and then an unpainted child when mpv attaches. This is the clearest wrong-picture case in the tree.

### Smallest change

Primary: call `capture_hold_frame()` before `load_url` in `apply_quality`, and paint that still on the GPUI surface while the host is hidden. The capture already exists and the decode path already exists at line 13825. The new part is the GPUI still from section 2.

Second pane: hide `pane.video` in `load_second_pane` before the old mpv is retired, and show it on `PlaybackRestart` instead of `FileLoaded`. That is two small edits and fixes both the panel gap and the wrong-frame case. A per-pane still is a later change; the global held frame must not be painted in pane 2 until then.

### Test

`the_second_host_waits_for_playback_restart` in `crates/app/src/ui.rs`, `mod tests`. Reuse the existing `host_change` test shape: assert `FileLoaded` hides and `PlaybackRestart` shows for the second pane. Add `a_quality_switch_captures_before_it_replaces_the_file` with a pure helper `capture_before_replace(event) -> bool`, covering the quality switch and the in-place reload.

## 6. The moment a segment cannot be read

### Where it happens

`crates/proxy/src/server.rs`, fn `segment` (line 1761). The empty-body branch is at line 1828, the upstream error branch at line 1842. The proxy has one retry for a 403 token refresh, not for a read error.

`crates/player/src/mpv.rs`, fn `MpvOptions::args` (line 134). `--stream-lavf-o=reconnect=1,reconnect_streamed=1` at line 157 makes libavformat retry one dropped connection. A 404, a 502, or a truncated body is not a dropped connection.

`ui.rs`, fn `capture_hold_frame` (line 13825). It sends `screenshot-to-file` (`mpv.rs` line 472, `protocol.rs` line 99), then polls the PNG forty times at 25 ms intervals and hands the pixels to the host. If mpv has already torn down its video output, no frame is written and the host keeps the panel colour.

`ui.rs`, fn `live_end` (line 14004) calls the capture after the failure is already reported. `live_end_reached` (line 28409) is what notices a live end when `--keep-open` suppresses `end-file`.

### What the viewer sees now

The picture freezes while the demuxer stalls. On an end that takes the full resolve, the host can show the held frame. On the in-place reload, the host is hidden at line 13889, so even a successful capture is not seen. If the screenshot fails, the host keeps the panel colour.

### Smallest change

Refresh the still on the first `PlaybackRestart` after each `FileLoaded`, not only at end of file. That gives the host a recent frame from the last good playback, and the capture is cheap because it happens once per successful load. The end-of-file capture stays as the last attempt. This is smaller than a timer and smaller than a second video pipeline. Section 4's segment retry removes most of the failures that reach this point.

### Test

`a_segment_failure_keeps_the_last_frame` in `crates/player/tests/last_frame.rs`, a new file. Mark it `#[ignore]`; it needs the pinned mpv and ffmpeg, plays a generated HLS fixture, kills the segment source, waits for `end-file`, and asserts the screenshot exists and is not empty. Add `a_restart_refreshes_the_still` in `crates/app/src/ui.rs` for the pure event decision.

## What cannot be settled without running the app

- Which layer the owner actually sees as grey: the host panel, mpv's child window, or the GPUI surface. Both app layers paint near-black in this tree.
- Whether the `STATIC` class brush paints before `video_window_proc` is installed on the first show.
- Whether mpv creates its child window at `FileLoaded` or at `PlaybackRestart` on the pinned build. The hide and show rules assume `PlaybackRestart` is the first painted frame.
- Whether `screenshot-to-file` succeeds after a segment error, before mpv tears down its video output.
- Whether a 502 segment ends the file at once or only after `--network-timeout=10`, which sets the length of the gap.
- Whether `--keep-open` holds a frame on an open error. mpv's manual limits it to the end of a file; this tree does not prove either way.
- Whether a GPUI still paints in time before the next mpv frame, and whether the host ever covers it while hidden.
- Whether a second pane has ever shown the primary's held frame in practice.
- Whether the failure row is readable over the black surface in fullscreen, and whether it overlaps the player bar.

## Suggested order

1. Identify the grey layer with a window capture and a `WM_ERASEBKGND` / `WM_PAINT` log. No product change.
2. Replace the `STATIC` host class with a class that has no system brush. One file, one test.
3. Fix the second pane: hide on load, show on `PlaybackRestart`. Two edits, one test.
4. Add the GPUI still and capture before a quality switch. This removes the longest primary gap.
5. Keep the held frame across a restart or channel switch; clear it only on a terminal stop.
6. Retry a failed segment once in the proxy.
7. Refresh the still on `PlaybackRestart`, then run the ignored real-mpv test.
8. Add the failure notice for a non-fatal live end, and check it in fullscreen.

Steps 2, 3 and 6 are independent and small. Step 4 depends on the still from step 3's decision about which layer draws it. Step 7 depends on step 4.
