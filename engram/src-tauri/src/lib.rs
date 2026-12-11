mod acp;
mod browser;
mod chief;
mod db;
mod dictation;
mod memory;
mod notify;
mod settings;

use acp::{Agent, Incoming};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};

/// The ACP adapter for Claude Code. It uses the user's existing Claude Code login.
// Pinned and offline-first so npx reuses its cached copy instead of asking the registry on every start.
// shortcut: version bumped by hand, until Engram bundles the adapter.
const AGENT_CMD: &str = "npx -y --prefer-offline @agentclientprotocol/claude-agent-acp@0.117.0";
/// Session modes offered by the Claude adapter that Engram exposes (bypassPermissions is left out on purpose).
const MODES: [&str; 4] = ["default", "acceptEdits", "plan", "auto"];

struct AppState {
    db: Mutex<rusqlite::Connection>,
    agents: tokio::sync::Mutex<HashMap<i64, Arc<Agent>>>,
    /// Permission requests waiting for the user: event id → (session id, JSON-RPC id to answer).
    perms: Mutex<HashMap<i64, (i64, Value)>>,
    root: PathBuf,
    chief: Mutex<chief::Watch>,
    dictation: dictation::Dictation,
    browser: browser::Browser,
}

type R<T> = Result<T, String>;
fn e<E: ToString>(x: E) -> String {
    x.to_string()
}

pub use notify::test as notify_test;

pub fn serve_memory(ws_dir: &str, product_dir: &str) {
    memory::serve(ws_dir, product_dir)
}

fn emit_session(app: &AppHandle, sid: i64) {
    let st = app.state::<AppState>();
    let s = db::session(&st.db.lock().unwrap(), sid);
    if let Ok(s) = s {
        let _ = app.emit("session", &s);
        chief::on_session(app, &s);
    }
}

fn slug(name: &str) -> String {
    let s: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() { "untitled".into() } else { s }
}

/// A new folder under `parent` named after `name`, never reusing an existing one.
fn new_dir(parent: &Path, name: &str) -> R<String> {
    let base = slug(name);
    let mut dir = parent.join(&base);
    let mut n = 2;
    while dir.exists() {
        dir = parent.join(format!("{base}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(memory::memory_dir(dir.to_str().ok_or("bad path")?)).map_err(e)?;
    Ok(dir.to_string_lossy().into())
}

#[derive(Serialize)]
struct All {
    workspaces: Vec<db::Workspace>,
    products: Vec<db::Product>,
    sessions: Vec<db::Session>,
    todos: Vec<db::Todo>,
}

#[tauri::command]
fn list_all(st: tauri::State<AppState>) -> R<All> {
    let c = st.db.lock().unwrap();
    Ok(All { workspaces: db::workspaces(&c).map_err(e)?, products: db::products(&c).map_err(e)?, sessions: db::sessions(&c).map_err(e)?, todos: db::todos(&c).map_err(e)? })
}

#[tauri::command]
fn create_workspace(st: tauri::State<AppState>, name: String) -> R<db::Workspace> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the workspace a name".into());
    }
    let dir = new_dir(&st.root, name)?;
    let c = st.db.lock().unwrap();
    let id = db::add_workspace(&c, name, &dir).map_err(e)?;
    db::workspace(&c, id).map_err(e)
}

#[tauri::command]
fn create_product(st: tauri::State<AppState>, workspace_id: i64, name: String, repo_path: String) -> R<db::Product> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the product a name".into());
    }
    let repo = Path::new(repo_path.trim());
    if !repo.is_absolute() || !repo.is_dir() {
        return Err("Pick the product's folder on this computer".into());
    }
    let c = st.db.lock().unwrap();
    let ws = db::workspace(&c, workspace_id).map_err(e)?;
    let dir = new_dir(Path::new(&ws.dir), name)?;
    let id = db::add_product(&c, workspace_id, name, &repo.to_string_lossy(), &dir).map_err(e)?;
    db::product(&c, id).map_err(e)
}

#[tauri::command]
async fn create_session(app: AppHandle, workspace_id: Option<i64>, product_id: Option<i64>, parent_id: Option<i64>, title: String, prompt: String, start: bool) -> R<db::Session> {
    new_session(&app, workspace_id, product_id, parent_id, title, prompt, start, None, "").await
}

/// Create a session. `mode` overrides the usual one (the parent's, or Ask before changes); `role` marks Chief's sessions.
#[allow(clippy::too_many_arguments)]
async fn new_session(app: &AppHandle, workspace_id: Option<i64>, product_id: Option<i64>, parent_id: Option<i64>, title: String, prompt: String, start: bool, mode: Option<&str>, role: &str) -> R<db::Session> {
    let prompt = prompt.trim().to_string();
    let mut title = title.trim().to_string();
    if title.is_empty() {
        title = title_from(&prompt);
    }
    if title.is_empty() {
        return Err("Give the session a title or a first message".into());
    }
    let sid = {
        let st = app.state::<AppState>();
        let c = st.db.lock().unwrap();
        // A sub-session lives where its parent lives and starts in its parent's mode.
        let (workspace_id, product_id, inherited) = match parent_id {
            Some(p) => {
                let parent = db::session(&c, p).map_err(e)?;
                (parent.workspace_id, parent.product_id, parent.mode)
            }
            // A product decides the workspace; with neither, it is a free session.
            None => match product_id {
                Some(id) => (Some(db::product(&c, id).map_err(e)?.workspace_id), product_id, "default".to_string()),
                None => (workspace_id, None, "default".to_string()),
            },
        };
        if let Some(w) = workspace_id {
            db::workspace(&c, w).map_err(|_| format!("There is no workspace #{w}"))?;
        }
        db::add_session(&c, workspace_id, product_id, parent_id, &title, &prompt, mode.unwrap_or(&inherited), role).map_err(e)?
    };
    if start && !prompt.is_empty() {
        start_turn(app, sid, prompt, false)?;
    }
    let st = app.state::<AppState>();
    let s = db::session(&st.db.lock().unwrap(), sid).map_err(e)?;
    let _ = app.emit("session", &s);
    Ok(s)
}

/// A session title from its first message: the first line, cut at a word near 60 characters.
fn title_from(prompt: &str) -> String {
    let line = prompt.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    if line.chars().count() <= 60 {
        return line.to_string();
    }
    let cut: String = line.chars().take(60).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{}…", cut.trim_end_matches([',', '.', ':', ';', ' ']))
}

#[tauri::command]
fn get_events(st: tauri::State<AppState>, session_id: i64) -> R<Vec<db::Event>> {
    db::events(&st.db.lock().unwrap(), session_id).map_err(e)
}

#[tauri::command]
fn set_status(app: AppHandle, session_id: i64, status: String) -> R<()> {
    if !db::STATUSES.contains(&status.as_str()) {
        return Err(format!("unknown status {status}"));
    }
    let st = app.state::<AppState>();
    db::set_session(&st.db.lock().unwrap(), session_id, "status", &status).map_err(e)?;
    chief::seen(&st, session_id, &status); // You did this yourself, so Chief isn't told.
    emit_session(&app, session_id);
    Ok(())
}

#[tauri::command]
async fn set_mode(app: AppHandle, session_id: i64, mode: String) -> R<()> {
    if !MODES.contains(&mode.as_str()) {
        return Err(format!("unknown mode {mode}"));
    }
    let st = app.state::<AppState>();
    if let Some(a) = st.agents.lock().await.get(&session_id).cloned() {
        a.request("session/set_mode", json!({"sessionId": a.session_id(), "modeId": mode})).await?;
    }
    db::set_session(&st.db.lock().unwrap(), session_id, "mode", &mode).map_err(e)?;
    emit_session(&app, session_id);
    Ok(())
}

/// Start (or reuse) the agent process for a session and open its ACP session.
async fn ensure_agent(app: &AppHandle, sid: i64) -> R<Arc<Agent>> {
    let st = app.state::<AppState>();
    let mut agents = st.agents.lock().await;
    if let Some(a) = agents.get(&sid) {
        return Ok(a.clone());
    }
    let (s, p, w) = {
        let c = st.db.lock().unwrap();
        let s = db::session(&c, sid).map_err(e)?;
        let p = s.product_id.map(|id| db::product(&c, id)).transpose().map_err(e)?;
        let w = s.workspace_id.map(|id| db::workspace(&c, id)).transpose().map_err(e)?;
        (s, p, w)
    };
    // Without a product, Claude works in a scratch folder of its own until the session is moved.
    let (cwd, product_dir) = match &p {
        Some(p) => (p.repo_path.clone(), p.dir.clone()),
        None => {
            let base = w.as_ref().map_or(st.root.clone(), |w| PathBuf::from(&w.dir));
            let d = if s.role == "chief" { st.root.join("chief") } else { base.join("sessions").join(sid.to_string()) };
            std::fs::create_dir_all(&d).map_err(e)?;
            (d.to_string_lossy().into_owned(), String::new())
        }
    };
    let h = app.clone();
    let agent = Agent::spawn(AGENT_CMD, move |m| on_agent_msg(&h, sid, m)).await.map_err(|err| format!("Could not start Claude Code: {err}"))?;
    agent
        .request("initialize", json!({"protocolVersion": 1, "clientCapabilities": {"mcpCapabilities": {"acp": true}}, "clientInfo": {"name": "engram", "version": env!("CARGO_PKG_VERSION")}}))
        .await?;
    let exe = std::env::current_exe().map_err(e)?;
    // Your connectors, plus the memory server when there is a workspace (free sessions have none).
    let mut servers = settings::mcp_servers(&settings::load(&st.root), settings::secret);
    if let Some(w) = &w {
        servers.push(json!({"name": "memory", "command": exe, "args": ["mcp-memory", w.dir, product_dir], "env": []}));
    }
    if s.role == "chief" {
        servers.push(chief::server());
    }
    let mcp = Value::Array(servers);
    let mut acp_id = None;
    if let Some(old) = &s.acp_session_id {
        let resumed = agent.request("session/resume", json!({"sessionId": old, "cwd": cwd, "mcpServers": mcp})).await;
        if resumed.is_ok() {
            acp_id = Some(old.clone());
        }
    }
    let acp_id = match acp_id {
        Some(id) => id,
        None => {
            let r = agent.request("session/new", json!({"cwd": cwd, "mcpServers": mcp})).await?;
            r["sessionId"].as_str().ok_or("Claude Code gave no session id")?.to_string()
        }
    };
    *agent.acp_id.lock().unwrap() = acp_id.clone();
    // Always set the mode: the adapter otherwise starts in the user's own Claude Code default, which may not ask first.
    agent.request("session/set_mode", json!({"sessionId": acp_id, "modeId": s.mode})).await?;
    db::set_session(&st.db.lock().unwrap(), sid, "acp_session_id", &acp_id).map_err(e)?;
    agents.insert(sid, agent.clone());
    Ok(agent)
}

/// Mark a session as stopped with an error shown in its conversation.
fn fail(app: &AppHandle, sid: i64, msg: &str) {
    let st = app.state::<AppState>();
    let c = st.db.lock().unwrap();
    if let Ok(ev) = db::add_event(&c, sid, "error", &json!({"text": msg})) {
        let _ = app.emit("event", ev);
    }
    let _ = db::set_session(&c, sid, "status", &"review");
    let _ = db::set_session(&c, sid, "activity", &"Stopped with an error");
    drop(c);
    emit_session(app, sid);
}

/// Your message to a session from its message box.
#[tauri::command]
async fn send_prompt(app: AppHandle, session_id: i64, text: String) -> R<()> {
    let st = app.state::<AppState>();
    if db::session(&st.db.lock().unwrap(), session_id).is_ok_and(|s| s.role == "chief") {
        chief::user_spoke(&st);
    }
    start_turn(&app, session_id, text, false)
}

/// Start a turn: store the message and run it in the background. `auto` marks Engram's own updates to Chief.
fn start_turn(app: &AppHandle, sid: i64, text: String, auto: bool) -> R<()> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("Write a message first".into());
    }
    let st = app.state::<AppState>();
    let (context, user_event) = {
        let c = st.db.lock().unwrap();
        let s = db::session(&c, sid).map_err(e)?;
        if s.status == "running" || s.status == "needs_you" {
            return Err("This session is still working. Stop it or wait for it to finish.".into());
        }
        // Context goes in front of the first prompt, and again after a move (a fresh Claude session).
        let events = db::events(&c, sid).map_err(e)?;
        let moved = events.iter().rposition(|ev| ev.kind == "moved");
        let first = !events[moved.map_or(0, |i| i + 1)..].iter().any(|ev| ev.kind == "user");
        let context = if first {
            let p = s.product_id.map(|id| db::product(&c, id)).transpose().map_err(e)?;
            let w = s.workspace_id.map(|id| db::workspace(&c, id)).transpose().map_err(e)?;
            let parent = s.parent_id.and_then(|id| db::session(&c, id).ok()).map(|p| p.title);
            let pd = p.as_ref().map_or("", |p| p.dir.as_str());
            let brief = if s.role == "chief" { chief::BRIEF } else { "" };
            let mut ctx = match &w {
                Some(w) => memory::context_block(&w.name, p.as_ref().map(|p| p.name.as_str()), parent.as_deref(), &w.dir, pd),
                None => parent.map(|t| format!("This is a sub-session of the session \"{t}\". Stay within the task below.\n\n")).unwrap_or_default(),
            };
            if moved.is_some() {
                ctx = format!("{}{}", ctx, transcript(&events));
            }
            format!("{}{brief}{ctx}", settings::about_you(&settings::load(&st.root)))
        } else {
            String::new()
        };
        let payload = if auto { json!({"text": text, "auto": true}) } else { json!({"text": text}) };
        let ev = db::add_event(&c, sid, "user", &payload).map_err(e)?;
        db::set_session(&c, sid, "status", &"running").map_err(e)?;
        db::set_session(&c, sid, "activity", &"Starting Claude Code…").map_err(e)?;
        db::set_session(&c, sid, "draft", &"").map_err(e)?;
        (context, ev)
    };
    let _ = app.emit("event", &user_event);
    emit_session(app, sid);

    // Starting Claude Code can take seconds, so the reply goes back now and the turn runs in the background.
    let h = app.clone();
    tauri::async_runtime::spawn(async move {
        let agent = match ensure_agent(&h, sid).await {
            Ok(a) => a,
            Err(err) => return fail(&h, sid, &err),
        };
        let _ = db::set_session(&h.state::<AppState>().db.lock().unwrap(), sid, "activity", &"Thinking…");
        emit_session(&h, sid);
        let prompt = json!([{"type": "text", "text": format!("{context}{text}")}]);
        let r = agent.request("session/prompt", json!({"sessionId": agent.session_id(), "prompt": prompt})).await;
        match r {
            Ok(_) => {
                let st = h.state::<AppState>();
                let c = st.db.lock().unwrap();
                // A turn that changed files waits for review; anything else is done.
                let edited = db::edited_since(&c, sid, user_event.id).unwrap_or(false);
                let _ = db::set_session(&c, sid, "status", &if edited { "review" } else { "done" });
                let _ = db::set_session(&c, sid, "activity", &"");
                drop(c);
                emit_session(&h, sid);
            }
            Err(err) => fail(&h, sid, &err),
        }
    });
    Ok(())
}

/// The conversation so far as plain text, newest kept when it is long.
fn transcript(events: &[db::Event]) -> String {
    let mut t = String::new();
    for ev in events {
        let who = match ev.kind.as_str() {
            "user" => "User",
            "agent" => "You",
            _ => continue,
        };
        t += &format!("{who}: {}\n\n", ev.payload["text"].as_str().unwrap_or(""));
    }
    const MAX: usize = 12000;
    if t.len() > MAX {
        let mut cut = t.len() - MAX;
        while !t.is_char_boundary(cut) {
            cut += 1;
        }
        t = format!("(earlier messages left out)\n{}", &t[cut..]);
    }
    format!("<engram-earlier-conversation>\nThis session was just moved into the product folder above. Here is the conversation so far; files from the scratch folder were not moved.\n\n{t}</engram-earlier-conversation>\n\n")
}

/// Put a folderless session into a product. Claude restarts there with the conversation so far.
#[tauri::command]
async fn move_session(app: AppHandle, session_id: i64, product_id: i64) -> R<()> {
    let st = app.state::<AppState>();
    {
        let c = st.db.lock().unwrap();
        let s = db::session(&c, session_id).map_err(e)?;
        let p = db::product(&c, product_id).map_err(e)?;
        if s.workspace_id.is_some_and(|w| w != p.workspace_id) {
            return Err("That product is in another workspace".into());
        }
        if s.status == "running" || s.status == "needs_you" {
            return Err("Stop the session before moving it".into());
        }
    }
    // shortcut: the old agent's exit is reported after this; a new agent started within those few ms could be dropped from the map. Track agent generations if that ever shows up.
    st.agents.lock().await.remove(&session_id);
    let c = st.db.lock().unwrap();
    let p = db::product(&c, product_id).map_err(e)?;
    db::set_session(&c, session_id, "product_id", &product_id).map_err(e)?;
    db::set_session(&c, session_id, "workspace_id", &p.workspace_id).map_err(e)?;
    db::set_session(&c, session_id, "acp_session_id", &None::<String>).map_err(e)?;
    let ev = db::add_event(&c, session_id, "moved", &json!({"product": p.name, "path": p.repo_path})).map_err(e)?;
    drop(c);
    let _ = app.emit("event", ev);
    emit_session(&app, session_id);
    Ok(())
}

/// Create (id 0) or update a to-do. Where it lives is set when it is created.
#[tauri::command]
fn save_todo(st: tauri::State<AppState>, todo: db::Todo) -> R<db::Todo> {
    let mut t = todo;
    t.title = t.title.trim().to_string();
    if t.title.is_empty() {
        return Err("Give the to-do a title".into());
    }
    let c = st.db.lock().unwrap();
    if t.id == 0 {
        if let Some(p) = t.product_id {
            t.workspace_id = Some(db::product(&c, p).map_err(e)?.workspace_id);
        } else if let Some(w) = t.workspace_id {
            db::workspace(&c, w).map_err(e)?;
        }
    }
    let id = db::save_todo(&c, &t).map_err(e)?;
    db::todo(&c, id).map_err(e)
}

#[tauri::command]
fn delete_todo(st: tauri::State<AppState>, id: i64) -> R<()> {
    db::delete_todo(&st.db.lock().unwrap(), id).map_err(e)
}

#[tauri::command]
fn dictation_start(st: tauri::State<AppState>) -> R<()> {
    st.dictation.start(&st.root)
}

#[tauri::command]
fn dictation_cancel(st: tauri::State<AppState>) {
    st.dictation.cancel()
}

/// Stop recording and return what was said.
#[tauri::command]
async fn dictation_stop(app: AppHandle) -> R<String> {
    let audio = app.state::<AppState>().dictation.stop()?;
    let h = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let st = h.state::<AppState>();
        st.dictation.transcribe(&st.root, &audio)
    })
    .await
    .map_err(e)?
}

#[derive(Serialize)]
struct SpeechModel {
    installed: bool,
    bytes: u64,
}

#[tauri::command]
fn speech_model(st: tauri::State<AppState>) -> SpeechModel {
    SpeechModel { installed: dictation::model_path(&st.root).exists(), bytes: dictation::MODEL_BYTES }
}

/// Download the Whisper model, reporting "model-progress" events, and check it before putting it in place.
#[tauri::command]
async fn download_model(app: AppHandle) -> R<()> {
    let path = dictation::model_path(&app.state::<AppState>().root);
    std::fs::create_dir_all(path.parent().unwrap()).map_err(e)?;
    let part = path.with_extension("part");
    // shortcut: uses the system's curl and shasum (macOS, Linux); switch to an HTTP crate for Windows.
    let mut child = tokio::process::Command::new("curl")
        .args(["-fsSL", "--retry", "2", "-o"]).arg(&part).arg(dictation::MODEL_URL)
        .kill_on_drop(true).spawn().map_err(|err| format!("Could not start the download: {err}"))?;
    let status = loop {
        if let Some(s) = child.try_wait().map_err(e)? {
            break s;
        }
        let bytes = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let _ = app.emit("model-progress", json!({"bytes": bytes, "total": dictation::MODEL_BYTES}));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    };
    let fail = |msg: &str| {
        let _ = std::fs::remove_file(&part);
        Err(msg.to_string())
    };
    if !status.success() {
        return fail("The download failed. Check your connection and try again.");
    }
    let sum = tokio::process::Command::new("shasum").args(["-a", "256"]).arg(&part).output().await.map_err(e)?;
    if !String::from_utf8_lossy(&sum.stdout).starts_with(dictation::MODEL_SHA256) {
        return fail("The downloaded model didn’t match the expected file, so it was discarded.");
    }
    std::fs::rename(&part, &path).map_err(e)
}

// ---- Viewer pane: the browser and files ----
// Async on purpose: sync commands run on the main thread, and webview calls wait for it.

#[tauri::command]
async fn browser_open(app: AppHandle, url: String, x: f64, y: f64, w: f64, h: f64, vh: f64) -> R<()> {
    app.state::<AppState>().browser.open(&app, &url, x, y, w, h, vh)
}

#[tauri::command]
async fn browser_place(app: AppHandle, x: f64, y: f64, w: f64, h: f64, vh: f64) -> R<()> {
    app.state::<AppState>().browser.place(&app, x, y, w, h, vh)
}

/// Hide the browser (`visible` false) while something covers the pane, or show it again.
#[tauri::command]
async fn browser_visible(st: tauri::State<'_, AppState>, visible: bool) -> R<()> {
    if visible { st.browser.show() } else { st.browser.hide() }
    Ok(())
}

#[tauri::command]
async fn browser_go(st: tauri::State<'_, AppState>, action: String) -> R<()> {
    st.browser.go(&action)
}

/// How to show a file in the viewer.
#[tauri::command]
fn view_file(st: tauri::State<AppState>, path: String) -> R<browser::FileView> {
    browser::view(&st.browser, Path::new(&path))
}

/// A Word document's bytes, for the viewer to convert.
#[tauri::command]
fn read_docx(path: String) -> R<tauri::ipc::Response> {
    let p = Path::new(&path);
    if !p.is_absolute() || p.extension().is_none_or(|x| !x.eq_ignore_ascii_case("docx")) {
        return Err("Not a Word document".into());
    }
    if std::fs::metadata(p).map_err(e)?.len() > 50_000_000 {
        return Err("That document is too large to show here".into());
    }
    Ok(tauri::ipc::Response::new(std::fs::read(p).map_err(e)?))
}

#[tauri::command]
fn open_with_default_app(app: AppHandle, path: String) -> R<()> {
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_path(path, None::<&str>).map_err(e)
}

/// Chief's session, created the first time it is asked for.
#[tauri::command]
fn chief_session(st: tauri::State<AppState>) -> R<db::Session> {
    let c = st.db.lock().unwrap();
    if let Some(s) = db::chief(&c).map_err(e)? {
        return Ok(s);
    }
    let id = db::add_session(&c, None, None, None, "Chief", "", "default", "chief").map_err(e)?;
    db::session(&c, id).map_err(e)
}

#[tauri::command]
fn get_settings(st: tauri::State<AppState>) -> settings::Settings {
    settings::load(&st.root)
}

/// Saves your settings. Connectors apply to sessions that start Claude Code from now on.
#[tauri::command]
fn save_settings(st: tauri::State<AppState>, settings: settings::Settings) -> R<settings::Settings> {
    settings::save(&st.root, settings)
}

/// Saves a connector's token (or environment lines) in the keychain, or removes it when `secret` is null.
#[tauri::command]
fn set_connector_secret(id: String, secret: Option<String>) -> R<()> {
    settings::set_secret(&id, secret.as_deref())
}

/// A macOS banner. False when this build can't show one, so the app uses the plugin instead.
/// `key` is "session-ID" or "todo-ID": one banner per thing, so a reminder replaces the last.
#[tauri::command]
fn notify(key: String, title: String, body: String) -> bool {
    notify::show(&key, &title, &body)
}

#[tauri::command]
fn rename(app: AppHandle, kind: String, id: i64, name: String) -> R<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err("The name can’t be empty".into());
    }
    let table = match kind.as_str() {
        "workspace" => "workspace",
        "product" => "product",
        "session" => "session",
        _ => return Err(format!("can’t rename a {kind}")),
    };
    db::rename(&app.state::<AppState>().db.lock().unwrap(), table, id, name).map_err(e)?;
    if table == "session" {
        emit_session(&app, id);
    }
    Ok(())
}

/// Delete a workspace, product or session. Their agents stop; folders and memory notes on disk are kept.
#[tauri::command]
async fn delete(app: AppHandle, kind: String, id: i64) -> R<()> {
    let st = app.state::<AppState>();
    let affected = {
        let c = st.db.lock().unwrap();
        match kind.as_str() {
            "workspace" => db::delete_workspace(&c, id),
            "product" => db::delete_product(&c, id),
            "session" => db::delete_session(&c, id),
            _ => return Err(format!("can’t delete a {kind}")),
        }
        .map_err(e)?
    };
    // Deleted sessions lose their agent; sessions moved out of a deleted product restart elsewhere next time.
    let mut agents = st.agents.lock().await;
    for sid in &affected {
        agents.remove(sid);
    }
    st.perms.lock().unwrap().retain(|_, (s, _)| !affected.contains(s));
    Ok(())
}

/// Memory notes for the memory editor: the workspace's, plus the product's when one is given.
#[tauri::command]
fn memory_notes(st: tauri::State<AppState>, workspace_id: i64, product_id: Option<i64>) -> R<Vec<memory::Note>> {
    let (w, p) = memory_dirs(&st, workspace_id, product_id)?;
    Ok(memory::notes(&w, &p))
}

/// Save or delete a note from the memory editor. Same name rules as the agents' memory tool.
#[tauri::command]
fn memory_change(st: tauri::State<AppState>, workspace_id: i64, product_id: Option<i64>, scope: String, name: String, content: Option<String>) -> R<String> {
    let (w, p) = memory_dirs(&st, workspace_id, product_id)?;
    match content {
        Some(content) => memory::call(&w, &p, "memory_write", &json!({"scope": scope, "name": name, "content": content})),
        None => memory::call(&w, &p, "memory_delete", &json!({"scope": scope, "name": name})),
    }
}

fn memory_dirs(st: &AppState, workspace_id: i64, product_id: Option<i64>) -> R<(String, String)> {
    let c = st.db.lock().unwrap();
    let w = db::workspace(&c, workspace_id).map_err(e)?;
    let p = match product_id {
        Some(id) => {
            let p = db::product(&c, id).map_err(e)?;
            if p.workspace_id != workspace_id {
                return Err("That product is in another workspace".into());
            }
            p.dir
        }
        None => String::new(),
    };
    Ok((w.dir, p))
}

#[tauri::command]
async fn respond_permission(app: AppHandle, event_id: i64, option_id: String) -> R<()> {
    let st = app.state::<AppState>();
    let (sid, rpc_id) = st.perms.lock().unwrap().remove(&event_id).ok_or("This request is no longer waiting")?;
    let agent = st.agents.lock().await.get(&sid).cloned().ok_or("The agent has stopped")?;
    agent.respond(rpc_id, json!({"outcome": {"outcome": "selected", "optionId": option_id}})).await?;
    let still_waiting = st.perms.lock().unwrap().values().any(|(s, _)| *s == sid);
    let c = st.db.lock().unwrap();
    let ev = db::event(&c, event_id).map_err(e)?;
    let mut p = ev.payload.clone();
    let chosen = p["options"].as_array().and_then(|o| o.iter().find(|o| o["optionId"] == option_id.as_str())).map(|o| o["name"].clone());
    p["answer"] = chosen.unwrap_or(json!(option_id));
    let ev = db::set_event(&c, event_id, &p).map_err(e)?;
    if !still_waiting {
        db::set_session(&c, sid, "status", &"running").map_err(e)?;
        db::set_session(&c, sid, "activity", &"Working…").map_err(e)?;
    }
    drop(c);
    let _ = app.emit("event", ev);
    emit_session(&app, sid);
    Ok(())
}

#[tauri::command]
async fn cancel(app: AppHandle, session_id: i64) -> R<()> {
    let st = app.state::<AppState>();
    let Some(agent) = st.agents.lock().await.get(&session_id).cloned() else { return Ok(()) };
    // ACP: answer every open permission request as cancelled, then cancel the turn.
    let waiting: Vec<(i64, Value)> = {
        let mut perms = st.perms.lock().unwrap();
        let ids: Vec<i64> = perms.iter().filter(|(_, (s, _))| *s == session_id).map(|(k, _)| *k).collect();
        ids.into_iter().filter_map(|k| perms.remove(&k).map(|(_, rpc)| (k, rpc))).collect()
    };
    for (event_id, rpc) in waiting {
        let _ = agent.respond(rpc, json!({"outcome": {"outcome": "cancelled"}})).await;
        let c = st.db.lock().unwrap();
        if let Ok(ev) = db::event(&c, event_id) {
            let mut p = ev.payload;
            p["answer"] = json!("Cancelled");
            if let Ok(ev) = db::set_event(&c, event_id, &p) {
                let _ = app.emit("event", ev);
            }
        }
    }
    agent.notify("session/cancel", json!({"sessionId": agent.session_id()})).await
}

fn on_agent_msg(app: &AppHandle, sid: i64, m: Incoming) {
    let st = app.state::<AppState>();
    match m {
        Incoming::Notification { method, params } if method == "session/update" => {
            let _ = on_update(app, &st, sid, &params["update"]);
        }
        Incoming::Request { id, method, params } if method == "session/request_permission" => {
            let tc = &params["toolCall"];
            let title = tc["title"].as_str().unwrap_or("use a tool").to_string();
            // Chief's own engram tools only read or start sessions you see on the board, so they don't ask.
            let is_chief = db::session(&st.db.lock().unwrap(), sid).is_ok_and(|s| s.role == "chief");
            let opts = params["options"].as_array().cloned().unwrap_or_default();
            let allow = opts.iter().find(|o| o["kind"] == "allow_always").or_else(|| opts.iter().find(|o| o["kind"] == "allow_once"));
            if let (true, true, Some(allow)) = (is_chief, title.starts_with("engram: "), allow) {
                let (h, choice) = (app.clone(), allow["optionId"].clone());
                tauri::async_runtime::spawn(async move {
                    if let Some(a) = h.state::<AppState>().agents.lock().await.get(&sid).cloned() {
                        let _ = a.respond(id, json!({"outcome": {"outcome": "selected", "optionId": choice}})).await;
                    }
                });
                return;
            }
            let payload = json!({"title": title, "toolCallId": tc["toolCallId"], "options": params["options"], "answer": null});
            let c = st.db.lock().unwrap();
            let Ok(ev) = db::add_event(&c, sid, "permission", &payload) else { return };
            st.perms.lock().unwrap().insert(ev.id, (sid, id));
            let _ = db::set_session(&c, sid, "status", &"needs_you");
            let _ = db::set_session(&c, sid, "activity", &format!("Wants to: {title}"));
            drop(c);
            let _ = app.emit("event", ev);
            emit_session(app, sid);
        }
        Incoming::Request { id, method, params } if method == "mcp/message" => {
            let h = app.clone();
            tauri::async_runtime::spawn(async move {
                let st = h.state::<AppState>();
                let is_chief = db::session(&st.db.lock().unwrap(), sid).is_ok_and(|s| s.role == "chief");
                let reply = if is_chief { chief::mcp(&h, &params).await } else { json!({"error": {"code": -32601, "message": "No such MCP server"}}) };
                if let Some(a) = st.agents.lock().await.get(&sid).cloned() {
                    let _ = a.respond(id, reply).await;
                }
            });
        }
        Incoming::Request { id, method, .. } => {
            let h = app.clone();
            tauri::async_runtime::spawn(async move {
                let a = h.state::<AppState>().agents.lock().await.get(&sid).cloned();
                if let Some(a) = a {
                    let _ = a.respond_error(id, &format!("Engram does not support {method}")).await;
                }
            });
        }
        Incoming::Exited => {
            let h = app.clone();
            tauri::async_runtime::spawn(async move {
                let st = h.state::<AppState>();
                st.agents.lock().await.remove(&sid);
                st.perms.lock().unwrap().retain(|_, (s, _)| *s != sid);
                {
                    let c = st.db.lock().unwrap();
                    if db::session(&c, sid).is_ok_and(|s| s.status == "running" || s.status == "needs_you") {
                        let _ = db::set_session(&c, sid, "status", &"review");
                        let _ = db::set_session(&c, sid, "activity", &"Claude Code stopped unexpectedly");
                    }
                }
                emit_session(&h, sid);
            });
        }
        Incoming::Notification { .. } => {}
    }
}

/// The file changes in a tool call's content, as [{path, oldText, newText}], or None if it has none.
fn diffs(u: &Value) -> Option<Value> {
    let d: Vec<Value> = u["content"].as_array()?.iter().filter(|c| c["type"] == "diff")
        .map(|c| json!({"path": c["path"], "oldText": c["oldText"], "newText": c["newText"]})).collect();
    (!d.is_empty()).then_some(Value::Array(d))
}

/// Turn one ACP `session/update` into stored conversation events.
fn on_update(app: &AppHandle, st: &AppState, sid: i64, u: &Value) -> rusqlite::Result<()> {
    let c = st.db.lock().unwrap();
    match u["sessionUpdate"].as_str().unwrap_or("") {
        "agent_message_chunk" => {
            let Some(text) = u["content"]["text"].as_str().filter(|t| !t.is_empty()) else { return Ok(()) };
            let mid = u["messageId"].clone();
            let ev = match db::last_event(&c, sid)? {
                // Chunks of the same message extend one event.
                Some(last) if last.kind == "agent" && last.payload["messageId"] == mid => {
                    let mut p = last.payload.clone();
                    p["text"] = json!(format!("{}{text}", p["text"].as_str().unwrap_or("")));
                    db::set_event(&c, last.id, &p)?
                }
                _ => db::add_event(&c, sid, "agent", &json!({"text": text, "messageId": mid}))?,
            };
            let _ = app.emit("event", ev);
        }
        "tool_call" => {
            let title = u["title"].as_str().unwrap_or("Tool");
            let mut p = json!({"toolCallId": u["toolCallId"], "title": title, "kind": u["kind"], "status": u["status"]});
            if let Some(d) = diffs(u) {
                p["diffs"] = d;
            }
            let ev = db::add_event(&c, sid, "tool", &p)?;
            db::set_session(&c, sid, "activity", &title)?;
            drop(c);
            let _ = app.emit("event", ev);
            emit_session(app, sid);
        }
        "tool_call_update" => {
            let Some(id) = u["toolCallId"].as_str() else { return Ok(()) };
            let Some(ev) = db::find_event(&c, sid, "tool", "toolCallId", id)? else { return Ok(()) };
            let mut p = ev.payload.clone();
            for k in ["title", "kind", "status"] {
                if !u[k].is_null() {
                    p[k] = u[k].clone();
                }
            }
            if let Some(d) = diffs(u) {
                p["diffs"] = d;
            }
            let _ = app.emit("event", db::set_event(&c, ev.id, &p)?);
        }
        "plan" => {
            let p = json!({"entries": u["entries"]});
            let ev = match db::last_event(&c, sid)? {
                Some(last) if last.kind == "plan" => db::set_event(&c, last.id, &p)?,
                _ => db::add_event(&c, sid, "plan", &p)?,
            };
            let _ = app.emit("event", ev);
        }
        _ => {}
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .register_uri_scheme_protocol(browser::SCHEME, |ctx, req| ctx.app_handle().state::<AppState>().browser.respond(&req.uri().to_string()))
        .setup(|app| {
            notify::request_permission();
            // ENGRAM_HOME lets tests and second profiles use their own data folder.
            let root = match std::env::var_os("ENGRAM_HOME") {
                Some(p) => PathBuf::from(p),
                None => app.path().home_dir()?.join("Engram"),
            };
            std::fs::create_dir_all(&root)?;
            let conn = db::open(&root.join("engram.db"))?;
            app.manage(AppState { db: Mutex::new(conn), agents: Default::default(), perms: Default::default(), root, chief: Default::default(), dictation: Default::default(), browser: Default::default() });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_all,
            create_workspace,
            create_product,
            create_session,
            get_events,
            set_status,
            set_mode,
            send_prompt,
            respond_permission,
            move_session,
            notify,
            get_settings,
            save_settings,
            set_connector_secret,
            rename,
            delete,
            memory_notes,
            memory_change,
            chief_session,
            save_todo,
            delete_todo,
            dictation_start,
            dictation_stop,
            dictation_cancel,
            speech_model,
            download_model,
            browser_open,
            browser_place,
            browser_visible,
            browser_go,
            view_file,
            read_docx,
            open_with_default_app,
            cancel
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // Whisper's GPU code aborts at process exit if the model still holds GPU memory.
            if let tauri::RunEvent::Exit = event {
                app.state::<AppState>().dictation.unload();
            }
        });
}

#[cfg(test)]
mod tests {
    #[test]
    fn slugs() {
        assert_eq!(super::slug("Acme Corp!"), "acme-corp");
        assert_eq!(super::slug("  "), "untitled");
        assert_eq!(super::title_from("\n  Fix the login bug\nmore detail"), "Fix the login bug");
        let t = super::title_from("Refactor the billing module so invoices, credit notes and refunds share one rounding helper");
        assert!(t.ends_with('…') && t.chars().count() <= 61 && !t.contains("helper"), "{t}");
    }

    #[test]
    fn diffs_come_from_tool_content() {
        let u = serde_json::json!({"content": [{"type": "content"}, {"type": "diff", "path": "/a.ts", "oldText": "x", "newText": "y"}]});
        assert_eq!(super::diffs(&u).unwrap()[0]["path"], "/a.ts");
        assert!(super::diffs(&serde_json::json!({"content": []})).is_none());
        assert!(super::diffs(&serde_json::json!({})).is_none());
    }

    #[test]
    fn transcript_keeps_the_newest_text() {
        let ev = |kind: &str, text: &str| super::db::Event { id: 0, session_id: 1, kind: kind.into(), payload: serde_json::json!({"text": text}) };
        let t = super::transcript(&[ev("user", "hi"), ev("tool", "x"), ev("agent", "hello")]);
        assert!(t.contains("User: hi\n\nYou: hello"));
        let long = super::transcript(&[ev("user", &"é".repeat(20000)), ev("agent", "last")]);
        assert!(long.contains("(earlier messages left out)") && long.contains("You: last"));
    }
}
