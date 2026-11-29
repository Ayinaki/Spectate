//! The only place in the app that calls Win32 directly: find mpv's child
//! window, keep it from taking keyboard focus, and fit it to the video area.

use gpui::Window;

#[derive(Debug, Clone, Copy)]
pub struct VideoRect {
    pub width: i32,
    pub height: i32,
    pub top: i32,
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

#[cfg(windows)]
pub fn fit_mpv_child(parent: isize, top: f32, bottom: f32) -> Option<VideoRect> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetClientRect, GetWindowLongPtrW, SWP_NOACTIVATE, SWP_NOOWNERZORDER,
        SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_EX_NOACTIVATE,
    };

    let parent = HWND(parent);
    let child = find_mpv_child(parent)?;

    let dpi = unsafe { GetDpiForWindow(parent) };
    let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };

    let mut client = RECT::default();
    unsafe { GetClientRect(parent, &mut client).ok()? };

    let top = (top * scale).round() as i32;
    let bottom = (bottom * scale).round() as i32;
    let width = client.right - client.left;
    let height = (client.bottom - client.top - top - bottom).max(0);

    let no_activate = unsafe {
        let style = GetWindowLongPtrW(child, GWL_EXSTYLE);
        SetWindowLongPtrW(child, GWL_EXSTYLE, style | WS_EX_NOACTIVATE.0 as isize);
        let no_activate = GetWindowLongPtrW(child, GWL_EXSTYLE) & WS_EX_NOACTIVATE.0 as isize != 0;
        SetWindowPos(
            child,
            None,
            0,
            top,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
        .ok()?;
        no_activate
    };

    Some(VideoRect {
        width,
        height,
        top,
        no_activate,
    })
}

#[cfg(not(windows))]
pub fn fit_mpv_child(_: isize, _: f32, _: f32) -> Option<VideoRect> {
    None
}

#[cfg(windows)]
fn find_mpv_child(
    parent: windows::Win32::Foundation::HWND,
) -> Option<windows::Win32::Foundation::HWND> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetClassNameW};

    let mut after = HWND(0);

    loop {
        let child = unsafe { FindWindowExW(parent, after, None, None) };
        if child.0 == 0 {
            return None;
        }

        let mut class = [0u16; 64];
        let len = unsafe { GetClassNameW(child, &mut class) };
        if len > 0 {
            let name = String::from_utf16_lossy(&class[..len as usize]);
            if name.eq_ignore_ascii_case("mpv") {
                return Some(child);
            }
        }

        after = child;
    }
}
