//! Mouse button and modifier state asked of the OS directly. Window events alone can't be
//! trusted for these: a window without keyboard focus doesn't see modifier changes, and on
//! macOS a focused window keeps getting pointer moves from anywhere on screen while the matching
//! button release can go to another window.

/// Brings `window` to the front and gives it the keyboard.
pub fn focus(window: &winit::window::Window) {
    #[cfg(target_os = "linux")]
    crate::linux::focus(window);
    #[cfg(not(target_os = "linux"))]
    window.focus_window();
}

/// The primary (left) mouse button is held right now.
pub fn left_button_down() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_LBUTTON};
        unsafe { GetKeyState(VK_LBUTTON as i32) < 0 }
    }
    #[cfg(target_os = "macos")]
    {
        let buttons: usize = unsafe { objc2::msg_send![objc2::class!(NSEvent), pressedMouseButtons] };
        buttons & 1 != 0
    }
    #[cfg(target_os = "linux")]
    {
        crate::linux::pointer_mask().is_some_and(|m| m.contains(x11rb::protocol::xproto::KeyButMask::BUTTON1))
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        true
    }
}

/// Ctrl (or ⌘ on macOS) is held right now.
pub fn resize_modifier_held() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL};
        unsafe { GetKeyState(VK_CONTROL as i32) < 0 }
    }
    #[cfg(target_os = "macos")]
    {
        // NSEventModifierFlagControl | NSEventModifierFlagCommand
        let flags: usize = unsafe { objc2::msg_send![objc2::class!(NSEvent), modifierFlags] };
        flags & ((1 << 18) | (1 << 20)) != 0
    }
    #[cfg(target_os = "linux")]
    {
        crate::linux::pointer_mask().is_some_and(|m| m.contains(x11rb::protocol::xproto::KeyButMask::CONTROL))
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        false
    }
}

/// `STICKIT_DEBUG=1`: print pointer and window events to stderr (for diagnosing platform quirks).
pub fn debug() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("STICKIT_DEBUG").is_some_and(|v| v != "0"))
}

/// Limits where `window` takes clicks to `area` (logical px from its top-left: x, y, w, h);
/// clicks elsewhere go to whatever is under it. macOS only: there the faint shadow a note draws
/// around its card catches clicks meant for the window below. Uses CoreGraphics' window event
/// shape, looked up at runtime; without it, the whole window keeps taking clicks. Returns
/// whether the area is in place (always, where there is nothing to do).
pub fn set_click_area(window: &winit::window::Window, area: (f64, f64, f64, f64)) -> bool {
    #[cfg(target_os = "macos")]
    return mac::set_click_area(window, area);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, area);
        true
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use std::ffi::{c_char, c_void, CStr};
    use std::sync::OnceLock;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    type MainConnection = unsafe extern "C" fn() -> i32;
    type NewRegion = unsafe extern "C" fn(*const CGRect, *mut *mut c_void) -> i32;
    type SetEventShape = unsafe extern "C" fn(i32, i32, *mut c_void) -> i32;
    type ReleaseRegion = unsafe extern "C" fn(*mut c_void) -> i32;

    extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }
    const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;

    struct Fns {
        conn: i32,
        new_region: NewRegion,
        set_shape: SetEventShape,
        release: ReleaseRegion,
    }

    fn fns() -> Option<&'static Fns> {
        static FNS: OnceLock<Option<Fns>> = OnceLock::new();
        FNS.get_or_init(|| unsafe {
            unsafe fn lookup<T: Copy>(name: &CStr) -> Option<T> {
                let p = unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) };
                // SAFETY: T is the function pointer type of `name`.
                (!p.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
            }
            let conn: MainConnection = lookup(c"CGSMainConnectionID")?;
            Some(Fns {
                conn: conn(),
                new_region: lookup(c"CGSNewRegionWithRect")?,
                set_shape: lookup(c"CGSSetWindowEventShape")?,
                release: lookup(c"CGSReleaseRegion")?,
            })
        })
        .as_ref()
    }

    pub fn set_click_area(window: &winit::window::Window, (x, y, w, h): (f64, f64, f64, f64)) -> bool {
        // Nothing to call: the whole window takes clicks, as it always did.
        let Some(f) = fns() else { return true };
        let Ok(handle) = window.window_handle() else { return false };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else { return false };
        // SAFETY: winit's handle holds a valid NSView; the event loop runs on the main thread.
        let view: &AnyObject = unsafe { handle.ns_view.cast().as_ref() };
        let Some(ns_window): Option<Retained<AnyObject>> = (unsafe { msg_send![view, window] }) else {
            return false;
        };
        let number: isize = unsafe { msg_send![&*ns_window, windowNumber] };
        if number <= 0 {
            return false;
        }
        let rect = CGRect::new(CGPoint::new(x, y), CGSize::new(w.max(0.0), h.max(0.0)));
        let mut region: *mut c_void = std::ptr::null_mut();
        // SAFETY: CoreGraphics' declarations; the region is released once applied.
        unsafe {
            if (f.new_region)(&rect, &mut region) != 0 || region.is_null() {
                return false;
            }
            let applied = (f.set_shape)(f.conn, number as i32, region) == 0;
            (f.release)(region);
            applied
        }
    }
}

/// `(x, y)` (window-relative, physical px) lies inside a `size` window.
pub fn inside(x: f64, y: f64, size: winit::dpi::PhysicalSize<u32>) -> bool {
    x >= 0.0 && y >= 0.0 && x < size.width as f64 && y < size.height as f64
}

/// Shows `icon` at once, besides `Window::set_cursor`. macOS applies a window's cursor only when
/// the pointer next moves with no button held, so one set at the start of a drag would appear
/// after the release, and one set at the release only once the pointer moves again. Elsewhere
/// `Window::set_cursor` alone is enough.
pub fn show_cursor(icon: winit::window::CursorIcon) {
    #[cfg(not(target_os = "macos"))]
    let _ = icon;
    #[cfg(target_os = "macos")]
    {
        use objc2::rc::{Allocated, Retained};
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        use objc2_core_foundation::CGPoint;
        use std::ffi::CString;

        unsafe fn ns_string(s: &str) -> Option<Retained<AnyObject>> {
            let c = CString::new(s).ok()?;
            unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
        }
        /// WebKit's move cursor: the one winit shows for `CursorIcon::Move`.
        unsafe fn load() -> Option<Retained<AnyObject>> {
            let dir = "/System/Library/Frameworks/ApplicationServices.framework/Versions/A/Frameworks/\
                       HIServices.framework/Versions/A/Resources/cursors/move";
            unsafe {
                let pdf = ns_string(&format!("{dir}/cursor.pdf"))?;
                let image: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
                let image: Option<Retained<AnyObject>> = msg_send![image, initByReferencingFile: &*pdf];
                let image = image?;
                let plist = ns_string(&format!("{dir}/info.plist"))?;
                let info: Option<Retained<AnyObject>> =
                    msg_send![class!(NSDictionary), dictionaryWithContentsOfFile: &*plist];
                let hot = |key: &str| -> f64 {
                    let (Some(info), Some(key)) = (info.as_ref(), ns_string(key)) else { return 0.0 };
                    let n: Option<Retained<AnyObject>> = msg_send![&**info, objectForKey: &*key];
                    n.map_or(0.0, |n| msg_send![&*n, doubleValue])
                };
                let hotspot = CGPoint::new(hot("hotx"), hot("hoty"));
                let cursor: Allocated<AnyObject> = msg_send![class!(NSCursor), alloc];
                msg_send![cursor, initWithImage: &*image, hotSpot: hotspot]
            }
        }
        thread_local! {
            static MOVE: Option<Retained<AnyObject>> = unsafe { load() };
        }
        use winit::window::CursorIcon;
        let cursor: Option<Retained<AnyObject>> = match icon {
            CursorIcon::Move => MOVE.with(|c| c.clone()),
            CursorIcon::Pointer => unsafe { msg_send![class!(NSCursor), pointingHandCursor] },
            CursorIcon::Text => unsafe { msg_send![class!(NSCursor), IBeamCursor] },
            CursorIcon::Grab => unsafe { msg_send![class!(NSCursor), openHandCursor] },
            CursorIcon::Grabbing => unsafe { msg_send![class!(NSCursor), closedHandCursor] },
            _ => unsafe { msg_send![class!(NSCursor), arrowCursor] },
        };
        if let Some(cursor) = cursor {
            let _: () = unsafe { msg_send![&*cursor, set] };
        }
    }
}

/// Opens a note's link: a web or mail address in the browser or mail app, a `file://` address
/// in the file's default app (a folder opens in the file manager chosen under `[general]`).
pub fn open_link(url: &str, file_manager: crate::config::FileManager) {
    if let Some(path) = file_url_path(url) {
        open_path(&path, file_manager);
        return;
    }
    #[cfg(windows)]
    let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

/// The local path a `file://` address names, as the OS writes it: `file:///C:/a` is `C:\a` on
/// Windows and `/a` on Unix. Both slash kinds work, so a pasted `file:///C:\a\b` opens too.
/// `file://server/share` names a network share. Anything else (or an empty path) is `None`.
fn file_url_path(url: &str) -> Option<std::path::PathBuf> {
    let rest = percent_decode(url.strip_prefix("file://")?);
    if rest.is_empty() {
        return None;
    }
    // `file://server/share` has no leading slash and no drive letter.
    if !rest.starts_with('/') && !is_drive(&rest) {
        #[cfg(windows)]
        let path = format!("\\\\{}", rest.replace('/', "\\"));
        #[cfg(not(windows))]
        let path = format!("//{rest}");
        return Some(path.into());
    }
    #[cfg(windows)]
    let path = {
        // `file:///C:/a` keeps the slash that precedes the drive.
        let local = rest.strip_prefix('/').filter(|p| is_drive(p)).unwrap_or(&rest);
        local.replace('/', "\\")
    };
    #[cfg(not(windows))]
    let path = rest;
    (!path.is_empty()).then(|| path.into())
}

fn is_drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// `%20` and the like back into bytes; a malformed escape is left as written.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2])) {
                out.push(hi << 4 | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn open_path(path: &std::path::Path, file_manager: crate::config::FileManager) {
    #[cfg(windows)]
    if file_manager == crate::config::FileManager::OneCommander && path.is_dir() && open_in_onecommander(path) {
        return;
    }
    #[cfg(not(windows))]
    let _ = file_manager;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
        let (verb, file) = (wide("open".as_ref()), wide(path.as_os_str()));
        unsafe {
            let none = std::ptr::null();
            ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), none, none, SW_SHOWNORMAL);
        }
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

/// Opens a folder in OneCommander: the copy its installer puts in Program Files or the per-user
/// programs folder, else one on PATH (the Store version's alias). False when none started.
#[cfg(windows)]
fn open_in_onecommander(path: &std::path::Path) -> bool {
    let mut candidates = Vec::with_capacity(3);
    let mut add = |dir: std::ffi::OsString, under_programs: bool| {
        let mut exe = std::path::PathBuf::from(dir);
        if under_programs {
            exe.push("Programs");
        }
        exe.push("OneCommander");
        exe.push("OneCommander.exe");
        candidates.push(exe);
    };
    if let Some(dir) = std::env::var_os("ProgramFiles") {
        add(dir, false);
    }
    if let Some(dir) = std::env::var_os("ProgramFiles(x86)") {
        add(dir, false);
    }
    if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
        add(dir, true);
    }
    let known = candidates.into_iter().find(|exe| exe.is_file());
    match known {
        Some(exe) => std::process::Command::new(exe).arg(path).spawn().is_ok(),
        None => std::process::Command::new("OneCommander.exe").arg(path).spawn().is_ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_become_paths() {
        assert_eq!(file_url_path("https://x.dev/a"), None);
        assert_eq!(file_url_path("file://"), None, "no path");
        assert_eq!(
            file_url_path("file:///home/me/a%20b.txt").as_deref(),
            Some(std::path::Path::new(if cfg!(windows) { "\\home\\me\\a b.txt" } else { "/home/me/a b.txt" }))
        );
        #[cfg(windows)]
        {
            assert_eq!(
                file_url_path("file:///C:/path/to/folder").as_deref(),
                Some(std::path::Path::new("C:\\path\\to\\folder"))
            );
            assert_eq!(
                file_url_path("file:///C:\\path\\to\\file.mp4").as_deref(),
                Some(std::path::Path::new("C:\\path\\to\\file.mp4"))
            );
            assert_eq!(
                file_url_path("file://server/share").as_deref(),
                Some(std::path::Path::new("\\\\server\\share"))
            );
        }
        #[cfg(not(windows))]
        {
            assert_eq!(
                file_url_path("file:///home/me/folder").as_deref(),
                Some(std::path::Path::new("/home/me/folder"))
            );
            assert_eq!(
                file_url_path("file:///C:/path/to/folder").as_deref(),
                Some(std::path::Path::new("/C:/path/to/folder"))
            );
            assert_eq!(file_url_path("file://server/share").as_deref(), Some(std::path::Path::new("//server/share")));
        }
    }

    #[test]
    fn percent_escapes_decode() {
        assert_eq!(percent_decode("a%20b%2Fc"), "a b/c");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }
}
