//! The only place in the app that calls Win32 directly: create the video
//! window, keep it from taking keyboard focus, and fit it to the video area.
//!
//! GPUI draws through DirectComposition on a window without a redirection
//! bitmap. A child HWND is not part of that composition tree, so mpv's video
//! was invisible when embedded as a child. The video therefore gets its own
//! owned top-level window, positioned over GPUI's client area.

use gpui::Window;

#[derive(Debug, Clone, Copy)]
pub struct VideoRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub visible: bool,
    pub no_activate: bool,
}

#[cfg(windows)]
pub fn window_handle(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[cfg(not(windows))]
pub fn window_handle(_: &Window) -> Option<isize> {
    None
}

/// GPUI starts a 10ms timer when the shell enters a native move or resize
/// loop and repaints on every tick. That is needed while a resize changes the
/// layout, but a caption drag only changes the window's position, and on a
/// high-refresh display the timer's ~15ms tick caps the drag well below the
/// monitor. The guard pauses those ticks for caption drags only, so the shell
/// keeps its snap previews and the video window still follows through
/// `WM_MOVE`. Resizes keep the timer.
///
/// A moved window also keeps receiving `WM_PAINT`, and GPUI redraws the whole
/// element tree on each one. That draw is what made a drag with the chat and
/// follow columns expanded run at about 12 FPS, so the paused guard validates
/// paints without drawing. Release invalidates once for the final frame.
/// `WM_MOVE` still reaches GPUI so the bounds and video fit stay current.
///
/// Only a caption press that armed within the last two seconds starts a
/// pause; a border resize leaves the arm clear and keeps both the timer and
/// the paints.
///
/// GPUI 0.2.2 uses `SIZE_MOVE_LOOP_TIMER_ID = 1`. If that changes, the guard
/// stops pausing ticks, which is a missed optimization rather than a stuck
/// window.
#[cfg(windows)]
const MOVE_LOOP_TIMER_ID: usize = 1;

#[cfg(windows)]
static PREVIOUS_WNDPROC: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

#[cfg(windows)]
static MOVE_TIMER_ARMED_AT: std::sync::Mutex<Option<std::time::Instant>> =
    std::sync::Mutex::new(None);

#[cfg(windows)]
static MOVE_TIMER_PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(all(windows, debug_assertions))]
static DRAG_MOVES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
#[cfg(all(windows, debug_assertions))]
static DRAG_PAINTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
#[cfg(all(windows, debug_assertions))]
static DRAG_MAX_MOVE_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Subclass the main window so caption drags can pause GPUI's move-loop
/// repaint timer. The old window procedure stays in the chain for every other
/// message.
#[cfg(windows)]
pub fn install_move_timer_guard(hwnd: isize) {
    use std::sync::atomic::Ordering;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{GWLP_WNDPROC, SetWindowLongPtrW};

    if PREVIOUS_WNDPROC.load(Ordering::SeqCst) != 0 {
        return;
    }

    let previous = unsafe {
        SetWindowLongPtrW(
            HWND(hwnd),
            GWLP_WNDPROC,
            guard_window_proc as *const () as usize as isize,
        )
    };
    if previous == 0 {
        tracing::warn!(
            error = %std::io::Error::last_os_error(),
            "could not install the window move timer guard"
        );
        return;
    }

    PREVIOUS_WNDPROC.store(previous, Ordering::SeqCst);
    tracing::info!("window move timer guard installed");
}

#[cfg(not(windows))]
pub fn install_move_timer_guard(_: isize) {}

/// Mark the next native move loop as a caption drag, whose repaint ticks can
/// be paused. Cleared by the first loop or by the end of the drag.
#[cfg(windows)]
pub fn arm_move_timer_guard() {
    if let Ok(mut armed) = MOVE_TIMER_ARMED_AT.lock() {
        *armed = Some(std::time::Instant::now());
    }
}

#[cfg(not(windows))]
pub fn arm_move_timer_guard() {}

#[cfg(windows)]
pub fn disarm_move_timer_guard() {
    use std::sync::atomic::Ordering;

    if let Ok(mut armed) = MOVE_TIMER_ARMED_AT.lock() {
        *armed = None;
    }
    MOVE_TIMER_PAUSED.store(false, Ordering::SeqCst);
}

#[cfg(not(windows))]
pub fn disarm_move_timer_guard() {}

#[cfg(windows)]
unsafe extern "system" fn guard_window_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::WindowsAndMessaging::{
        WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_MOVE, WM_PAINT, WM_SIZE, WM_TIMER,
    };

    if msg == WM_ENTERSIZEMOVE {
        // Only a caption drag armed this; a resize started from a border
        // leaves the flag clear and keeps GPUI's timer.
        let armed = MOVE_TIMER_ARMED_AT
            .lock()
            .ok()
            .and_then(|mut armed| armed.take())
            .is_some_and(|at| at.elapsed() < Duration::from_secs(2));
        let result = unsafe { call_previous(hwnd, msg, wparam, lparam) };
        if armed {
            MOVE_TIMER_PAUSED.store(true, Ordering::SeqCst);
            #[cfg(debug_assertions)]
            {
                DRAG_MOVES.store(0, Ordering::Relaxed);
                DRAG_PAINTS.store(0, Ordering::Relaxed);
                DRAG_MAX_MOVE_NS.store(0, Ordering::Relaxed);
                tracing::info!("caption drag: paused the repaint timer");
            }
        }
        return result;
    }

    if msg == WM_MOVE && MOVE_TIMER_PAUSED.load(Ordering::SeqCst) {
        // The bounds observer still needs to update `window_bounds` and fit
        // the video, but timing it shows whether that work is the remaining
        // per-move cost.
        #[cfg(debug_assertions)]
        let start = std::time::Instant::now();
        let result = unsafe { call_previous(hwnd, msg, wparam, lparam) };
        #[cfg(debug_assertions)]
        {
            DRAG_MOVES.fetch_add(1, Ordering::Relaxed);
            DRAG_MAX_MOVE_NS.fetch_max(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
        }
        return result;
    }

    if msg == WM_PAINT && MOVE_TIMER_PAUSED.load(Ordering::SeqCst) {
        if !left_button_down() {
            // The drag ended without an exit message and the timer never
            // ticked. Recover on this paint, otherwise the suppressed paints
            // would leave the shell blank.
            MOVE_TIMER_PAUSED.store(false, Ordering::SeqCst);
        } else {
            // GPUI draws the whole element tree on WM_PAINT when the window
            // is dirty, and a moved window keeps getting paints. That draw
            // is what made an expanded chat and follow column turn a drag
            // into ~12 FPS. The content is static during a move, so validate
            // without drawing; the exit handler invalidates once for the
            // final frame.
            unsafe {
                use windows::Win32::Graphics::Gdi::ValidateRect;
                let _ = ValidateRect(hwnd, None);
            }
            #[cfg(debug_assertions)]
            DRAG_PAINTS.fetch_add(1, Ordering::Relaxed);
            return LRESULT(0);
        }
    }

    if msg == WM_TIMER && wparam.0 == MOVE_LOOP_TIMER_ID && MOVE_TIMER_PAUSED.load(Ordering::SeqCst)
    {
        if left_button_down() {
            return LRESULT(0);
        }
        // A missed WM_EXITSIZEMOVE must not leave the window unable to
        // repaint. The button is up, so let this tick through and resume the
        // timer, and make sure the state skipped by the pause is drawn.
        MOVE_TIMER_PAUSED.store(false, Ordering::SeqCst);
        unsafe {
            use windows::Win32::Graphics::Gdi::InvalidateRect;
            let _ = InvalidateRect(hwnd, None, false);
        }
    }

    if msg == WM_DPICHANGED || msg == WM_SIZE {
        // Crossing monitors or restoring from maximized/snapped changes the
        // layout inside the move loop. Let the timer resume so that layout
        // paints before the drag ends.
        MOVE_TIMER_PAUSED.store(false, Ordering::SeqCst);
    }

    if msg == WM_EXITSIZEMOVE {
        #[cfg(debug_assertions)]
        if MOVE_TIMER_PAUSED.load(Ordering::SeqCst) {
            // `paints` counts the WM_PAINT messages swallowed during the drag.
            tracing::info!(
                moves = DRAG_MOVES.swap(0, Ordering::Relaxed),
                paints = DRAG_PAINTS.swap(0, Ordering::Relaxed),
                max_move_us = DRAG_MAX_MOVE_NS.swap(0, Ordering::Relaxed) / 1_000,
                "caption drag: repaint paused"
            );
        }
        MOVE_TIMER_PAUSED.store(false, Ordering::SeqCst);
        let result = unsafe { call_previous(hwnd, msg, wparam, lparam) };
        // The paused ticks only marked the window dirty; draw the final frame
        // now that the drag is over. One repaint per drag is cheap.
        unsafe {
            use windows::Win32::Graphics::Gdi::InvalidateRect;
            let _ = InvalidateRect(hwnd, None, false);
        }
        return result;
    }

    unsafe { call_previous(hwnd, msg, wparam, lparam) }
}

#[cfg(windows)]
unsafe fn call_previous(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use std::sync::atomic::Ordering;
    use windows::Win32::UI::WindowsAndMessaging::{CallWindowProcW, DefWindowProcW, WNDPROC};

    let previous = PREVIOUS_WNDPROC.load(Ordering::SeqCst);
    if previous == 0 {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: the value was returned by SetWindowLongPtrW(GWLP_WNDPROC) and
    // stays valid for the lifetime of the window.
    let previous: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(previous) };
    unsafe { CallWindowProcW(previous, hwnd, msg, wparam, lparam) }
}

#[cfg(windows)]
pub fn create_video_window(owner: isize) -> Option<isize> {
    use windows::Win32::Foundation::{HINSTANCE, HWND};
    use windows::Win32::System::SystemServices::SS_BLACKRECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, HMENU, WINDOW_STYLE, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
    };
    use windows::core::w;

    let style = WINDOW_STYLE(WS_POPUP.0 | WS_CLIPCHILDREN.0 | WS_CLIPSIBLINGS.0 | SS_BLACKRECT.0);
    let ex_style = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT;

    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            w!("STATIC"),
            w!("Spectate video"),
            style,
            0,
            0,
            0,
            0,
            HWND(owner),
            HMENU(0),
            HINSTANCE(0),
            None,
        )
    };

    if hwnd.0 == 0 {
        tracing::warn!("could not create the video window");
        None
    } else {
        Some(hwnd.0)
    }
}

#[cfg(not(windows))]
pub fn create_video_window(_: isize) -> Option<isize> {
    None
}

#[cfg(windows)]
pub fn make_preview_window(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };

    let hwnd = HWND(hwnd);
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let style = style | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 as isize;
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
        let _ = SetWindowPos(
            hwnd,
            HWND(0),
            0,
            0,
            0,
            0,
            SWP_NOMOVE
                | SWP_NOSIZE
                | SWP_NOZORDER
                | SWP_NOOWNERZORDER
                | SWP_NOACTIVATE
                | SWP_FRAMECHANGED,
        );
    }
}

#[cfg(not(windows))]
pub fn make_preview_window(_: isize) {}

/// The video window is created first and owned by the app window, so Windows
/// keeps every later popup below it and the opaque video covers the card.
/// Raise the preview to the top of the non-topmost band, without activating.
#[cfg(windows)]
pub fn raise_preview_window(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos,
    };

    unsafe {
        let _ = SetWindowPos(
            HWND(hwnd),
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

#[cfg(not(windows))]
pub fn raise_preview_window(_: isize) {}

/// GPUI 0.2.2 never reads `WindowOptions::focus` on Windows, so a new window
/// activates itself while it is created. The hover card remembers who had the
/// foreground and hands it back once the card is up.
#[cfg(windows)]
pub fn foreground_window() -> Option<isize> {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let hwnd = unsafe { GetForegroundWindow() };
    (hwnd.0 != 0).then_some(hwnd.0)
}

#[cfg(not(windows))]
pub fn foreground_window() -> Option<isize> {
    None
}

#[cfg(windows)]
pub fn restore_foreground_window(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;

    if hwnd != 0 {
        unsafe {
            let _ = SetForegroundWindow(HWND(hwnd));
        }
    }
}

#[cfg(not(windows))]
pub fn restore_foreground_window(_: isize) {}

#[cfg(windows)]
pub fn toggle_maximize(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsZoomed, SW_MAXIMIZE, SW_RESTORE, ShowWindowAsync,
    };

    let hwnd = HWND(hwnd);
    let restore = unsafe { IsZoomed(hwnd) }.as_bool();
    unsafe {
        let _ = ShowWindowAsync(hwnd, if restore { SW_RESTORE } else { SW_MAXIMIZE });
    }
}

#[cfg(not(windows))]
pub fn toggle_maximize(_: isize) {}

#[cfg(windows)]
pub fn minimize_window(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SW_MINIMIZE, ShowWindowAsync};

    unsafe {
        let _ = ShowWindowAsync(HWND(hwnd), SW_MINIMIZE);
    }
}

#[cfg(not(windows))]
pub fn minimize_window(_: isize) {}

#[cfg(windows)]
pub fn close_window(hwnd: isize) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

    unsafe {
        let _ = PostMessageW(HWND(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

#[cfg(not(windows))]
pub fn close_window(_: isize) {}

#[cfg(windows)]
pub fn window_origin(hwnd: isize) -> Option<(i32, i32)> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

    let mut rect = RECT::default();
    unsafe { GetWindowRect(HWND(hwnd), &mut rect).ok()? };
    Some((rect.left, rect.top))
}

#[cfg(not(windows))]
pub fn window_origin(_: isize) -> Option<(i32, i32)> {
    None
}

#[cfg(windows)]
pub fn cursor_position() -> Option<(i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point).ok()? };
    Some((point.x, point.y))
}

#[cfg(not(windows))]
pub fn cursor_position() -> Option<(i32, i32)> {
    None
}

#[cfg(windows)]
pub fn left_button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};

    unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 }
}

#[cfg(not(windows))]
pub fn left_button_down() -> bool {
    false
}

#[cfg(windows)]
pub fn move_window(hwnd: isize, x: i32, y: i32) {
    use windows::Win32::Foundation::{BOOL, HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, MoveWindow};

    unsafe {
        let hwnd = HWND(hwnd);
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return;
        }

        // SetWindowPos with SWP_NOZORDER is ignored for this borderless
        // frame, and dropping that flag would raise the owner above the video
        // window. MoveWindow keeps the z-order and still moves the frame.
        let _ = MoveWindow(
            hwnd,
            x,
            y,
            rect.right - rect.left,
            rect.bottom - rect.top,
            BOOL(0),
        );
    }
}

#[cfg(not(windows))]
pub fn move_window(_: isize, _: i32, _: i32) {}

/// Ask the shell to run its own move loop, which is what shows the snap
/// previews. Posted rather than sent, because the modal loop cannot run inside
/// the event dispatch that reports the press.
#[cfg(windows)]
pub fn post_move_loop(hwnd: isize) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SC_MOVE, WM_SYSCOMMAND};

    unsafe {
        let _ = PostMessageW(
            HWND(hwnd),
            WM_SYSCOMMAND,
            WPARAM(SC_MOVE as usize | 2),
            LPARAM(0),
        );
    }
}

#[cfg(not(windows))]
pub fn post_move_loop(_: isize) {}

#[cfg(windows)]
pub fn fit_video_window(
    owner: isize,
    video: isize,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
) -> Option<VideoRect> {
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetClientRect, GetWindowLongPtrW, IsWindowVisible, SWP_NOACTIVATE,
        SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos, WS_EX_NOACTIVATE,
    };

    let owner = HWND(owner);
    let video = HWND(video);

    let dpi = unsafe { GetDpiForWindow(owner) };
    let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };

    let mut client = RECT::default();
    unsafe { GetClientRect(owner, &mut client).ok()? };

    let left = (left * scale).round() as i32;
    let top = (top * scale).round() as i32;
    let right = (right * scale).round() as i32;
    let bottom = (bottom * scale).round() as i32;
    let width = (client.right - client.left - left - right).max(0);
    let height = (client.bottom - client.top - top - bottom).max(0);

    let mut origin = POINT { x: left, y: top };
    if !unsafe { ClientToScreen(owner, &mut origin) }.as_bool() {
        return None;
    }

    unsafe {
        SetWindowPos(
            video,
            HWND(0),
            origin.x,
            origin.y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
        .ok()?;
    }

    let visible = unsafe { IsWindowVisible(video) }.as_bool();
    let no_activate =
        unsafe { GetWindowLongPtrW(video, GWL_EXSTYLE) & WS_EX_NOACTIVATE.0 as isize != 0 };

    Some(VideoRect {
        x: origin.x,
        y: origin.y,
        width,
        height,
        visible,
        no_activate,
    })
}

#[cfg(not(windows))]
pub fn fit_video_window(_: isize, _: isize, _: f32, _: f32, _: f32, _: f32) -> Option<VideoRect> {
    None
}

#[cfg(windows)]
pub fn show_video_window(owner: isize, video: isize, show: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_HWNDPREV, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, HWND_TOP, SW_HIDE,
        SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos,
        ShowWindow, WS_EX_TOPMOST,
    };

    let owner = HWND(owner);
    let video = HWND(video);

    unsafe {
        let _ = ShowWindow(video, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });

        if show {
            // The video is owned by the app window, but SetWindowPos treats
            // hWndInsertAfter as "below" and the opaque GPUI window would then
            // cover it. Place the video directly above its owner instead.
            let above = GetWindow(owner, GW_HWNDPREV);
            if above != video {
                let above_is_topmost = above.0 != 0
                    && GetWindowLongPtrW(above, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as isize != 0;
                let insert_after = if above.0 == 0 || above_is_topmost {
                    HWND_TOP
                } else {
                    above
                };
                let _ = SetWindowPos(
                    video,
                    insert_after,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
        }
    }
}

#[cfg(not(windows))]
pub fn show_video_window(_: isize, _: isize, _: bool) {}

#[cfg(windows)]
pub fn is_window_minimized(owner: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::IsIconic;

    unsafe { IsIconic(HWND(owner)).as_bool() }
}

#[cfg(not(windows))]
pub fn is_window_minimized(_: isize) -> bool {
    false
}

/// Put the bottom of the window's client area on the monitor work area. The
/// development placement uses client bounds, but Windows adds a title bar and
/// frame above them, so the frame otherwise ends below the display edge and
/// clips the bottom of the playback strip.
#[cfg(windows)]
pub fn anchor_window_bottom(owner: isize) {
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::{
        ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetWindowRect, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
        SetWindowPos,
    };

    let owner = HWND(owner);
    let mut client = RECT::default();
    let mut outer = RECT::default();
    unsafe {
        if GetClientRect(owner, &mut client).is_err() || GetWindowRect(owner, &mut outer).is_err() {
            return;
        }
    }

    let mut origin = POINT { x: 0, y: 0 };
    if !unsafe { ClientToScreen(owner, &mut origin) }.as_bool() {
        return;
    }

    let monitor = unsafe { MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return;
    }

    let frame_top = origin.y - outer.top;
    let wanted_client_top = info.rcWork.bottom - client.bottom;
    let wanted_outer_top = wanted_client_top - frame_top;
    if (outer.top - wanted_outer_top).abs() <= 1 {
        return;
    }

    unsafe {
        let _ = SetWindowPos(
            owner,
            HWND(0),
            outer.left,
            wanted_outer_top,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

#[cfg(not(windows))]
pub fn anchor_window_bottom(_: isize) {}

#[cfg(windows)]
pub fn refresh_video_window(video: isize) {
    use std::thread::sleep;
    use std::time::Duration;

    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        RDW_ALLCHILDREN, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
    };

    let video = HWND(video);
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(video, &mut rect) }.is_err() {
        return;
    }

    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width < 3 || height < 3 {
        return;
    }

    // A same-size show leaves mpv's child unpainted. Change the size by two
    // pixels, give mpv a moment to handle the resize, then restore it and
    // force a redraw of the video window and its child.
    unsafe {
        let _ = SetWindowPos(
            video,
            HWND(0),
            0,
            0,
            width - 2,
            height,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    sleep(Duration::from_millis(40));
    unsafe {
        let _ = SetWindowPos(
            video,
            HWND(0),
            0,
            0,
            width,
            height,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let _ = RedrawWindow(
            video,
            None,
            None,
            RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN,
        );
    }
}

#[cfg(not(windows))]
pub fn refresh_video_window(_: isize) {}

/// Seal bytes for the current Windows user. There is no password to manage
/// and another user on the same machine cannot read the result.
#[cfg(windows)]
pub fn protect(bytes: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };
    use windows::core::PCWSTR;

    if bytes.is_empty() {
        return None;
    }

    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();

    unsafe {
        CryptProtectData(
            &input,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .ok()?;

        let sealed = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(output.pbData as *mut _));
        Some(sealed)
    }
}

#[cfg(not(windows))]
pub fn protect(_: &[u8]) -> Option<Vec<u8>> {
    None
}

#[cfg(windows)]
pub fn unprotect(bytes: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    if bytes.is_empty() {
        return None;
    }

    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();

    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .ok()?;

        let plain = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(output.pbData as *mut _));
        Some(plain)
    }
}

#[cfg(not(windows))]
pub fn unprotect(_: &[u8]) -> Option<Vec<u8>> {
    None
}

/// Open a URL in the user's default browser. Used for the login instructions;
/// Spectate never embeds a browser.
///
/// ShellExecuteW pumps the Windows message loop, which can re-enter GPUI while
/// a click listener still holds the app state. Launch it on its own thread so
/// the UI thread only queues the request.
#[cfg(windows)]
pub fn open_url(url: &str) -> bool {
    let url = url.to_string();
    std::thread::Builder::new()
        .name("open-url".to_string())
        .spawn(move || {
            use windows::Win32::UI::Shell::ShellExecuteW;
            use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
            use windows::core::{PCWSTR, w};

            let wide: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
            // SAFETY: the buffer is NUL-terminated and outlives the call.
            let result = unsafe {
                ShellExecuteW(
                    None,
                    w!("open"),
                    PCWSTR(wide.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                )
            };
            if result.0 as isize <= 32 {
                tracing::warn!("could not open the browser");
            }
        })
        .is_ok()
}

#[cfg(not(windows))]
pub fn open_url(_: &str) -> bool {
    false
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn dpapi_round_trips_bytes() {
        let plain = b"spectate login";
        let sealed = super::protect(plain).unwrap();
        assert_ne!(sealed, plain);
        assert_eq!(super::unprotect(&sealed).unwrap(), plain);
    }
}
