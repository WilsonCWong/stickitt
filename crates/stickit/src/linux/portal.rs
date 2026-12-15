//! Desktop portals: light or dark, and global shortcuts on Wayland, where only the desktop may
//! listen to every key. The desktop asks the user and has the last word on each shortcut.

use super::bus::{Message, Value};
use super::session::{Session, Then};
use crate::app::UserEvent;
use crate::config::GlobalAction;
use global_hotkey::hotkey::{HotKey, Modifiers};

pub const BUS: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";

#[derive(Default)]
pub struct State {
    wanted: Vec<(HotKey, GlobalAction)>,
    /// The shortcut session's object path.
    session: Option<String>,
    /// Numbers our requests, so answers to an abandoned one are ignored.
    round: u32,
}

pub fn start(s: &Session) {
    // Ties granted shortcuts to the app rather than to this run of it. Must come before any
    // other portal call; older portals don't have it.
    let app = vec![Value::str(super::APP_ID), Value::dict([])];
    s.bus.tell(BUS, PATH, "org.freedesktop.host.portal.Registry", "Register", app);
    let rule =
        format!("type='signal',sender='{BUS}',interface='{SETTINGS}',member='SettingChanged',arg0='{APPEARANCE}'");
    s.bus.tell_bus("AddMatch", vec![Value::Str(rule)]);
    s.call(Then::Theme, BUS, PATH, SETTINGS, "Read", vec![Value::str(APPEARANCE), Value::str("color-scheme")]);
}

/// The portal came back after a restart, without our shortcuts.
pub fn restarted(s: &Session) {
    start(s);
    if let Ok(mut state) = s.shortcuts.lock() {
        if state.session.take().is_some() {
            open(s, &mut state);
        }
    }
}

pub fn stop(s: &Session) {
    if let Some(session) = s.shortcuts.lock().ok().and_then(|mut s| s.session.take()) {
        s.bus.tell(BUS, &session, "org.freedesktop.portal.Session", "Close", vec![]);
    }
}

/// Asks the desktop for these shortcuts instead of the current ones.
pub fn bind(s: &Session, wanted: Vec<(HotKey, GlobalAction)>) {
    if s.shortcuts.lock().map_or(true, |state| state.wanted == wanted) {
        return;
    }
    stop(s);
    if let Ok(mut state) = s.shortcuts.lock() {
        state.wanted = wanted;
        state.round += 1;
        open(s, &mut state);
    }
}

fn open(s: &Session, state: &mut State) {
    if state.wanted.is_empty() {
        return;
    }
    state.round += 1;
    let options = [
        ("handle_token", Value::Str(format!("stickitt_open_{}", state.round))),
        ("session_handle_token", Value::Str(format!("stickitt_{}", state.round))),
    ];
    s.call(Then::ShortcutSession, BUS, PATH, SHORTCUTS, "CreateSession", vec![Value::dict(options)]);
}

pub fn answered(s: &Session, then: Then, m: &Message) {
    match then {
        Then::Theme if m.error.is_empty() => theme(s, m.body.first()),
        // Real answers to these come as signals; here they either started or failed.
        Then::ShortcutSession | Then::BindShortcuts if !m.error.is_empty() => {
            eprintln!("stickit: this desktop has no global shortcuts portal ({}); see the README", m.error);
            s.send(UserEvent::NoPortalShortcuts);
        }
        _ => {}
    }
}

fn theme(s: &Session, scheme: Option<&Value>) {
    if let Some(scheme) = scheme.and_then(|v| v.inner().as_u32()) {
        s.send(UserEvent::SystemTheme(scheme == 1));
    }
}

pub fn signalled(s: &Session, m: &Message) {
    match (m.interface.as_str(), m.member.as_str()) {
        (SETTINGS, "SettingChanged") if m.body.get(1).and_then(Value::as_str) == Some("color-scheme") => {
            theme(s, m.body.get(2));
        }
        (SHORTCUTS, "Activated") => {
            let Some(id) = m.body.get(1).and_then(Value::as_str) else { return };
            if let Some(action) = GlobalAction::ALL.iter().copied().find(|a| a.key() == id) {
                s.send(UserEvent::Global(action));
            }
        }
        ("org.freedesktop.portal.Request", "Response") => responded(s, m),
        _ => {}
    }
}

fn responded(s: &Session, m: &Message) {
    let Ok(mut state) = s.shortcuts.lock() else { return };
    let token = m.path.rsplit('/').next().unwrap_or_default();
    let [code, results] = &m.body[..] else { return };
    let granted = code.as_u32() == Some(0);
    if token == format!("stickitt_open_{}", state.round) {
        let Some(session) = results.get("session_handle").and_then(Value::as_str).filter(|_| granted) else {
            return s.send(UserEvent::NoPortalShortcuts);
        };
        state.session = Some(session.to_string());
        let shortcuts = state.wanted.iter().filter_map(|(key, action)| {
            let options =
                [("description", Value::str(action.doc())), ("preferred_trigger", Value::Str(trigger(*key)?))];
            Some(Value::Struct(vec![Value::str(action.key()), Value::dict(options)]))
        });
        let body = vec![
            Value::Path(session.to_string()),
            Value::Array("(sa{sv})".into(), shortcuts.collect()),
            Value::str(""),
            Value::dict([("handle_token", Value::Str(format!("stickitt_bind_{}", state.round)))]),
        ];
        s.call(Then::BindShortcuts, BUS, PATH, SHORTCUTS, "BindShortcuts", body);
    } else if token == format!("stickitt_bind_{}", state.round) && !granted {
        // The user said no: don't look for a way around it.
        eprintln!("stickit: the desktop did not grant global shortcuts");
    }
}

/// `CTRL+ALT+n`: the portal's way to write a shortcut, with XKB key names.
fn trigger(hotkey: HotKey) -> Option<String> {
    let mut out = String::new();
    for (flag, name) in [
        (Modifiers::CONTROL, "CTRL+"),
        (Modifiers::ALT, "ALT+"),
        (Modifiers::SHIFT, "SHIFT+"),
        (Modifiers::META, "LOGO+"),
    ] {
        if hotkey.mods.intersects(flag) {
            out.push_str(name);
        }
    }
    Some(out + &super::keys::name(hotkey.key)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_use_xkb_names() {
        for (binding, expected) in [
            ("CmdOrCtrl+Alt+N", "CTRL+ALT+n"),
            ("Ctrl+Alt+Comma", "CTRL+ALT+comma"),
            ("Super+Shift+ArrowUp", "SHIFT+LOGO+Up"),
            ("Ctrl+F12", "CTRL+F12"),
            ("Ctrl+1", "CTRL+1"),
        ] {
            assert_eq!(trigger(binding.parse().unwrap()).as_deref(), Some(expected));
        }
        for action in GlobalAction::ALL {
            assert!(trigger(action.default_binding().parse().unwrap()).is_some());
        }
    }
}
