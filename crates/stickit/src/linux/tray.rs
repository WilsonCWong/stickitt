//! The tray icon, as the StatusNotifierItem and dbusmenu protocols that KDE, GNOME (with the
//! AppIndicator extension), Waybar and other panels speak. The panel draws the icon and menu;
//! we only answer its questions.

use super::bus::{Message, Value};
use super::session::{self, Session};
use crate::app::UserEvent;
use crate::tray::{Hints, MAX_HIDDEN, NOTE_PREFIX};

pub const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
const MENU_PATH: &str = "/MenuBar";

/// Menu ids, parent first; hidden notes follow from `FIRST_NOTE` on.
const HIDDEN: i32 = 6;
const REVEAL_ALL: i32 = 11;
const FIRST_NOTE: i32 = 100;
/// (id, action, label); no label is a separator.
const ITEMS: [(i32, &str, &str); 10] = [
    (1, "new", "New note"),
    (2, "paste", "Paste as note"),
    (3, "", ""),
    (4, "dock", "Open dock"),
    (5, "toggle", "Hide all notes"),
    (HIDDEN, "", "Hidden notes"),
    (7, "", ""),
    (8, "settings", "Settings…"),
    (9, "", ""),
    (10, "quit", "Quit Stick-itt"),
];

#[derive(Default)]
pub struct State {
    /// The bus name of the icon that is up.
    name: Option<String>,
    icons: u32,
    /// Width, height and big-endian ARGB.
    pixmap: Vec<u8>,
    size: i32,
    /// "Hide all notes" is on.
    all_hidden: bool,
    notes: Vec<(i64, String)>,
    revision: u32,
}

/// The icon; dropping it takes it down.
pub struct Tray(());

impl Tray {
    /// `rgba` is a square icon image.
    pub fn new(rgba: Vec<u8>, size: u32, _: Hints) -> Option<Self> {
        let session = session::get()?;
        let name = {
            let mut s = session.tray.lock().ok()?;
            s.pixmap = rgba.as_chunks().0.iter().flat_map(|&[r, g, b, a]| [a, r, g, b]).collect();
            s.size = size as i32;
            s.icons += 1;
            let name = format!("{ITEM}-{}-{}", std::process::id(), s.icons);
            s.name = Some(name.clone());
            name
        };
        session.bus.tell_bus("RequestName", vec![Value::Str(name), Value::U32(4)]);
        register(session);
        Some(Self(()))
    }

    /// Lists the hidden notes.
    pub fn set_hidden_notes(&mut self, mut notes: Vec<(i64, String)>) {
        notes.truncate(MAX_HIDDEN);
        change(|s| {
            let changed = s.notes != notes;
            s.notes = notes;
            changed
        });
    }

    /// Follows "hide all notes" so the item reads as the action it will take.
    pub fn set_notes_hidden(&self, hidden: bool) {
        change(|s| std::mem::replace(&mut s.all_hidden, hidden) != hidden);
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let Some(session) = session::get() else { return };
        if let Some(name) = session.tray.lock().ok().and_then(|mut s| s.name.take()) {
            session.bus.tell_bus("ReleaseName", vec![Value::Str(name)]);
        }
    }
}

/// Tells the panel when `f` changed the menu.
fn change(f: impl FnOnce(&mut State) -> bool) {
    let Some(session) = session::get() else { return };
    let revision = {
        let Ok(mut s) = session.tray.lock() else { return };
        if !f(&mut s) {
            return;
        }
        s.revision += 1;
        s.revision
    };
    session.bus.signal(MENU_PATH, MENU, "LayoutUpdated", vec![Value::U32(revision), Value::I32(0)]);
}

/// Puts the icon up with the panel that is running, if any.
pub fn register(session: &Session) {
    let name = session.tray.lock().ok().and_then(|s| s.name.clone());
    if let Some(name) = name {
        session.bus.tell(
            WATCHER,
            "/StatusNotifierWatcher",
            WATCHER,
            "RegisterStatusNotifierItem",
            vec![Value::Str(name)],
        );
    }
}

/// Answers a panel; None when the call isn't for the tray.
pub fn answer(session: &Session, m: &Message) -> Option<Vec<Value>> {
    let s = session.tray.lock().ok()?;
    let arg = |i: usize| m.body.get(i);
    match (m.path.as_str(), m.member.as_str()) {
        (ITEM_PATH | MENU_PATH, "GetAll") => {
            let props = if m.path == ITEM_PATH { item_properties(&s) } else { menu_properties() };
            Some(vec![Value::dict(props)])
        }
        (ITEM_PATH | MENU_PATH, "Get") => {
            let props = if m.path == ITEM_PATH { item_properties(&s) } else { menu_properties() };
            let name = arg(1)?.as_str()?;
            Some(vec![Value::variant(props.into_iter().find(|(k, _)| *k == name)?.1)])
        }
        (ITEM_PATH, "Activate" | "SecondaryActivate") => {
            session.send(UserEvent::TrayClick);
            Some(vec![])
        }
        (ITEM_PATH, "ContextMenu" | "Scroll") => Some(vec![]),
        (MENU_PATH, "GetLayout") => {
            let depth = arg(1)?.as_i32()?;
            Some(vec![Value::U32(s.revision), layout(&s, arg(0)?.as_i32()?, depth)?])
        }
        (MENU_PATH, "GetGroupProperties") => {
            let ids: Vec<i32> = arg(0)?.items().iter().filter_map(Value::as_i32).collect();
            // No ids means every item.
            let ids = if ids.is_empty() { all_ids(&s) } else { ids };
            let props = ids
                .into_iter()
                .filter_map(|id| Some(Value::Struct(vec![Value::I32(id), Value::dict(properties(&s, id)?)])))
                .collect();
            Some(vec![Value::Array("(ia{sv})".into(), props)])
        }
        (MENU_PATH, "GetProperty") => {
            let name = arg(1)?.as_str()?;
            let props = properties(&s, arg(0)?.as_i32()?)?;
            Some(vec![Value::variant(props.into_iter().find(|(k, _)| *k == name)?.1)])
        }
        (MENU_PATH, "Event") => {
            clicked(session, &s, &m.body);
            Some(vec![])
        }
        (MENU_PATH, "EventGroup") => {
            arg(0)?.items().iter().for_each(|e| clicked(session, &s, e.items()));
            Some(vec![Value::Array("i".into(), vec![])])
        }
        (MENU_PATH, "AboutToShow") => Some(vec![Value::Bool(false)]),
        (MENU_PATH, "AboutToShowGroup") => {
            Some(vec![Value::Array("i".into(), vec![]), Value::Array("i".into(), vec![])])
        }
        _ => None,
    }
}

fn clicked(session: &Session, s: &State, event: &[Value]) {
    let [id, kind, ..] = event else { return };
    if kind.as_str() != Some("clicked") {
        return;
    }
    if let Some(action) = id.as_i32().and_then(|id| action(s, id)) {
        session.send(UserEvent::Menu(action));
    }
}

/// The command (see `tray::command`) behind a menu id.
fn action(s: &State, id: i32) -> Option<String> {
    if id == REVEAL_ALL {
        return Some("reveal-all".into());
    }
    if id >= FIRST_NOTE {
        let note = s.notes.iter().find(|(n, _)| note_id(*n) == id)?.0;
        return Some(format!("{NOTE_PREFIX}{note}"));
    }
    ITEMS.iter().find(|i| i.0 == id && !i.1.is_empty()).map(|i| i.1.to_string())
}

/// Follows the note, not its place in the list: the list can change while the menu is open.
fn note_id(note: i64) -> i32 {
    FIRST_NOTE + (note % (i32::MAX - FIRST_NOTE) as i64) as i32
}

fn note_ids(s: &State) -> Vec<i32> {
    let mut ids: Vec<i32> = s.notes.iter().map(|(n, _)| note_id(*n)).collect();
    if ids.len() > 1 {
        ids.push(REVEAL_ALL);
    }
    ids
}

fn all_ids(s: &State) -> Vec<i32> {
    std::iter::once(0).chain(ITEMS.iter().map(|i| i.0)).chain(note_ids(s)).collect()
}

/// `(ia{sv}av)`: an item and `depth` levels below it (-1: all).
fn layout(s: &State, id: i32, depth: i32) -> Option<Value> {
    let children = match id {
        _ if depth == 0 => vec![],
        0 => ITEMS.iter().map(|i| i.0).collect(),
        HIDDEN => note_ids(s),
        _ => vec![],
    };
    let children = children.into_iter().filter_map(|c| layout(s, c, depth - 1)).map(Value::variant).collect();
    Some(Value::Struct(vec![Value::I32(id), Value::dict(properties(s, id)?), Value::Array("v".into(), children)]))
}

type Properties = Vec<(&'static str, Value)>;

fn properties(s: &State, id: i32) -> Option<Properties> {
    // An underscore marks a mnemonic.
    let label = |text: &str| ("label", Value::Str(text.replace('_', "__")));
    let submenu = ("children-display", Value::str("submenu"));
    Some(match id {
        0 => vec![submenu],
        5 if s.all_hidden => vec![label("Show notes")],
        HIDDEN if s.notes.is_empty() => vec![label("Hidden notes"), ("enabled", Value::Bool(false))],
        HIDDEN => vec![label(&format!("Hidden notes ({})", s.notes.len())), submenu],
        REVEAL_ALL => vec![label("Show them all")],
        _ if id >= FIRST_NOTE => vec![label(&s.notes.iter().find(|(n, _)| note_id(*n) == id)?.1)],
        _ => match ITEMS.iter().find(|i| i.0 == id)?.2 {
            "" => vec![("type", Value::str("separator"))],
            text => vec![label(text)],
        },
    })
}

fn menu_properties() -> Properties {
    vec![
        ("Version", Value::U32(3)),
        ("TextDirection", Value::str("ltr")),
        ("Status", Value::str("normal")),
        ("IconThemePath", Value::Array("s".into(), vec![])),
    ]
}

fn item_properties(s: &State) -> Properties {
    let image = Value::Struct(vec![Value::I32(s.size), Value::I32(s.size), Value::Bytes(s.pixmap.clone())]);
    let none = || Value::Array("(iiay)".into(), vec![]);
    vec![
        ("Category", Value::str("ApplicationStatus")),
        ("Id", Value::str("stickitt")),
        ("Title", Value::str("Stick-itt")),
        ("Status", Value::str("Active")),
        ("WindowId", Value::I32(0)),
        ("IconName", Value::str("")),
        ("IconPixmap", Value::Array("(iiay)".into(), vec![image])),
        ("OverlayIconName", Value::str("")),
        ("OverlayIconPixmap", none()),
        ("AttentionIconName", Value::str("")),
        ("AttentionIconPixmap", none()),
        ("AttentionMovieName", Value::str("")),
        ("IconThemePath", Value::str("")),
        ("ToolTip", Value::Struct(vec![Value::str(""), none(), Value::str("Stick-itt"), Value::str("")])),
        ("ItemIsMenu", Value::Bool(false)),
        ("Menu", Value::Path(MENU_PATH.into())),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_has_properties_and_the_right_command() {
        let s = State { notes: vec![(3, "a_b".into()), (9, "c".into())], ..Default::default() };
        for id in all_ids(&s) {
            assert!(properties(&s, id).is_some(), "{id}");
        }
        for (id, command) in [(1, "new"), (10, "quit"), (note_id(9), "note:9"), (REVEAL_ALL, "reveal-all")] {
            assert_eq!(action(&s, id).as_deref(), Some(command));
            assert!(crate::tray::command(command).is_some(), "{command}");
        }
        for id in [0, 3, HIDDEN, note_id(4)] {
            assert_eq!(action(&s, id), None, "{id}");
        }
        assert_eq!(properties(&s, note_id(3)).unwrap()[0].1, Value::str("a__b"));
    }

    #[test]
    fn the_layout_nests_hidden_notes() {
        let s = State { notes: vec![(3, "a".into())], ..Default::default() };
        let children = |v: &Value| v.items()[2].items().to_vec();
        let all = layout(&s, 0, -1).unwrap();
        assert_eq!(children(&all).len(), ITEMS.len());
        assert_eq!(children(children(&all)[5].inner()).len(), 1);
        assert!(children(children(&layout(&s, 0, 1).unwrap())[5].inner()).is_empty());
        assert_eq!(layout(&s, 77, -1), None);
    }
}
