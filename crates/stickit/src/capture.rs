//! Keeping windows out of screen shares, recordings and screenshots.

use winit::window::Window;

/// Hides `window` from screen capture (or shows it again). Windows 10 2004+ excludes it from
/// captures entirely; older Windows shows it black instead. macOS asks capture to skip it.
pub fn hide(window: &Window, on: bool) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WDA_NONE,
        };
        let Some(hwnd) = crate::desktops::hwnd(window) else { return };
        unsafe {
            if !on {
                SetWindowDisplayAffinity(hwnd, WDA_NONE);
            } else if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 {
                SetWindowDisplayAffinity(hwnd, WDA_MONITOR);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        use objc2::msg_send;
        let Some(w) = crate::desktops::hwnd(window) else { return };
        // NSWindowSharingNone = 0, NSWindowSharingReadOnly = 1 (the default).
        let sharing: usize = if on { 0 } else { 1 };
        let _: () = unsafe { msg_send![&*w, setSharingType: sharing] };
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = (window, on);
}
