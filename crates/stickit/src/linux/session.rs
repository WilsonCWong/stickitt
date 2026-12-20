//! The app's D-Bus connection: one thread that sleeps until the desktop says something, serving
//! the tray ([`super::tray`]), shortcuts and theme ([`super::portal`]) and KDE's virtual
//! desktops ([`super::kwin`]). Without a session bus the app runs without them.

use super::bus::{Bus, Inbox, Kind, Message, Value};
use super::{kwin, portal, tray};
use crate::app::UserEvent;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use winit::event_loop::EventLoopProxy;

/// What to do with the answer to a call.
pub enum Then {
    Theme,
    ShortcutSession,
    BindShortcuts,
    RunKwinScript { name: String, once: bool },
    UnloadKwinScript(String),
}

pub struct Session {
    pub bus: Bus,
    proxy: Mutex<EventLoopProxy<UserEvent>>,
    calls: Mutex<HashMap<u32, Then>>,
    pub tray: Mutex<tray::State>,
    pub shortcuts: Mutex<portal::State>,
}

static SESSION: OnceLock<Session> = OnceLock::new();

pub fn get() -> Option<&'static Session> {
    SESSION.get()
}

/// Connects and starts listening.
pub fn start(proxy: EventLoopProxy<UserEvent>) {
    let (bus, inbox) = match Bus::connect() {
        Ok(b) => b,
        Err(e) => return eprintln!("stickit: no session bus, so no tray icon: {e}"),
    };
    let session = SESSION.get_or_init(|| Session {
        bus,
        proxy: Mutex::new(proxy),
        calls: Mutex::default(),
        tray: Mutex::default(),
        shortcuts: Mutex::default(),
    });
    // Panels and portals restart (an update, a crash): register with the new one.
    for name in [tray::WATCHER, portal::BUS] {
        let rule = format!("type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{name}'");
        session.bus.tell_bus("AddMatch", vec![Value::Str(rule)]);
    }
    portal::start(session);
    kwin::start(session);
    let _ =
        std::thread::Builder::new().name("stickit-dbus".into()).stack_size(256 << 10).spawn(|| session.listen(inbox));
}

/// Says goodbye where just disconnecting isn't enough.
pub fn stop() {
    if let Some(session) = get() {
        portal::stop(session);
        kwin::stop(session);
    }
}

impl Session {
    pub fn send(&self, e: UserEvent) {
        if let Ok(p) = self.proxy.lock() {
            let _ = p.send_event(e);
        }
    }

    /// Calls a method and remembers what to do with the answer.
    pub fn call(&self, then: Then, to: &str, path: &str, interface: &str, member: &str, body: Vec<Value>) {
        let serial = self.bus.next_serial();
        if let Ok(mut calls) = self.calls.lock() {
            calls.insert(serial, then);
        }
        self.bus.call(serial, to, path, interface, member, body);
    }

    fn listen(&self, mut inbox: Inbox) {
        while let Ok(m) = inbox.next() {
            match m.kind {
                Kind::Call => {
                    let answer = tray::answer(self, &m).or_else(|| kwin::answer(self, &m));
                    self.bus.reply(&m, answer);
                }
                Kind::Return | Kind::Error => {
                    let then = self.calls.lock().ok().and_then(|mut c| c.remove(&m.reply_to));
                    match then {
                        Some(t @ (Then::Theme | Then::ShortcutSession | Then::BindShortcuts)) => {
                            portal::answered(self, t, &m)
                        }
                        Some(t) => kwin::answered(self, t, &m),
                        None => {}
                    }
                }
                Kind::Signal if m.member == "NameOwnerChanged" => self.owner_changed(&m),
                Kind::Signal => portal::signalled(self, &m),
            }
        }
    }

    fn owner_changed(&self, m: &Message) {
        let [name, _, owner] = &m.body[..] else { return };
        if owner.as_str().is_none_or(str::is_empty) {
            return;
        }
        match name.as_str() {
            Some(tray::WATCHER) => tray::register(self),
            Some(portal::BUS) => portal::restarted(self),
            _ => {}
        }
    }
}
