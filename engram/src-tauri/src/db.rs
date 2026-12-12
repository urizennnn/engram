//! SQLite store: workspaces → products → sessions (with sub-sessions) → events.
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

pub const STATUSES: [&str; 5] = ["todo", "running", "needs_you", "review", "done"];

#[derive(Serialize, Clone)]
pub struct Workspace {
    pub id: i64,
    pub name: String,
    pub dir: String,
}

#[derive(Serialize, Clone)]
pub struct Product {
    pub id: i64,
    pub workspace_id: i64,
    pub name: String,
    pub repo_path: String,
    pub dir: String,
}

#[derive(Serialize, Clone)]
pub struct Session {
    pub id: i64,
    /// None for a free session that belongs to no workspace.
    pub workspace_id: Option<i64>,
    /// None until the user moves the session into a product's folder.
    pub product_id: Option<i64>,
    pub parent_id: Option<i64>,
    pub title: String,
    pub status: String,
    pub mode: String,
    pub acp_session_id: Option<String>,
    pub draft: String,
    pub activity: String,
    pub updated_at: i64,
    /// "" for your own sessions, "chief" for Chief itself, "dispatched" for sessions Chief started.
    pub role: String,
}

/// A to-do on the board: in a workspace (and maybe a product), or free when both are None.
#[derive(Serialize, serde::Deserialize, Clone)]
pub struct Todo {
    #[serde(default)]
    pub id: i64,
    pub workspace_id: Option<i64>,
    pub product_id: Option<i64>,
    pub title: String,
    #[serde(default)]
    pub note: String,
    /// Unix seconds; None when it has no due date.
    pub due_at: Option<i64>,
    #[serde(default)]
    pub done: bool,
    /// The due-date reminder has gone out.
    #[serde(default)]
    pub reminded: bool,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Serialize, Clone)]
pub struct Event {
    pub id: i64,
    pub session_id: i64,
    pub kind: String,
    pub payload: Value,
}

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    let c = Connection::open(path)?;
    c.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA foreign_keys=ON;
         CREATE TABLE IF NOT EXISTS workspace(id INTEGER PRIMARY KEY, name TEXT NOT NULL, dir TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS product(id INTEGER PRIMARY KEY, workspace_id INTEGER NOT NULL REFERENCES workspace(id),
             name TEXT NOT NULL, repo_path TEXT NOT NULL, dir TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS session(id INTEGER PRIMARY KEY, workspace_id INTEGER REFERENCES workspace(id),
             product_id INTEGER REFERENCES product(id),
             parent_id INTEGER REFERENCES session(id), title TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'todo',
             mode TEXT NOT NULL DEFAULT 'default', acp_session_id TEXT, draft TEXT NOT NULL DEFAULT '',
             activity TEXT NOT NULL DEFAULT '', updated_at INTEGER NOT NULL DEFAULT (unixepoch()));
         CREATE TABLE IF NOT EXISTS event(id INTEGER PRIMARY KEY, session_id INTEGER NOT NULL REFERENCES session(id),
             kind TEXT NOT NULL, payload TEXT NOT NULL);
         CREATE INDEX IF NOT EXISTS event_session ON event(session_id, id);
         CREATE TABLE IF NOT EXISTS todo(id INTEGER PRIMARY KEY, workspace_id INTEGER REFERENCES workspace(id),
             product_id INTEGER REFERENCES product(id), title TEXT NOT NULL, note TEXT NOT NULL DEFAULT '',
             due_at INTEGER, done INTEGER NOT NULL DEFAULT 0, reminded INTEGER NOT NULL DEFAULT 0,
             updated_at INTEGER NOT NULL DEFAULT (unixepoch()));",
    )?;
    let has_role: bool = c.query_row("SELECT COUNT(*) > 0 FROM pragma_table_info('session') WHERE name='role'", [], |r| r.get(0))?;
    if !has_role {
        c.execute("ALTER TABLE session ADD COLUMN role TEXT NOT NULL DEFAULT ''", [])?;
    }
    // "claude:<id>" or "codex:<id>" for a session imported from that tool.
    let has_source: bool = c.query_row("SELECT COUNT(*) > 0 FROM pragma_table_info('session') WHERE name='source'", [], |r| r.get(0))?;
    if !has_source {
        c.execute("ALTER TABLE session ADD COLUMN source TEXT NOT NULL DEFAULT ''", [])?;
    }
    // Sessions that were mid-turn when the app quit are no longer running.
    c.execute(
        "UPDATE session SET status='review', activity='Interrupted when Engram closed' WHERE status IN ('running','needs_you')",
        [],
    )?;
    Ok(c)
}

fn session_row(r: &Row) -> rusqlite::Result<Session> {
    Ok(Session {
        id: r.get(0)?,
        workspace_id: r.get(1)?,
        product_id: r.get(2)?,
        parent_id: r.get(3)?,
        title: r.get(4)?,
        status: r.get(5)?,
        mode: r.get(6)?,
        acp_session_id: r.get(7)?,
        draft: r.get(8)?,
        activity: r.get(9)?,
        updated_at: r.get(10)?,
        role: r.get(11)?,
    })
}
const SESSION_COLS: &str =
    "id, workspace_id, product_id, parent_id, title, status, mode, acp_session_id, draft, activity, updated_at, role";

fn event_row(r: &Row) -> rusqlite::Result<Event> {
    let p: String = r.get(3)?;
    Ok(Event { id: r.get(0)?, session_id: r.get(1)?, kind: r.get(2)?, payload: serde_json::from_str(&p).unwrap_or(Value::Null) })
}

pub fn workspaces(c: &Connection) -> rusqlite::Result<Vec<Workspace>> {
    let mut s = c.prepare("SELECT id, name, dir FROM workspace ORDER BY id")?;
    let v = s.query_map([], |r| Ok(Workspace { id: r.get(0)?, name: r.get(1)?, dir: r.get(2)? }))?.collect();
    v
}

pub fn products(c: &Connection) -> rusqlite::Result<Vec<Product>> {
    let mut s = c.prepare("SELECT id, workspace_id, name, repo_path, dir FROM product ORDER BY id")?;
    let v = s
        .query_map([], |r| Ok(Product { id: r.get(0)?, workspace_id: r.get(1)?, name: r.get(2)?, repo_path: r.get(3)?, dir: r.get(4)? }))?
        .collect();
    v
}

pub fn product(c: &Connection, id: i64) -> rusqlite::Result<Product> {
    c.query_row("SELECT id, workspace_id, name, repo_path, dir FROM product WHERE id=?1", [id], |r| {
        Ok(Product { id: r.get(0)?, workspace_id: r.get(1)?, name: r.get(2)?, repo_path: r.get(3)?, dir: r.get(4)? })
    })
}

pub fn workspace(c: &Connection, id: i64) -> rusqlite::Result<Workspace> {
    c.query_row("SELECT id, name, dir FROM workspace WHERE id=?1", [id], |r| Ok(Workspace { id: r.get(0)?, name: r.get(1)?, dir: r.get(2)? }))
}

pub fn sessions(c: &Connection) -> rusqlite::Result<Vec<Session>> {
    let mut s = c.prepare(&format!("SELECT {SESSION_COLS} FROM session ORDER BY updated_at DESC"))?;
    let v = s.query_map([], session_row)?.collect();
    v
}

pub fn session(c: &Connection, id: i64) -> rusqlite::Result<Session> {
    c.query_row(&format!("SELECT {SESSION_COLS} FROM session WHERE id=?1"), [id], session_row)
}

pub fn add_workspace(c: &Connection, name: &str, dir: &str) -> rusqlite::Result<i64> {
    c.execute("INSERT INTO workspace(name, dir) VALUES(?1, ?2)", params![name, dir])?;
    Ok(c.last_insert_rowid())
}

pub fn add_product(c: &Connection, ws: i64, name: &str, repo: &str, dir: &str) -> rusqlite::Result<i64> {
    c.execute("INSERT INTO product(workspace_id, name, repo_path, dir) VALUES(?1, ?2, ?3, ?4)", params![ws, name, repo, dir])?;
    Ok(c.last_insert_rowid())
}

#[allow(clippy::too_many_arguments)]
pub fn add_session(c: &Connection, ws: Option<i64>, product: Option<i64>, parent: Option<i64>, title: &str, draft: &str, mode: &str, role: &str) -> rusqlite::Result<i64> {
    c.execute(
        "INSERT INTO session(workspace_id, product_id, parent_id, title, draft, mode, role) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![ws, product, parent, title, draft, mode, role],
    )?;
    Ok(c.last_insert_rowid())
}

/// Chief's session, if it has been created.
pub fn chief(c: &Connection) -> rusqlite::Result<Option<Session>> {
    c.query_row(&format!("SELECT {SESSION_COLS} FROM session WHERE role='chief' ORDER BY id LIMIT 1"), [], session_row).optional()
}

/// Rename a workspace, product or session. `table` is always a literal from our own code.
pub fn rename(c: &Connection, table: &str, id: i64, name: &str) -> rusqlite::Result<()> {
    let col = if table == "session" { "title" } else { "name" };
    c.execute(&format!("UPDATE {table} SET {col}=?1 WHERE id=?2"), params![name, id])?;
    Ok(())
}

fn ids(c: &Connection, sql: &str, id: i64) -> rusqlite::Result<Vec<i64>> {
    let mut s = c.prepare(sql)?;
    let v = s.query_map([id], |r| r.get(0))?.collect();
    v
}

const TODO_COLS: &str = "id, workspace_id, product_id, title, note, due_at, done, reminded, updated_at";

fn todo_row(r: &Row) -> rusqlite::Result<Todo> {
    Ok(Todo { id: r.get(0)?, workspace_id: r.get(1)?, product_id: r.get(2)?, title: r.get(3)?, note: r.get(4)?,
        due_at: r.get(5)?, done: r.get(6)?, reminded: r.get(7)?, updated_at: r.get(8)? })
}

pub fn todos(c: &Connection) -> rusqlite::Result<Vec<Todo>> {
    let mut s = c.prepare(&format!("SELECT {TODO_COLS} FROM todo ORDER BY updated_at DESC"))?;
    let v = s.query_map([], todo_row)?.collect();
    v
}

pub fn todo(c: &Connection, id: i64) -> rusqlite::Result<Todo> {
    c.query_row(&format!("SELECT {TODO_COLS} FROM todo WHERE id=?1"), [id], todo_row)
}

/// Insert a to-do (id 0) or update one. A new due date sends its reminder again.
pub fn save_todo(c: &Connection, t: &Todo) -> rusqlite::Result<i64> {
    if t.id == 0 {
        c.execute(
            "INSERT INTO todo(workspace_id, product_id, title, note, due_at, done) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![t.workspace_id, t.product_id, t.title, t.note, t.due_at, t.done],
        )?;
        return Ok(c.last_insert_rowid());
    }
    c.execute(
        "UPDATE todo SET title=?1, note=?2, reminded=CASE WHEN due_at IS ?3 THEN ?4 ELSE 0 END, due_at=?3, done=?5,
           updated_at=unixepoch() WHERE id=?6",
        params![t.title, t.note, t.due_at, t.reminded, t.done, t.id],
    )?;
    Ok(t.id)
}

pub fn delete_todo(c: &Connection, id: i64) -> rusqlite::Result<()> {
    c.execute("DELETE FROM todo WHERE id=?1", [id])?;
    Ok(())
}

/// Claude Code ids of Engram's own sessions, and the `source` of every imported one.
pub fn import_keys(c: &Connection) -> rusqlite::Result<(std::collections::HashSet<String>, std::collections::HashSet<String>)> {
    let mut q = c.prepare("SELECT COALESCE(acp_session_id, ''), source FROM session")?;
    let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok((rows.iter().map(|r| r.0.clone()).collect(), rows.into_iter().map(|r| r.1).filter(|s| !s.is_empty()).collect()))
}

/// Add a session brought over from another tool, finished, with its history and then `marker` as events. Returns its id.
#[allow(clippy::too_many_arguments)]
pub fn import_session(c: &Connection, ws: Option<i64>, product: Option<i64>, title: &str, source: &str, acp: Option<&str>, updated: i64, events: &[(&str, Value)], marker: &Value) -> rusqlite::Result<i64> {
    let tx = c.unchecked_transaction()?;
    let id = add_session(&tx, ws, product, None, title, "", "default", "")?;
    tx.execute("UPDATE session SET source=?2, acp_session_id=?3, status='done', updated_at=?4 WHERE id=?1", rusqlite::params![id, source, acp, updated])?;
    for (kind, p) in events {
        add_event(&tx, id, kind, p)?;
    }
    add_event(&tx, id, "imported", marker)?;
    tx.commit()?;
    Ok(id)
}

/// Delete a session, its sub-sessions and their events. Returns every deleted session id.
pub fn delete_session(c: &Connection, id: i64) -> rusqlite::Result<Vec<i64>> {
    let gone = ids(c, "WITH RECURSIVE t(id) AS (SELECT ?1 UNION SELECT s.id FROM session s JOIN t ON s.parent_id=t.id) SELECT id FROM t", id)?;
    let tx = c.unchecked_transaction()?;
    for s in &gone {
        tx.execute("DELETE FROM event WHERE session_id=?1", [s])?;
    }
    let list = gone.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    tx.execute(&format!("DELETE FROM session WHERE id IN ({list})"), [])?;
    tx.commit()?;
    Ok(gone)
}

/// Delete a product. Its sessions stay in the workspace with no folder. Returns those session ids.
pub fn delete_product(c: &Connection, id: i64) -> rusqlite::Result<Vec<i64>> {
    let moved = ids(c, "SELECT id FROM session WHERE product_id=?1", id)?;
    let tx = c.unchecked_transaction()?;
    tx.execute("UPDATE session SET product_id=NULL, acp_session_id=NULL WHERE product_id=?1", [id])?;
    tx.execute("UPDATE todo SET product_id=NULL WHERE product_id=?1", [id])?;
    tx.execute("DELETE FROM product WHERE id=?1", [id])?;
    tx.commit()?;
    Ok(moved)
}

/// Delete a workspace with its products, sessions and events. Returns the deleted session ids.
pub fn delete_workspace(c: &Connection, id: i64) -> rusqlite::Result<Vec<i64>> {
    let gone = ids(c, "SELECT id FROM session WHERE workspace_id=?1", id)?;
    let tx = c.unchecked_transaction()?;
    tx.execute("DELETE FROM event WHERE session_id IN (SELECT id FROM session WHERE workspace_id=?1)", [id])?;
    // Sub-sessions can live elsewhere (a parent moved, or Chief moved them): they lose the parent, not their place.
    tx.execute("UPDATE session SET parent_id=NULL WHERE parent_id IN (SELECT id FROM session WHERE workspace_id=?1)", [id])?;
    tx.execute("DELETE FROM session WHERE workspace_id=?1", [id])?;
    tx.execute("DELETE FROM todo WHERE workspace_id=?1", [id])?;
    tx.execute("DELETE FROM product WHERE workspace_id=?1", [id])?;
    tx.execute("DELETE FROM workspace WHERE id=?1", [id])?;
    tx.commit()?;
    Ok(gone)
}

/// Update one column of a session. `col` is always a literal from our own code, never user input.
pub fn set_session(c: &Connection, id: i64, col: &str, val: &dyn rusqlite::ToSql) -> rusqlite::Result<()> {
    c.execute(&format!("UPDATE session SET {col}=?1, updated_at=unixepoch() WHERE id=?2"), params![val, id])?;
    Ok(())
}

pub fn events(c: &Connection, session: i64) -> rusqlite::Result<Vec<Event>> {
    let mut s = c.prepare("SELECT id, session_id, kind, payload FROM event WHERE session_id=?1 ORDER BY id")?;
    let v = s.query_map([session], event_row)?.collect();
    v
}

pub fn event(c: &Connection, id: i64) -> rusqlite::Result<Event> {
    c.query_row("SELECT id, session_id, kind, payload FROM event WHERE id=?1", [id], event_row)
}

pub fn add_event(c: &Connection, session: i64, kind: &str, payload: &Value) -> rusqlite::Result<Event> {
    c.execute("INSERT INTO event(session_id, kind, payload) VALUES(?1, ?2, ?3)", params![session, kind, payload.to_string()])?;
    event(c, c.last_insert_rowid())
}

pub fn set_event(c: &Connection, id: i64, payload: &Value) -> rusqlite::Result<Event> {
    c.execute("UPDATE event SET payload=?1 WHERE id=?2", params![payload.to_string(), id])?;
    event(c, id)
}

/// The latest event of this kind whose payload field `key` equals `val` (e.g. a tool call by its id).
pub fn find_event(c: &Connection, session: i64, kind: &str, key: &str, val: &str) -> rusqlite::Result<Option<Event>> {
    c.query_row(
        "SELECT id, session_id, kind, payload FROM event WHERE session_id=?1 AND kind=?2 AND json_extract(payload, ?3)=?4 ORDER BY id DESC LIMIT 1",
        params![session, kind, format!("$.{key}"), val],
        event_row,
    )
    .optional()
}

pub fn last_event(c: &Connection, session: i64) -> rusqlite::Result<Option<Event>> {
    c.query_row("SELECT id, session_id, kind, payload FROM event WHERE session_id=?1 ORDER BY id DESC LIMIT 1", [session], event_row)
        .optional()
}

/// Did the agent edit, move or delete files after event `since` (the turn's user message)?
pub fn edited_since(c: &Connection, session: i64, since: i64) -> rusqlite::Result<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM event WHERE session_id=?1 AND id>?2 AND kind='tool'
           AND json_extract(payload, '$.kind') IN ('edit', 'delete', 'move'))",
        params![session, since],
        |r| r.get(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn store_round_trip() {
        let c = open(Path::new(":memory:")).unwrap();
        let w = add_workspace(&c, "Acme", "/tmp/acme").unwrap();
        let p = add_product(&c, w, "Billing", "/tmp/repo", "/tmp/acme/billing").unwrap();
        let s = add_session(&c, Some(w), Some(p), None, "Fix rounding", "fix it", "default", "").unwrap();
        let sub = add_session(&c, None, None, Some(s), "Tests", "", "default", "dispatched").unwrap();
        assert_eq!(session(&c, sub).unwrap().product_id, None);
        assert_eq!(session(&c, sub).unwrap().parent_id, Some(s));
        assert_eq!(session(&c, sub).unwrap().role, "dispatched");
        assert!(chief(&c).unwrap().is_none());
        set_session(&c, s, "status", &"running").unwrap();
        assert_eq!(session(&c, s).unwrap().status, "running");
        add_event(&c, s, "tool", &json!({"toolCallId": "t1", "title": "Read"})).unwrap();
        let e = find_event(&c, s, "tool", "toolCallId", "t1").unwrap().unwrap();
        assert_eq!(e.payload["title"], "Read");
        assert!(find_event(&c, s, "tool", "toolCallId", "nope").unwrap().is_none());
        assert_eq!(events(&c, s).unwrap().len(), 1);
        assert!(!edited_since(&c, s, 0).unwrap());
        add_event(&c, s, "tool", &json!({"toolCallId": "t2", "kind": "edit"})).unwrap();
        assert!(edited_since(&c, s, 0).unwrap());

        rename(&c, "session", s, "Fix rounding properly").unwrap();
        assert_eq!(session(&c, s).unwrap().title, "Fix rounding properly");
        let s2 = add_session(&c, Some(w), Some(p), None, "Other", "", "default", "").unwrap();
        let mut t = Todo { id: 0, workspace_id: Some(w), product_id: Some(p), title: "Call Dana".into(), note: String::new(),
            due_at: Some(100), done: false, reminded: false, updated_at: 0 };
        t.id = save_todo(&c, &t).unwrap();
        t.reminded = true;
        save_todo(&c, &t).unwrap();
        assert!(todo(&c, t.id).unwrap().reminded);
        t.due_at = Some(200); // a new due date means a new reminder
        save_todo(&c, &t).unwrap();
        assert!(!todo(&c, t.id).unwrap().reminded);
        assert_eq!(delete_product(&c, p).unwrap(), vec![s, s2]);
        assert_eq!(todo(&c, t.id).unwrap().product_id, None);
        assert_eq!(session(&c, s2).unwrap().product_id, None);
        let mut gone = delete_session(&c, s).unwrap();
        gone.sort();
        assert_eq!(gone, vec![s, sub]);
        assert!(events(&c, s).unwrap().is_empty());
        // A sub-session outside the workspace stays, without its parent.
        let outside = add_session(&c, None, None, Some(s2), "Outside", "", "default", "").unwrap();
        assert_eq!(delete_workspace(&c, w).unwrap(), vec![s2]);
        assert!(workspaces(&c).unwrap().is_empty() && todos(&c).unwrap().is_empty());
        assert_eq!(sessions(&c).unwrap().iter().map(|s| (s.id, s.parent_id)).collect::<Vec<_>>(), vec![(outside, None)]);
    }
}
