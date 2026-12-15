//! Hyprland, over its own socket. It is a tiling compositor that knows nothing of a note's
//! place, so before a window appears we tell it: float, no frame (notes draw their own), and
//! which workspace. Workspaces go by name, which is also their number.

use super::Desktops;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// A workspace switch or a moved window is seen at most this late.
const FRESH: Duration = Duration::from_millis(50);

static CACHE: Mutex<Option<(Instant, Arc<Desktops>)>> = Mutex::new(None);

pub fn used() -> bool {
    static USED: OnceLock<bool> = OnceLock::new();
    *USED.get_or_init(|| super::wayland() && request("j/version").is_some())
}

fn request(command: &str) -> Option<String> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    let instance = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let path = std::path::Path::new(&dir).join("hypr").join(instance).join(".socket.sock");
    let mut socket = UnixStream::connect(path).ok()?;
    socket.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
    socket.write_all(command.as_bytes()).ok()?;
    let mut answer = String::new();
    socket.read_to_string(&mut answer).ok()?;
    Some(answer)
}

/// Runs Lua in the compositor. Versions before Lua configs refuse it; notes still work there
/// with the rules from the README.
fn lua(code: &str) {
    if let Some(e) = request(&format!("/eval {code}")).filter(|a| a.trim() != "ok") {
        if std::env::var_os("STICKIT_DEBUG").is_some() {
            eprintln!("hyprland: {} for {code}", e.trim());
        }
    }
}

/// Windows are told apart by class, the only name Hyprland matches rules on.
fn class(name: &str) -> String {
    format!("^{}[.]{name}$", super::APP_ID.replace('.', "[.]"))
}

/// Run before `name`'s window appears. A rule set again keeps what it isn't told anew, so every
/// field is always there.
pub fn before_show(name: &str, desktop: Option<&str>, everywhere: bool, focus: bool) {
    let look = "border_size=0, rounding=0, no_shadow=true, no_blur=true, no_dim=true, no_anim=true";
    let class = class(name);
    // Without a desktop of its own: the one the user is on.
    let on =
        desktop.map(str::to_string).or_else(|| desktops().map(|d| d.current.clone())).unwrap_or_else(|| "1".into());
    let app = format!("^{}[.].*$", super::APP_ID.replace('.', "[.]"));
    // Every new rule makes Hyprland look at all its windows again, so ones it has are left alone.
    // `stickitt` (what it has) goes when the config is reloaded, like the rules themselves, but
    // properties set on a window stay: each gets both.
    let rule =
        format!("no_initial_focus={}, pin={everywhere}, workspace={}", !focus, quote(&(workspace(&on) + " silent")));
    lua(&format!(
        "stickitt = stickitt or {{}}
        if not stickitt.look then
            stickitt.look = hl.window_rule({{name='stickitt', match={{class={app}}}, float=true, opacity='1 override', {look}}})
            hl.on('window.open', function(w)
                if not w.class:find('{id}', 1, true) then return end
                for _, p in ipairs({{'border_size', 'rounding'}}) do
                    hl.dispatch(hl.dsp.window.set_prop({{window=w, prop=p, value='0'}}))
                end
                for _, p in ipairs({{'no_shadow', 'no_blur', 'no_dim', 'no_anim'}}) do
                    hl.dispatch(hl.dsp.window.set_prop({{window=w, prop=p, value='1'}}))
                end
            end)
        end
        if stickitt[{name}] ~= {spec} then
            hl.window_rule({{name={name}, match={{class={class}}}, {rule}}})
            stickitt[{name}] = {spec}
        end",
        app = quote(&app),
        name = quote(&format!("stickitt-{name}")),
        spec = quote(&rule),
        class = quote(&class),
        id = super::APP_ID,
    ));
}

/// Only if it isn't focused already: Hyprland moves the pointer along with the focus.
pub fn focus(name: &str) {
    let window = quote(&format!("class:{}", class(name)));
    lua(&format!(
        "local w, active = hl.get_window({window}), hl.get_active_window()
        if w and not (active and active.address == w.address) then hl.dispatch(hl.dsp.focus({{window=w}})) end"
    ));
}

pub fn move_to(name: &str, desktop: &str) {
    let window = quote(&format!("class:{}", class(name)));
    let to = quote(&workspace(desktop));
    lua(&format!("hl.dispatch(hl.dsp.window.move({{window={window}, workspace={to}, follow=false}}))"));
    forget();
}

/// Shows a window on every workspace, or only on its own.
pub fn pin(name: &str, on: bool) {
    let pinned = desktops().and_then(|d| d.windows.get(name).map(Vec::is_empty));
    if pinned.is_some_and(|p| p != on) {
        let window = quote(&format!("class:{}", class(name)));
        lua(&format!("hl.dispatch(hl.dsp.window.pin({{window={window}}}))"));
        forget();
    }
}

fn forget() {
    if let Ok(mut c) = CACHE.lock() {
        *c = None;
    }
}

/// How to write a workspace's name where Hyprland wants one.
fn workspace(name: &str) -> String {
    if name.parse::<i32>().is_ok() || name.starts_with("special:") {
        name.to_string()
    } else {
        format!("name:{name}")
    }
}

/// A Lua string.
fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn desktops() -> Option<Arc<Desktops>> {
    let mut cache = CACHE.lock().ok()?;
    if let Some((_, d)) = cache.as_ref().filter(|(at, _)| at.elapsed() < FRESH) {
        return Some(d.clone());
    }
    let json = |what: &str| serde_json::from_str::<serde_json::Value>(&request(&format!("j/{what}"))?).ok();
    let d =
        parse(&json("activeworkspace")?, &json("monitors")?, &json("workspaces")?, &json("clients")?).map(Arc::new)?;
    *cache = Some((Instant::now(), d.clone()));
    Some(d)
}

fn parse(
    active: &serde_json::Value,
    monitors: &serde_json::Value,
    workspaces: &serde_json::Value,
    clients: &serde_json::Value,
) -> Option<Desktops> {
    let text = |v: &serde_json::Value| v.as_str().map(str::to_string);
    let mut all: Vec<(i64, String)> =
        workspaces.as_array()?.iter().filter_map(|w| Some((w["id"].as_i64()?, text(&w["name"])?))).collect();
    all.retain(|(_, name)| !name.starts_with("special:"));
    // Named workspaces have negative ids; they go last.
    all.sort_by_key(|(id, _)| (*id < 0, id.abs()));
    let prefix = format!("{}.", super::APP_ID);
    let windows = clients.as_array()?.iter().filter(|c| c["pid"].as_u64() == Some(std::process::id() as u64));
    let windows = windows.filter_map(|c| {
        let name = c["class"].as_str()?.strip_prefix(&prefix)?.to_string();
        let on = if c["pinned"].as_bool()? { vec![] } else { vec![text(&c["workspace"]["name"])?] };
        Some((name, on))
    });
    let title = |name: &str| if name.parse::<i32>().is_ok() { format!("Workspace {name}") } else { name.to_string() };
    Some(Desktops {
        current: text(&active["name"])?,
        shown: monitors.as_array()?.iter().filter_map(|m| text(&m["activeWorkspace"]["name"])).collect(),
        all: all.into_iter().map(|(_, name)| (name.clone(), Some(title(&name)))).collect(),
        windows: windows.collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn workspaces_and_windows_are_read() {
        let pid = std::process::id();
        let d = parse(
            &json!({"id": 2, "name": "2"}),
            &json!([{"activeWorkspace": {"name": "2"}}, {"activeWorkspace": {"name": "web"}}]),
            &json!([{"id": -1337, "name": "web"}, {"id": 10, "name": "10"}, {"id": 2, "name": "2"},
                    {"id": -99, "name": "special:special"}]),
            &json!([
                {"pid": pid, "class": "dev.stickitt.Stickitt.note-4", "pinned": false, "workspace": {"name": "10"}},
                {"pid": pid, "class": "dev.stickitt.Stickitt.dock", "pinned": true, "workspace": {"name": "2"}},
                {"pid": 1, "class": "dev.stickitt.Stickitt.note-5", "pinned": false, "workspace": {"name": "2"}},
            ]),
        )
        .unwrap();
        assert_eq!(d.all.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["2", "10", "web"]);
        assert_eq!(d.all[0].1.as_deref(), Some("Workspace 2"));
        assert_eq!(d.shown, ["2", "web"]);
        assert_eq!(d.windows.len(), 2);
        assert_eq!(d.windows["note-4"], ["10"]);
        assert!(d.windows["dock"].is_empty());
    }

    #[test]
    fn names_are_quoted_for_lua() {
        assert_eq!(quote("a\"b\\c\n"), "\"a\\\"b\\\\c\\u{a}\"");
        assert_eq!((workspace("3"), workspace("web")), ("3".into(), "name:web".into()));
        assert_eq!(class("dock"), "^dev[.]stickitt[.]Stickitt[.]dock$");
    }
}
