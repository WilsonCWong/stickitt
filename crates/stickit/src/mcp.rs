//! `stickit mcp`: your notes for AI agents, over the Model Context Protocol (JSON-RPC 2.0, one
//! message per line on stdin and stdout). The agent starts this process; the app itself runs no
//! server. Reads come straight from the database. Changes go through the running app, so an
//! open note updates in front of you (and its earlier text goes to its history); when the app
//! isn't running they are made in the database here.

use crate::config::Config;
use crate::store::{NoteRecord, Store, DEFAULT_LIST};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// How long to wait for the running app to apply a change.
const APP_WAIT: Duration = Duration::from_secs(4);

struct Server {
    store: Store,
    /// The running app's single-instance key (to signal it).
    key: PathBuf,
    read_only: bool,
    history: usize,
}

/// Serves until stdin closes; returns the process exit code.
pub fn serve(db: &Path, key: &Path, config: &Config) -> i32 {
    let store = match Store::open(db) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("stickit mcp: cannot open {}: {e}", db.display());
            return 1;
        }
    };
    let server =
        Server { store, key: key.to_path_buf(), read_only: config.mcp.read_only, history: config.general.history };
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => server.handle(&msg),
            Err(e) => Some(error(Value::Null, -32700, &format!("Parse error: {e}"))),
        };
        if let Some(reply) = reply {
            if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    }
    0
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

impl Server {
    /// The reply to one message (None for notifications).
    fn handle(&self, msg: &Value) -> Option<Value> {
        let id = msg.get("id").cloned()?;
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        Some(match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(VERSIONS[0]);
                let version = VERSIONS.iter().find(|v| **v == asked).copied().unwrap_or(VERSIONS[0]);
                result(
                    id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": {"tools": {"listChanged": false}},
                        "serverInfo": {"name": "stick-itt", "title": "Stick-itt", "version": env!("CARGO_PKG_VERSION")},
                        "instructions": INSTRUCTIONS,
                    }),
                )
            }
            "ping" => result(id, json!({})),
            "tools/list" => result(id, json!({"tools": self.tools()})),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                let (text, failed) = match self.call(name, &args) {
                    Ok(text) => (text, false),
                    Err(text) => (text, true),
                };
                result(id, json!({"content": [{"type": "text", "text": text}], "isError": failed}))
            }
            _ => error(id, -32601, &format!("Method not found: {method}")),
        })
    }

    fn tools(&self) -> Vec<Value> {
        let id = json!({"type": "integer", "description": "The note's id, from list_notes."});
        let tab = json!({"type": "integer", "description": "The tab's 0-based index, from list_tabs."});
        let text = |about: &str| json!({"type": "string", "description": about});
        let mut tools = vec![
            json!({
                "name": "list_notes",
                "description": "List the notes: id, title (the first line), list and reminder. With query, only notes whose text contains it (case ignored).",
                "inputSchema": {"type": "object", "properties": {"query": text("Optional text to search for.")}},
                "annotations": {"readOnlyHint": true},
            }),
            json!({
                "name": "read_note",
                "description": "Read a note's active tab's full Markdown text.",
                "inputSchema": {"type": "object", "properties": {"id": id}, "required": ["id"]},
                "annotations": {"readOnlyHint": true},
            }),
            json!({
                "name": "list_tabs",
                "description": "List a note's tabs: 0-based index and title (the custom title or first line), marking the active tab.",
                "inputSchema": {"type": "object", "properties": {"id": id}, "required": ["id"]},
                "annotations": {"readOnlyHint": true},
            }),
            json!({
                "name": "read_tab",
                "description": "Read one tab's full Markdown text.",
                "inputSchema": {"type": "object", "properties": {"id": id, "tab": tab}, "required": ["id", "tab"]},
                "annotations": {"readOnlyHint": true},
            }),
        ];
        if !self.read_only {
            tools.extend([
                json!({
                    "name": "create_note",
                    "description": "Create a note and show it. Its first line is its title.",
                    "inputSchema": {"type": "object", "properties": {"text": text("The note's Markdown text.")}, "required": ["text"]},
                }),
                json!({
                    "name": "append_to_note",
                    "description": "Add text to the end of a note's active tab, on a new line.",
                    "inputSchema": {"type": "object", "properties": {"id": id, "text": text("Markdown to add.")}, "required": ["id", "text"]},
                }),
                json!({
                    "name": "replace_in_note",
                    "description": "Replace one exact piece of a note's active tab, e.g. tick a to-do by replacing '- [ ] Milk' with '- [x] Milk'. find must occur exactly once.",
                    "inputSchema": {"type": "object", "properties": {
                        "id": id, "find": text("The exact text to replace."), "replace": text("What to put instead.")
                    }, "required": ["id", "find", "replace"]},
                }),
                json!({
                    "name": "update_note",
                    "description": "Replace a note's active tab's whole text. The earlier text stays in the note's history.",
                    "inputSchema": {"type": "object", "properties": {"id": id, "text": text("The note's new Markdown text.")}, "required": ["id", "text"]},
                    "annotations": {"destructiveHint": true},
                }),
                json!({
                    "name": "create_tab",
                    "description": "Add a new tab to the end of a note and show it. Its first line is its title.",
                    "inputSchema": {"type": "object", "properties": {"id": id, "text": text("The new tab's Markdown text.")}, "required": ["id", "text"]},
                }),
                json!({
                    "name": "update_tab",
                    "description": "Replace one tab's whole Markdown text. The note's other tabs are left untouched.",
                    "inputSchema": {"type": "object", "properties": {"id": id, "tab": tab, "text": text("The tab's new Markdown text.")}, "required": ["id", "tab", "text"]},
                    "annotations": {"destructiveHint": true},
                }),
                json!({
                    "name": "delete_tab",
                    "description": "Delete one tab from a note. A note keeps at least one tab; to clear its only tab, replace its text instead.",
                    "inputSchema": {"type": "object", "properties": {"id": id, "tab": tab}, "required": ["id", "tab"]},
                    "annotations": {"destructiveHint": true},
                }),
                json!({
                    "name": "trash_note",
                    "description": "Move a note to the trash (it can be restored from the dock's trash).",
                    "inputSchema": {"type": "object", "properties": {"id": id}, "required": ["id"]},
                    "annotations": {"destructiveHint": true},
                }),
            ]);
        }
        tools
    }

    fn call(&self, name: &str, args: &Value) -> Result<String, String> {
        let id = || args.get("id").and_then(Value::as_i64).ok_or("id is required (a number from list_notes).");
        let tab = || -> Result<usize, String> {
            let n =
                args.get("tab").and_then(Value::as_i64).ok_or("tab is required (a 0-based index from list_tabs).")?;
            usize::try_from(n).map_err(|_| "tab must be 0 or more.".to_string())
        };
        let text = |key: &str| {
            args.get(key).and_then(Value::as_str).map(str::to_string).ok_or(format!("{key} is required (text)."))
        };
        let db = |e: rusqlite::Error| e.to_string();
        match name {
            "list_notes" => {
                let query = args.get("query").and_then(Value::as_str).unwrap_or("").to_lowercase();
                let lists = self.store.lists().map_err(db)?;
                let notes = self.store.load().map_err(db)?;
                let lines: Vec<String> = notes
                    .iter()
                    .filter(|n| query.is_empty() || n.body().to_lowercase().contains(&query))
                    .map(|n| {
                        let list = lists.iter().find(|l| l.id == n.list).map_or("", |l| l.name.as_str());
                        let mut line = format!(
                            "{} · {} ({list})",
                            n.id,
                            n.title().map(str::to_string).unwrap_or_else(|| crate::note::title_of(n.body()))
                        );
                        if let Some(r) = &n.reminder {
                            if let Some(t) = chrono::DateTime::from_timestamp(r.due, 0) {
                                let local = t.with_timezone(&chrono::Local);
                                line.push_str(&format!(" · reminder {}", local.format("%a %-d %b %-I:%M %p")));
                            }
                        }
                        if n.hidden {
                            line.push_str(" · hidden");
                        }
                        line
                    })
                    .collect();
                Ok(if lines.is_empty() { "No notes.".into() } else { lines.join("\n") })
            }
            "read_note" => {
                let n = self.store.note(id()?).map_err(db)?.ok_or("There is no such note.")?;
                Ok(n.body().to_string())
            }
            "list_tabs" => {
                let n = self.store.note(id()?).map_err(db)?.ok_or("There is no such note.")?;
                let lines: Vec<String> = n
                    .tabs
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        let title = t.title.clone().unwrap_or_else(|| crate::note::title_of(&t.body));
                        let active = if i == n.active_tab { " (active)" } else { "" };
                        format!("{i} · {title}{active}")
                    })
                    .collect();
                Ok(lines.join("\n"))
            }
            "read_tab" => {
                let n = self.store.note(id()?).map_err(db)?.ok_or("There is no such note.")?;
                let tab = tab()?;
                let t = n
                    .tabs
                    .get(tab)
                    .ok_or_else(|| format!("There is no tab {tab} in note {} (it has {} tabs).", n.id, n.tabs.len()))?;
                Ok(t.body.clone())
            }
            "create_note" => self.change(0, "create", &text("text")?, "").map(|id| format!("Created note {id}.")),
            "append_to_note" => {
                let id = id()?;
                self.change(id, "append", &text("text")?, "").map(|_| format!("Added to note {id}."))
            }
            "replace_in_note" => {
                let id = id()?;
                self.change(id, "replace", &text("find")?, &text("replace")?).map(|_| format!("Updated note {id}."))
            }
            "update_note" => {
                let id = id()?;
                self.change(id, "set", &text("text")?, "").map(|_| format!("Replaced the text of note {id}."))
            }
            "create_tab" => {
                let id = id()?;
                self.change(id, "tab_create", &text("text")?, "").map(|_| format!("Added a tab to note {id}."))
            }
            "update_tab" => {
                let id = id()?;
                let tab = tab()?;
                self.change(id, "tab_update", &tab.to_string(), &text("text")?)
                    .map(|_| format!("Replaced the text of tab {tab} in note {id}."))
            }
            "delete_tab" => {
                let id = id()?;
                let tab = tab()?;
                self.change(id, "tab_delete", &tab.to_string(), "")
                    .map(|_| format!("Deleted tab {tab} from note {id}."))
            }
            "trash_note" => {
                let id = id()?;
                self.change(id, "trash", "", "").map(|_| format!("Moved note {id} to the trash."))
            }
            _ => Err(format!("Unknown tool: {name}")),
        }
    }

    /// Makes a change through the running app (so an open note updates live), or here when the
    /// app isn't running. Returns the app's result (a new note's id for "create").
    fn change(&self, note: i64, op: &str, a: &str, b: &str) -> Result<String, String> {
        if self.read_only {
            return Err("Stick-itt lets agents read notes but not change them ([mcp] read_only).".into());
        }
        let db = |e: rusqlite::Error| e.to_string();
        if op != "create" && self.store.note(note).map_err(db)?.is_none() {
            return Err(format!("There is no note {note} (or it is in the trash)."));
        }
        let edit = self.store.queue_edit(note, op, a, b).map_err(db)?;
        if crate::instance::poke(&self.key) {
            let until = Instant::now() + APP_WAIT;
            while Instant::now() < until {
                match self.store.edit_outcome(edit).map_err(db)? {
                    Some((state, out)) if state == "done" => return Ok(out),
                    Some((state, out)) if state == "failed" => return Err(out),
                    _ => std::thread::sleep(Duration::from_millis(30)),
                }
            }
        }
        // The app isn't running (or didn't answer): make the change here, unless it took it.
        if !self.store.claim_edit(edit, "mcp").map_err(db)? {
            return Ok("Stick-itt is applying it.".into());
        }
        let outcome = self.apply_here(note, op, a, b);
        let (ok, text) = match &outcome {
            Ok(s) => (true, s.as_str()),
            Err(e) => (false, e.as_str()),
        };
        let _ = self.store.finish_edit(edit, ok, text);
        outcome
    }

    fn apply_here(&self, note: i64, op: &str, a: &str, b: &str) -> Result<String, String> {
        let db = |e: rusqlite::Error| e.to_string();
        match op {
            "create" => {
                let rec = NoteRecord {
                    id: 0,
                    tabs: vec![a.to_string().into()],
                    active_tab: 0,
                    pos: None,
                    size: crate::note::DEFAULT_SIZE,
                    color: 0,
                    mode: 0,
                    zoom: 100,
                    reminder: None,
                    icon: String::new(),
                    list: DEFAULT_LIST,
                    desktop: None,
                    hidden: false,
                    view: 0,
                };
                self.store.insert(&rec).map(|id| id.to_string()).map_err(db)
            }
            "trash" => self.store.trash(note).map(|_| "ok".into()).map_err(db),
            "tab_create" => {
                let mut rec = self.store.note(note).map_err(db)?.ok_or("There is no such note.")?;
                let at = rec.tabs.len();
                rec.tabs.push(a.to_string().into());
                rec.active_tab = at;
                self.store.keep_version(note, self.history).map_err(db)?;
                self.store.set_tabs(note, &rec.tabs, rec.active_tab).map_err(db)?;
                Ok("ok".into())
            }
            "tab_update" => {
                let tab = a.parse::<usize>().map_err(|_| format!("Invalid tab index: {a}"))?;
                let mut rec = self.store.note(note).map_err(db)?.ok_or("There is no such note.")?;
                if tab >= rec.tabs.len() {
                    return Err(format!("There is no tab {tab} in note {note} (it has {} tabs).", rec.tabs.len()));
                }
                rec.tabs[tab].body = b.to_string();
                if tab == rec.active_tab {
                    self.store.keep_version(note, self.history).map_err(db)?;
                }
                self.store.set_tabs(note, &rec.tabs, rec.active_tab).map_err(db)?;
                Ok("ok".into())
            }
            "tab_delete" => {
                let tab = a.parse::<usize>().map_err(|_| format!("Invalid tab index: {a}"))?;
                let mut rec = self.store.note(note).map_err(db)?.ok_or("There is no such note.")?;
                if rec.tabs.len() <= 1 {
                    return Err("A note must keep at least one tab; replace its text instead.".into());
                }
                if tab >= rec.tabs.len() {
                    return Err(format!("There is no tab {tab} in note {note} (it has {} tabs).", rec.tabs.len()));
                }
                let was_active = tab == rec.active_tab;
                rec.tabs.remove(tab);
                if tab < rec.active_tab {
                    rec.active_tab -= 1;
                } else if was_active {
                    rec.active_tab = rec.active_tab.min(rec.tabs.len() - 1);
                }
                if was_active {
                    self.store.keep_version(note, self.history).map_err(db)?;
                }
                self.store.set_tabs(note, &rec.tabs, rec.active_tab).map_err(db)?;
                Ok("ok".into())
            }
            _ => {
                let rec = self.store.note(note).map_err(db)?.ok_or("There is no such note.")?;
                let body = crate::agent::apply(rec.body(), op, a, b)?;
                self.store.keep_version(note, self.history).map_err(db)?;
                self.store.set_body(note, &body).map_err(db)?;
                Ok("ok".into())
            }
        }
    }
}

const INSTRUCTIONS: &str = "Stick-itt is the user's sticky notes. Each note is Markdown; its first line is its title. \
Besides headings, lists, quotes and code it understands: to-dos `- [ ] task` / `- [x] done`, colour badges \
`==green:On track==` (yellow, gray, brown, orange, green, blue, purple, pink, red), text colours `{red: text}`, \
callouts `> 💡 text`, tables, reminders typed as `@fri 9am`, and links to other notes as `[[Note title]]`. \
A note can have several tabs: list_tabs shows them, read_tab reads one, and create_tab, update_tab and \
delete_tab change one tab without touching the rest. \
Prefer append_to_note and replace_in_note over update_note for small changes: they keep the rest of the note \
exactly as the user left it. Changes appear in the open note right away and can be undone there.";

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> Server {
        let store = Store::in_memory().unwrap();
        // No app runs under this key, so changes are made in the database here.
        Server { store, key: PathBuf::from("stickit-mcp-test-no-app.db"), read_only: false, history: 10 }
    }

    fn call(s: &Server, line: &str) -> Value {
        s.handle(&serde_json::from_str(line).unwrap()).unwrap()
    }

    fn tool(s: &Server, name: &str, args: Value) -> (String, bool) {
        let msg =
            json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": name, "arguments": args}});
        let r = s.handle(&msg).unwrap();
        let text = r["result"]["content"][0]["text"].as_str().unwrap().to_string();
        (text, r["result"]["isError"].as_bool().unwrap())
    }

    #[test]
    fn handshake_and_tools() {
        let s = server();
        let r = call(&s, r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#);
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert!(s.handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        let r = call(&s, r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
        assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 12);
        let r = call(&s, r#"{"jsonrpc":"2.0","id":3,"method":"nope"}"#);
        assert_eq!(r["error"]["code"], -32601);
    }

    #[test]
    fn notes_round_trip_without_the_app() {
        let s = server();
        let (out, err) = tool(&s, "create_note", json!({"text": "# Groceries\n- [ ] Milk"}));
        assert!(!err, "{out}");
        let id: i64 = out.trim_start_matches("Created note ").trim_end_matches('.').parse().unwrap();
        assert!(tool(&s, "list_notes", json!({})).0.contains(&format!("{id} · Groceries")));
        assert!(tool(&s, "list_notes", json!({"query": "MILK"})).0.contains("Groceries"));
        assert_eq!(tool(&s, "list_notes", json!({"query": "bread"})).0, "No notes.");
        assert!(!tool(&s, "replace_in_note", json!({"id": id, "find": "- [ ] Milk", "replace": "- [x] Milk"})).1);
        assert!(!tool(&s, "append_to_note", json!({"id": id, "text": "- [ ] Eggs"})).1);
        assert_eq!(tool(&s, "read_note", json!({"id": id})).0, "# Groceries\n- [x] Milk\n- [ ] Eggs");
        assert!(tool(&s, "replace_in_note", json!({"id": id, "find": "Bread", "replace": "x"})).1);
        // A whole-text change keeps the earlier text in the note's history.
        assert!(!tool(&s, "update_note", json!({"id": id, "text": "# Shopping"})).1);
        assert_eq!(s.store.history(id).unwrap()[0].body, "# Groceries\n- [x] Milk\n- [ ] Eggs");
        assert!(!tool(&s, "trash_note", json!({"id": id})).1);
        assert!(tool(&s, "read_note", json!({"id": id})).1, "a trashed note is gone");
        assert!(tool(&s, "read_note", json!({})).1, "id is required");
    }

    #[test]
    fn tabs_round_trip_without_the_app() {
        let s = server();
        let (out, err) = tool(&s, "create_note", json!({"text": "# Groceries\n- [ ] Milk"}));
        assert!(!err, "{out}");
        let id: i64 = out.trim_start_matches("Created note ").trim_end_matches('.').parse().unwrap();
        let (tabs, err) = tool(&s, "list_tabs", json!({"id": id}));
        assert!(!err, "{tabs}");
        assert_eq!(tabs, "0 · Groceries (active)");
        assert_eq!(tool(&s, "read_tab", json!({"id": id, "tab": 0})).0, "# Groceries\n- [ ] Milk");
        assert!(!tool(&s, "create_tab", json!({"id": id, "text": "# Steps\n- [ ] Walk"})).1);
        let tabs = tool(&s, "list_tabs", json!({"id": id})).0;
        assert!(tabs.contains("0 · Groceries\n"), "{tabs}");
        assert!(tabs.contains("1 · Steps (active)"), "{tabs}");
        assert_eq!(tool(&s, "read_note", json!({"id": id})).0, "# Steps\n- [ ] Walk");
        assert!(!tool(&s, "update_tab", json!({"id": id, "tab": 0, "text": "# Shopping"})).1);
        assert_eq!(tool(&s, "read_tab", json!({"id": id, "tab": 0})).0, "# Shopping");
        assert_eq!(tool(&s, "read_note", json!({"id": id})).0, "# Steps\n- [ ] Walk", "other tabs stay put");
        assert!(!tool(&s, "delete_tab", json!({"id": id, "tab": 0})).1);
        assert_eq!(tool(&s, "list_tabs", json!({"id": id})).0, "0 · Steps (active)");
        assert!(tool(&s, "delete_tab", json!({"id": id, "tab": 0})).1, "the last tab stays");
        assert!(tool(&s, "read_tab", json!({"id": id, "tab": 5})).1);
        assert!(tool(&s, "list_tabs", json!({})).1, "id is required");
    }

    #[test]
    fn read_only_hides_changes() {
        let mut s = server();
        s.read_only = true;
        let r = call(&s, r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
        assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 4);
        assert!(tool(&s, "create_note", json!({"text": "x"})).1);
        assert!(tool(&s, "create_tab", json!({"id": 1, "text": "x"})).1);
    }
}
