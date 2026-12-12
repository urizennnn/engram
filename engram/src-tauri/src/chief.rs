//! Chief: one pinned session that plans work and runs it through other sessions.
//! Its tools are an MCP server that Engram serves over the ACP connection itself (`type: "acp"`,
//! answered from `mcp/message` requests), and Engram, not Claude, watches the sessions it started.
use crate::{db, memory, AppState, R};
use serde_json::{json, Value};
use std::collections::HashMap;
use tauri::{AppHandle, Emitter, Manager};

/// The MCP server Chief's Claude Code gets. Its id only has to be unique on the connection.
pub fn server() -> Value {
    json!({"type": "acp", "name": "engram", "serverId": "engram-chief"})
}

/// Automatic wake-ups in a row, with no message from you, before Chief waits for you.
const MAX_AUTO: u32 = 5;
const PAUSED: &str = "Updates paused: reply to Chief to continue";
const MCP_VERSION: &str = "2026-07-28";

pub const BRIEF: &str = "<engram-chief>
You are Chief, the coordinator inside Engram. Engram is a desktop workspace where the user runs Claude Code sessions, \
organised as workspaces (one per organisation) → products (a code folder each) → sessions. \
You do not do the work yourself: you plan it, start sessions with the engram tools, keep track of them and report back.
- Call overview to see what exists before starting anything.
- Give each session a clear, self-contained first message: it knows nothing of this conversation.
- When a session you started finishes or needs the user, Engram sends you a message that starts with [Engram update]. \
Summarise it in a line or two and suggest the next step. Don't repeat the whole reply.
- You can create workspaces and move sessions between workspaces, products and Free sessions when the user asks you to organise them.
- You can't answer permission prompts. When a session needs the user, tell them to open it.
- When you mention a session, link it as [its title](engram://session/ID).
- Keep replies short.
</engram-chief>

";

/// What Chief's watcher remembers between status changes.
#[derive(Default)]
pub struct Watch {
    /// The last status reported per session, so a status is reported once.
    reported: HashMap<i64, String>,
    /// Reports waiting for Chief to be free.
    inbox: Vec<String>,
    /// Automatic wake-ups since your last message to Chief.
    auto: u32,
}

/// You wrote to Chief yourself: it may be woken again.
pub fn user_spoke(st: &AppState) {
    st.chief.lock().unwrap().auto = 0;
}

/// A status you set yourself: not worth a report.
pub fn seen(st: &AppState, id: i64, status: &str) {
    st.chief.lock().unwrap().reported.insert(id, status.to_string());
}

/// Called after every session change. Queues a report when a session Chief started stops for review, done
/// or you, and wakes Chief when it is free.
pub fn on_session(app: &AppHandle, s: &db::Session) {
    let st = app.state::<AppState>();
    match s.role.as_str() {
        "dispatched" => {
            let waiting = matches!(s.status.as_str(), "review" | "done" | "needs_you");
            let mut w = st.chief.lock().unwrap();
            if !waiting {
                w.reported.remove(&s.id);
                return;
            }
            if w.reported.get(&s.id) == Some(&s.status) {
                return;
            }
            w.reported.insert(s.id, s.status.clone());
            drop(w);
            let last = db::events(&st.db.lock().unwrap(), s.id).ok().and_then(|ev| last_reply(&ev));
            st.chief.lock().unwrap().inbox.push(report(s, last.as_deref()));
        }
        "chief" => {}
        _ => return,
    }
    wake(app);
}

fn wake(app: &AppHandle) {
    let h = app.clone();
    tauri::async_runtime::spawn(async move {
        let st = h.state::<AppState>();
        let Ok(Some(chief)) = db::chief(&st.db.lock().unwrap()) else { return };
        if chief.status == "running" || chief.status == "needs_you" {
            return; // Reports wait until Chief's turn ends.
        }
        let text = {
            let mut w = st.chief.lock().unwrap();
            if w.inbox.is_empty() {
                return;
            }
            if w.auto >= MAX_AUTO {
                drop(w);
                if chief.activity != PAUSED {
                    let _ = db::set_session(&st.db.lock().unwrap(), chief.id, "activity", &PAUSED);
                    crate::emit_session(&h, chief.id);
                }
                return;
            }
            w.auto += 1;
            std::mem::take(&mut w.inbox).join("\n\n")
        };
        if crate::start_turn(&h, chief.id, text.clone(), true).is_err() {
            // Another wake got there first: keep the reports for the next one.
            st.chief.lock().unwrap().inbox.insert(0, text);
        }
    });
}

/// The text of the last reply in a session, if any.
fn last_reply(events: &[db::Event]) -> Option<String> {
    events.iter().rev().find(|e| e.kind == "agent").and_then(|e| e.payload["text"].as_str()).map(str::to_string)
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    format!("{}…", text.chars().take(max).collect::<String>().trim_end())
}

fn status_words(status: &str) -> &'static str {
    match status {
        "todo" => "to do",
        "running" => "running",
        "needs_you" => "waiting for the user",
        "review" => "ready for review",
        _ => "done",
    }
}

fn report(s: &db::Session, last: Option<&str>) -> String {
    let mut t = format!("[Engram update] Session #{} “{}” is now {}.", s.id, s.title, status_words(&s.status));
    if s.status == "needs_you" && !s.activity.is_empty() {
        t += &format!(" It asks: {}.", s.activity);
    }
    if let Some(last) = last {
        t += &format!("\nIts last reply:\n{}", cut(last, 1500));
    }
    t
}

// ---- The engram MCP server ----

fn tools() -> Value {
    let id = |what: &str| json!({"type": "integer", "description": what});
    json!([
        {"name": "overview", "description": "Every workspace, product and session in Engram, with ids, status and what each session is doing.",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "start_session", "description": "Create a session and start it with a first message. Give a product_id to work in that product's folder, only a workspace_id for a session in that workspace with no folder yet, or neither for a free session. It appears on the user's board.",
         "inputSchema": {"type": "object", "required": ["prompt"], "properties": {
            "prompt": {"type": "string", "description": "The first message: a complete, self-contained task."},
            "workspace_id": id("Workspace to put it in, when there is no product."),
            "product_id": id("Product whose folder it works in."),
            "title": {"type": "string", "description": "Short title. Defaults to the first line of the prompt."},
            "mode": {"type": "string", "enum": ["default", "acceptEdits", "plan"], "description": "default asks the user before changes (the default), acceptEdits edits files without asking, plan only plans."}}}},
        {"name": "message_session", "description": "Send a follow-up message to a session that is not working right now.",
         "inputSchema": {"type": "object", "required": ["session_id", "text"], "properties": {"session_id": id("The session."), "text": {"type": "string"}}}},
        {"name": "read_session", "description": "A session's status, its last reply and the files it changed.",
         "inputSchema": {"type": "object", "required": ["session_id"], "properties": {"session_id": id("The session.")}}},
        {"name": "stop_session", "description": "Stop a running session's current turn.",
         "inputSchema": {"type": "object", "required": ["session_id"], "properties": {"session_id": id("The session.")}}},
        {"name": "create_workspace", "description": "Create a workspace: a group of products and sessions with its own memory. Returns its id.",
         "inputSchema": {"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}}}},
        {"name": "move_session", "description": "Move a session that is not working right now. Give a product_id to put it in that product (it then works in the product's folder), only a workspace_id for that workspace with no folder, or neither for Free sessions. Claude carries on there with the conversation so far.",
         "inputSchema": {"type": "object", "required": ["session_id"], "properties": {"session_id": id("The session."), "workspace_id": id("Workspace to move it to, when there is no product."), "product_id": id("Product to move it into.")}}},
        {"name": "read_memory", "description": "The memory notes of a workspace, and of one of its products when product_id is given.",
         "inputSchema": {"type": "object", "required": ["workspace_id"], "properties": {"workspace_id": id("The workspace."), "product_id": id("A product in it.")}}}
    ])
}

/// Answer one `mcp/message` request from Chief's agent: the response carrier, `{result}` or `{error}`.
pub async fn mcp(app: &AppHandle, params: &Value) -> Value {
    let meta = json!({"io.modelcontextprotocol/serverInfo": {"name": "engram", "version": env!("CARGO_PKG_VERSION")}});
    let result = match params["method"].as_str().unwrap_or("") {
        "server/discover" => json!({"supportedVersions": [MCP_VERSION], "capabilities": {"tools": {}},
            "instructions": "Engram's own tools: see and run the user's Claude Code sessions."}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let p = &params["params"];
            let out = call(app, p["name"].as_str().unwrap_or(""), &p["arguments"]).await;
            let (text, is_error) = match out {
                Ok(t) => (t, false),
                Err(e) => (e, true),
            };
            json!({"content": [{"type": "text", "text": text}], "isError": is_error})
        }
        "ping" => json!({}),
        m => return json!({"error": {"code": -32601, "message": format!("Method not found: {m}")}}),
    };
    let mut result = result;
    result["resultType"] = json!("complete");
    result["_meta"] = meta;
    json!({"result": result})
}

fn arg_id(a: &Value, key: &str) -> R<Option<i64>> {
    match &a[key] {
        Value::Null => Ok(None),
        v => v.as_i64().map(Some).ok_or(format!("{key} must be a number")),
    }
}

/// A session Chief may act on: any session but Chief itself.
fn target(st: &AppState, a: &Value) -> R<db::Session> {
    let id = arg_id(a, "session_id")?.ok_or("session_id is required")?;
    let s = db::session(&st.db.lock().unwrap(), id).map_err(|_| format!("There is no session #{id}"))?;
    if s.role == "chief" {
        return Err("That is your own session".into());
    }
    Ok(s)
}

async fn call(app: &AppHandle, name: &str, a: &Value) -> R<String> {
    let st = app.state::<AppState>();
    match name {
        "overview" => overview(&st),
        "start_session" => {
            let prompt = a["prompt"].as_str().unwrap_or("").trim().to_string();
            if prompt.is_empty() {
                return Err("prompt is required".into());
            }
            let mode = a["mode"].as_str().unwrap_or("default");
            // Trusted mode stays the user's choice.
            if !["default", "acceptEdits", "plan"].contains(&mode) {
                return Err("mode must be default, acceptEdits or plan".into());
            }
            let (ws, product) = (arg_id(a, "workspace_id")?, arg_id(a, "product_id")?);
            let title = a["title"].as_str().unwrap_or("").to_string();
            let s = crate::new_session(app, ws, product, None, title, prompt, true, Some(mode), "dispatched").await?;
            Ok(format!("Started session #{} “{}”. Engram will tell you when it finishes or needs the user.", s.id, s.title))
        }
        "message_session" => {
            let s = target(&st, a)?;
            let text = a["text"].as_str().unwrap_or("").to_string();
            crate::start_turn(app, s.id, text, false)?;
            Ok(format!("Sent to #{} “{}”.", s.id, s.title))
        }
        "read_session" => {
            let s = target(&st, a)?;
            let events = db::events(&st.db.lock().unwrap(), s.id).map_err(|e| e.to_string())?;
            let mut files: Vec<&str> = events.iter().filter(|e| e.kind == "tool")
                .flat_map(|e| e.payload["diffs"].as_array().into_iter().flatten().filter_map(|d| d["path"].as_str()))
                .collect();
            files.sort();
            files.dedup();
            let mut t = format!("#{} “{}”: {}.", s.id, s.title, status_words(&s.status));
            if !s.activity.is_empty() {
                t += &format!(" {}.", s.activity);
            }
            t += &format!("\nFiles changed: {}", if files.is_empty() { "none".to_string() } else { files.join(", ") });
            t += &format!("\nLast reply:\n{}", last_reply(&events).map_or("(none yet)".into(), |r| cut(&r, 4000)));
            Ok(t)
        }
        "stop_session" => {
            let s = target(&st, a)?;
            crate::cancel(app.clone(), s.id).await?;
            Ok(format!("Stopped #{} “{}”.", s.id, s.title))
        }
        "create_workspace" => {
            let w = crate::add_workspace(&st, a["name"].as_str().unwrap_or(""))?;
            let _ = app.emit("changed", ());
            Ok(format!("Created workspace #{} “{}”.", w.id, w.name))
        }
        "move_session" => {
            let s = target(&st, a)?;
            crate::move_to(app, s.id, arg_id(a, "workspace_id")?, arg_id(a, "product_id")?).await?;
            Ok(format!("Moved #{} “{}”.", s.id, s.title))
        }
        "read_memory" => {
            let w = arg_id(a, "workspace_id")?.ok_or("workspace_id is required")?;
            let (wd, pd) = crate::memory_dirs(&st, w, arg_id(a, "product_id")?)?;
            let notes = memory::notes(&wd, &pd);
            if notes.is_empty() {
                return Ok("No memory notes yet.".into());
            }
            Ok(notes.iter().map(|n| format!("## {} ({})\n{}", n.name, n.scope, n.content)).collect::<Vec<_>>().join("\n\n"))
        }
        _ => Err(format!("Unknown tool {name}")),
    }
}

fn overview(st: &AppState) -> R<String> {
    let c = st.db.lock().unwrap();
    let e = |x: rusqlite::Error| x.to_string();
    let (wss, products, sessions) = (db::workspaces(&c).map_err(e)?, db::products(&c).map_err(e)?, db::sessions(&c).map_err(e)?);
    let sessions: Vec<_> = sessions.into_iter().filter(|s| s.role != "chief").collect();
    let line = |s: &db::Session| {
        let by = if s.role == "dispatched" { ", started by you" } else { "" };
        let doing = if s.activity.is_empty() { String::new() } else { format!(" — {}", s.activity) };
        format!("    - #{} “{}” [{}{by}]{doing}\n", s.id, s.title, status_words(&s.status))
    };
    // Done sessions are history: only the latest few of each place are listed.
    let list = |of: &dyn Fn(&db::Session) -> bool| {
        let mut t = String::new();
        let mut done = 0;
        for s in sessions.iter().filter(|s| of(s)) {
            if s.status == "done" {
                done += 1;
                if done > 5 {
                    continue;
                }
            }
            t += &line(s);
        }
        if done > 5 {
            t += &format!("    - and {} older done sessions\n", done - 5);
        }
        if t.is_empty() { "    (no sessions)\n".into() } else { t }
    };
    let mut t = String::new();
    for w in &wss {
        t += &format!("Workspace #{} {}\n", w.id, w.name);
        for p in products.iter().filter(|p| p.workspace_id == w.id) {
            t += &format!("  Product #{} {} ({})\n{}", p.id, p.name, p.repo_path, list(&|s| s.product_id == Some(p.id)));
        }
        t += &format!("  No folder yet\n{}", list(&|s| s.workspace_id == Some(w.id) && s.product_id.is_none()));
    }
    t += &format!("Free sessions (no workspace)\n{}", list(&|s| s.workspace_id.is_none()));
    if wss.is_empty() {
        t += "There are no workspaces yet: the user creates them in Engram with +.\n";
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(status: &str, activity: &str) -> db::Session {
        db::Session { id: 7, workspace_id: None, product_id: None, parent_id: None, title: "Fix rounding".into(), status: status.into(),
            mode: "default".into(), acp_session_id: None, draft: String::new(), activity: activity.into(), updated_at: 0, role: "dispatched".into() }
    }

    #[test]
    fn reports_say_what_happened() {
        let r = report(&session("review", ""), Some(&"x".repeat(2000)));
        assert!(r.starts_with("[Engram update] Session #7 “Fix rounding” is now ready for review."), "{r}");
        assert!(r.ends_with('…') && r.chars().count() < 1700);
        assert!(report(&session("needs_you", "Run tests"), None).contains("It asks: Run tests."));
    }

    #[test]
    fn lists_tools() {
        let names: Vec<String> = tools().as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().into()).collect();
        assert_eq!(names, ["overview", "start_session", "message_session", "read_session", "stop_session", "create_workspace", "move_session", "read_memory"]);
        let modes = &tools()[1]["inputSchema"]["properties"]["mode"]["enum"];
        assert!(!modes.as_array().unwrap().contains(&json!("auto")), "Chief must not start Trusted sessions");
    }
}
