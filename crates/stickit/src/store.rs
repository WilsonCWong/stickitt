//! SQLite persistence: notes, the tabs inside them, the lists they belong to, profiles (named
//! sets of active lists) and small settings. Note writes are batched into a single transaction.

use crate::reminder::{Reminder, Repeat};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::Path;

/// One tab: its Markdown source and, when the user set one, a title that overrides the first
/// line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabRecord {
    pub body: String,
    pub title: Option<String>,
}

impl From<&str> for TabRecord {
    fn from(body: &str) -> Self {
        Self { body: body.into(), title: None }
    }
}

impl From<String> for TabRecord {
    fn from(body: String) -> Self {
        Self { body, title: None }
    }
}

#[derive(Clone, Debug)]
pub struct NoteRecord {
    pub id: i64,
    /// Every tab, in tab-bar order. Always at least one.
    pub tabs: Vec<TabRecord>,
    /// Index into `tabs` of the tab the note is showing.
    pub active_tab: usize,
    /// Outer position in physical pixels (None → let the OS place it).
    pub pos: Option<(i32, i32)>,
    /// Inner size in logical pixels.
    pub size: (f64, f64),
    /// A preset index or `theme::CUSTOM + hue`.
    pub color: u16,
    pub mode: u8,
    pub zoom: u16,
    pub reminder: Option<Reminder>,
    /// Page icon (an emoji), empty for none.
    pub icon: String,
    pub list: i64,
    /// Virtual desktop the note lives on (a GUID string), when known.
    pub desktop: Option<String>,
    /// Closed with ×: kept (and listed in the dock) but not shown until reopened.
    pub hidden: bool,
    /// How the note is shown: 0 = full page, 1 = compact (one line).
    pub view: u8,
}

impl NoteRecord {
    /// The active tab's text, with a safe fallback so older or damaged rows still open.
    pub fn body(&self) -> &str {
        self.tabs.get(self.active_tab).or_else(|| self.tabs.first()).map_or("", |t| t.body.as_str())
    }

    /// The active tab's custom title, if the user set one.
    pub fn title(&self) -> Option<&str> {
        self.tabs.get(self.active_tab).or_else(|| self.tabs.first()).and_then(|t| t.title.as_deref())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    /// Lists shown (and notes visible) while this profile is active.
    pub lists: Vec<i64>,
}

pub struct Store {
    conn: Connection,
}

const SCHEMA_VERSION: i32 = 8;
/// A note's earlier text is kept at most this often (seconds), so a burst of typing is one version.
const HISTORY_EVERY: i64 = 300;

/// An edit queued by `stickit mcp`.
pub struct AgentEdit {
    pub id: i64,
    pub note: i64,
    pub op: String,
    pub a: String,
    pub b: String,
}

/// An earlier text of a note.
pub struct Version {
    pub id: i64,
    /// When this text was replaced (Unix seconds).
    pub saved_at: i64,
    pub body: String,
}
/// The list every note falls back to; it can be renamed but not deleted.
pub const DEFAULT_LIST: i64 = 1;
/// The profile showing every list; created on first run.
pub const DEFAULT_PROFILE: i64 = 1;

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> rusqlite::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> rusqlite::Result<Self> {
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;")?;
        // `stickit mcp` shares the file with the app: wait out the other's write instead of failing.
        conn.busy_timeout(std::time::Duration::from_secs(3))?;
        let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 1 {
            conn.execute_batch(
                "CREATE TABLE notes (
                    id INTEGER PRIMARY KEY,
                    body TEXT NOT NULL DEFAULT '',
                    x INTEGER, y INTEGER,
                    w REAL NOT NULL, h REAL NOT NULL,
                    color INTEGER NOT NULL DEFAULT 0,
                    mode INTEGER NOT NULL DEFAULT 0,
                    zoom INTEGER NOT NULL DEFAULT 100,
                    reminder_due INTEGER,
                    reminder_anchor INTEGER,
                    reminder_repeat TEXT,
                    deleted_at INTEGER,
                    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
                );",
            )?;
        }
        if version < 2 {
            conn.execute_batch("ALTER TABLE notes ADD COLUMN icon TEXT NOT NULL DEFAULT '';")?;
        }
        if version < 3 {
            conn.execute_batch(
                "CREATE TABLE lists (id INTEGER PRIMARY KEY, name TEXT NOT NULL, position INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE profiles (id INTEGER PRIMARY KEY, name TEXT NOT NULL, position INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE profile_lists (
                    profile_id INTEGER NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
                    list_id INTEGER NOT NULL REFERENCES lists(id) ON DELETE CASCADE,
                    PRIMARY KEY (profile_id, list_id)
                 );
                 CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO lists (id, name) VALUES (1, 'Notes');
                 INSERT INTO profiles (id, name) VALUES (1, 'All');
                 INSERT INTO profile_lists VALUES (1, 1);
                 ALTER TABLE notes ADD COLUMN list_id INTEGER NOT NULL DEFAULT 1;
                 ALTER TABLE notes ADD COLUMN desktop TEXT;",
            )?;
        }
        if version < 4 {
            conn.execute_batch("ALTER TABLE notes ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;")?;
        }
        if version < 5 {
            conn.execute_batch("ALTER TABLE notes ADD COLUMN view INTEGER NOT NULL DEFAULT 0;")?;
        }
        if version < 6 {
            // Existing notes become a single tab holding their old body. `notes.body` stays as a
            // mirror of the active tab so a pre-tabs build can still read the note.
            conn.execute_batch(
                "CREATE TABLE tabs (
                    note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
                    position INTEGER NOT NULL,
                    body TEXT NOT NULL,
                    PRIMARY KEY (note_id, position)
                 );
                 ALTER TABLE notes ADD COLUMN active_tab INTEGER NOT NULL DEFAULT 0;
                 INSERT INTO tabs (note_id, position, body) SELECT id, 0, body FROM notes;
                 CREATE TABLE note_history (
                    id INTEGER PRIMARY KEY,
                    note_id INTEGER NOT NULL,
                    body TEXT NOT NULL,
                    saved_at INTEGER NOT NULL DEFAULT (unixepoch())
                 );
                 CREATE INDEX note_history_note ON note_history (note_id, id);",
            )?;
        }
        if version < 7 {
            // A tab title the user set; NULL means the first line of the body.
            conn.execute_batch("ALTER TABLE tabs ADD COLUMN title TEXT;")?;
            conn.execute_batch(
                "CREATE TABLE agent_edits (
                    id INTEGER PRIMARY KEY,
                    note_id INTEGER NOT NULL DEFAULT 0,
                    op TEXT NOT NULL,
                    a TEXT NOT NULL DEFAULT '',
                    b TEXT NOT NULL DEFAULT '',
                    state TEXT NOT NULL DEFAULT 'pending',
                    result TEXT NOT NULL DEFAULT '',
                    created_at INTEGER NOT NULL DEFAULT (unixepoch())
                 );",
            )?;
        }
        if version < 8 {
            // Both fork layouts used schema version 7: one had tabs, the other history and agent
            // edits. Bring whichever one is open up to the combined schema.
            let has_col = |table: &str, col: &str| -> rusqlite::Result<bool> {
                let sql = format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?1");
                conn.query_row(&sql, [col], |r| r.get::<_, i64>(0)).map(|n| n > 0)
            };
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS tabs (
                    note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
                    position INTEGER NOT NULL,
                    body TEXT NOT NULL,
                    PRIMARY KEY (note_id, position)
                 );
                 CREATE TABLE IF NOT EXISTS note_history (
                    id INTEGER PRIMARY KEY,
                    note_id INTEGER NOT NULL,
                    body TEXT NOT NULL,
                    saved_at INTEGER NOT NULL DEFAULT (unixepoch())
                 );
                 CREATE INDEX IF NOT EXISTS note_history_note ON note_history (note_id, id);
                 CREATE TABLE IF NOT EXISTS agent_edits (
                    id INTEGER PRIMARY KEY,
                    note_id INTEGER NOT NULL DEFAULT 0,
                    op TEXT NOT NULL,
                    a TEXT NOT NULL DEFAULT '',
                    b TEXT NOT NULL DEFAULT '',
                    state TEXT NOT NULL DEFAULT 'pending',
                    result TEXT NOT NULL DEFAULT '',
                    created_at INTEGER NOT NULL DEFAULT (unixepoch())
                 );",
            )?;
            if !has_col("notes", "active_tab")? {
                conn.execute_batch("ALTER TABLE notes ADD COLUMN active_tab INTEGER NOT NULL DEFAULT 0;")?;
            }
            conn.execute_batch(
                "INSERT INTO tabs (note_id, position, body)
                 SELECT id, 0, body FROM notes
                 WHERE NOT EXISTS (SELECT 1 FROM tabs WHERE tabs.note_id = notes.id);",
            )?;
            if !has_col("tabs", "title")? {
                conn.execute_batch("ALTER TABLE tabs ADD COLUMN title TEXT;")?;
            }
        }
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(Self { conn })
    }

    // ---- notes ------------------------------------------------------------------------------

    /// Notes that are not in the trash.
    pub fn load(&self) -> rusqlite::Result<Vec<NoteRecord>> {
        self.notes_where("deleted_at IS NULL ORDER BY id", [])
    }

    /// The trash, most recently deleted first.
    pub fn trashed(&self, limit: i64) -> rusqlite::Result<Vec<NoteRecord>> {
        self.notes_where("deleted_at IS NOT NULL ORDER BY deleted_at DESC, id DESC LIMIT ?1", [limit])
    }

    fn notes_where<P: rusqlite::Params>(&self, filter: &str, args: P) -> rusqlite::Result<Vec<NoteRecord>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT id, x, y, w, h, color, mode, zoom,
                    reminder_due, reminder_anchor, reminder_repeat, icon, list_id, desktop, hidden, view,
                    active_tab, body
             FROM notes WHERE {filter}"
        ))?;
        let rows = stmt.query_map(args, |r| {
            let x: Option<i32> = r.get(1)?;
            let y: Option<i32> = r.get(2)?;
            let due: Option<i64> = r.get(8)?;
            let anchor: Option<i64> = r.get(9)?;
            let repeat: Option<String> = r.get(10)?;
            Ok(NoteRecord {
                id: r.get(0)?,
                // Fallback for a row written by a pre-tabs build after the migration.
                tabs: vec![r.get::<_, String>(17)?.into()],
                active_tab: r.get::<_, i64>(16)? as usize,
                pos: x.zip(y),
                size: (r.get(3)?, r.get(4)?),
                color: r.get(5)?,
                mode: r.get(6)?,
                zoom: r.get(7)?,
                reminder: due.map(|due| Reminder {
                    due,
                    anchor: anchor.unwrap_or(due),
                    repeat: Repeat::decode(repeat.as_deref().unwrap_or("")),
                }),
                icon: r.get(11)?,
                list: r.get(12)?,
                desktop: r.get(13)?,
                hidden: r.get(14)?,
                view: r.get(15)?,
            })
        })?;
        let mut recs = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        self.attach_tabs(&mut recs)?;
        Ok(recs)
    }

    /// Loads every note's tabs in one query, so opening a large note set is still cheap.
    fn attach_tabs(&self, recs: &mut [NoteRecord]) -> rusqlite::Result<()> {
        if recs.is_empty() {
            return Ok(());
        }
        let mut stmt = self.conn.prepare("SELECT note_id, body, title FROM tabs ORDER BY note_id, position")?;
        let rows =
            stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, TabRecord { body: r.get(1)?, title: r.get(2)? })))?;
        let mut by_note: HashMap<i64, Vec<TabRecord>> = HashMap::new();
        for row in rows {
            let (id, tab) = row?;
            by_note.entry(id).or_default().push(tab);
        }
        for rec in recs {
            if let Some(tabs) = by_note.remove(&rec.id) {
                rec.tabs = tabs;
            }
            if rec.tabs.is_empty() {
                rec.tabs.push(TabRecord::default());
            }
            rec.active_tab = rec.active_tab.min(rec.tabs.len() - 1);
        }
        Ok(())
    }

    pub fn insert(&self, rec: &NoteRecord) -> rusqlite::Result<i64> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO notes (body, active_tab, w, h, color, mode, zoom, icon, list_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                rec.body(),
                rec.active_tab as i64,
                rec.size.0,
                rec.size.1,
                rec.color,
                rec.mode,
                rec.zoom,
                rec.icon,
                rec.list
            ],
        )?;
        let id = tx.last_insert_rowid();
        {
            let mut stmt =
                tx.prepare_cached("INSERT INTO tabs (note_id, position, body, title) VALUES (?1, ?2, ?3, ?4)")?;
            for (position, tab) in rec.tabs.iter().enumerate() {
                stmt.execute(params![id, position as i64, tab.body, tab.title])?;
            }
        }
        tx.commit()?;
        Ok(id)
    }

    /// Saves the notes. A note whose text changed first keeps its earlier text as a version (at
    /// most one per `HISTORY_EVERY`, the newest `history` of them; 0 keeps none).
    pub fn save_all<'a>(
        &mut self,
        recs: impl IntoIterator<Item = &'a NoteRecord>,
        history: usize,
    ) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut keep = tx.prepare_cached(
                "INSERT INTO note_history (note_id, body)
                 SELECT id, body FROM notes WHERE id = ?1 AND body != ?2 AND trim(body) != ''
                    AND NOT EXISTS
                    (SELECT 1 FROM note_history WHERE note_id = ?1 AND saved_at > unixepoch() - ?3)",
            )?;
            let mut prune = tx.prepare_cached(
                "DELETE FROM note_history WHERE note_id = ?1 AND id NOT IN
                    (SELECT id FROM note_history WHERE note_id = ?1 ORDER BY id DESC LIMIT ?2)",
            )?;
            let mut stmt = tx.prepare_cached(
                "UPDATE notes SET body=?2, x=?3, y=?4, w=?5, h=?6, color=?7, mode=?8, zoom=?9,
                    reminder_due=?10, reminder_anchor=?11, reminder_repeat=?12, icon=?13, list_id=?14,
                    desktop=COALESCE(?15, desktop), hidden=?16, view=?17, active_tab=?18, updated_at=unixepoch()
                 WHERE id=?1",
            )?;
            let mut upsert = tx.prepare_cached(
                "INSERT INTO tabs (note_id, position, body, title) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(note_id, position) DO UPDATE SET body=excluded.body, title=excluded.title",
            )?;
            let mut trim = tx.prepare_cached("DELETE FROM tabs WHERE note_id=?1 AND position>=?2")?;
            for r in recs {
                if history > 0 && keep.execute(params![r.id, r.body(), HISTORY_EVERY])? > 0 {
                    prune.execute(params![r.id, history as i64])?;
                }
                let rem = r.reminder.as_ref();
                stmt.execute(params![
                    r.id,
                    r.body(),
                    r.pos.map(|p| p.0),
                    r.pos.map(|p| p.1),
                    r.size.0,
                    r.size.1,
                    r.color,
                    r.mode,
                    r.zoom,
                    rem.map(|r| r.due),
                    rem.map(|r| r.anchor),
                    rem.map(|r| r.repeat.encode()),
                    r.icon,
                    r.list,
                    r.desktop,
                    r.hidden,
                    r.view,
                    r.active_tab as i64,
                ])?;
                for (position, tab) in r.tabs.iter().enumerate() {
                    upsert.execute(params![r.id, position as i64, tab.body, tab.title])?;
                }
                trim.execute(params![r.id, r.tabs.len() as i64])?;
            }
        }
        tx.commit()
    }

    /// Soft delete: the note goes to the trash (restorable from the manager later).
    pub fn trash(&self, id: i64) -> rusqlite::Result<()> {
        self.conn.execute("UPDATE notes SET deleted_at=unixepoch() WHERE id=?1", [id])?;
        Ok(())
    }

    /// Takes a note out of the trash and returns it.
    pub fn restore(&self, id: i64) -> rusqlite::Result<Option<NoteRecord>> {
        self.conn.execute("UPDATE notes SET deleted_at=NULL WHERE id=?1", [id])?;
        Ok(self.notes_where("id=?1", [id])?.pop())
    }

    /// Deletes one trashed note for good, with its earlier versions.
    pub fn purge(&self, id: i64) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM notes WHERE id=?1 AND deleted_at IS NOT NULL", [id])?;
        self.forget_history()
    }

    /// Deletes trashed notes for good: all of them, or those trashed more than `age` seconds ago.
    pub fn empty_trash(&self, age: Option<i64>) -> rusqlite::Result<usize> {
        let gone = match age {
            None => self.conn.execute("DELETE FROM notes WHERE deleted_at IS NOT NULL", []),
            Some(age) => self
                .conn
                .execute("DELETE FROM notes WHERE deleted_at IS NOT NULL AND deleted_at < unixepoch() - ?1", [age]),
        }?;
        if gone > 0 {
            self.forget_history()?;
        }
        Ok(gone)
    }

    /// A note that is not in the trash.
    pub fn note(&self, id: i64) -> rusqlite::Result<Option<NoteRecord>> {
        Ok(self.notes_where("id=?1 AND deleted_at IS NULL", [id])?.pop())
    }

    /// Sets a note's text (for `stickit mcp` while the app isn't running): both the mirrored body
    /// and the active tab, which is what the app reads.
    pub fn set_body(&self, id: i64, body: &str) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("UPDATE notes SET body=?2, updated_at=unixepoch() WHERE id=?1", params![id, body])?;
        tx.execute(
            "UPDATE tabs SET body=?2
             WHERE note_id=?1 AND position=(SELECT active_tab FROM notes WHERE id=?1)",
            params![id, body],
        )?;
        tx.commit()
    }

    /// Replaces a note's tabs and active tab (for `stickit mcp` while the app isn't running),
    /// keeping the mirrored body in step with the active tab.
    pub fn set_tabs(&self, id: i64, tabs: &[TabRecord], active_tab: usize) -> rusqlite::Result<()> {
        if tabs.is_empty() {
            return Ok(());
        }
        let active = active_tab.min(tabs.len() - 1);
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE notes SET body=?2, active_tab=?3, updated_at=unixepoch() WHERE id=?1",
            params![id, &tabs[active].body, active as i64],
        )?;
        {
            let mut upsert = tx.prepare_cached(
                "INSERT INTO tabs (note_id, position, body, title) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(note_id, position) DO UPDATE SET body=excluded.body, title=excluded.title",
            )?;
            for (position, tab) in tabs.iter().enumerate() {
                upsert.execute(params![id, position as i64, tab.body, tab.title])?;
            }
        }
        tx.execute("DELETE FROM tabs WHERE note_id=?1 AND position>=?2", params![id, tabs.len() as i64])?;
        tx.commit()
    }

    // ---- agent edits ------------------------------------------------------------------------

    /// Queues an edit from `stickit mcp` for the running app; returns its id.
    pub fn queue_edit(&self, note: i64, op: &str, a: &str, b: &str) -> rusqlite::Result<i64> {
        self.conn
            .execute("DELETE FROM agent_edits WHERE state != 'pending' AND created_at < unixepoch() - 86400", [])?;
        self.conn
            .execute("INSERT INTO agent_edits (note_id, op, a, b) VALUES (?1, ?2, ?3, ?4)", params![note, op, a, b])?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Recent edits nobody has taken yet (older ones are left to `stickit mcp`, which waits).
    pub fn pending_edits(&self) -> rusqlite::Result<Vec<AgentEdit>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, note_id, op, a, b FROM agent_edits
             WHERE state = 'pending' AND created_at >= unixepoch() - 60 ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(AgentEdit { id: r.get(0)?, note: r.get(1)?, op: r.get(2)?, a: r.get(3)?, b: r.get(4)? })
        })?;
        rows.collect()
    }

    /// Takes an edit for `by` ("app" or "mcp"); false when the other side has it.
    pub fn claim_edit(&self, id: i64, by: &str) -> rusqlite::Result<bool> {
        let n =
            self.conn.execute("UPDATE agent_edits SET state=?2 WHERE id=?1 AND state='pending'", params![id, by])?;
        Ok(n == 1)
    }

    pub fn finish_edit(&self, id: i64, ok: bool, result: &str) -> rusqlite::Result<()> {
        let state = if ok { "done" } else { "failed" };
        self.conn.execute("UPDATE agent_edits SET state=?2, result=?3 WHERE id=?1", params![id, state, result])?;
        Ok(())
    }

    /// An edit's state ("pending", "app", "mcp", "done", "failed") and result.
    pub fn edit_outcome(&self, id: i64) -> rusqlite::Result<Option<(String, String)>> {
        self.conn
            .query_row("SELECT state, result FROM agent_edits WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
    }

    // ---- history ----------------------------------------------------------------------------

    /// A note's earlier texts, newest first.
    pub fn history(&self, note: i64) -> rusqlite::Result<Vec<Version>> {
        let mut stmt =
            self.conn.prepare("SELECT id, saved_at, body FROM note_history WHERE note_id = ?1 ORDER BY id DESC")?;
        let rows = stmt.query_map([note], |r| Ok(Version { id: r.get(0)?, saved_at: r.get(1)?, body: r.get(2)? }))?;
        rows.collect()
    }

    /// Deletes one kept version.
    pub fn delete_version(&self, id: i64) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM note_history WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Keeps only each note's newest `history` versions (after the setting is lowered).
    pub fn prune_history(&self, history: usize) -> rusqlite::Result<()> {
        self.conn.execute(
            "DELETE FROM note_history WHERE id IN
                (SELECT id FROM (SELECT id, row_number() OVER (PARTITION BY note_id ORDER BY id DESC) AS n
                                 FROM note_history) WHERE n > ?1)",
            [history as i64],
        )?;
        Ok(())
    }

    /// Keeps the note's stored text as a version now, whatever was kept recently (before going
    /// back to an older one, so that is undoable too). Text already kept last is not repeated.
    pub fn keep_version(&self, note: i64, history: usize) -> rusqlite::Result<()> {
        if history == 0 {
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO note_history (note_id, body)
             SELECT id, body FROM notes n WHERE id = ?1 AND trim(body) != ''
                AND body IS NOT (SELECT body FROM note_history WHERE note_id = n.id ORDER BY id DESC LIMIT 1)",
            [note],
        )?;
        self.conn.execute(
            "DELETE FROM note_history WHERE note_id = ?1 AND id NOT IN
                (SELECT id FROM note_history WHERE note_id = ?1 ORDER BY id DESC LIMIT ?2)",
            params![note, history as i64],
        )?;
        Ok(())
    }

    /// Drops the versions of notes that no longer exist.
    fn forget_history(&self) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM note_history WHERE note_id NOT IN (SELECT id FROM notes)", [])?;
        Ok(())
    }

    // ---- lists & profiles -------------------------------------------------------------------

    pub fn lists(&self) -> rusqlite::Result<Vec<List>> {
        let mut stmt = self.conn.prepare("SELECT id, name FROM lists ORDER BY position, id")?;
        let rows = stmt.query_map([], |r| Ok(List { id: r.get(0)?, name: r.get(1)? }))?;
        rows.collect()
    }

    pub fn profiles(&self) -> rusqlite::Result<Vec<Profile>> {
        let mut stmt = self.conn.prepare("SELECT id, name FROM profiles ORDER BY position, id")?;
        let mut profiles: Vec<Profile> = stmt
            .query_map([], |r| Ok(Profile { id: r.get(0)?, name: r.get(1)?, lists: Vec::new() }))?
            .collect::<rusqlite::Result<_>>()?;
        let mut links = self.conn.prepare(
            "SELECT pl.list_id FROM profile_lists pl JOIN lists l ON l.id = pl.list_id
             WHERE pl.profile_id = ?1 ORDER BY l.position, l.id",
        )?;
        for p in &mut profiles {
            p.lists = links.query_map([p.id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        }
        Ok(profiles)
    }

    /// Creates a list and adds it to `profile` so it shows up right away.
    pub fn create_list(&self, name: &str, profile: i64) -> rusqlite::Result<i64> {
        self.conn.execute(
            "INSERT INTO lists (name, position) VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM lists))",
            [name],
        )?;
        let id = self.conn.last_insert_rowid();
        self.conn.execute("INSERT OR IGNORE INTO profile_lists VALUES (?1, ?2)", [profile, id])?;
        // The catch-all profile always shows every list.
        self.conn.execute("INSERT OR IGNORE INTO profile_lists VALUES (?1, ?2)", [DEFAULT_PROFILE, id])?;
        Ok(id)
    }

    /// Deletes a list. Its notes move to the default list, and every profile that showed the
    /// list now shows the default list too, so they stay in sight. With `trash_notes` they go to
    /// the trash instead (and come back into the default list if restored). Either way no
    /// profile is left showing no list at all.
    pub fn delete_list(&self, id: i64, trash_notes: bool) -> rusqlite::Result<()> {
        if id == DEFAULT_LIST {
            return Ok(());
        }
        if trash_notes {
            self.conn
                .execute("UPDATE notes SET deleted_at = unixepoch() WHERE list_id = ?1 AND deleted_at IS NULL", [id])?;
        }
        self.conn.execute("UPDATE notes SET list_id = ?1 WHERE list_id = ?2", [DEFAULT_LIST, id])?;
        let shown_by = if trash_notes {
            // Only the profiles that would be left empty.
            "SELECT profile_id, ?1 FROM profile_lists pl WHERE list_id = ?2 AND NOT EXISTS
             (SELECT 1 FROM profile_lists o WHERE o.profile_id = pl.profile_id AND o.list_id != ?2)"
        } else {
            "SELECT profile_id, ?1 FROM profile_lists WHERE list_id = ?2"
        };
        self.conn.execute(&format!("INSERT OR IGNORE INTO profile_lists {shown_by}"), [DEFAULT_LIST, id])?;
        self.conn.execute("DELETE FROM profile_lists WHERE list_id = ?1", [id])?;
        self.conn.execute("DELETE FROM lists WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Creates a profile showing `lists`.
    pub fn create_profile(&self, name: &str, lists: &[i64]) -> rusqlite::Result<i64> {
        self.conn.execute(
            "INSERT INTO profiles (name, position) VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM profiles))",
            [name],
        )?;
        let id = self.conn.last_insert_rowid();
        for l in lists {
            self.conn.execute("INSERT OR IGNORE INTO profile_lists VALUES (?1, ?2)", [id, *l])?;
        }
        Ok(id)
    }

    pub fn delete_profile(&self, id: i64) -> rusqlite::Result<()> {
        if id != DEFAULT_PROFILE {
            self.conn.execute("DELETE FROM profiles WHERE id = ?1", [id])?;
        }
        Ok(())
    }

    /// Shows or hides `list` in `profile`. A profile always shows at least one list: hiding the
    /// last one shows the default list instead (and the default list can't be the one hidden).
    pub fn set_profile_list(&self, profile: i64, list: i64, on: bool) -> rusqlite::Result<()> {
        if on {
            self.conn.execute("INSERT OR IGNORE INTO profile_lists VALUES (?1, ?2)", [profile, list])?;
            return Ok(());
        }
        let others: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM profile_lists WHERE profile_id = ?1 AND list_id != ?2",
            [profile, list],
            |r| r.get(0),
        )?;
        if others == 0 {
            if list == DEFAULT_LIST {
                return Ok(());
            }
            self.conn.execute("INSERT OR IGNORE INTO profile_lists VALUES (?1, ?2)", [profile, DEFAULT_LIST])?;
        }
        self.conn.execute("DELETE FROM profile_lists WHERE profile_id = ?1 AND list_id = ?2", [profile, list])?;
        Ok(())
    }

    // ---- settings ---------------------------------------------------------------------------

    pub fn setting(&self, key: &str) -> Option<String> {
        self.conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional().ok().flatten()
    }

    pub fn set_setting(&self, key: &str, value: &str) {
        let _ = self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        );
    }

    #[cfg(test)]
    pub fn count(&self) -> rusqlite::Result<i64> {
        self.conn.query_row("SELECT COUNT(*) FROM notes WHERE deleted_at IS NULL", [], |r| r.get(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trash_and_restore() {
        let store = Store::in_memory().unwrap();
        let a = store.insert(&note()).unwrap();
        let b = store.insert(&note()).unwrap();
        store.trash(a).unwrap();
        store.trash(b).unwrap();
        assert_eq!(store.load().unwrap().len(), 0);
        assert_eq!(store.trashed(10).unwrap().len(), 2);
        let back = store.restore(a).unwrap().unwrap();
        assert_eq!((back.id, back.icon.as_str()), (a, "📌"));
        assert_eq!(store.load().unwrap().len(), 1);
        // Just trashed, so not old enough to purge yet.
        assert_eq!(store.empty_trash(Some(3600)).unwrap(), 0);
        // Purging only touches the trash.
        store.purge(a).unwrap();
        assert_eq!(store.load().unwrap().len(), 1);
        assert_eq!(store.empty_trash(None).unwrap(), 1);
        assert!(store.trashed(10).unwrap().is_empty());
        assert_eq!(store.load().unwrap().len(), 1);
    }

    fn note() -> NoteRecord {
        NoteRecord {
            id: 0,
            tabs: vec!["hi".into()],
            active_tab: 0,
            pos: None,
            size: (260.0, 240.0),
            color: 2,
            mode: 1,
            zoom: 100,
            reminder: None,
            icon: "📌".into(),
            list: DEFAULT_LIST,
            desktop: None,
            hidden: false,
            view: 0,
        }
    }

    #[test]
    fn history_keeps_earlier_text() {
        let mut store = Store::in_memory().unwrap();
        let mut rec = note();
        rec.id = store.insert(&rec).unwrap();
        // Moving or recolouring a note is not a new version; changing its text is.
        rec.color = 5;
        store.save_all([&rec], 20).unwrap();
        assert!(store.history(rec.id).unwrap().is_empty());
        rec.tabs[0].body = "first draft".into();
        store.save_all([&rec], 20).unwrap();
        let kept = store.history(rec.id).unwrap();
        assert_eq!(kept.iter().map(|v| v.body.as_str()).collect::<Vec<_>>(), ["hi"]);
        // More typing within a few minutes belongs to the same version.
        rec.tabs[0].body = "first draft, continued".into();
        store.save_all([&rec], 20).unwrap();
        assert_eq!(store.history(rec.id).unwrap().len(), 1);
        // Going back keeps what is being replaced, once.
        store.keep_version(rec.id, 20).unwrap();
        store.keep_version(rec.id, 20).unwrap();
        let kept = store.history(rec.id).unwrap();
        assert_eq!(kept.iter().map(|v| v.body.as_str()).collect::<Vec<_>>(), ["first draft, continued", "hi"]);
        assert!(store.history(rec.id + 1).unwrap().is_empty(), "versions belong to their note");
        // Only the newest are kept; none at all when history is off.
        store.keep_version(rec.id, 1).unwrap();
        assert_eq!(store.history(rec.id).unwrap().len(), 1);
        let mut other = note();
        other.id = store.insert(&other).unwrap();
        other.tabs[0].body = "changed".into();
        store.save_all([&other], 0).unwrap();
        assert!(store.history(other.id).unwrap().is_empty());
        // A version can be deleted, and lowering the setting drops the oldest of the rest.
        for body in ["one", "two", "three"] {
            rec.tabs[0].body = body.into();
            store.save_all([&rec], 20).unwrap();
            store.keep_version(rec.id, 20).unwrap();
        }
        let kept = store.history(rec.id).unwrap();
        assert_eq!(kept.len(), 4);
        store.delete_version(kept[1].id).unwrap();
        let left: Vec<String> = store.history(rec.id).unwrap().into_iter().map(|v| v.body).collect();
        assert_eq!(left, ["three", "one", "first draft, continued"]);
        store.prune_history(2).unwrap();
        let left: Vec<String> = store.history(rec.id).unwrap().into_iter().map(|v| v.body).collect();
        assert_eq!(left, ["three", "one"]);
        // A note deleted for good takes its versions with it.
        store.trash(rec.id).unwrap();
        store.purge(rec.id).unwrap();
        assert!(store.history(rec.id).unwrap().is_empty());
    }

    #[test]
    fn roundtrip() {
        let mut store = Store::in_memory().unwrap();
        let mut rec = note();
        rec.id = store.insert(&rec).unwrap();
        rec.pos = Some((10, -20));
        rec.reminder = Some(Reminder { due: 5, anchor: 4, repeat: Repeat::Every(60) });
        rec.desktop = Some("{A}".into());
        rec.hidden = true;
        rec.view = 1;
        rec.tabs = vec![
            "first".into(),
            TabRecord { body: "second".into(), title: Some("Second title".into()) },
            "third".into(),
        ];
        rec.active_tab = 1;
        store.save_all([&rec], 20).unwrap();
        // A save without a known desktop keeps the stored one.
        rec.desktop = None;
        store.save_all([&rec], 20).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].pos, Some((10, -20)));
        assert_eq!(loaded[0].reminder, rec.reminder);
        assert_eq!(loaded[0].icon, "📌");
        assert_eq!(loaded[0].desktop.as_deref(), Some("{A}"));
        assert_eq!(loaded[0].tabs, rec.tabs);
        assert_eq!(loaded[0].title(), Some("Second title"));
        assert_eq!(loaded[0].active_tab, 1);
        assert_eq!(loaded[0].body(), "second");
        assert!(loaded[0].hidden);
        assert_eq!(loaded[0].view, 1);
        store.trash(rec.id).unwrap();
        assert_eq!(store.count().unwrap(), 0);
    }

    #[test]
    fn migration_turns_old_notes_into_one_tab() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE notes (
                id INTEGER PRIMARY KEY,
                body TEXT NOT NULL DEFAULT '',
                x INTEGER, y INTEGER, w REAL NOT NULL, h REAL NOT NULL,
                color INTEGER NOT NULL DEFAULT 0,
                mode INTEGER NOT NULL DEFAULT 0,
                zoom INTEGER NOT NULL DEFAULT 100,
                reminder_due INTEGER, reminder_anchor INTEGER, reminder_repeat TEXT,
                deleted_at INTEGER,
                created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
                icon TEXT NOT NULL DEFAULT '',
                list_id INTEGER NOT NULL DEFAULT 1,
                desktop TEXT,
                hidden INTEGER NOT NULL DEFAULT 0,
                view INTEGER NOT NULL DEFAULT 0
             );
             INSERT INTO notes (body, w, h) VALUES ('old text', 260, 240);
             PRAGMA user_version=5;",
        )
        .unwrap();
        let store = Store::init(conn).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].tabs, vec!["old text".into()]);
        assert_eq!(loaded[0].title(), None);
        assert_eq!(loaded[0].active_tab, 0);
    }

    #[test]
    fn migration_adds_titles_to_existing_tabs() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE notes (
                id INTEGER PRIMARY KEY,
                body TEXT NOT NULL DEFAULT '',
                x INTEGER, y INTEGER, w REAL NOT NULL, h REAL NOT NULL,
                color INTEGER NOT NULL DEFAULT 0,
                mode INTEGER NOT NULL DEFAULT 0,
                zoom INTEGER NOT NULL DEFAULT 100,
                reminder_due INTEGER, reminder_anchor INTEGER, reminder_repeat TEXT,
                deleted_at INTEGER,
                created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
                icon TEXT NOT NULL DEFAULT '',
                list_id INTEGER NOT NULL DEFAULT 1,
                desktop TEXT,
                hidden INTEGER NOT NULL DEFAULT 0,
                view INTEGER NOT NULL DEFAULT 0,
                active_tab INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE tabs (
                note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
                position INTEGER NOT NULL,
                body TEXT NOT NULL,
                PRIMARY KEY (note_id, position)
             );
             INSERT INTO notes (body, w, h) VALUES ('old text', 260, 240);
             INSERT INTO tabs (note_id, position, body) VALUES (1, 0, 'old text');
             PRAGMA user_version=6;",
        )
        .unwrap();
        let store = Store::init(conn).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded[0].body(), "old text");
        assert_eq!(loaded[0].title(), None);
    }

    #[test]
    fn closing_a_tab_persists_the_remaining_ones() {
        let mut store = Store::in_memory().unwrap();
        let mut rec = note();
        rec.id = store.insert(&rec).unwrap();
        rec.tabs = vec!["a".into(), "b".into(), "c".into()];
        rec.active_tab = 2;
        store.save_all([&rec], 20).unwrap();
        rec.tabs.truncate(1);
        rec.active_tab = 0;
        store.save_all([&rec], 20).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded[0].tabs, vec!["a".into()]);
        assert_eq!(loaded[0].active_tab, 0);
    }

    #[test]
    fn set_tabs_rewrites_the_tabs_and_active_body() {
        let store = Store::in_memory().unwrap();
        let mut rec = note();
        rec.id = store.insert(&rec).unwrap();
        let tabs = vec!["first".into(), TabRecord { body: "second".into(), title: Some("Second title".into()) }];
        store.set_tabs(rec.id, &tabs, 1).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded[0].tabs, tabs);
        assert_eq!(loaded[0].active_tab, 1);
        assert_eq!(loaded[0].body(), "second");
        // Shrinking removes the trailing rows.
        store.set_tabs(rec.id, &tabs[..1], 0).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded[0].tabs, vec!["first".into()]);
        assert_eq!(loaded[0].active_tab, 0);
    }

    #[test]
    fn lists_and_profiles() {
        let mut store = Store::in_memory().unwrap();
        let work = store.create_list("Work", DEFAULT_PROFILE).unwrap();
        let focus = store.create_profile("Focus", &[work]).unwrap();
        let profiles = store.profiles().unwrap();
        assert_eq!(profiles[0].lists, vec![DEFAULT_LIST, work]);
        assert_eq!(profiles[1], Profile { id: focus, name: "Focus".into(), lists: vec![work] });

        let mut rec = note();
        rec.list = work;
        rec.id = store.insert(&rec).unwrap();
        store.save_all([&rec], 20).unwrap();
        store.delete_list(work, false).unwrap();
        assert_eq!(store.load().unwrap()[0].list, DEFAULT_LIST);
        // The profile that showed the list now shows where its notes went.
        assert_eq!(store.profiles().unwrap()[1].lists, vec![DEFAULT_LIST]);

        store.set_setting("profile", "2");
        store.set_setting("profile", "3");
        assert_eq!(store.setting("profile").as_deref(), Some("3"));
    }

    #[test]
    fn deleting_a_list_with_its_notes() {
        let store = Store::in_memory().unwrap();
        let work = store.create_list("Work", DEFAULT_PROFILE).unwrap();
        let home = store.create_list("Home", DEFAULT_PROFILE).unwrap();
        let focus = store.create_profile("Focus", &[work]).unwrap();
        let both = store.create_profile("Both", &[work, home]).unwrap();
        let id = store.insert(&NoteRecord { list: work, ..note() }).unwrap();
        let lists_of = |p: i64| store.profiles().unwrap().into_iter().find(|x| x.id == p).map(|x| x.lists);
        store.delete_list(work, true).unwrap();
        // The note is in the trash, and comes back into the default list.
        assert!(store.load().unwrap().iter().all(|n| n.id != id));
        assert_eq!(store.restore(id).unwrap().map(|n| n.list), Some(DEFAULT_LIST));
        // A profile left with nothing shows the default list; one with other lists keeps them.
        assert_eq!(lists_of(focus), Some(vec![DEFAULT_LIST]));
        assert_eq!(lists_of(both), Some(vec![home]));
    }

    #[test]
    fn a_profile_always_shows_a_list() {
        let store = Store::in_memory().unwrap();
        let work = store.create_list("Work", DEFAULT_PROFILE).unwrap();
        let focus = store.create_profile("Focus", &[work]).unwrap();
        let lists_of = |p: i64| store.profiles().unwrap().into_iter().find(|x| x.id == p).map(|x| x.lists);
        // Hiding the last list shows the default one instead.
        store.set_profile_list(focus, work, false).unwrap();
        assert_eq!(lists_of(focus), Some(vec![DEFAULT_LIST]));
        // ...which can't be hidden while it's the only one.
        store.set_profile_list(focus, DEFAULT_LIST, false).unwrap();
        assert_eq!(lists_of(focus), Some(vec![DEFAULT_LIST]));
        store.set_profile_list(focus, work, true).unwrap();
        store.set_profile_list(focus, DEFAULT_LIST, false).unwrap();
        assert_eq!(lists_of(focus), Some(vec![work]));
    }

    #[test]
    fn toggling_lists_and_protected_defaults() {
        let store = Store::in_memory().unwrap();
        let work = store.create_list("Work", DEFAULT_PROFILE).unwrap();
        let focus = store.create_profile("Focus", &[work]).unwrap();
        let id = store.insert(&NoteRecord { list: work, ..note() }).unwrap();
        let lists_of = |p: i64| store.profiles().unwrap().into_iter().find(|x| x.id == p).map(|x| x.lists);
        assert_eq!(lists_of(focus), Some(vec![work]));
        // The catch-all profile shows every list.
        assert!(lists_of(DEFAULT_PROFILE).unwrap().contains(&work));
        store.set_profile_list(focus, DEFAULT_LIST, true).unwrap();
        assert_eq!(lists_of(focus).unwrap().len(), 2);
        store.set_profile_list(focus, DEFAULT_LIST, false).unwrap();
        assert_eq!(lists_of(focus), Some(vec![work]));
        // Deleting a list moves its notes to the default list.
        store.delete_list(work, false).unwrap();
        assert_eq!(store.load().unwrap().iter().find(|n| n.id == id).map(|n| n.list), Some(DEFAULT_LIST));
        // The defaults can't be deleted.
        store.delete_list(DEFAULT_LIST, true).unwrap();
        store.delete_profile(DEFAULT_PROFILE).unwrap();
        assert!(store.lists().unwrap().iter().any(|l| l.id == DEFAULT_LIST));
        assert!(lists_of(DEFAULT_PROFILE).is_some());
        store.delete_profile(focus).unwrap();
        assert_eq!(lists_of(focus), None);
    }

    #[test]
    fn file_store_persists_notes_and_settings() {
        let path = std::env::temp_dir().join(format!("stickit-test-{}.db", std::process::id()));
        let cleanup = || {
            for ext in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
            }
        };
        cleanup();
        {
            let store = Store::open(&path).unwrap();
            store.insert(&note()).unwrap();
            store.set_setting("dock_side", "left");
            store.set_setting("dock_side", "right");
        }
        {
            let store = Store::open(&path).unwrap();
            assert_eq!(store.load().unwrap().len(), 1);
            assert_eq!(store.setting("dock_side").as_deref(), Some("right"));
            assert_eq!(store.setting("missing"), None);
        }
        cleanup();
    }

    #[test]
    fn migration_brings_an_upstream_v7_database_to_the_combined_schema() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE notes (
                id INTEGER PRIMARY KEY,
                body TEXT NOT NULL DEFAULT '',
                x INTEGER, y INTEGER, w REAL NOT NULL, h REAL NOT NULL,
                color INTEGER NOT NULL DEFAULT 0,
                mode INTEGER NOT NULL DEFAULT 0,
                zoom INTEGER NOT NULL DEFAULT 100,
                reminder_due INTEGER, reminder_anchor INTEGER, reminder_repeat TEXT,
                deleted_at INTEGER,
                created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
                icon TEXT NOT NULL DEFAULT '',
                list_id INTEGER NOT NULL DEFAULT 1,
                desktop TEXT,
                hidden INTEGER NOT NULL DEFAULT 0,
                view INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE note_history (
                id INTEGER PRIMARY KEY, note_id INTEGER NOT NULL, body TEXT NOT NULL,
                saved_at INTEGER NOT NULL DEFAULT (unixepoch())
             );
             CREATE INDEX note_history_note ON note_history (note_id, id);
             CREATE TABLE agent_edits (
                id INTEGER PRIMARY KEY, note_id INTEGER NOT NULL DEFAULT 0, op TEXT NOT NULL,
                a TEXT NOT NULL DEFAULT '', b TEXT NOT NULL DEFAULT '',
                state TEXT NOT NULL DEFAULT 'pending', result TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL DEFAULT (unixepoch())
             );
             INSERT INTO notes (body, w, h) VALUES ('upstream text', 260, 240);
             PRAGMA user_version=7;",
        )
        .unwrap();
        let store = Store::init(conn).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].tabs, vec!["upstream text".into()]);
        assert_eq!(loaded[0].title(), None);
        store.queue_edit(loaded[0].id, "set", "new", "").unwrap();
    }

    #[test]
    fn migration_brings_a_tabs_v7_database_to_the_combined_schema() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE notes (
                id INTEGER PRIMARY KEY,
                body TEXT NOT NULL DEFAULT '',
                x INTEGER, y INTEGER, w REAL NOT NULL, h REAL NOT NULL,
                color INTEGER NOT NULL DEFAULT 0,
                mode INTEGER NOT NULL DEFAULT 0,
                zoom INTEGER NOT NULL DEFAULT 100,
                reminder_due INTEGER, reminder_anchor INTEGER, reminder_repeat TEXT,
                deleted_at INTEGER,
                created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
                icon TEXT NOT NULL DEFAULT '',
                list_id INTEGER NOT NULL DEFAULT 1,
                desktop TEXT,
                hidden INTEGER NOT NULL DEFAULT 0,
                view INTEGER NOT NULL DEFAULT 0,
                active_tab INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE tabs (
                note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
                position INTEGER NOT NULL,
                body TEXT NOT NULL,
                title TEXT,
                PRIMARY KEY (note_id, position)
             );
             INSERT INTO notes (body, w, h, active_tab) VALUES ('second', 260, 240, 1);
             INSERT INTO tabs (note_id, position, body, title) VALUES (1, 0, 'first', NULL);
             INSERT INTO tabs (note_id, position, body, title) VALUES (1, 1, 'second', 'Second');
             PRAGMA user_version=7;",
        )
        .unwrap();
        let store = Store::init(conn).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].tabs.len(), 2);
        assert_eq!(loaded[0].title(), Some("Second"));
        store.queue_edit(loaded[0].id, "set", "new", "").unwrap();
        assert_eq!(store.history(loaded[0].id).unwrap().len(), 0);
    }
}
