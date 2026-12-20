//! KDE's virtual desktops on Wayland, which KWin no longer tells X11 apps about. A small script
//! in KWin reports our own windows when something changes; moving one takes a second, one-off
//! script. Both only touch this process's windows and are unloaded when the app quits.

use super::bus::{Message, Value};
use super::session::{self, Session, Then};
use super::Desktops;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const KWIN: &str = "org.kde.KWin";
const PATH: &str = "/dev/stickitt/Windows";

/// The last report, as sent and as read.
static STATE: Mutex<Option<(String, Arc<Desktops>)>> = Mutex::new(None);
/// Moves waiting for KWin to know the window (None: every desktop).
static MOVES: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);

pub fn used() -> bool {
    super::wayland()
        && std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|v| v.eq_ignore_ascii_case("KDE")))
}

pub fn desktops() -> Option<Arc<Desktops>> {
    STATE.lock().ok()?.as_ref().map(|s| s.1.clone())
}

/// Where a window is headed, until KWin confirms it.
pub fn pending(name: &str) -> Option<Option<String>> {
    MOVES.lock().ok()?.as_ref()?.get(name).cloned()
}

pub fn move_to(name: String, desktop: Option<String>) {
    if let Ok(mut moves) = MOVES.lock() {
        moves.get_or_insert_default().insert(name, desktop);
    }
    if let Some(s) = session::get() {
        run_moves(s);
    }
}

fn script(role: &str) -> String {
    format!("stickitt-{}-{role}", std::process::id())
}

pub fn start(s: &Session) {
    if used() {
        // A name to find `Snapshot` by.
        let name = format!("dev.stickitt.Windows.p{}", std::process::id());
        s.bus.tell_bus("RequestName", vec![Value::Str(name), Value::U32(4)]);
        let watcher = include_str!("kwin.js")
            .replace("@PID@", &std::process::id().to_string())
            .replace("@BUS@", &format!("{:?}", s.bus.name));
        load(s, "watch", &watcher, false);
    }
}

pub fn stop(s: &Session) {
    if used() {
        unload(s, &script("watch"));
        if let Some(dir) = super::private_dir() {
            let _ = std::fs::remove_file(dir.join(script("watch") + ".js"));
        }
    }
}

fn path(name: &str) -> Option<PathBuf> {
    Some(super::private_dir()?.join(format!("{name}.js")))
}

/// Scripts are handed to KWin as files.
fn load(s: &Session, role: &str, code: &str, once: bool) {
    let name = script(role);
    let Some(path) = path(&name).filter(|p| std::fs::write(p, code).is_ok()) else { return };
    let args = vec![Value::Str(path.to_string_lossy().into_owned()), Value::str(&name)];
    s.call(Then::RunKwinScript { name, once }, KWIN, "/Scripting", "org.kde.kwin.Scripting", "loadScript", args);
}

fn unload(s: &Session, name: &str) {
    s.bus.tell(KWIN, "/Scripting", "org.kde.kwin.Scripting", "unloadScript", vec![Value::str(name)]);
}

pub fn answered(s: &Session, then: Then, m: &Message) {
    match then {
        Then::RunKwinScript { name, once } => {
            let Some(id) = m.body.first().and_then(Value::as_i32).filter(|&id| id >= 0) else {
                return eprintln!("stickit: KWin refused a script, so notes can't follow its desktops: {}", m.error);
            };
            let path = format!("/Scripting/Script{id}");
            if once {
                s.call(Then::UnloadKwinScript(name), KWIN, &path, "org.kde.kwin.Script", "run", vec![]);
            } else {
                s.bus.tell(KWIN, &path, "org.kde.kwin.Script", "run", vec![]);
            }
        }
        Then::UnloadKwinScript(name) => {
            unload(s, &name);
            if let Some(path) = path(&name) {
                let _ = std::fs::remove_file(path);
            }
        }
        _ => {}
    }
}

/// Moves the waiting windows KWin knows by now.
fn run_moves(s: &Session) {
    let Some(known) = desktops() else { return };
    let moves: Vec<(String, Option<String>)> = {
        let Ok(mut moves) = MOVES.lock() else { return };
        let Some(moves) = moves.as_mut() else { return };
        // Done already, or to a desktop that has since been removed.
        moves.retain(|name, to| {
            known.windows.get(name) != Some(&to.iter().cloned().collect())
                && to.as_ref().is_none_or(|to| known.all.iter().any(|(id, _)| id == to))
        });
        moves.iter().filter(|(n, _)| known.windows.contains_key(*n)).map(|(n, d)| (n.clone(), d.clone())).collect()
    };
    if moves.is_empty() {
        return;
    }
    let code = format!(
        "for (const [name, id] of {}) for (const w of workspace.windowList()) {{
            if (w.pid !== {} || w.resourceName !== name) continue;
            const desktop = workspace.desktops.find(d => d.id === id);
            if (id === null) w.onAllDesktops = true; else if (desktop) w.desktops = [desktop];
        }}",
        serde_json::json!(moves),
        std::process::id()
    );
    use std::sync::atomic::{AtomicU32, Ordering};
    static RUN: AtomicU32 = AtomicU32::new(0);
    load(s, &format!("move-{}", RUN.fetch_add(1, Ordering::Relaxed)), &code, true);
}

pub fn answer(s: &Session, m: &Message) -> Option<Vec<Value>> {
    if m.path != PATH {
        return None;
    }
    match m.member.as_str() {
        "Update" => {
            let json = m.body.first()?.as_str()?;
            let desktops = Arc::new(parse(json)?);
            *STATE.lock().ok()? = Some((json.to_string(), desktops));
            run_moves(s);
            Some(vec![])
        }
        // For tests and troubleshooting.
        "Snapshot" => Some(vec![Value::Str(STATE.lock().ok()?.as_ref().map(|s| s.0.clone()).unwrap_or_default())]),
        _ => None,
    }
}

fn parse(json: &str) -> Option<Desktops> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let text = |v: &serde_json::Value| v.as_str().map(str::to_string);
    let current = text(&v["current"])?;
    let windows = v["windows"].as_array()?.iter().filter_map(|w| {
        let on = w["desktops"].as_array()?.iter().filter_map(text).collect();
        Some((text(&w["name"])?, on))
    });
    Some(Desktops {
        shown: vec![current.clone()],
        current,
        all: v["desktops"].as_array()?.iter().filter_map(|d| Some((text(&d[0])?, text(&d[1])))).collect(),
        windows: windows.collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_are_read() {
        let json = r#"{"current":"b","desktops":[["a","One"],["b","Two"]],
            "windows":[{"name":"n1","desktops":["a"]},{"name":"dock","desktops":[]}]}"#;
        let d = parse(json).unwrap();
        assert_eq!(d.current, "b");
        assert_eq!(d.all[1], ("b".into(), Some("Two".into())));
        assert_eq!(d.windows["n1"], ["a"]);
        assert!(d.windows["dock"].is_empty());
        assert!(parse("{}").is_none() && parse("nonsense").is_none());
    }
}
