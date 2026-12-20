//! The connected displays, and system notifications when they change (winit has none).

use std::sync::OnceLock;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::window::Window;

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    /// Stable across reconnects; displays of one model can share it.
    pub id: String,
    /// Origin and size in physical px.
    pub pos: PhysicalPosition<i32>,
    pub size: PhysicalSize<u32>,
    pub scale: f64,
    pub primary: bool,
}

/// The connected displays; can be empty during a switch.
pub fn list(window: &Window) -> Vec<Display> {
    imp::list(window).into_iter().filter(|d| d.size.width > 0 && d.size.height > 0).collect()
}

/// The display `home` if connected, else the primary. `at`, the current origin, breaks ties.
pub fn pick<'a>(displays: &'a [Display], home: Option<&str>, at: PhysicalPosition<i32>) -> Option<&'a Display> {
    displays
        .iter()
        .filter(|d| home == Some(d.id.as_str()))
        .min_by_key(|d| d.pos != at)
        .or_else(|| displays.iter().find(|d| d.primary))
        .or_else(|| displays.first())
}

static ON_CHANGE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Calls `f` whenever the displays change, once `watch` has been called.
pub fn on_change(f: impl Fn() + Send + Sync + 'static) {
    let _ = ON_CHANGE.set(Box::new(f));
}

/// Starts listening. Windows sends the notification to `window`.
pub fn watch(window: &Window) {
    imp::watch(window);
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub(crate) fn changed() {
    if let Some(f) = ON_CHANGE.get() {
        f();
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn from_winit(window: &Window) -> Vec<Display> {
    let primary = window.primary_monitor();
    window
        .available_monitors()
        .map(|m| Display {
            id: m.name().unwrap_or_default(),
            pos: m.position(),
            size: m.size(),
            scale: m.scale_factor(),
            primary: primary.as_ref() == Some(&m),
        })
        .collect()
}

#[cfg(windows)]
mod imp {
    pub(super) use super::from_winit as list;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_DISPLAYCHANGE, WM_NCDESTROY};
    use winit::window::Window;

    const ID: usize = 0x5354_4b44;

    pub fn watch(window: &Window) {
        if let Some(hwnd) = crate::desktops::hwnd(window) {
            unsafe { SetWindowSubclass(hwnd, Some(proc), ID, 0) };
        }
    }

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _id: usize, _data: usize) -> LRESULT {
        match msg {
            WM_DISPLAYCHANGE => super::changed(),
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, Some(proc), ID);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

/// Uses CoreGraphics: winit can panic on a display being disconnected, and reads a late scale.
#[cfg(target_os = "macos")]
mod imp {
    use super::Display;
    use objc2_core_graphics::{
        CGDirectDisplayID, CGDisplayBounds, CGDisplayChangeSummaryFlags, CGDisplayCopyDisplayMode, CGDisplayMode,
        CGDisplayModelNumber, CGDisplayRegisterReconfigurationCallback, CGDisplaySerialNumber, CGDisplayVendorNumber,
        CGError, CGGetActiveDisplayList, CGMainDisplayID,
    };
    use std::ffi::c_void;
    use winit::dpi::{PhysicalPosition, PhysicalSize};
    use winit::window::Window;

    pub fn list(_: &Window) -> Vec<Display> {
        let mut ids: [CGDirectDisplayID; 16] = [0; 16];
        let mut count = 0;
        // SAFETY: `ids` has room for the 16 asked for, and both pointers outlive the call.
        let status = unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) };
        if status != CGError::Success {
            return Vec::new();
        }
        let main = CGMainDisplayID();
        ids.iter().take(count as usize).map(|&id| display(id, id == main)).collect()
    }

    fn display(id: CGDirectDisplayID, primary: bool) -> Display {
        // Bounds are in points.
        let bounds = CGDisplayBounds(id);
        let mode = CGDisplayCopyDisplayMode(id);
        let (points, pixels) = (CGDisplayMode::width(mode.as_deref()), CGDisplayMode::pixel_width(mode.as_deref()));
        let scale = if points > 0 && pixels > points { pixels as f64 / points as f64 } else { 1.0 };
        let px = |v: f64| (v * scale).round();
        Display {
            // `CGDirectDisplayID` can change on reconnect.
            id: format!("{}-{}-{}", CGDisplayVendorNumber(id), CGDisplayModelNumber(id), CGDisplaySerialNumber(id)),
            pos: PhysicalPosition::new(px(bounds.origin.x) as i32, px(bounds.origin.y) as i32),
            size: PhysicalSize::new(px(bounds.size.width) as u32, px(bounds.size.height) as u32),
            scale,
            primary,
        }
    }

    pub fn watch(_: &Window) {
        // SAFETY: `reconfigured` matches the signature and never looks at the null user data.
        unsafe { CGDisplayRegisterReconfigurationCallback(Some(reconfigured), std::ptr::null_mut()) };
    }

    /// Called before and after each change.
    unsafe extern "C-unwind" fn reconfigured(_: CGDirectDisplayID, flags: CGDisplayChangeSummaryFlags, _: *mut c_void) {
        if !flags.contains(CGDisplayChangeSummaryFlags::BeginConfigurationFlag) {
            super::changed();
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    pub(super) use crate::linux::displays as list;

    /// `linux::start` listens.
    pub fn watch(_: &winit::window::Window) {}
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod imp {
    pub(super) use super::from_winit as list;

    pub fn watch(_: &winit::window::Window) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(id: &str, x: i32, primary: bool) -> Display {
        let (pos, size) = (PhysicalPosition::new(x, 0), PhysicalSize::new(1920, 1080));
        Display { id: id.into(), pos, size, scale: 1.0, primary }
    }

    fn picked(displays: &[Display], home: Option<&str>, at: i32) -> Option<(String, i32)> {
        pick(displays, home, PhysicalPosition::new(at, 0)).map(|d| (d.id.clone(), d.pos.x))
    }

    #[test]
    fn picks_the_primary_without_a_home() {
        let (laptop, external) = (display("laptop", 0, true), display("external", 0, true));
        assert_eq!(picked(&[external], None, 0), Some(("external".into(), 0)));
        assert_eq!(picked(&[laptop], None, 0), Some(("laptop".into(), 0)));
        assert_eq!(picked(&[], None, 0), None);
        assert_eq!(picked(&[display("only", 0, false)], None, 0), Some(("only".into(), 0)));
    }

    #[test]
    fn picks_home_while_connected() {
        let both = [display("laptop", 0, true), display("external", 1920, false)];
        let home = Some("external");
        assert_eq!(picked(&both, home, 1920), Some(("external".into(), 1920)));
        assert_eq!(picked(&both[..1], home, 1920), Some(("laptop".into(), 0)), "unplugged");
        assert_eq!(picked(&both, home, 0), Some(("external".into(), 1920)), "plugged in again");
        let twins = [display("external", -1920, false), display("laptop", 0, true), display("external", 1920, false)];
        assert_eq!(picked(&twins, home, 1920), Some(("external".into(), 1920)));
        assert_eq!(picked(&twins, home, -1920), Some(("external".into(), -1920)));
    }
}
