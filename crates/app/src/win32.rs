//! The only place in the app that calls Win32 directly: create the video
//! window, keep it from taking keyboard focus, and fit it to the video area.
//!
//! It also subclasses the shell window for the move-timer guard and applies
//! the fullscreen style mark that keeps OBS's Game Capture from hooking
//! Spectate automatically.
//!
//! GPUI draws through DirectComposition on a window without a redirection
//! bitmap. A child HWND is not part of that composition tree, so mpv's video
//! was invisible when embedded as a child. The video therefore gets its own
//! owned top-level window, positioned over GPUI's client area.

use gpui::Window;
use std::path::PathBuf;

/// `GetLocalTime` writes one of these. The app declares the call here rather
/// than enabling another `windows` crate feature for a single lookup.
#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[cfg(windows)]
unsafe extern "system" {
    fn GetLocalTime(time: *mut SystemTime);
}

/// Local time minus UTC for watch activity and chat timestamps.
#[cfg(windows)]
pub fn local_utc_offset_seconds() -> i64 {
    let mut local = SystemTime::default();
    // SAFETY: GetLocalTime fills one SYSTEMTIME through a live, correctly
    // sized pointer and has no other precondition.
    unsafe { GetLocalTime(&mut local) };

    let utc = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0);
    let local_seconds =
        i64::from(local.hour) * 3_600 + i64::from(local.minute) * 60 + i64::from(local.second);
    clock_offset(utc, i64::from(local.day_of_week), local_seconds)
}

#[cfg(any(windows, test))]
fn clock_offset(utc: i64, weekday: i64, local_seconds: i64) -> i64 {
    // The epoch was a Thursday. Windows numbers Sunday as zero.
    let utc_weekday = (utc.div_euclid(86_400) + 4).rem_euclid(7);
    let days = (weekday - utc_weekday + 1).rem_euclid(7) - 1;
    days * 86_400 + local_seconds - utc.rem_euclid(86_400)
}

#[test]
fn watch_days_follow_the_local_weekday_across_midnight() {
    let saturday = 2 * 86_400 + 12 * 3_600;
    assert_eq!(clock_offset(saturday, 0, 2 * 3_600), 14 * 3_600);
    assert_eq!(clock_offset(saturday, 0, 0), 12 * 3_600);
    assert_eq!(clock_offset(3 * 86_400, 6, 16 * 3_600), -8 * 3_600);
}

#[cfg(not(windows))]
pub fn local_utc_offset_seconds() -> i64 {
    0
}

/// Holds the named mutex that marks this process as the only Spectate. The
/// handle stays open until the guard drops at the end of `main`.
#[cfg(windows)]
pub struct SingleInstance {
    handle: Option<windows::Win32::Foundation::HANDLE>,
}

#[cfg(windows)]
impl Drop for SingleInstance {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            // SAFETY: the handle came from CreateMutexW and is owned here.
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(handle);
            }
        }
    }
}

/// `Some` when this process owns the single-instance mutex. `None` means
/// another Spectate already has it. A mutex that cannot be created at all is
/// treated as available, so a weird permissions problem does not block launch.
#[cfg(windows)]
pub fn single_instance() -> Option<SingleInstance> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;

    let name = instance_name();
    // SAFETY: no security attributes, no initial ownership, and the name lives
    // through the call.
    let handle = match unsafe { CreateMutexW(None, false, windows::core::PCWSTR(name.as_ptr())) } {
        Ok(handle) => handle,
        Err(err) => {
            tracing::warn!(error = %err, "could not create the single-instance mutex");
            return Some(SingleInstance { handle: None });
        }
    };

    // Read the error before logging: another Win32 call can overwrite it.
    // SAFETY: GetLastError has no preconditions.
    let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if already_running {
        // SAFETY: this handle is owned by this branch and no longer needed.
        unsafe {
            let _ = CloseHandle(handle);
        }
        return None;
    }

    Some(SingleInstance {
        handle: Some(handle),
    })
}

/// The single-instance mutex name. A debug build can add a suffix so two check
/// runs use separate config folders at the same time; a release build always
/// shares one instance.
#[cfg(windows)]
fn instance_name() -> windows::core::HSTRING {
    #[cfg(debug_assertions)]
    if let Ok(suffix) = std::env::var("SPECTATE_INSTANCE_SUFFIX") {
        let suffix: String = suffix
            .trim()
            .chars()
            .filter(|character| character.is_ascii_alphanumeric() || *character == '-')
            .collect();
        if !suffix.is_empty() {
            return windows::core::HSTRING::from(format!("Local\\Spectate-{suffix}"));
        }
    }
    windows::core::HSTRING::from("Local\\Spectate")
}

#[cfg(not(windows))]
pub struct SingleInstance;

#[cfg(not(windows))]
pub fn single_instance() -> Option<SingleInstance> {
    Some(SingleInstance)
}

#[cfg(windows)]
pub fn already_running_message() {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
    use windows::core::w;

    // SAFETY: both strings are static and null-terminated by the `w!` macro.
    unsafe {
        MessageBoxW(
            HWND::default(),
            w!("Spectate is already running. Switch to the open window."),
            w!("Spectate"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

#[cfg(not(windows))]
pub fn already_running_message() {}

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
/// `WM_MOVE`. A border resize keeps the timer; a caption drag that restores
/// a maximized window or crosses monitors lets one paint lay out the new
/// bounds and stays paused, so the rest of that drag keeps the display rate.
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

/// The first paint after a resize inside a paused caption drag draws.
#[cfg(windows)]
static MOVE_TIMER_PAINT_ONCE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Windows sends this broadcast to every top-level window when the machine
/// leaves sleep.
#[cfg(windows)]
const WM_POWERBROADCAST: u32 = 0x0218;
/// The machine woke on its own, the case a disconnected stream waits for.
#[cfg(windows)]
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
/// The viewer woke the machine from a suspend they asked for.
#[cfg(windows)]
const PBT_APMRESUMESUSPEND: usize = 0x0007;

/// Set by the window procedure on a resume, taken once by the app's poll.
#[cfg(windows)]
static RESUMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Take the resume mark. True once per wake from sleep.
#[cfg(windows)]
pub fn take_resume() -> bool {
    use std::sync::atomic::Ordering;

    RESUMED.swap(false, Ordering::SeqCst)
}

#[cfg(not(windows))]
pub fn take_resume() -> bool {
    false
}

/// The hotkey id Spectate registers for the global mute chord. It stays below
/// 0xC000, the range Windows reserves for application hotkeys.
const MUTE_HOTKEY_ID: i32 = 0x5350;
/// The hotkey chord: Ctrl+Alt+M.
#[cfg(windows)]
const WM_HOTKEY: u32 = 0x0312;
/// Set by the window procedure when the global mute hotkey fires, taken once by
/// the app's poll.
static GLOBAL_MUTE_PRESSED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Record one press of the global mute hotkey. The window procedure calls this;
/// the poll takes the mark and toggles mute once.
#[cfg(any(windows, test))]
fn note_global_mute() {
    use std::sync::atomic::Ordering;

    GLOBAL_MUTE_PRESSED.store(true, Ordering::SeqCst);
}

/// Take the pending global mute press. True once per key press.
pub fn take_global_mute() -> bool {
    use std::sync::atomic::Ordering;

    GLOBAL_MUTE_PRESSED.swap(false, Ordering::SeqCst)
}

/// What a settings change should do to the global mute registration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalHotkeyStep {
    Register,
    Unregister,
    Keep,
}

/// Register the chord only when it becomes wanted, and release it only when it
/// is held, so an unrelated settings change never re-registers a live chord.
pub fn global_hotkey_step(enabled: bool, registered: bool) -> GlobalHotkeyStep {
    match (enabled, registered) {
        (true, false) => GlobalHotkeyStep::Register,
        (false, true) => GlobalHotkeyStep::Unregister,
        _ => GlobalHotkeyStep::Keep,
    }
}

/// Register Ctrl+Alt+M as a system-wide hotkey owned by the shell window. The
/// error text goes to the status line and the log.
#[cfg(windows)]
pub fn register_global_mute(hwnd: isize) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, VK_M,
    };

    if hwnd == 0 {
        return Err("no window".to_string());
    }
    // SAFETY: the handle is this process's shell window; Windows reports a
    // chord owned by another process as an error instead of stealing it.
    unsafe {
        RegisterHotKey(
            HWND(hwnd),
            MUTE_HOTKEY_ID,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            VK_M.0 as u32,
        )
    }
    .map_err(|err| err.to_string())
}

#[cfg(not(windows))]
pub fn register_global_mute(_: isize) -> Result<(), String> {
    Err("the global mute hotkey needs Windows".to_string())
}

/// Release the global mute chord when the shell window holds it. Windows also
/// releases it on its own when the window is destroyed.
#[cfg(windows)]
pub fn unregister_global_mute(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey;

    if hwnd == 0 {
        return;
    }
    // SAFETY: releasing a chord this window does not hold only reports an
    // error that the caller has nothing to do with.
    let _ = unsafe { UnregisterHotKey(HWND(hwnd), MUTE_HOTKEY_ID) };
}

#[cfg(not(windows))]
pub fn unregister_global_mute(_: isize) {}

/// What the shell's own hit test answers while the video fills the window:
/// windowed fill, or the mini player. The interior is client area so every
/// pointer move reaches the shell and wakes the playback bar; only the thin
/// outer frame resizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoHit {
    Client,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// The window state the shell's fill hit test needs besides the point and the
/// outer window size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoHitFrame {
    /// Resize frame thickness at the window's DPI, in physical pixels.
    pub border: i32,
    /// Windowed fill or the mini player is on.
    pub fill_mode: bool,
    pub maximized: bool,
    pub fullscreen: bool,
}

/// The shell's hit-test rule in windowed fill and in the mini player. `x` and
/// `y` are physical pixels from the outer window's top-left corner, and
/// `width` and `height` are its outer size. `None` leaves the normal frame to
/// GPUI and Windows, with its caption and window buttons. A maximized or
/// fullscreen window has no resize border, so every point inside it is client
/// area.
pub fn video_hit_test(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    frame: VideoHitFrame,
) -> Option<VideoHit> {
    if !frame.fill_mode || x < 0 || y < 0 || x >= width || y >= height {
        return None;
    }
    let border = frame.border;
    if frame.fullscreen
        || frame.maximized
        || border <= 0
        || width <= border * 2
        || height <= border * 2
    {
        return Some(VideoHit::Client);
    }
    let left = x < border;
    let right = x >= width - border;
    let top = y < border;
    let bottom = y >= height - border;
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => VideoHit::TopLeft,
        (_, true, true, _) => VideoHit::TopRight,
        (true, _, _, true) => VideoHit::BottomLeft,
        (_, true, _, true) => VideoHit::BottomRight,
        (true, ..) => VideoHit::Left,
        (_, true, ..) => VideoHit::Right,
        (_, _, true, _) => VideoHit::Top,
        (_, _, _, true) => VideoHit::Bottom,
        _ => VideoHit::Client,
    })
}

#[cfg(windows)]
fn video_hit_code(hit: VideoHit) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::WindowsAndMessaging::{
        HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
        HTTOPRIGHT,
    };

    LRESULT(match hit {
        VideoHit::Client => HTCLIENT as isize,
        VideoHit::Left => HTLEFT as isize,
        VideoHit::Right => HTRIGHT as isize,
        VideoHit::Top => HTTOP as isize,
        VideoHit::Bottom => HTBOTTOM as isize,
        VideoHit::TopLeft => HTTOPLEFT as isize,
        VideoHit::TopRight => HTTOPRIGHT as isize,
        VideoHit::BottomLeft => HTBOTTOMLEFT as isize,
        VideoHit::BottomRight => HTBOTTOMRIGHT as isize,
    })
}

/// True while windowed fill or the mini player owns the shell's hit test.
#[cfg(windows)]
static VIDEO_HIT_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Switch the shell between the normal frame and the fill hit-test rule.
#[cfg(windows)]
pub fn set_video_hit_test(active: bool) {
    VIDEO_HIT_ACTIVE.store(active, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(not(windows))]
pub fn set_video_hit_test(_: bool) {}

/// OBS only checks the window style while it scans for a fullscreen game.
#[cfg(windows)]
const OBS_HINT_ACTIVE: u8 = 1;
/// The window was maximized before the hint was applied.
#[cfg(windows)]
const OBS_HINT_MAXIMIZE: u8 = 2;
/// The clear waits for GPUI's restore style change.
#[cfg(windows)]
const OBS_HINT_LEAVING: u8 = 4;
#[cfg(windows)]
static OBS_HINT_STATE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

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
    use std::sync::atomic::Ordering;

    if let Ok(mut armed) = MOVE_TIMER_ARMED_AT.lock() {
        *armed = Some(std::time::Instant::now());
    }
    MOVE_TIMER_PAINT_ONCE.store(false, Ordering::SeqCst);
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
    MOVE_TIMER_PAINT_ONCE.store(false, Ordering::SeqCst);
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
        WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_MOVE, WM_NCCALCSIZE, WM_NCHITTEST,
        WM_PAINT, WM_SIZE, WM_STYLECHANGING, WM_TIMER,
    };

    if msg == WM_NCHITTEST && VIDEO_HIT_ACTIVE.load(Ordering::SeqCst) {
        // In windowed fill and in the mini player the shell answers the hit
        // test itself: the whole interior is client area so a pointer move
        // over the video reaches the reveal zone, and only the thin outer
        // border resizes. GPUI's cached hit boxes and the top strip's default
        // caption answer never win over that zone.
        use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, IsZoomed, SM_CXPADDEDBORDER, SM_CXSIZEFRAME,
        };

        // lparam packs the screen x and y as signed 16-bit values.
        let x = i32::from((lparam.0 & 0xffff) as u16 as i16);
        let y = i32::from(((lparam.0 >> 16) & 0xffff) as u16 as i16);
        let mut rect = windows::Win32::Foundation::RECT::default();
        // SAFETY: hwnd is the shell window this procedure is installed on,
        // and rect is a live out pointer.
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
            // SAFETY: both calls only read system metrics and window state.
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
            let border = unsafe {
                GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi)
                    + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
            };
            // SAFETY: hwnd is the shell window this procedure is installed on.
            let maximized = unsafe { IsZoomed(hwnd) }.as_bool();
            let fullscreen = OBS_HINT_STATE.load(Ordering::SeqCst) & OBS_HINT_ACTIVE != 0;
            let frame = VideoHitFrame {
                border,
                fill_mode: true,
                maximized,
                fullscreen,
            };
            if let Some(hit) = video_hit_test(
                x - rect.left,
                y - rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                frame,
            ) {
                return video_hit_code(hit);
            }
        }
    }

    if msg == WM_NCCALCSIZE
        && wparam.0 != 0
        && OBS_HINT_STATE.load(Ordering::SeqCst) & OBS_HINT_ACTIVE != 0
    {
        // The mark's `WS_BORDER` would otherwise shrink the client area by
        // 2 px and draw a 1 px frame at the monitor edge, which shows the
        // window behind. Returning 0 keeps the proposed rectangle, the
        // whole window, so fullscreen has no gap; the style bits stay for
        // OBS.
        return LRESULT(0);
    }

    if msg == WM_HOTKEY && wparam.0 == MUTE_HOTKEY_ID as usize {
        note_global_mute();
        return LRESULT(0);
    }

    if msg == WM_POWERBROADCAST {
        // A resume is the one power event the app acts on. The message still
        // goes down the chain, so the shell handles it as before.
        if wparam.0 == PBT_APMRESUMEAUTOMATIC || wparam.0 == PBT_APMRESUMESUSPEND {
            RESUMED.store(true, Ordering::SeqCst);
        }
        return unsafe { call_previous(hwnd, msg, wparam, lparam) };
    }

    if msg == WM_STYLECHANGING {
        // GPUI writes the fullscreen style on a deferred task. That style
        // drops `WS_CAPTION`, which also contains `WS_BORDER`, so it strips
        // the border this mark sets; on exit it restores the style saved on
        // entering, which brings the bits back. Edit the pending style in
        // place, before it is applied, so OBS never sees the window
        // unmarked and no nested style write is needed.
        let result = unsafe { call_previous(hwnd, msg, wparam, lparam) };
        apply_obs_style_change(hwnd, lparam);
        return result;
    }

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
            tracing::info!("caption drag: paused the repaint timer");
        }
        return result;
    }

    if msg == WM_MOVE && MOVE_TIMER_PAUSED.load(Ordering::SeqCst) {
        // The bounds observer still needs to update `window_bounds` and fit
        // the video, so chain the message through.
        return unsafe { call_previous(hwnd, msg, wparam, lparam) };
    }

    if msg == WM_PAINT && MOVE_TIMER_PAUSED.load(Ordering::SeqCst) {
        if !left_button_down() {
            // The drag ended without an exit message and the timer never
            // ticked. Recover on this paint, otherwise the suppressed paints
            // would leave the shell blank.
            MOVE_TIMER_PAUSED.store(false, Ordering::SeqCst);
            MOVE_TIMER_PAINT_ONCE.store(false, Ordering::SeqCst);
        } else if MOVE_TIMER_PAINT_ONCE.swap(false, Ordering::SeqCst) {
            // A restore from maximized or a monitor crossing resized the
            // window inside the drag. Draw this one frame at the new bounds,
            // then validate the rest so the drag keeps the display rate.
            return unsafe { call_previous(hwnd, msg, wparam, lparam) };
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
        MOVE_TIMER_PAINT_ONCE.store(false, Ordering::SeqCst);
        unsafe {
            use windows::Win32::Graphics::Gdi::InvalidateRect;
            let _ = InvalidateRect(hwnd, None, false);
        }
    }

    if (msg == WM_DPICHANGED || msg == WM_SIZE) && MOVE_TIMER_PAUSED.load(Ordering::SeqCst) {
        // A caption drag that starts on a maximized window restores it, and
        // crossing monitors resizes it, so those drags resize inside the move
        // loop. Keep the drag paused, or it falls back to the repaint-bound
        // speed for the rest of the drag, and let exactly one paint lay out
        // the new bounds. A resize that arrived before the loop paused the
        // timer still gets GPUI's timer paint, so that order needs nothing.
        MOVE_TIMER_PAINT_ONCE.store(true, Ordering::SeqCst);
        let result = unsafe { call_previous(hwnd, msg, wparam, lparam) };
        // The resize leaves no update region by itself, so ask for that one
        // paint after GPUI has recorded the new bounds.
        unsafe {
            use windows::Win32::Graphics::Gdi::InvalidateRect;
            let _ = InvalidateRect(hwnd, None, false);
        }
        return result;
    }

    if msg == WM_EXITSIZEMOVE {
        MOVE_TIMER_PAUSED.store(false, Ordering::SeqCst);
        MOVE_TIMER_PAINT_ONCE.store(false, Ordering::SeqCst);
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

/// The panel colour behind mpv, as 0x00RRGGBB. It matches the app's video
/// background. When mpv takes its output window down there is nothing to
/// show, and the static class brush used to erase the host to the system
/// gray instead.
pub const VIDEO_BACKGROUND: u32 = 0x000E_0E10;

/// The previous procedure for the video window. The host paints its own
/// background and any held frame; every other message stays in the chain.
#[cfg(windows)]
static VIDEO_PREVIOUS_WNDPROC: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);

/// A frame captured from mpv at the end of a live file, kept until the next
/// session has something to draw. Top-down 32-bit BGRA.
#[cfg(windows)]
struct HeldFrame {
    bytes: Vec<u8>,
    width: u32,
    height: u32,
}

#[cfg(windows)]
static HELD_FRAME: std::sync::Mutex<Option<HeldFrame>> = std::sync::Mutex::new(None);

/// 0x00RRGGBB to the 0x00BBGGRR a GDI brush wants.
#[cfg(windows)]
fn colorref(rgb: u32) -> u32 {
    ((rgb & 0x00FF_0000) >> 16) | (rgb & 0x0000_FF00) | ((rgb & 0x0000_00FF) << 16)
}

/// DIB pixels are BGRA; the decoder hands back RGBA.
#[cfg(windows)]
fn bgra_from_rgba(rgba: &[u8]) -> Vec<u8> {
    let mut bgra = Vec::with_capacity(rgba.len());
    for pixel in rgba.as_chunks::<4>().0 {
        bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
    }
    bgra
}

/// The brush is created once. A per-paint brush would leak a GDI handle on
/// every erase, and the host erases on every show.
#[cfg(windows)]
fn video_brush() -> windows::Win32::Graphics::Gdi::HBRUSH {
    use std::sync::OnceLock;
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::Graphics::Gdi::{CreateSolidBrush, HBRUSH};

    static BRUSH: OnceLock<isize> = OnceLock::new();
    // SAFETY: CreateSolidBrush has no precondition and the handle is kept for
    // the life of the process.
    let brush =
        *BRUSH.get_or_init(|| unsafe { CreateSolidBrush(COLORREF(colorref(VIDEO_BACKGROUND))).0 });

    HBRUSH(brush)
}

/// One `BITMAPINFO` for a top-down 32-bit image. A negative height means the
/// first row in memory is the top row, which is how the decoder hands it over.
#[cfg(windows)]
fn bitmap_info(width: u32, height: u32) -> windows::Win32::Graphics::Gdi::BITMAPINFO {
    use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, RGBQUAD};

    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: width * height * 4,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [RGBQUAD::default()],
    }
}

/// Paint one client rectangle: the held frame when there is one, the panel
/// colour otherwise. Split out so the pixels can be checked without a window.
#[cfg(windows)]
fn paint_client(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    rect: windows::Win32::Foundation::RECT,
    frame: Option<(&[u8], u32, u32)>,
) {
    use windows::Win32::Graphics::Gdi::{DIB_RGB_COLORS, FillRect, SRCCOPY, StretchDIBits};

    if let Some((bytes, width, height)) = frame
        && width > 0
        && height > 0
        && bytes.len() >= width as usize * height as usize * 4
    {
        let info = bitmap_info(width, height);
        // SAFETY: bytes holds width * height * 4 live bytes and the header
        // describes exactly that buffer.
        let painted = unsafe {
            StretchDIBits(
                hdc,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                0,
                0,
                width as i32,
                height as i32,
                Some(bytes.as_ptr().cast()),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            )
        };
        if painted != 0 {
            return;
        }
    }

    // SAFETY: rect is a live value and the brush lives for the process.
    unsafe {
        let _ = FillRect(hdc, &rect, video_brush());
    }
}

/// Paint whatever the host should show right now.
#[cfg(windows)]
fn paint_held(hdc: windows::Win32::Graphics::Gdi::HDC, rect: windows::Win32::Foundation::RECT) {
    match HELD_FRAME.lock() {
        Ok(held) => {
            let frame = held
                .as_ref()
                .map(|frame| (frame.bytes.as_slice(), frame.width, frame.height));
            paint_client(hdc, rect, frame);
        }
        Err(_) => paint_client(hdc, rect, None),
    }
}

/// The video host paints itself: the panel colour, or the frame held from the
/// last session. Without this the static class brush erased it to the system
/// gray whenever mpv took its output window down.
#[cfg(windows)]
unsafe extern "system" fn video_window_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use std::sync::atomic::Ordering;
    use windows::Win32::Foundation::{LRESULT, RECT};
    use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, HDC, PAINTSTRUCT};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, GetClientRect, HTTRANSPARENT, WM_ERASEBKGND, WM_NCHITTEST,
        WM_PAINT, WNDPROC,
    };

    if msg == WM_NCHITTEST {
        // The host never takes the mouse. Its owner, the GPUI shell, is in
        // the same thread underneath it, so Windows passes the hit test down
        // to the shell: the reveal zone, clicks, and the resize border belong
        // there. Without this the default procedure reports the top strip of
        // the popup as a caption.
        return LRESULT(HTTRANSPARENT as isize);
    }

    if msg == WM_ERASEBKGND || msg == WM_PAINT {
        let mut rect = RECT::default();
        // SAFETY: hwnd is the window this procedure was installed on.
        if unsafe { GetClientRect(hwnd, &mut rect) }.is_err() {
            return LRESULT(0);
        }

        if msg == WM_ERASEBKGND {
            // Returning 1 says the erase is done, so the static brush never
            // runs.
            paint_held(HDC(wparam.0 as isize), rect);
            return LRESULT(1);
        }

        let mut paint = PAINTSTRUCT::default();
        // SAFETY: a paint begun here is ended before returning.
        unsafe {
            let hdc = BeginPaint(hwnd, &mut paint);
            paint_held(hdc, rect);
            let _ = EndPaint(hwnd, &paint);
        }
        return LRESULT(0);
    }

    let previous = VIDEO_PREVIOUS_WNDPROC.load(Ordering::SeqCst);
    if previous == 0 {
        // SAFETY: no previous procedure was recorded, so the default one owns
        // this message.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: the value came from SetWindowLongPtrW(GWLP_WNDPROC) on this
    // window and stays valid while the window exists.
    let previous: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(previous) };
    // SAFETY: the procedure belongs to this window and receives its messages.
    unsafe { CallWindowProcW(previous, hwnd, msg, wparam, lparam) }
}

/// Hold a frame the host should keep painting until the next session draws.
/// Safe from any thread: the frame is behind a mutex and the repaint is a
/// request, not a draw.
#[cfg(windows)]
pub fn hold_video_frame(video: isize, rgba: &[u8], width: u32, height: u32) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::InvalidateRect;

    if width == 0 || height == 0 || rgba.len() < width as usize * height as usize * 4 {
        return;
    }

    let frame = HeldFrame {
        bytes: bgra_from_rgba(rgba),
        width,
        height,
    };
    if let Ok(mut held) = HELD_FRAME.lock() {
        *held = Some(frame);
    }
    // SAFETY: an invalidated window paints on its own thread; a window that is
    // gone just fails the call.
    unsafe {
        let _ = InvalidateRect(HWND(video), None, false);
    }
}

#[cfg(not(windows))]
pub fn hold_video_frame(_: isize, _: &[u8], _: u32, _: u32) {}

/// Drop the held frame and repaint the panel colour.
#[cfg(windows)]
pub fn clear_video_frame(video: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::InvalidateRect;

    if let Ok(mut held) = HELD_FRAME.lock() {
        held.take();
    }
    // SAFETY: see hold_video_frame.
    unsafe {
        let _ = InvalidateRect(HWND(video), None, false);
    }
}

#[cfg(not(windows))]
pub fn clear_video_frame(_: isize) {}

#[cfg(windows)]
unsafe extern "system" {
    fn GetModuleHandleW(module_name: *const u16) -> isize;
}

/// The class the video host is created from. It has no background brush, so
/// Windows has no system gray to erase the host with before the paint hook
/// runs. The host paints itself on every erase and paint.
#[cfg(windows)]
const VIDEO_HOST_CLASS: windows::core::PCWSTR = windows::core::w!("SpectateVideoHost");

#[cfg(windows)]
unsafe extern "system" fn video_host_default_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    // SAFETY: passes the window's own message to the default procedure.
    unsafe { windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(windows)]
fn ensure_video_host_class() -> bool {
    use std::sync::OnceLock;

    use windows::Win32::Foundation::HINSTANCE;
    use windows::Win32::Graphics::Gdi::HBRUSH;
    use windows::Win32::UI::WindowsAndMessaging::{RegisterClassW, WNDCLASSW};

    static REGISTERED: OnceLock<bool> = OnceLock::new();
    *REGISTERED.get_or_init(|| {
        // SAFETY: a null module name asks for this process's module.
        let module = unsafe { GetModuleHandleW(std::ptr::null()) };
        let class = WNDCLASSW {
            lpfnWndProc: Some(video_host_default_proc),
            hInstance: HINSTANCE(module),
            hbrBackground: HBRUSH(0),
            lpszClassName: VIDEO_HOST_CLASS,
            ..Default::default()
        };
        // SAFETY: the class is fully set and lives through the call.
        let atom = unsafe { RegisterClassW(&class) };
        if atom == 0 {
            tracing::warn!(
                error = %std::io::Error::last_os_error(),
                "could not register the video host class"
            );
        }
        atom != 0
    })
}

#[cfg(windows)]
pub fn create_video_window(owner: isize) -> Option<isize> {
    use std::sync::atomic::Ordering;

    use windows::Win32::Foundation::{HINSTANCE, HWND};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, GWLP_WNDPROC, HMENU, SetWindowLongPtrW, WINDOW_STYLE, WS_CLIPCHILDREN,
        WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
    };
    use windows::core::w;

    if !ensure_video_host_class() {
        return None;
    }

    let style = WINDOW_STYLE(WS_POPUP.0 | WS_CLIPCHILDREN.0 | WS_CLIPSIBLINGS.0);
    let ex_style = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT;

    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            VIDEO_HOST_CLASS,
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
        return None;
    }

    // Paint the host from this point on. The host class has no background
    // brush, so no class paint can erase it to gray before this hook runs.
    // SAFETY: the window was just created and the procedure outlives it.
    let previous = unsafe {
        SetWindowLongPtrW(
            hwnd,
            GWLP_WNDPROC,
            video_window_proc as *const () as usize as isize,
        )
    };
    if previous == 0 {
        tracing::warn!(
            error = %std::io::Error::last_os_error(),
            "could not install the video window paint hook"
        );
    } else {
        VIDEO_PREVIOUS_WNDPROC.store(previous, Ordering::SeqCst);
    }

    Some(hwnd.0)
}

#[cfg(not(windows))]
pub fn create_video_window(_: isize) -> Option<isize> {
    None
}

/// Tear down a video host window. The second pane owns one, so closing the
/// split has to destroy it rather than leave an empty black rectangle above
/// the shell.
#[cfg(windows)]
pub fn destroy_video_window(video: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

    if video == 0 {
        return;
    }
    // SAFETY: the handle belongs to a window this process created.
    let _ = unsafe { DestroyWindow(HWND(video)) };
}

#[cfg(not(windows))]
pub fn destroy_video_window(_: isize) {}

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

/// Set a preview window's size in place, keeping its position, its Z order,
/// and the foreground window. GPUI's `Window::resize` posts `SetWindowPos`
/// without `SWP_NOACTIVATE`, which activates the window and raises it to the
/// top of its band, so a dropdown taking its results would steal focus from
/// the field. The preview windows are borderless, so this outer size is their
/// content size.
#[cfg(windows)]
pub fn resize_preview_window(hwnd: isize, width: i32, height: i32) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos,
    };

    unsafe {
        let _ = SetWindowPos(
            HWND(hwnd),
            HWND(0),
            0,
            0,
            width,
            height,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
pub fn resize_preview_window(_: isize, _: i32, _: i32) {}

/// Raise a window to the top of the band it shares with the other non-topmost
/// windows, without activating it. A preview popup needs this because the video
/// window is created first and owned by the app window, so Windows keeps every
/// later popup below it. The shell needs it on a top bar press: GPUI takes the
/// caption message for its own drag, so the raise DefWindowProc would do on a
/// caption press never happens.
#[cfg(windows)]
pub fn raise_without_activating(hwnd: isize) {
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
pub fn raise_without_activating(_: isize) {}

/// Keep the shell above other applications while the mini player is on, so
/// its exit bar over the topmost video host stays visible and clickable. The
/// call never activates the window and leaves its place and size alone.
#[cfg(windows)]
pub fn set_shell_topmost(hwnd: isize, topmost: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };

    if hwnd == 0 {
        return;
    }
    let insert_after = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    // SAFETY: the handle is the shell window this process created; the call
    // only changes its z-order band and reports failure without panicking.
    unsafe {
        let _ = SetWindowPos(
            HWND(hwnd),
            insert_after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
pub fn set_shell_topmost(_: isize, _: bool) {}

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

/// Bring the shell back from the taskbar and give it the foreground. A toast
/// click is a user action, so Windows honours the request it may refuse from a
/// background process.
#[cfg(windows)]
pub fn raise_window(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };

    unsafe {
        if IsIconic(HWND(hwnd)).as_bool() {
            let _ = ShowWindow(HWND(hwnd), SW_RESTORE);
        }
        let _ = SetForegroundWindow(HWND(hwnd));
    }
}

#[cfg(not(windows))]
pub fn raise_window(_: isize) {}

/// Initialise WinRT on this thread for the toast API. A thread that already
/// joined COM in either mode answers with an error, which is fine: the toast
/// calls still work from that apartment.
#[cfg(windows)]
pub fn init_winrt() {
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};

    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
}

#[cfg(not(windows))]
pub fn init_winrt() {}

/// Flash the taskbar button three times and stop. `FLASHW_TIMERNOFG` is absent
/// on purpose: it would blink until the viewer returned, and the caller already
/// checks that the window is in the background. The call moves nothing and
/// takes no focus.
#[cfg(windows)]
pub fn flash_taskbar_button(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{FLASHW_TRAY, FLASHWINFO, FlashWindowEx};

    let info = FLASHWINFO {
        cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
        hwnd: HWND(hwnd),
        dwFlags: FLASHW_TRAY,
        uCount: 3,
        dwTimeout: 0,
    };
    // SAFETY: `info` is a live, correctly sized FLASHWINFO naming the app's own
    // top-level window. The call reads it and returns at once.
    unsafe {
        let _ = FlashWindowEx(&info);
    }
}

#[cfg(not(windows))]
pub fn flash_taskbar_button(_: isize) {}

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

fn point_inside_client(cursor: (i32, i32), origin: (i32, i32), width: i32, height: i32) -> bool {
    cursor.0 >= origin.0
        && cursor.1 >= origin.1
        && cursor.0 < origin.0 + width
        && cursor.1 < origin.1 + height
}

/// GPUI does not send a hover-off when the pointer crosses straight to another
/// monitor. The background poll uses this client-area test to close previews.
#[cfg(windows)]
pub fn cursor_in_client(hwnd: isize) -> bool {
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos};

    let mut client = RECT::default();
    if unsafe { GetClientRect(HWND(hwnd), &mut client) }.is_err() {
        return true;
    }
    let mut origin = POINT { x: 0, y: 0 };
    if !unsafe { ClientToScreen(HWND(hwnd), &mut origin) }.as_bool() {
        return true;
    }
    let mut cursor = POINT::default();
    if unsafe { GetCursorPos(&mut cursor) }.is_err() {
        return true;
    }

    point_inside_client(
        (cursor.x, cursor.y),
        (origin.x, origin.y),
        client.right - client.left,
        client.bottom - client.top,
    )
}

#[cfg(not(windows))]
pub fn cursor_in_client(_: isize) -> bool {
    true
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
pub fn window_dpi(hwnd: isize) -> u32 {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;

    let dpi = unsafe { GetDpiForWindow(HWND(hwnd)) };
    if dpi == 0 { 96 } else { dpi }
}

#[cfg(not(windows))]
pub fn window_dpi(_: isize) -> u32 {
    96
}

#[cfg(windows)]
pub fn fit_video_window(
    owner: isize,
    video: isize,
    view: [f32; 4],
    host: Option<[f32; 4]>,
    dimensions: Option<(u32, u32)>,
) -> Option<VideoRect> {
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::Graphics::Gdi::{
        CreateRectRgn, DeleteObject, GetWindowRgnBox, HRGN, SetWindowRgn,
    };
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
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

    let physical = |edges: [f32; 4]| edges.map(|edge| (edge * scale).round() as i32);
    let [left, top, right, bottom] = physical(view);
    let width = (client.right - left - right).max(0);
    let height = (client.bottom - top - bottom).max(0);
    let mut origin = POINT { x: left, y: top };
    if !unsafe { ClientToScreen(owner, &mut origin) }.as_bool() {
        return None;
    }

    let mut current = RECT::default();
    let known = unsafe { GetWindowRect(video, &mut current) }.is_ok();
    let position = |x, y, w, h| {
        let mut flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        if known && current.right - current.left == w && current.bottom - current.top == h {
            flags |= windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE;
        }
        if known
            && current.left == x
            && current.top == y
            && current.right == x + w
            && current.bottom == y + h
        {
            return Some(());
        }
        unsafe { SetWindowPos(video, HWND(0), x, y, w, h, flags) }.ok()
    };
    let clipped = host.is_some_and(|edges| {
        let [l, t, r, b] = physical(edges);
        let mut host_width = (client.right - l - r).max(width);
        let mut host_height = (client.bottom - t - b).max(height);
        // Match mpv's aspect fit throughout the slide. Only the limiting
        // axis sets the picture scale. Clip the spare space on the other.
        if let Some((w, h)) = dimensions.filter(|&(w, h)| w != 0 && h != 0) {
            if i64::from(width) * i64::from(h) <= i64::from(height) * i64::from(w) {
                host_width = width;
            } else {
                host_height = height;
            }
        }
        if (host_width, host_height) == (width, height) {
            return false;
        }
        let x = (host_width - width) / 2;
        let y = (host_height - height) / 2;
        // Windows takes ownership of the region only on success.
        unsafe {
            let region = CreateRectRgn(x, y, x + width, y + height);
            if region.0 == 0 {
                return false;
            }
            if SetWindowRgn(video, region, true) == 0 {
                let _ = DeleteObject(region);
                return false;
            }
        }
        position(origin.x - x, origin.y - y, host_width, host_height).is_some()
    });
    if !clipped {
        position(origin.x, origin.y, width, height)?;
        unsafe {
            if GetWindowRgnBox(video, &mut RECT::default()).0 != 0 {
                SetWindowRgn(video, HRGN(0), true);
            }
        }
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
pub fn fit_video_window(
    _: isize,
    _: isize,
    _: [f32; 4],
    _: Option<[f32; 4]>,
    _: Option<(u32, u32)>,
) -> Option<VideoRect> {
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

/// Put the video host above other applications for the mini player, or back in
/// the normal band. Keeps its place, size, and the shell's focus.
#[cfg(windows)]
pub fn set_video_topmost(video: isize, topmost: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
        SetWindowPos,
    };

    if video == 0 {
        return;
    }
    let insert_after = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    // SAFETY: the handle belongs to this process's video host; the call only
    // changes its z-order and reports failure without panicking.
    unsafe {
        let _ = SetWindowPos(
            HWND(video),
            insert_after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

#[cfg(not(windows))]
pub fn set_video_topmost(_: isize, _: bool) {}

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

#[cfg(windows)]
pub fn is_window_maximized(owner: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::IsZoomed;

    unsafe { IsZoomed(HWND(owner)).as_bool() }
}

#[cfg(not(windows))]
pub fn is_window_maximized(_: isize) -> bool {
    false
}

/// A first run asks for a 1600x900 client, but Windows adds an invisible frame,
/// so the outer window is a little larger. On a display near that size the
/// bottom of the playback strip can sit under the taskbar. Clamp the outer
/// window to the monitor work area only when it does not fit, then center it
/// there. Working in native window rectangles keeps this correct at any DPI.
#[cfg(windows)]
pub fn fit_window_to_work_area(owner: isize) {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos,
    };

    let owner = HWND(owner);
    let mut rect = RECT::default();
    if let Err(err) = unsafe { GetWindowRect(owner, &mut rect) } {
        tracing::warn!(error = %err, "could not read the window bounds");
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

    let Some(fitted) = fitted_rect(info.rcWork, rect) else {
        return;
    };
    let width = fitted.right - fitted.left;
    let height = fitted.bottom - fitted.top;
    if let Err(err) = unsafe {
        SetWindowPos(
            owner,
            HWND(0),
            fitted.left,
            fitted.top,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
    } {
        tracing::warn!(error = %err, "could not fit the window to the work area");
    } else {
        tracing::info!(
            x = fitted.left,
            y = fitted.top,
            width,
            height,
            "window fitted to the work area"
        );
    }
}

/// Return the centered frame only when the outer window is larger than the
/// monitor work area. A window that already fits keeps GPUI's placement.
#[cfg(windows)]
fn fitted_rect(
    work: windows::Win32::Foundation::RECT,
    outer: windows::Win32::Foundation::RECT,
) -> Option<windows::Win32::Foundation::RECT> {
    let max_width = (work.right - work.left).max(1);
    let max_height = (work.bottom - work.top).max(1);
    let width = outer.right - outer.left;
    let height = outer.bottom - outer.top;
    if width <= max_width && height <= max_height {
        return None;
    }

    let width = width.min(max_width);
    let height = height.min(max_height);
    let left = work.left + (max_width - width) / 2;
    let top = work.top + (max_height - height) / 2;
    Some(windows::Win32::Foundation::RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    })
}

#[cfg(not(windows))]
pub fn fit_window_to_work_area(_: isize) {}

/// Size the window so its outer rectangle is `width` by `height` logical
/// pixels, keeping the place it already has.
///
/// GPUI's window bounds size the client area, and Windows adds an invisible
/// frame around it, so a size asked for on the command line would otherwise
/// come out a frame larger than requested. Native pixels keep this correct at
/// any DPI.
#[cfg(windows)]
pub fn set_outer_size(owner: isize, width: f32, height: f32) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos,
    };

    let scale = window_dpi(owner) as f32 / 96.0;
    let width = (width * scale).round() as i32;
    let height = (height * scale).round() as i32;
    if width <= 0 || height <= 0 {
        return;
    }
    if let Err(err) = unsafe {
        SetWindowPos(
            HWND(owner),
            HWND(0),
            0,
            0,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOMOVE,
        )
    } {
        tracing::warn!(error = %err, "could not size the window");
    } else {
        tracing::info!(width, height, "window sized to the outer size");
    }
}

#[cfg(not(windows))]
pub fn set_outer_size(_: isize, _: f32, _: f32) {}

/// Debug builds attach a console, and Windows is free to open it on the primary
/// display. Put it at the top of the display the app window is on, so the
/// development console does not cover the primary monitor. A maximized console
/// is restored first or Windows would keep it maximized on the old display.
#[cfg(all(windows, debug_assertions))]
pub fn place_console_window(app_hwnd: isize) {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::System::Console::GetConsoleWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, IsIconic, IsWindowVisible, IsZoomed, SW_RESTORE, SWP_NOACTIVATE,
        SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos, ShowWindow,
    };

    let console = unsafe { GetConsoleWindow() };
    if console.0 == 0 || !unsafe { IsWindowVisible(console) }.as_bool() {
        return;
    }

    if unsafe { IsIconic(console) }.as_bool() || unsafe { IsZoomed(console) }.as_bool() {
        let _ = unsafe { ShowWindow(console, SW_RESTORE) };
    }

    let app = HWND(app_hwnd);
    let monitor = unsafe { MonitorFromWindow(app, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return;
    }

    let work = info.rcWork;
    let mut rect = RECT::default();
    if let Err(err) = unsafe { GetWindowRect(console, &mut rect) } {
        tracing::warn!(error = %err, "could not read the debug console bounds");
    }
    let width = (rect.right - rect.left).clamp(320, (work.right - work.left).max(320));
    let height = (rect.bottom - rect.top).clamp(200, (work.bottom - work.top).max(200));

    match unsafe {
        SetWindowPos(
            console,
            HWND(0),
            work.left,
            work.top,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
    } {
        Ok(()) => tracing::info!(
            x = work.left,
            y = work.top,
            width,
            height,
            "debug console placed"
        ),
        Err(err) => tracing::warn!(error = %err, "could not place the debug console"),
    }
}

#[cfg(all(not(windows), debug_assertions))]
pub fn place_console_window(_: isize) {}

/// OBS's Game Capture source hooks the process that owns the foreground
/// fullscreen window in "Capture any fullscreen application" mode, but its
/// detector skips a window that looks like a regular maximized one
/// (`WS_MAXIMIZE | WS_BORDER`). Mark Spectate's window that way while it is
/// fullscreen, so that mode never hooks it automatically. "Capture specific
/// window" and the hotkey mode do not read the style, so both still capture
/// Spectate when the user asks for it.
///
/// The mark is set before GPUI applies the fullscreen style. That style drops
/// `WS_CAPTION`, which also contains `WS_BORDER`, so it would strip the
/// border bit; the window procedure keeps both bits in the pending style
/// before it applies, so GPUI's frame change lands on a marked window. On
/// exit, GPUI restores the saved style, whose caption bits contain the
/// border, and the window procedure drops the mark from that style change.
/// GPUI recalculates the frame on entering, which would draw a 1 px frame
/// and shrink the client area by 2 px; while the mark is active, the window
/// procedure answers `WM_NCCALCSIZE` with 0, which keeps the whole window
/// as the client. Fullscreen therefore has no gap, and the video fills the
/// monitor.
///
/// shortcut: an internal OBS fullscreen filter, upgrade if it stops skipping
/// regular maximized windows.
#[cfg(windows)]
pub fn mark_obs_fullscreen(hwnd: isize) {
    use std::sync::atomic::Ordering;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_BORDER, WS_MAXIMIZE,
    };

    let hwnd = HWND(hwnd);
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    let state = OBS_HINT_STATE.load(Ordering::SeqCst);
    // A quick re-entry can beat the pending exit style change. This mark's
    // own style write sends a style change too, so dropping the pending
    // clear first keeps that message from clearing the bits just set.
    let saved = if state & OBS_HINT_ACTIVE != 0 {
        state & !OBS_HINT_LEAVING
    } else if style & WS_MAXIMIZE.0 as isize != 0 {
        // A window maximized before fullscreen keeps WS_MAXIMIZE when GPUI
        // restores it, so only the border is ours to clear.
        OBS_HINT_ACTIVE | OBS_HINT_MAXIMIZE
    } else {
        OBS_HINT_ACTIVE
    };
    OBS_HINT_STATE.store(saved, Ordering::SeqCst);

    let wanted = style | WS_MAXIMIZE.0 as isize | WS_BORDER.0 as isize;
    if wanted != style {
        unsafe { SetWindowLongPtrW(hwnd, GWL_STYLE, wanted) };
    }
}

#[cfg(not(windows))]
pub fn mark_obs_fullscreen(_: isize) {}

/// Queue the clear for the style change GPUI makes when it leaves fullscreen.
/// Clearing right away would expose the still-fullscreen window to OBS for the
/// few milliseconds before GPUI restores the window. GPUI's restore re-adds the
/// caption bits, so it always changes the style; a quick re-entry drops the
/// queued clear before its own style change.
#[cfg(windows)]
pub fn request_obs_hint_clear() {
    OBS_HINT_STATE.fetch_or(OBS_HINT_LEAVING, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(not(windows))]
pub fn request_obs_hint_clear() {}

/// Keep the hint on the style change GPUI makes while fullscreen, because its
/// fullscreen style drops `WS_CAPTION`, and clear it on the style change it
/// makes on exit. Called from the window procedure for `WM_STYLECHANGING`,
/// whose `styleNew` this edits before it applies.
#[cfg(windows)]
fn apply_obs_style_change(
    hwnd: windows::Win32::Foundation::HWND,
    lparam: windows::Win32::Foundation::LPARAM,
) {
    use std::sync::atomic::Ordering;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetWindowLongPtrW, STYLESTRUCT, WS_BORDER, WS_MAXIMIZE,
    };

    // SAFETY: `WM_STYLECHANGING` passes a `STYLESTRUCT`, and the window
    // procedure may modify its `styleNew`.
    let styles = unsafe { &mut *(lparam.0 as *mut STYLESTRUCT) };
    // `WM_STYLECHANGING` is also sent for `GWL_EXSTYLE` changes, which this
    // must leave alone. The old value is still current.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    if styles.styleOld as isize != style {
        return;
    }

    let state = OBS_HINT_STATE.load(Ordering::SeqCst);
    if state & OBS_HINT_LEAVING != 0 {
        if styles.styleNew & WS_BORDER.0 != 0 {
            // GPUI restores the style saved on entering, which re-adds the
            // caption bits and the mark. Apply that style without the mark;
            // another change (DPI, placement) before the restore keeps the
            // clear queued.
            styles.styleNew &= !WS_BORDER.0;
            if state & OBS_HINT_MAXIMIZE == 0 {
                styles.styleNew &= !WS_MAXIMIZE.0;
            }
            OBS_HINT_STATE.store(0, Ordering::SeqCst);
        }
        return;
    }

    if state & OBS_HINT_ACTIVE == 0 {
        return;
    }

    // GPUI's fullscreen style drops `WS_CAPTION`, and `WS_CAPTION` contains
    // `WS_BORDER`, so that write would strip the border. Add both bits to
    // the pending style, so the applied style is the marked one.
    styles.styleNew |= WS_MAXIMIZE.0;
    styles.styleNew |= WS_BORDER.0;
}

#[cfg(windows)]
static VIDEO_REFRESH_PENDING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Clears the coalescing flag on every exit path, including a thread that
/// exits before it can restore a window.
#[cfg(windows)]
struct RefreshPending;

#[cfg(windows)]
impl Drop for RefreshPending {
    fn drop(&mut self) {
        VIDEO_REFRESH_PENDING.store(false, std::sync::atomic::Ordering::Release);
    }
}

#[cfg(windows)]
unsafe fn restore_video_window(video: windows::Win32::Foundation::HWND, width: i32, height: i32) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        RDW_ALLCHILDREN, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
    };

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

/// A same-size show can leave mpv's child unpainted. Shrink the host by two
/// pixels now, then restore it from a short-lived thread after 40ms and redraw.
/// The UI caller never sleeps. Repeated calls while a refresh is pending are
/// collapsed, which also keeps the resize work from piling up during a burst of
/// playback events.
#[cfg(windows)]
pub fn refresh_video_window(video: isize) {
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, IsWindow, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
    };

    if VIDEO_REFRESH_PENDING.swap(true, Ordering::AcqRel) {
        return;
    }
    let pending = RefreshPending;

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

    let shrunk = unsafe {
        SetWindowPos(
            video,
            HWND(0),
            0,
            0,
            width - 2,
            height,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
    if shrunk.is_err() {
        return;
    }

    let spawned = std::thread::Builder::new()
        .name("video-refresh".to_string())
        .spawn(move || {
            let _pending = pending;
            std::thread::sleep(Duration::from_millis(40));
            if unsafe { !IsWindow(video).as_bool() } {
                return;
            }

            // If the host changed size while this refresh was pending, leave
            // the new fit alone and only ask for a repaint. Restoring the
            // captured size would undo that newer layout.
            let mut current = RECT::default();
            if unsafe { GetWindowRect(video, &mut current) }.is_err() {
                return;
            }
            if current.right - current.left == width - 2 && current.bottom - current.top == height {
                unsafe {
                    restore_video_window(video, width, height);
                }
            } else {
                unsafe {
                    use windows::Win32::Graphics::Gdi::{
                        RDW_ALLCHILDREN, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow,
                    };
                    let _ = RedrawWindow(
                        video,
                        None,
                        None,
                        RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN,
                    );
                }
            }
        });

    if spawned.is_err() {
        // The guard was dropped with the failed closure, so restore directly
        // rather than leave the host two pixels narrow.
        unsafe {
            restore_video_window(video, width, height);
        }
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

/// A save dialog for choosing where an exported settings file goes. None when
/// the viewer cancels. The dialog pumps its own message loop, so it blocks the
/// caller until it closes.
#[cfg(windows)]
pub fn save_file_dialog(owner: Option<isize>, title: &str, default_name: &str) -> Option<PathBuf> {
    file_dialog(owner, title, default_name, true)
}

/// An open dialog for choosing a settings file to import. None on cancel.
#[cfg(windows)]
pub fn open_file_dialog(owner: Option<isize>, title: &str) -> Option<PathBuf> {
    file_dialog(owner, title, "settings.json", false)
}

#[cfg(windows)]
fn file_dialog(
    owner: Option<isize>,
    title: &str,
    default_name: &str,
    save: bool,
) -> Option<PathBuf> {
    let title = title.to_string();
    let default_name = default_name.to_string();

    on_dialog_thread(move || show_file_dialog(owner, &title, &default_name, save)).flatten()
}

/// A common dialog pumps the calling thread's message queue until it closes.
/// On the GPUI thread that re-enters the window procedure while the app cell is
/// already borrowed, and the panic that follows leaves the window procedure
/// and aborts the process. Pump the dialog on its own thread with COM
/// initialised, and wait for the choice here.
#[cfg(windows)]
fn on_dialog_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("spectate-dialog".to_string())
        .spawn(move || {
            let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let result = work();
            if initialized {
                unsafe { CoUninitialize() };
            }
            sender.send(result).ok();
        })
        .ok()?;

    receiver.recv().ok()
}

#[cfg(windows)]
fn show_file_dialog(
    owner: Option<isize>,
    title: &str,
    default_name: &str,
    save: bool,
) -> Option<PathBuf> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_OVERWRITEPROMPT,
        OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    use windows::core::{PCWSTR, PWSTR};

    // The dialog writes the chosen path back into this buffer.
    let mut file: Vec<u16> = default_name.encode_utf16().collect();
    file.resize(1024, 0);
    let filter: Vec<u16> = "Spectate settings (*.json)\0*.json\0All files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();

    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner.map(HWND).unwrap_or_default(),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: if save {
            OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST
        } else {
            OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST
        },
        ..Default::default()
    };

    let picked = unsafe {
        if save {
            GetSaveFileNameW(&mut dialog)
        } else {
            GetOpenFileNameW(&mut dialog)
        }
    };
    if !picked.as_bool() {
        return None;
    }

    let len = file.iter().position(|ch| *ch == 0).unwrap_or(file.len());
    Some(PathBuf::from(String::from_utf16_lossy(&file[..len])))
}

#[cfg(not(windows))]
pub fn save_file_dialog(
    _owner: Option<isize>,
    _title: &str,
    _default_name: &str,
) -> Option<PathBuf> {
    None
}

#[cfg(not(windows))]
pub fn open_file_dialog(_owner: Option<isize>, _title: &str) -> Option<PathBuf> {
    None
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn the_dialog_thread_has_com_and_is_not_the_caller() {
        use windows::Win32::System::Com::{APTTYPE, APTTYPEQUALIFIER, CoGetApartmentType};

        let caller = std::thread::current().id();
        let (thread, initialized) = super::on_dialog_thread(|| {
            let mut apartment: APTTYPE = unsafe { std::mem::zeroed() };
            let mut qualifier: APTTYPEQUALIFIER = unsafe { std::mem::zeroed() };
            let result = unsafe { CoGetApartmentType(&mut apartment, &mut qualifier) };
            (std::thread::current().id(), result.is_ok())
        })
        .expect("the dialog thread should start");

        assert_ne!(
            thread, caller,
            "a dialog must not pump the GPUI thread's queue"
        );
        assert!(initialized, "the dialog thread needs COM as an STA");
    }

    #[test]
    fn a_cursor_on_the_client_edge_is_inside() {
        use super::point_inside_client;

        assert!(point_inside_client((10, 10), (10, 10), 100, 50));
        assert!(point_inside_client((109, 59), (10, 10), 100, 50));
        assert!(!point_inside_client((110, 10), (10, 10), 100, 50));
        assert!(!point_inside_client((10, 60), (10, 10), 100, 50));
        assert!(!point_inside_client((9, 10), (10, 10), 100, 50));
    }

    #[test]
    fn a_client_on_a_negative_monitor_is_still_bounded() {
        use super::point_inside_client;

        assert!(point_inside_client((-1910, 100), (-1920, 0), 1920, 1080));
        assert!(!point_inside_client((-1921, 100), (-1920, 0), 1920, 1080));
        assert!(!point_inside_client((-1910, 1080), (-1920, 0), 1920, 1080));
    }

    #[test]
    fn dpapi_round_trips_bytes() {
        let plain = b"spectate login";
        let sealed = super::protect(plain).unwrap();
        assert_ne!(sealed, plain);
        assert_eq!(super::unprotect(&sealed).unwrap(), plain);
    }

    #[test]
    fn obs_hint_sets_and_clears_the_fullscreen_style() {
        use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, POINT, RECT, WPARAM};
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GWL_EXSTYLE, GWL_STYLE, GetClientRect,
            GetWindowLongPtrW, GetWindowRect, HMENU, SWP_FRAMECHANGED, SWP_NOACTIVATE,
            SWP_NOZORDER, SendMessageW, SetWindowLongPtrW, SetWindowPos, WINDOW_STYLE,
            WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_SIZE, WS_BORDER, WS_CAPTION, WS_EX_TOOLWINDOW,
            WS_MAXIMIZE, WS_POPUP,
        };
        use windows::core::w;

        let create = || {
            let hwnd = unsafe {
                CreateWindowExW(
                    Default::default(),
                    w!("STATIC"),
                    w!("OBS hint test"),
                    WINDOW_STYLE(WS_POPUP.0),
                    100,
                    100,
                    400,
                    300,
                    HWND(0),
                    HMENU(0),
                    HINSTANCE(0),
                    None,
                )
            };
            assert_ne!(hwnd.0, 0, "could not create the test window");
            hwnd
        };
        let style = |hwnd| unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
        let maximize = WS_MAXIMIZE.0 as isize;
        let border = WS_BORDER.0 as isize;
        let hint = maximize | border;

        let window = create();
        super::install_move_timer_guard(window.0);
        assert_eq!(style(window) & hint, 0);
        super::mark_obs_fullscreen(window.0);
        assert_eq!(style(window) & hint, hint);

        // The mark's border would otherwise shrink the client area by a
        // frame on every edge, which is the gap fullscreen showed. Fullscreen
        // covers the monitor, whose edge is where that frame showed, so the
        // whole window must stay the client there.
        let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // A headless runner has no display to fit a fullscreen window on,
        // so the client check cannot run there; the style checks above
        // still ran. The check runs here, where the gap appeared.
        if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            let sizes = |hwnd| {
                let mut outer = RECT::default();
                let mut client = RECT::default();
                assert!(unsafe { GetWindowRect(hwnd, &mut outer) }.is_ok());
                assert!(unsafe { GetClientRect(hwnd, &mut client) }.is_ok());
                (
                    outer.right - outer.left,
                    outer.bottom - outer.top,
                    client.right - client.left,
                    client.bottom - client.top,
                )
            };
            let fit_monitor = |hwnd| unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    HWND(0),
                    info.rcMonitor.left,
                    info.rcMonitor.top,
                    info.rcMonitor.right - info.rcMonitor.left,
                    info.rcMonitor.bottom - info.rcMonitor.top,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            };

            fit_monitor(window);
            let (window_width, window_height, client_width, client_height) = sizes(window);
            assert_eq!(client_width, window_width);
            assert_eq!(client_height, window_height);

            // The same placement without the window procedure shows the
            // frame the mark would otherwise add, so this sees the gap if it
            // comes back. Both windows stay hidden, so a test run never
            // shows them.
            let plain = create();
            unsafe {
                SetWindowLongPtrW(plain, GWL_STYLE, WS_POPUP.0 as isize | maximize | border);
            }
            fit_monitor(plain);
            let (window_width, _, client_width, _) = sizes(plain);
            assert!(client_width < window_width);
            unsafe {
                let _ = DestroyWindow(plain);
            }
        } else {
            eprintln!("no display, skipped the fullscreen client check");
        }

        // GPUI's fullscreen style drops WS_CAPTION, which also contains
        // WS_BORDER. The window procedure puts both bits back on the style
        // change that write causes.
        unsafe {
            SetWindowLongPtrW(window, GWL_STYLE, WS_POPUP.0 as isize | maximize);
        }
        assert_eq!(style(window) & hint, hint);

        // An extended-style change must not be mistaken for a style change.
        unsafe {
            SetWindowLongPtrW(window, GWL_EXSTYLE, WS_EX_TOOLWINDOW.0 as isize);
        }
        assert_eq!(style(window) & hint, hint);

        // GPUI's restore changes the style, and the window procedure clears
        // the hint when that change lands.
        super::request_obs_hint_clear();
        unsafe {
            SetWindowLongPtrW(
                window,
                GWL_STYLE,
                WS_POPUP.0 as isize | WS_CAPTION.0 as isize,
            );
        }
        assert_eq!(style(window) & hint, 0);

        // An intervening style change before GPUI's restore keeps the
        // queued clear for the change that brings the caption bits back.
        super::request_obs_hint_clear();
        unsafe {
            SetWindowLongPtrW(window, GWL_STYLE, WS_POPUP.0 as isize | maximize);
        }
        unsafe {
            SetWindowLongPtrW(
                window,
                GWL_STYLE,
                WS_POPUP.0 as isize | WS_CAPTION.0 as isize | hint,
            );
        }
        assert_eq!(style(window) & hint, 0);

        // A quick re-entry drops the pending clear, so GPUI's restore does
        // not clear the bits of the new fullscreen session.
        super::mark_obs_fullscreen(window.0);
        super::request_obs_hint_clear();
        super::mark_obs_fullscreen(window.0);
        unsafe {
            SetWindowLongPtrW(window, GWL_STYLE, WS_POPUP.0 as isize | maximize);
        }
        assert_eq!(style(window) & hint, hint);
        unsafe {
            SetWindowLongPtrW(
                window,
                GWL_STYLE,
                WS_POPUP.0 as isize | WS_CAPTION.0 as isize | hint,
            );
        }
        assert_eq!(style(window) & hint, hint);

        // End the re-entered session, so the next case starts unmarked.
        super::request_obs_hint_clear();
        unsafe {
            SetWindowLongPtrW(
                window,
                GWL_STYLE,
                WS_POPUP.0 as isize | WS_CAPTION.0 as isize,
            );
        }
        assert_eq!(style(window) & hint, 0);

        // A window maximized before fullscreen keeps WS_MAXIMIZE on exit.
        unsafe {
            SetWindowLongPtrW(
                window,
                GWL_STYLE,
                WS_POPUP.0 as isize | WS_CAPTION.0 as isize | maximize,
            );
        }
        super::mark_obs_fullscreen(window.0);
        unsafe {
            SetWindowLongPtrW(window, GWL_STYLE, WS_POPUP.0 as isize | maximize);
        }
        assert_eq!(style(window) & hint, hint);
        super::request_obs_hint_clear();
        unsafe {
            SetWindowLongPtrW(
                window,
                GWL_STYLE,
                WS_POPUP.0 as isize | WS_CAPTION.0 as isize | maximize | border,
            );
        }
        assert_eq!(style(window) & maximize, maximize);
        assert_eq!(style(window) & border, 0);

        // A caption drag from a maximized window restores it inside the
        // move loop. The drag stays paused and one paint lays out the new
        // bounds.
        super::arm_move_timer_guard();
        unsafe { SendMessageW(window, WM_ENTERSIZEMOVE, WPARAM(0), LPARAM(0)) };
        assert!(super::MOVE_TIMER_PAUSED.load(std::sync::atomic::Ordering::SeqCst));
        unsafe { SendMessageW(window, WM_SIZE, WPARAM(0), LPARAM(0)) };
        assert!(super::MOVE_TIMER_PAUSED.load(std::sync::atomic::Ordering::SeqCst));
        assert!(super::MOVE_TIMER_PAINT_ONCE.load(std::sync::atomic::Ordering::SeqCst));
        unsafe { SendMessageW(window, WM_SIZE, WPARAM(0), LPARAM(0)) };
        assert!(super::MOVE_TIMER_PAINT_ONCE.load(std::sync::atomic::Ordering::SeqCst));
        unsafe { SendMessageW(window, WM_EXITSIZEMOVE, WPARAM(0), LPARAM(0)) };
        assert!(!super::MOVE_TIMER_PAUSED.load(std::sync::atomic::Ordering::SeqCst));
        assert!(!super::MOVE_TIMER_PAINT_ONCE.load(std::sync::atomic::Ordering::SeqCst));

        // A border resize never arms the guard, so its move loop must not
        // pause the timer and its size change must not queue a paint.
        super::disarm_move_timer_guard();
        unsafe { SendMessageW(window, WM_ENTERSIZEMOVE, WPARAM(0), LPARAM(0)) };
        assert!(!super::MOVE_TIMER_PAUSED.load(std::sync::atomic::Ordering::SeqCst));
        unsafe { SendMessageW(window, WM_SIZE, WPARAM(0), LPARAM(0)) };
        assert!(!super::MOVE_TIMER_PAUSED.load(std::sync::atomic::Ordering::SeqCst));
        assert!(!super::MOVE_TIMER_PAINT_ONCE.load(std::sync::atomic::Ordering::SeqCst));
        unsafe { SendMessageW(window, WM_EXITSIZEMOVE, WPARAM(0), LPARAM(0)) };

        unsafe {
            let _ = DestroyWindow(window);
        }
    }
}

#[cfg(all(test, windows))]
mod work_area_tests {
    use windows::Win32::Foundation::RECT;

    #[test]
    fn an_outer_frame_is_clamped_to_the_work_area() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1600,
            bottom: 860,
        };
        // A 1600x900 client is 1616x909 once Windows adds its invisible frame.
        let outer = RECT {
            left: 8,
            top: 4,
            right: 1624,
            bottom: 913,
        };

        let fitted = super::fitted_rect(work, outer).expect("the frame should be clamped");
        assert_eq!(fitted.left, 0);
        assert_eq!(fitted.top, 0);
        assert_eq!(fitted.right - fitted.left, 1600);
        assert_eq!(fitted.bottom - fitted.top, 860);
    }

    #[test]
    fn a_window_that_fits_is_untouched() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let outer = RECT {
            left: 152,
            top: 65,
            right: 1768,
            bottom: 974,
        };

        assert!(super::fitted_rect(work, outer).is_none());
    }

    #[test]
    fn rgba_bytes_become_bgra_for_the_dib() {
        let rgba = [10, 20, 30, 255, 40, 50, 60, 128];

        assert_eq!(
            super::bgra_from_rgba(&rgba),
            vec![30, 20, 10, 255, 60, 50, 40, 128]
        );
    }

    #[test]
    fn the_panel_colour_is_converted_to_a_colorref() {
        // 0x000E0E10 is dark with a blue bias; a COLORREF names blue first.
        assert_eq!(super::colorref(0x000E_0E10), 0x0010_0E0E);
        assert_eq!(super::colorref(0x00FF_0000), 0x0000_00FF);
    }

    #[test]
    fn video_slide_centres_the_picture_and_clips_only_spare_space() {
        use windows::Win32::Foundation::{HWND, RECT};
        use windows::Win32::Graphics::Gdi::GetWindowRgnBox;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
        };

        let owner = super::create_video_window(0).unwrap();
        let video = super::create_video_window(owner).unwrap();
        let mut bounds = RECT::default();
        let mut clip = RECT::default();
        // Both test windows stay hidden.
        unsafe {
            SetWindowPos(
                HWND(owner),
                HWND(0),
                0,
                0,
                800,
                600,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
            .unwrap();
        }
        for (dimensions, horizontal) in [
            ((4, 5), true),
            ((16, 9), false),
            ((16, 9), true),
            ((4, 5), false),
        ] {
            for margin in [10., 40., 70., 20.] {
                let insets = if horizontal {
                    [margin, 0., 0., 0.]
                } else {
                    [0., 0., 0., margin]
                };
                let view =
                    super::fit_video_window(owner, video, insets, Some([0.; 4]), Some(dimensions))
                        .unwrap();
                unsafe {
                    GetWindowRect(HWND(video), &mut bounds).unwrap();
                }
                let expected = if dimensions == (16, 9) {
                    (view.width, 600)
                } else {
                    (800, view.height)
                };
                assert_eq!(
                    (bounds.right - bounds.left, bounds.bottom - bounds.top),
                    expected
                );
                assert!((bounds.left + bounds.right - (2 * view.x + view.width)).abs() <= 1);
                assert!((bounds.top + bounds.bottom - (2 * view.y + view.height)).abs() <= 1);
                let clipped = unsafe { GetWindowRgnBox(HWND(video), &mut clip).0 != 0 };
                assert_eq!(clipped, expected != (view.width, view.height));
                if !clipped {
                    continue;
                }
                assert_eq!(
                    (clip.right - clip.left, clip.bottom - clip.top),
                    (view.width, view.height)
                );
                assert_eq!(
                    (bounds.left + clip.left, bounds.top + clip.top),
                    (view.x, view.y)
                );
            }
        }
        let view = super::fit_video_window(owner, video, [20., 0., 0., 0.], None, None).unwrap();
        unsafe {
            GetWindowRect(HWND(video), &mut bounds).unwrap();
            assert_eq!(GetWindowRgnBox(HWND(video), &mut clip).0, 0);
        }
        assert_eq!(
            (bounds.right - bounds.left, bounds.bottom - bounds.top),
            (view.width, view.height)
        );
        super::destroy_video_window(video);
        super::destroy_video_window(owner);
    }

    #[test]
    fn the_video_host_class_has_no_system_brush() {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            DestroyWindow, GCLP_HBRBACKGROUND, GetClassLongPtrW,
        };

        let video = super::create_video_window(0).expect("the video host should be created");
        // SAFETY: the window was just created here and is alive for the read.
        let brush = unsafe { GetClassLongPtrW(HWND(video), GCLP_HBRBACKGROUND) };
        assert_eq!(brush, 0, "the host class must not paint a background brush");
        // SAFETY: this test owns the window and destroys it once.
        unsafe {
            let _ = DestroyWindow(HWND(video));
        }
    }

    /// The paint path, checked by pixels rather than by reading the code: a
    /// memory DC with a DIB section, the same `paint_client` the window
    /// procedure calls, then `GetPixel`. A display DC is needed only to create
    /// a compatible one; if the runner has none, the DIB's own bits are read
    /// instead.
    #[test]
    fn the_paint_path_fills_the_panel_and_stretches_a_held_frame() {
        use windows::Win32::Foundation::{COLORREF, RECT};
        use windows::Win32::Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
            DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetPixel, HBITMAP, HDC, RGBQUAD,
            ReleaseDC, SelectObject,
        };

        const SIZE: i32 = 4;
        let area = RECT {
            left: 0,
            top: 0,
            right: SIZE,
            bottom: SIZE,
        };

        let screen = unsafe { GetDC(None) };
        let dc = unsafe { CreateCompatibleDC(screen) };
        assert!(dc.0 != 0, "a memory DC is needed to paint into");

        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                biHeight: -SIZE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: (SIZE * SIZE * 4) as u32,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [RGBQUAD::default()],
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap: HBITMAP = unsafe {
            CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .expect("the DIB section should be created")
        };
        let previous = unsafe { SelectObject(dc, bitmap) };

        super::paint_client(HDC(dc.0), area, None);
        let panel = unsafe { GetPixel(dc, SIZE / 2, SIZE / 2) };
        assert_eq!(
            panel,
            COLORREF(super::colorref(super::VIDEO_BACKGROUND)),
            "an empty host paints the panel colour"
        );
        assert_ne!(
            panel,
            COLORREF(0x00F0_F0F0),
            "the system gray must not appear"
        );

        // Every pixel the same, so a stretched sample cannot depend on how
        // the blit rounds. RGBA (10, 200, 30) is COLORREF 0x000AC81E.
        let frame = [10u8, 200, 30, 255].repeat(4);
        super::paint_client(HDC(dc.0), area, Some((&frame, 2, 2)));
        let centre = unsafe { GetPixel(dc, SIZE / 2, SIZE / 2) };
        assert_eq!(
            centre,
            COLORREF(0x000A_C81E),
            "a held frame replaces the panel colour"
        );

        unsafe {
            SelectObject(dc, previous);
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(dc);
            if screen.0 != 0 {
                let _ = ReleaseDC(None, screen);
            }
        }
    }
}

// The machine facts the diagnostics copy reports. The two calls are declared
// here instead of enabling more `windows` crate features, as with
// `GetLocalTime` above.

#[cfg(windows)]
const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
#[cfg(windows)]
const RRF_RT_REG_SZ: u32 = 0x0000_0002;
#[cfg(windows)]
const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
#[cfg(windows)]
const NT_KEY: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
#[cfg(windows)]
const CPU_KEY: &str = "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0";
#[cfg(windows)]
const GPU_KEY: &str =
    "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0000";

#[cfg(windows)]
#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        key: isize,
        subkey: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut std::ffi::c_void,
        size: *mut u32,
    ) -> i32;
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct MemoryStatusEx {
    length: u32,
    memory_load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page_file: u64,
    avail_page_file: u64,
    total_virtual: u64,
    avail_virtual: u64,
    avail_extended_virtual: u64,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> i32;
}

#[cfg(windows)]
fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A registry string value, trimmed. None on a missing key or value.
#[cfg(windows)]
fn registry_string(subkey: &str, value: &str) -> Option<String> {
    use std::ptr::null_mut;

    let subkey = utf16(subkey);
    let value = utf16(value);
    let mut size = 0u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            &mut size,
        )
    };
    if status != 0 || size == 0 {
        return None;
    }
    let mut buffer = vec![0u16; size as usize / 2 + 1];
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let len = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]).trim().to_string())
}

#[cfg(windows)]
fn registry_dword(subkey: &str, value: &str) -> Option<u32> {
    use std::ptr::null_mut;

    let subkey = utf16(subkey);
    let value = utf16(value);
    let mut data = 0u32;
    let mut size = 4u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    (status == 0 && size == 4).then_some(data)
}

#[cfg(windows)]
fn memory_gib() -> Option<(f64, f64)> {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let mut status = MemoryStatusEx {
        length: std::mem::size_of::<MemoryStatusEx>() as u32,
        ..Default::default()
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    (ok != 0).then_some((
        status.total_phys as f64 / GIB,
        status.avail_phys as f64 / GIB,
    ))
}

/// Windows name, display version, and build with UBR. `ProductName` still
/// says "Windows 10" on Windows 11, so a build at 22000 or later corrects it.
#[cfg(windows)]
pub fn windows_version() -> String {
    let product = registry_string(NT_KEY, "ProductName");
    let display = registry_string(NT_KEY, "DisplayVersion");
    let build =
        registry_string(NT_KEY, "CurrentBuildNumber").and_then(|text| text.parse::<u32>().ok());
    let ubr = registry_dword(NT_KEY, "UBR");

    let mut name = product.unwrap_or_else(|| "Windows".to_string());
    if build.is_some_and(|build| build >= 22000) && name.starts_with("Windows 10") {
        name = name.replacen("Windows 10", "Windows 11", 1);
    }
    if let Some(display) = display {
        name.push(' ');
        name.push_str(&display);
    }
    match build {
        Some(build) => match ubr {
            Some(ubr) => format!("{name} (build {build}.{ubr})"),
            None => format!("{name} (build {build})"),
        },
        None => format!("{name} (build unknown)"),
    }
}

#[cfg(windows)]
pub fn cpu_name() -> String {
    registry_string(CPU_KEY, "ProcessorNameString").unwrap_or_else(|| "unknown CPU".to_string())
}

#[cfg(windows)]
pub fn gpu_name() -> String {
    let name = registry_string(GPU_KEY, "DriverDesc");
    let driver = registry_string(GPU_KEY, "DriverVersion");
    match (name, driver) {
        (Some(name), Some(driver)) => format!("{name} (driver {driver})"),
        (Some(name), None) => name,
        (None, _) => "unknown GPU".to_string(),
    }
}

#[cfg(windows)]
pub fn memory_summary() -> String {
    match memory_gib() {
        Some((total, free)) => format!("{total:.1} GiB total, {free:.1} GiB free"),
        None => "unknown memory".to_string(),
    }
}

#[cfg(not(windows))]
pub fn windows_version() -> String {
    "Windows (unavailable)".to_string()
}

#[cfg(not(windows))]
pub fn cpu_name() -> String {
    "unknown CPU".to_string()
}

#[cfg(not(windows))]
pub fn gpu_name() -> String {
    "unknown GPU".to_string()
}

#[cfg(not(windows))]
pub fn memory_summary() -> String {
    "unknown memory".to_string()
}

#[cfg(test)]
mod hotkey_tests {
    use super::*;

    #[test]
    fn a_global_mute_press_is_taken_once() {
        let _ = take_global_mute();
        assert!(!take_global_mute());
        note_global_mute();
        assert!(take_global_mute());
        assert!(!take_global_mute());
    }

    #[test]
    fn the_global_hotkey_only_changes_when_the_wanted_state_differs() {
        assert_eq!(global_hotkey_step(false, false), GlobalHotkeyStep::Keep);
        assert_eq!(
            global_hotkey_step(false, true),
            GlobalHotkeyStep::Unregister
        );
        assert_eq!(global_hotkey_step(true, false), GlobalHotkeyStep::Register);
        assert_eq!(global_hotkey_step(true, true), GlobalHotkeyStep::Keep);
    }
}

#[cfg(test)]
mod hit_tests {
    use super::{VideoHit, VideoHitFrame, video_hit_test};

    const BORDER: i32 = 8;

    fn frame(fill_mode: bool, maximized: bool, fullscreen: bool) -> VideoHitFrame {
        VideoHitFrame {
            border: BORDER,
            fill_mode,
            maximized,
            fullscreen,
        }
    }

    #[test]
    fn the_normal_frame_keeps_its_own_hit_test() {
        let normal = frame(false, false, false);
        assert_eq!(video_hit_test(5, 5, 800, 600, normal), None);
        assert_eq!(video_hit_test(400, 300, 800, 600, normal), None);
    }

    #[test]
    fn fill_mode_resizes_only_on_the_thin_outer_border() {
        let fill = frame(true, false, false);
        let hit = |x, y| video_hit_test(x, y, 800, 600, fill);

        // The interior is client area, including the top strip where the
        // hidden title bar's drag and window buttons used to sit.
        assert_eq!(hit(8, 8), Some(VideoHit::Client));
        assert_eq!(hit(400, 20), Some(VideoHit::Client));
        assert_eq!(hit(400, 300), Some(VideoHit::Client));
        assert_eq!(hit(791, 591), Some(VideoHit::Client));

        // One pixel into the border on any side, the border owns the point.
        assert_eq!(hit(400, 7), Some(VideoHit::Top));
        assert_eq!(hit(400, 8), Some(VideoHit::Client));
        assert_eq!(hit(7, 300), Some(VideoHit::Left));
        assert_eq!(hit(792, 300), Some(VideoHit::Right));
        assert_eq!(hit(400, 592), Some(VideoHit::Bottom));
        assert_eq!(hit(0, 300), Some(VideoHit::Left));
        assert_eq!(hit(799, 300), Some(VideoHit::Right));
        assert_eq!(hit(400, 0), Some(VideoHit::Top));
        assert_eq!(hit(400, 599), Some(VideoHit::Bottom));

        // Corners belong to their two edges together.
        assert_eq!(hit(0, 0), Some(VideoHit::TopLeft));
        assert_eq!(hit(7, 7), Some(VideoHit::TopLeft));
        assert_eq!(hit(792, 0), Some(VideoHit::TopRight));
        assert_eq!(hit(0, 592), Some(VideoHit::BottomLeft));
        assert_eq!(hit(799, 599), Some(VideoHit::BottomRight));

        // Points outside the window are not ours to answer.
        assert_eq!(hit(-1, 300), None);
        assert_eq!(hit(800, 300), None);
        assert_eq!(hit(400, -1), None);
        assert_eq!(hit(400, 600), None);
    }

    #[test]
    fn a_maximized_or_fullscreen_window_has_no_resize_border() {
        for (maximized, fullscreen) in [(true, false), (false, true), (true, true)] {
            let state = frame(true, maximized, fullscreen);
            for (x, y) in [(0, 0), (400, 300), (799, 599)] {
                assert_eq!(
                    video_hit_test(x, y, 800, 600, state),
                    Some(VideoHit::Client),
                    "({x}, {y}) maximized={maximized} fullscreen={fullscreen}"
                );
            }
        }
    }

    #[test]
    fn a_window_without_room_for_a_border_is_all_client_area() {
        let no_border = VideoHitFrame {
            border: 0,
            ..frame(true, false, false)
        };
        assert_eq!(
            video_hit_test(0, 0, 800, 600, no_border),
            Some(VideoHit::Client)
        );
        let fill = frame(true, false, false);
        assert_eq!(video_hit_test(1, 1, 10, 10, fill), Some(VideoHit::Client));
        assert_eq!(video_hit_test(10, 0, 10, 10, fill), None);
    }
}
