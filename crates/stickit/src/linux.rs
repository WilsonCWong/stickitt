//! Linux. Notes are X11 windows, through XWayland on Wayland desktops: they need to choose their
//! place, hide and stack, which Wayland doesn't let a window do and XWayland does everywhere.
//! What X11 can't say goes to the desktop directly: D-Bus ([`session`]) or Hyprland's socket
//! ([`hypr`]). Threads here sleep until they are told something; nothing polls.

pub mod bus;
pub mod hypr;
pub mod keys;
pub mod kwin;
pub mod portal;
pub mod session;
pub mod tray;

use crate::app::UserEvent;
use crate::config::GlobalAction;
use global_hotkey::hotkey::HotKey;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use winit::event_loop::EventLoopProxy;
use winit::platform::x11::{WindowAttributesExtX11, WindowType};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowAttributes};
use x11rb::connection::Connection;
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConfigureWindowAux, ConnectionExt, EventMask,
    Gravity, KeyButMask, MapState, PropMode, Window as XWindow,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

pub const APP_ID: &str = "dev.stickitt.Stickitt";

/// Where a desktop says its workspaces and our windows are.
#[derive(Clone, Debug, Default)]
pub struct Desktops {
    pub current: String,
    /// The ones on screen now: one for each monitor on Hyprland.
    pub shown: Vec<String>,
    /// (id, name) in order.
    pub all: Vec<(String, Option<String>)>,
    /// By window name; no desktops means all of them.
    pub windows: HashMap<String, Vec<String>>,
}

/// What we know of a window that the X server doesn't.
struct Placed {
    name: String,
    /// The desktop it belongs on, for when it is next shown.
    desktop: Option<String>,
    everywhere: bool,
    /// It has been on screen, so it has a place to come back to.
    seen: bool,
    shown: bool,
}

static WINDOWS: Mutex<Option<HashMap<XWindow, Placed>>> = Mutex::new(None);

pub fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

/// A folder only this user can look into, for the instance socket and KWin's scripts.
pub fn private_dir() -> Option<std::path::PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let uid = rustix::process::getuid().as_raw();
    let dir = dirs::runtime_dir().unwrap_or_else(std::env::temp_dir).join(format!("stickitt-{uid}"));
    let _ = std::fs::DirBuilder::new().mode(0o700).create(&dir);
    let meta = std::fs::symlink_metadata(&dir).ok()?;
    (meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0).then_some(dir)
}

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        _NET_CURRENT_DESKTOP,
        _NET_NUMBER_OF_DESKTOPS,
        _NET_DESKTOP_NAMES,
        _NET_WM_DESKTOP,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_BELOW,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_USER_TIME,
        _NET_ACTIVE_WINDOW,
        _KDE_NET_WM_STATE_SKIP_SWITCHER,
    }
}

pub struct X11 {
    pub conn: RustConnection,
    pub root: XWindow,
    pub atoms: Atoms,
}

pub fn x11() -> Option<&'static X11> {
    static DISPLAY: OnceLock<Option<X11>> = OnceLock::new();
    DISPLAY
        .get_or_init(|| {
            let (conn, screen) = x11rb::connect(None).map_err(|e| eprintln!("stickit: X11: {e}")).ok()?;
            let root = conn.setup().roots[screen].root;
            let atoms = Atoms::new(&conn).ok()?.reply().ok()?;
            Some(X11 { conn, root, atoms })
        })
        .as_ref()
}

pub fn xid(window: &Window) -> Option<XWindow> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(h) => h.window.try_into().ok(),
        RawWindowHandle::Xcb(h) => Some(h.window.get()),
        _ => None,
    }
}

impl X11 {
    pub fn values(&self, window: XWindow, property: Atom, kind: Atom) -> Option<Vec<u32>> {
        let reply = self.conn.get_property(false, window, property, kind, 0, 4096).ok()?.reply().ok()?;
        let values = reply.value32()?.collect();
        Some(values)
    }

    pub fn cardinal(&self, window: XWindow, property: Atom) -> Option<u32> {
        self.values(window, property, AtomEnum::CARDINAL.into())?.first().copied()
    }

    pub fn message(&self, window: XWindow, property: Atom, data: [u32; 5]) -> bool {
        let event = ClientMessageEvent::new(32, window, property, data);
        self.conn
            .send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, event)
            .is_ok_and(|c| c.check().is_ok())
    }

    /// Hyprland leaves X11 windows without a place in the corner: step each new note down from
    /// near the middle of the screen the pointer is on.
    fn place_new(&self, window: XWindow) {
        static NEXT: AtomicI32 = AtomicI32::new(0);
        let screen = || {
            let at = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
            let (x, y) = (at.root_x, at.root_y);
            let monitors = self.conn.randr_get_monitors(self.root, true).ok()?.reply().ok()?.monitors;
            let under = monitors.iter().find(|m| {
                (m.x..m.x.saturating_add_unsigned(m.width)).contains(&x)
                    && (m.y..m.y.saturating_add_unsigned(m.height)).contains(&y)
            });
            under.or(monitors.first()).map(|m| (m.x as i32, m.y as i32, m.width as i32, m.height as i32))
        };
        let size = self.conn.get_geometry(window).ok().and_then(|c| c.reply().ok());
        let Some(((mx, my, mw, mh), size)) = screen().zip(size) else { return };
        let step = (NEXT.fetch_add(1, Ordering::Relaxed) % 8 - 3) * 32;
        let x = mx + ((mw - size.width as i32) / 2 + step).max(0);
        let y = my + ((mh - size.height as i32) / 3 + step).max(0);
        let _ = self.conn.configure_window(window, &ConfigureWindowAux::new().x(x).y(y));
        let _ = self.conn.flush();
    }

    /// Marks the window's current place as chosen by the user, so it is shown right there.
    fn keep_place(&self, window: XWindow, seen: bool) -> bool {
        use x11rb::properties::{WmSizeHints, WmSizeHintsSpecification};
        let hints = WmSizeHints::get_normal_hints(&self.conn, window).ok().and_then(|c| c.reply().ok());
        let at = self.conn.translate_coordinates(window, self.root, 0, 0).ok().and_then(|c| c.reply().ok());
        // A new note without a place yet is for the window manager to put somewhere.
        let Some((mut hints, at)) = hints.flatten().filter(|h| seen || h.position.is_some()).zip(at) else {
            return false;
        };
        hints.position = Some((WmSizeHintsSpecification::UserSpecified, at.dst_x.into(), at.dst_y.into()));
        let _ = hints.set_normal_hints(&self.conn, window);
        true
    }

    pub fn move_to(&self, window: XWindow, desktop: u32) -> bool {
        if desktop != u32::MAX
            && !self.cardinal(self.root, self.atoms._NET_NUMBER_OF_DESKTOPS).is_some_and(|n| desktop < n)
        {
            return false;
        }
        let Some(mapped) = self.conn.get_window_attributes(window).ok().and_then(|c| c.reply().ok()) else {
            return false;
        };
        if mapped.map_state == MapState::UNMAPPED {
            return self
                .conn
                .change_property32(
                    PropMode::REPLACE,
                    window,
                    self.atoms._NET_WM_DESKTOP,
                    AtomEnum::CARDINAL,
                    &[desktop],
                )
                .is_ok_and(|c| c.check().is_ok());
        }
        self.message(window, self.atoms._NET_WM_DESKTOP, [desktop, 1, 0, 0, 0])
    }

    pub fn state(&self, window: XWindow, state: Atom, on: bool) {
        let Some(attrs) = self.conn.get_window_attributes(window).ok().and_then(|c| c.reply().ok()) else {
            return;
        };
        if attrs.map_state == MapState::UNMAPPED {
            let mut states = self.values(window, self.atoms._NET_WM_STATE, AtomEnum::ATOM.into()).unwrap_or_default();
            states.retain(|&s| s != state);
            if on {
                states.push(state);
            }
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                window,
                self.atoms._NET_WM_STATE,
                AtomEnum::ATOM,
                &states,
            );
            let _ = self.conn.flush();
        } else {
            self.message(window, self.atoms._NET_WM_STATE, [u32::from(on), state, 0, 1, 0]);
        }
    }
}

pub fn pointer_mask() -> Option<KeyButMask> {
    let x = x11()?;
    Some(x.conn.query_pointer(x.root).ok()?.reply().ok()?.mask)
}

/// What every window of ours has in common; `role` ("dock", "note-12") tells it from the others.
pub fn attributes(attrs: WindowAttributes, role: &str) -> WindowAttributes {
    let instance = format!("stickitt-{}-{role}", std::process::id());
    let class = if hypr::used() { format!("{APP_ID}.{role}") } else { APP_ID.to_string() };
    // Tiling window managers float dialogs.
    attrs.with_name(class, instance).with_x11_window_type(vec![WindowType::Dialog]).with_transparent(true)
}

/// Run once a window exists, before it is shown. `tool`: not a window to switch to.
pub fn created(window: &Window, role: &str, tool: bool) {
    let (Some(x), Some(id)) = (x11(), xid(window)) else { return };
    // By default a resize throws the picture away and shows black until the next paint. Keep it,
    // and leave what the window grows by see-through.
    let keep = ChangeWindowAttributesAux::new().bit_gravity(Gravity::NORTH_WEST).background_pixel(0);
    let _ = x.conn.change_window_attributes(id, &keep);
    let _ = x.conn.flush();
    let name = if hypr::used() { role.to_string() } else { format!("stickitt-{}-{role}", std::process::id()) };
    if let Ok(mut windows) = WINDOWS.lock() {
        windows
            .get_or_insert_default()
            .insert(id, Placed { name, desktop: None, everywhere: false, seen: false, shown: false });
    }
    if tool {
        for state in [
            x.atoms._NET_WM_STATE_SKIP_TASKBAR,
            x.atoms._NET_WM_STATE_SKIP_PAGER,
            x.atoms._KDE_NET_WM_STATE_SKIP_SWITCHER,
        ] {
            x.state(id, state, true);
        }
    }
}

/// Resizes a window from its left (`west`) or top (`north`) edge. One request, and the picture
/// stays with the corner that doesn't move, so nothing jumps before the next paint.
pub fn resize_from(window: &Window, (x, y): (i32, i32), (w, h): (u32, u32), west: bool, north: bool) {
    let (Some(x11), Some(id)) = (x11(), xid(window)) else { return };
    let gravity = match (west, north) {
        (true, true) => Gravity::SOUTH_EAST,
        (true, false) => Gravity::NORTH_EAST,
        (false, true) => Gravity::SOUTH_WEST,
        (false, false) => Gravity::NORTH_WEST,
    };
    let _ = x11.conn.change_window_attributes(id, &ChangeWindowAttributesAux::new().bit_gravity(gravity));
    let _ = x11.conn.configure_window(id, &ConfigureWindowAux::new().x(x).y(y).width(w).height(h));
    let _ = x11.conn.flush();
}

/// The window is gone.
pub fn forget(window: &Window) {
    if let (Some(id), Ok(mut windows)) = (xid(window), WINDOWS.lock()) {
        windows.get_or_insert_default().remove(&id);
    }
}

fn placed<T>(id: XWindow, f: impl FnOnce(&mut Placed) -> T) -> Option<T> {
    WINDOWS.lock().ok()?.as_mut()?.get_mut(&id).map(f)
}

static FOCUS_NEXT: AtomicBool = AtomicBool::new(false);

/// Whether the next window shown should get the keyboard. Window managers give it to every new
/// window, also ones the user didn't ask for, unless told otherwise before it appears.
pub fn focus_next(on: bool) {
    FOCUS_NEXT.store(on, Ordering::Relaxed);
}

/// winit leaves out windows that aren't on screen yet, such as a new note.
pub fn focus(window: &Window) {
    let (Some(x), Some(id)) = (x11(), xid(window)) else { return };
    if !hypr::used() {
        // 2: on the user's behalf, so it isn't taken for stealing focus.
        x.message(id, x.atoms._NET_ACTIVE_WINDOW, [2, x11rb::CURRENT_TIME, 0, 0, 0]);
    } else if let Some(name) = placed(id, |p| p.name.clone()) {
        hypr::focus(&name);
    }
}

/// Shows or hides a window. A window manager forgets a hidden window, so its desktop, place and
/// stacking (1 above, -1 below) are written down again before it comes back.
pub fn set_visible(window: &Window, on: bool, stacking: i8) {
    let (Some(x), Some(id)) = (x11(), xid(window)) else { return window.set_visible(on) };
    if is_shown(id) == on {
        return;
    }
    if !on {
        if let Some(d) = desktop_of(id) {
            placed(id, |p| p.desktop = Some(d));
        }
        placed(id, |p| p.shown = false);
        return window.set_visible(false);
    }
    x.state(id, x.atoms._NET_WM_STATE_ABOVE, stacking > 0);
    x.state(id, x.atoms._NET_WM_STATE_BELOW, stacking < 0);
    let seen = placed(id, |p| std::mem::replace(&mut p.seen, true)).unwrap_or(false);
    let has_place = x.keep_place(id, seen);
    let focus = FOCUS_NEXT.swap(false, Ordering::Relaxed);
    let _ = if focus {
        x.conn.delete_property(id, x.atoms._NET_WM_USER_TIME)
    } else {
        x.conn.change_property32(PropMode::REPLACE, id, x.atoms._NET_WM_USER_TIME, AtomEnum::CARDINAL, &[0])
    };
    let _ = x.conn.flush();
    if let Some((name, desktop, everywhere)) = placed(id, |p| (p.name.clone(), p.desktop.clone(), p.everywhere)) {
        if hypr::used() {
            if !has_place && name.starts_with("note-") {
                x.place_new(id);
            }
            hypr::before_show(&name, desktop.as_deref(), everywhere, focus);
        } else if kwin::used() {
            if everywhere || desktop.is_some() {
                kwin::move_to(name, desktop.filter(|_| !everywhere));
            }
        } else if everywhere {
            x.move_to(id, u32::MAX);
        } else if let Some(d) = desktop.and_then(|d| d.parse().ok()) {
            x.move_to(id, d);
        }
    }
    placed(id, |p| p.shown = true);
    window.set_visible(true);
}

fn is_shown(id: XWindow) -> bool {
    placed(id, |p| p.shown).unwrap_or(false)
}

pub fn desktops() -> Option<Arc<Desktops>> {
    if hypr::used() {
        return hypr::desktops();
    }
    if kwin::used() {
        return kwin::desktops();
    }
    let x = x11()?;
    let current = x.cardinal(x.root, x.atoms._NET_CURRENT_DESKTOP)?.to_string();
    let count = x.cardinal(x.root, x.atoms._NET_NUMBER_OF_DESKTOPS).unwrap_or(0);
    let names = x.conn.get_property(false, x.root, x.atoms._NET_DESKTOP_NAMES, AtomEnum::ANY, 0, 4096);
    let names = names.ok().and_then(|c| c.reply().ok()).map(|p| p.value).unwrap_or_default();
    let all = self::names(&names, count);
    Some(Arc::new(Desktops { shown: vec![current.clone()], current, all, windows: HashMap::new() }))
}

/// The desktop a window is on, or goes to when it is next shown. None for all of them.
pub fn desktop_of(id: XWindow) -> Option<String> {
    let (name, remembered, everywhere) = placed(id, |p| (p.name.clone(), p.desktop.clone(), p.everywhere))?;
    if everywhere {
        return None;
    }
    if !is_shown(id) {
        return remembered;
    }
    if hypr::used() || kwin::used() {
        if let Some(to) = kwin::pending(&name) {
            return to;
        }
        return match desktops().and_then(|d| d.windows.get(&name).map(|on| on.first().cloned())) {
            Some(on) => on,
            // Just shown: the desktop hasn't told us about it yet.
            None => remembered,
        };
    }
    let x = x11()?;
    x.cardinal(id, x.atoms._NET_WM_DESKTOP).filter(|&n| n != u32::MAX).map(|n| n.to_string()).or(remembered)
}

pub fn move_to(id: XWindow, desktop: &str) -> bool {
    let Some(name) = placed(id, |p| {
        p.desktop = Some(desktop.to_string());
        p.name.clone()
    }) else {
        return false;
    };
    let Some(x) = x11().filter(|_| is_shown(id)) else { return true };
    if hypr::used() {
        hypr::move_to(&name, desktop);
    } else if kwin::used() {
        kwin::move_to(name, Some(desktop.to_string()));
    } else {
        // The all-desktops number is for `show_on_all`, not a desktop a note was on.
        return desktop.parse().is_ok_and(|d| d != u32::MAX && x.move_to(id, d));
    }
    true
}

pub fn show_on_all(window: &Window, on: bool) {
    let (Some(x), Some(id)) = (x11(), xid(window)) else { return };
    let Some((was, name)) = placed(id, |p| (std::mem::replace(&mut p.everywhere, on), p.name.clone())) else { return };
    if was == on || !is_shown(id) {
        return;
    }
    let current = || desktops().map(|d| d.current.clone());
    if hypr::used() {
        hypr::pin(&name, on);
    } else if kwin::used() {
        kwin::move_to(name, if on { None } else { current() });
    } else if let Some(d) = if on { Some(u32::MAX) } else { current().and_then(|d| d.parse().ok()) } {
        x.move_to(id, d);
    }
}

/// Asks for these global shortcuts instead of the current ones: through the desktop on Wayland
/// (unless it can't), else from the X server.
pub fn bind_shortcuts(wanted: Vec<(HotKey, GlobalAction)>, portal: bool) {
    match session::get().filter(|_| portal && wayland()) {
        Some(s) => portal::bind(s, wanted),
        None => keys::grab(&wanted),
    }
}

/// Starts listening to the X server (shortcuts, displays) and the session bus.
pub fn start(proxy: EventLoopProxy<UserEvent>) {
    session::start(proxy.clone());
    let Some(x) = x11() else { return };
    let _ = x.conn.randr_select_input(x.root, randr::NotifyMask::SCREEN_CHANGE | randr::NotifyMask::CRTC_CHANGE);
    let _ = x.conn.flush();
    let listen = move || {
        let mut repeats = keys::Repeats::default();
        while let Ok(e) = x.conn.wait_for_event() {
            match e {
                Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => crate::displays::changed(),
                Event::KeyRelease(e) => repeats.released(&e),
                Event::KeyPress(e) => {
                    if let Some(action) = repeats.pressed(&e) {
                        let _ = proxy.send_event(UserEvent::Global(action));
                    }
                }
                _ => {}
            }
        }
    };
    let _ = std::thread::Builder::new().name("stickit-x11".into()).stack_size(256 << 10).spawn(listen);
}

/// Called as the app quits.
pub fn stop() {
    session::stop();
}

/// The connected displays, asked anew: winit's list can be a step behind after a change.
pub fn displays(window: &Window) -> Vec<crate::displays::Display> {
    let Some(x) = x11() else { return Vec::new() };
    let reply = x.conn.randr_get_monitors(x.root, true).ok().and_then(|c| c.reply().ok());
    let name = |atom| {
        let reply = x.conn.get_atom_name(atom).ok()?.reply().ok()?;
        Some(String::from_utf8_lossy(&reply.name).into_owned())
    };
    let scale_at = |px: i16, py: i16| {
        let at = |m: &winit::monitor::MonitorHandle| m.position() == (px as i32, py as i32).into();
        window.available_monitors().find(at).map_or(window.scale_factor(), |m| m.scale_factor())
    };
    let monitors = reply.map(|r| r.monitors).unwrap_or_default().into_iter();
    monitors
        .map(|m| crate::displays::Display {
            id: name(m.name).unwrap_or_default(),
            pos: (m.x as i32, m.y as i32).into(),
            size: (m.width as u32, m.height as u32).into(),
            scale: scale_at(m.x, m.y),
            primary: m.primary,
        })
        .collect()
}

pub fn pin_to_bottom(window: &Window, on: bool) {
    if let (Some(x), Some(id)) = (x11(), xid(window)) {
        x.state(id, x.atoms._NET_WM_STATE_BELOW, on);
    }
}

/// X Shape leaves fully transparent pixels click-through, including rounded corners.
pub fn input_region(data: &[u8], width: u32) -> Vec<x11rb::protocol::xproto::Rectangle> {
    use x11rb::protocol::xproto::Rectangle;
    if width == 0 || width > i16::MAX as u32 {
        return Vec::new();
    }
    let mut rects: Vec<Rectangle> = Vec::new();
    for (y, row) in data.chunks_exact(width as usize * 4).take(i16::MAX as usize).enumerate() {
        let mut x = 0;
        while x < width as usize {
            if row[x * 4 + 3] == 0 {
                x += 1;
                continue;
            }
            let start = x;
            while x < width as usize && row[x * 4 + 3] != 0 {
                x += 1;
            }
            let span = (x - start) as u16;
            if let Some(last) = rects
                .last_mut()
                .filter(|r| r.x == start as i16 && r.width == span && r.y as usize + r.height as usize == y)
            {
                last.height += 1;
            } else {
                rects.push(Rectangle { x: start as i16, y: y as i16, width: span, height: 1 });
            }
        }
    }
    rects
}

pub fn set_input_region(window: &Window, rectangles: &[x11rb::protocol::xproto::Rectangle]) {
    use x11rb::protocol::shape::{ConnectionExt, SK, SO};
    let (Some(x), Some(id)) = (x11(), xid(window)) else { return };
    let _ = x.conn.shape_rectangles(
        SO::SET,
        SK::INPUT,
        x11rb::protocol::xproto::ClipOrdering::UNSORTED,
        id,
        0,
        0,
        rectangles,
    );
    let _ = x.conn.flush();
}

/// ARGB32 visuals keep softbuffer's high byte; scale every premultiplied channel together.
pub fn opacity(data: &mut [u8], opacity: u8) {
    if opacity != 255 {
        for channel in data {
            *channel = ((*channel as u16 * opacity as u16 + 127) / 255) as u8;
        }
    }
}

pub fn names(bytes: &[u8], count: u32) -> Vec<(String, Option<String>)> {
    let names: Vec<_> = bytes.split(|&b| b == 0).collect();
    (0..count.min(256))
        .map(|i| {
            let name = names.get(i as usize).map(|s| String::from_utf8_lossy(s).into_owned()).filter(|s| !s.is_empty());
            (i.to_string(), name)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_names_keep_indices_and_handle_missing_names() {
        assert_eq!(
            names(b"Work\0Home\0", 3),
            vec![("0".into(), Some("Work".into())), ("1".into(), Some("Home".into())), ("2".into(), None)]
        );
        assert!(names(b"", 0).is_empty());
        assert_eq!(names(b"", u32::MAX).len(), 256);
        assert_eq!(names(b"\xff\0", 1)[0].1.as_deref(), Some("�"));
    }

    #[test]
    fn input_shape_excludes_transparency_and_preserves_holes() {
        let mut data = [0; 4 * 4 * 3];
        for (x, y) in [(1, 0), (2, 0), (1, 1), (2, 1), (0, 2), (3, 2)] {
            data[(y * 4 + x) * 4 + 3] = 255;
        }
        let r = input_region(&data, 4);
        assert_eq!(r.len(), 3);
        assert_eq!((r[0].x, r[0].y, r[0].width, r[0].height), (1, 0, 2, 2));
        assert_eq!((r[1].x, r[1].y, r[1].width, r[1].height), (0, 2, 1, 1));
        assert_eq!(r[2].x, 3);
        assert!(input_region(&data, 0).is_empty());
        let mut pixel = [20, 40, 60, 80];
        opacity(&mut pixel, 128);
        assert_eq!(pixel, [10, 20, 30, 40]);
        opacity(&mut pixel, 0);
        assert_eq!(pixel, [0; 4]);
    }
}
