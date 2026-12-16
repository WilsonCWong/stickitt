//! Key names and global shortcuts on X11: the X server wakes us for the keys we grab, where the
//! `global-hotkey` crate's Linux backend polls twenty times a second.

use crate::config::GlobalAction;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use std::sync::Mutex;
use x11rb::protocol::xproto::{ConnectionExt, GrabMode, KeyPressEvent, KeyReleaseEvent, ModMask};

struct Grab {
    code: u8,
    mods: u16,
    action: GlobalAction,
}

static GRABS: Mutex<Vec<Grab>> = Mutex::new(Vec::new());

/// Caps Lock and Num Lock don't change a shortcut.
const LOCKS: [u16; 4] = [0, 1 << 1, 1 << 4, (1 << 1) | (1 << 4)];
/// Shift, Control, Alt and Super.
const MODS: u16 = 1 | (1 << 2) | (1 << 3) | (1 << 6);

/// The XKB name of a key: `n`, `comma`, `Up`, `F5`.
pub fn name(key: Code) -> Option<String> {
    Some(keysym(key)?.0)
}

/// A key's XKB name and keysym.
fn keysym(key: Code) -> Option<(String, u32)> {
    let (name, sym) = match key {
        Code::Enter => ("Return", 0xff0d),
        Code::Escape => ("Escape", 0xff1b),
        Code::Backspace => ("BackSpace", 0xff08),
        Code::Delete => ("Delete", 0xffff),
        Code::Tab => ("Tab", 0xff09),
        Code::Space => ("space", 0x20),
        Code::ArrowLeft => ("Left", 0xff51),
        Code::ArrowUp => ("Up", 0xff52),
        Code::ArrowRight => ("Right", 0xff53),
        Code::ArrowDown => ("Down", 0xff54),
        Code::Equal => ("equal", 0x3d),
        Code::Minus => ("minus", 0x2d),
        Code::Comma => ("comma", 0x2c),
        Code::Period => ("period", 0x2e),
        Code::Slash => ("slash", 0x2f),
        Code::Backquote => ("grave", 0x60),
        Code::BracketLeft => ("bracketleft", 0x5b),
        Code::BracketRight => ("bracketright", 0x5d),
        _ => {
            let name = key.to_string();
            if let Some(c) = name.strip_prefix("Key").or_else(|| name.strip_prefix("Digit")) {
                let c = c.to_ascii_lowercase();
                let sym = *c.as_bytes().first()? as u32;
                return Some((c, sym));
            }
            let n = name.strip_prefix('F')?.parse().ok().filter(|n| (1..=24).contains(n))?;
            let n: u32 = n;
            return Some((name, 0xffbd + n));
        }
    };
    Some((name.to_string(), sym))
}

/// Grabs these shortcuts instead of the current ones.
pub fn grab(wanted: &[(HotKey, GlobalAction)]) {
    let (Some(x), Ok(mut grabs)) = (super::x11(), GRABS.lock()) else { return };
    for g in grabs.drain(..) {
        for lock in LOCKS {
            let _ = x.conn.ungrab_key(g.code, x.root, ModMask::from(g.mods | lock));
        }
    }
    let setup = x11rb::connection::Connection::setup(&x.conn);
    let (first, last) = (setup.min_keycode, setup.max_keycode);
    let Some(map) = x.conn.get_keyboard_mapping(first, last - first + 1).ok().and_then(|c| c.reply().ok()) else {
        return;
    };
    let per_key = map.keysyms_per_keycode.max(1) as usize;
    for &(key, action) in wanted {
        let code = keysym(key.key).and_then(|(_, sym)| {
            // The unshifted symbol of any layout first, so "1" isn't found on a shifted key.
            let find = |level: usize| map.keysyms.chunks(per_key).position(|k| k.get(level) == Some(&sym));
            (0..per_key).find_map(find).map(|i| first + i as u8)
        });
        let Some(code) = code else {
            eprintln!("stickit: {}: this keyboard has no such key", action.key());
            continue;
        };
        let mut mods = 0;
        for (flag, mask) in
            [(Modifiers::SHIFT, 1), (Modifiers::CONTROL, 1 << 2), (Modifiers::ALT, 1 << 3), (Modifiers::META, 1 << 6)]
        {
            if key.mods.intersects(flag) {
                mods |= mask;
            }
        }
        let taken = LOCKS.iter().any(|lock| {
            let grab =
                x.conn.grab_key(false, x.root, ModMask::from(mods | lock), code, GrabMode::ASYNC, GrabMode::ASYNC);
            !grab.is_ok_and(|c| c.check().is_ok())
        });
        if taken {
            eprintln!("stickit: {}: another app already uses this shortcut", action.key());
        }
        grabs.push(Grab { code, mods, action });
    }
}

/// Tells a held key's repeats (a release and a press at the same instant) from real presses.
#[derive(Default)]
pub struct Repeats {
    released: Option<(u8, u32)>,
}

impl Repeats {
    pub fn released(&mut self, e: &KeyReleaseEvent) {
        self.released = Some((e.detail, e.time));
    }

    /// The shortcut behind a fresh press.
    pub fn pressed(&mut self, e: &KeyPressEvent) -> Option<GlobalAction> {
        if self.released.take() == Some((e.detail, e.time)) {
            return None;
        }
        let mods = u16::from(e.state) & MODS;
        GRABS.lock().ok()?.iter().find(|g| g.code == e.detail && g.mods == mods).map(|g| g.action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_names_and_symbols() {
        for (key, expected, sym) in [
            (Code::KeyN, "n", 0x6e),
            (Code::Digit1, "1", 0x31),
            (Code::F12, "F12", 0xffc9),
            (Code::Comma, "comma", 0x2c),
        ] {
            assert_eq!(keysym(key), Some((expected.to_string(), sym)));
        }
        assert_eq!(keysym(Code::Unidentified), None);
        assert_eq!(keysym(Code::Fn), None);
        for action in GlobalAction::ALL {
            let key: HotKey = action.default_binding().parse().unwrap();
            assert!(keysym(key.key).is_some());
        }
    }
}
