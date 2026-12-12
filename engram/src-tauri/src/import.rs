//! Finding Claude Code and Codex sessions on this Mac and turning their history into Engram events.
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

#[derive(Serialize, Clone, Debug)]
pub struct Found {
    /// "claude" or "codex".
    pub source: String,
    /// The tool's own session id.
    pub id: String,
    pub path: String,
    pub title: String,
    /// The folder the session worked in.
    pub cwd: String,
    /// Unix seconds of the last change.
    pub updated: i64,
    /// Already in Engram.
    pub imported: bool,
}

impl Found {
    /// What Engram stores in `session.source` for an imported session.
    pub fn key(&self) -> String {
        format!("{}:{}", self.source, self.id)
    }
}

fn raw(path: &Path) -> impl Iterator<Item = String> {
    let f = std::fs::File::open(path).ok();
    f.into_iter().flat_map(|f| BufReader::new(f).lines().map_while(Result::ok))
}

fn lines(path: &Path) -> impl Iterator<Item = Value> {
    raw(path).filter_map(|l| serde_json::from_str(&l).ok())
}

fn modified(path: &Path) -> i64 {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

fn short(t: &str) -> String {
    let t = t.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    if t.chars().count() > 70 { format!("{}…", t.chars().take(70).collect::<String>()) } else { t.to_string() }
}

/// Text the user typed, without the tags tools wrap around it (system reminders, slash-command output).
fn typed(t: &str) -> Option<&str> {
    let t = t.trim();
    (!t.is_empty() && !t.starts_with('<') && !t.starts_with("[Request interrupted")).then_some(t)
}

// ---- Claude Code: ~/.claude/projects/<folder>/<session id>.jsonl ----

/// What Engram puts in front of a session's first message when it works outside the Engram folder.
const ENGRAM_TAGS: [&str; 3] = ["<engram-context>", "<engram-chief>", "<engram-earlier-conversation>"];

/// One block of a Claude message's content as an Engram event, or None to leave it out.
fn claude_block(role: &str, b: &Value, mid: &Value) -> Option<(&'static str, Value)> {
    match b["type"].as_str()? {
        "text" if role == "user" => typed(b["text"].as_str()?).map(|t| ("user", json!({"text": t}))),
        "text" => Some(("agent", json!({"text": b["text"], "messageId": mid}))),
        "tool_use" => {
            let i = &b["input"];
            let path = i["file_path"].as_str().or(i["path"].as_str()).or(i["notebook_path"].as_str());
            let mut p = json!({"toolCallId": b["id"], "kind": "other", "status": "completed",
                "title": match (path, i["command"].as_str(), i["description"].as_str()) {
                    (Some(f), _, _) => format!("{} {f}", b["name"].as_str().unwrap_or("Tool")),
                    (_, _, Some(d)) => d.to_string(),
                    (_, Some(c), _) => short(c),
                    _ => b["name"].as_str().unwrap_or("Tool").to_string(),
                }});
            match b["name"].as_str() {
                Some("Edit") => p["diffs"] = json!([{"path": path, "oldText": i["old_string"], "newText": i["new_string"]}]),
                Some("Write") => p["diffs"] = json!([{"path": path, "oldText": null, "newText": i["content"]}]),
                _ => {}
            }
            Some(("tool", p))
        }
        _ => None,
    }
}

pub fn claude_events(path: &Path) -> Vec<(&'static str, Value)> {
    let mut out: Vec<(&'static str, Value)> = vec![];
    for d in lines(path) {
        let role = d["type"].as_str().unwrap_or("");
        if !(role == "user" || role == "assistant") || d["isSidechain"] == true || d["isMeta"] == true || d["isCompactSummary"] == true {
            continue;
        }
        let m = &d["message"];
        let mid = m["id"].clone();
        let blocks = match &m["content"] {
            Value::String(s) => vec![json!({"type": "text", "text": s})],
            Value::Array(a) => a.clone(),
            _ => continue,
        };
        for b in &blocks {
            let Some((kind, p)) = claude_block(role, b, &mid) else { continue };
            // An answer streamed as several lines of the same message is one event.
            if let Some((k, last)) = out.last_mut() {
                if kind == "agent" && *k == "agent" && last["messageId"] == p["messageId"] && !mid.is_null() {
                    last["text"] = json!(format!("{}\n\n{}", last["text"].as_str().unwrap_or(""), p["text"].as_str().unwrap_or("")));
                    continue;
                }
            }
            out.push((kind, p));
        }
    }
    out
}

fn claude_info(path: &Path) -> Option<Found> {
    let (mut id, mut cwd, mut title, mut first) = (None, None, None, None);
    // Sessions run to many megabytes: parse only title lines, and user lines until the first message is found.
    for l in raw(path) {
        let wanted = l.contains("\"custom-title\"") || l.contains("\"summary\"") || (first.is_none() && l.contains("\"user\""));
        let Some(d) = wanted.then(|| serde_json::from_str::<Value>(&l).ok()).flatten() else { continue };
        match d["type"].as_str() {
            Some("custom-title") => title = d["customTitle"].as_str().map(String::from),
            Some("summary") if title.is_none() => title = d["summary"].as_str().map(String::from),
            Some("user") if d["isSidechain"] != true && d["isMeta"] != true => {
                // Engram's own sessions open with its context block; one Engram no longer tracks (after a move) is still its own.
                if id.is_none() && ENGRAM_TAGS.iter().any(|t| l.contains(t)) {
                    return None;
                }
                id = id.or(d["sessionId"].as_str().map(String::from));
                cwd = cwd.or(d["cwd"].as_str().map(String::from));
                if first.is_none() {
                    let c = &d["message"]["content"];
                    let t = c.as_str().or_else(|| c.as_array()?.iter().find(|b| b["type"] == "text")?["text"].as_str());
                    first = t.and_then(typed).map(short);
                }
            }
            _ => {}
        }
    }
    let first = first?; // No message from you: nothing worth importing.
    Some(Found { source: "claude".into(), id: id?, path: path.to_string_lossy().into(), title: title.unwrap_or(first), cwd: cwd?, updated: modified(path), imported: false })
}

// ---- Codex: ~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl and ~/.codex/archived_sessions ----

pub fn codex_events(path: &Path) -> Vec<(&'static str, Value)> {
    let mut out = vec![];
    for d in lines(path) {
        if d["type"] != "response_item" {
            continue;
        }
        let p = &d["payload"];
        let text = || p["content"].as_array().map(|a| a.iter().filter_map(|c| c["text"].as_str()).filter_map(typed).collect::<Vec<_>>().join("\n")).unwrap_or_default();
        match (p["type"].as_str().unwrap_or(""), p["role"].as_str().unwrap_or("")) {
            ("message", "user") => {
                if let Some(t) = typed(&text()) {
                    out.push(("user", json!({"text": t})));
                }
            }
            ("message", "assistant") => {
                let t = p["content"].as_array().map(|a| a.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
                if !t.trim().is_empty() {
                    out.push(("agent", json!({"text": t, "messageId": p["id"]})));
                }
            }
            ("function_call" | "custom_tool_call", _) => {
                let args = p["arguments"].as_str().or(p["input"].as_str()).unwrap_or("");
                let cmd = serde_json::from_str::<Value>(args).ok().and_then(|a| {
                    a["cmd"].as_str().map(String::from).or_else(|| Some(a["command"].as_array()?.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" ")))
                }).filter(|c| !c.is_empty()).unwrap_or_else(|| args.to_string());
                let name = p["name"].as_str().unwrap_or("Tool");
                let title = if cmd.is_empty() { name.to_string() } else { format!("{name}: {}", short(&cmd)) };
                out.push(("tool", json!({"toolCallId": p["call_id"], "kind": "other", "status": "completed", "title": title})));
            }
            _ => {}
        }
    }
    out
}

fn codex_info(path: &Path, names: &HashMap<String, String>) -> Option<Found> {
    let (mut id, mut cwd, mut first) = (None, None, None);
    for d in lines(path) {
        let p = &d["payload"];
        if d["type"] == "session_meta" {
            id = p["id"].as_str().map(String::from);
            cwd = p["cwd"].as_str().map(String::from);
        } else if first.is_none() && d["type"] == "response_item" && p["type"] == "message" && p["role"] == "user" {
            first = p["content"].as_array().and_then(|a| a.iter().filter_map(|c| c["text"].as_str()).find_map(typed)).map(short);
        }
        if id.is_some() && first.is_some() {
            break;
        }
    }
    let (id, first) = (id?, first?);
    Some(Found { source: "codex".into(), title: names.get(&id).cloned().unwrap_or(first), id, path: path.to_string_lossy().into(), cwd: cwd?, updated: modified(path), imported: false })
}

fn jsonl_under(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() && depth > 0 {
            jsonl_under(&p, depth - 1, out);
        } else if p.extension().is_some_and(|x| x == "jsonl") {
            out.push(p);
        }
    }
}

/// Every Claude Code and Codex session under `home`, newest first.
pub fn scan(home: &Path) -> Vec<Found> {
    let mut claude = vec![];
    // Depth 1: <project>/<session>.jsonl. Subagent transcripts sit deeper and are left out.
    jsonl_under(&home.join(".claude/projects"), 1, &mut claude);
    let mut codex = vec![];
    jsonl_under(&home.join(".codex/sessions"), 3, &mut codex);
    jsonl_under(&home.join(".codex/archived_sessions"), 0, &mut codex);
    // Codex keeps the names you gave threads in an index; the last entry for an id wins.
    let names: HashMap<String, String> = lines(&home.join(".codex/session_index.jsonl"))
        .filter_map(|d| Some((d["id"].as_str()?.to_string(), d["thread_name"].as_str()?.to_string()))).collect();
    let mut found: Vec<Found> = claude.iter().filter_map(|p| claude_info(p)).chain(codex.iter().filter_map(|p| codex_info(p, &names))).collect();
    found.sort_by(|a, b| b.updated.cmp(&a.updated));
    found
}

pub fn events(source: &str, path: &Path) -> Vec<(&'static str, Value)> {
    if source == "codex" { codex_events(path) } else { claude_events(path) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_formats() {
        let dir = std::env::temp_dir().join(format!("engram-import-{}", std::process::id()));
        let proj = dir.join(".claude/projects/-w");
        let day = dir.join(".codex/sessions/2026/12/11");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(proj.join("c1.jsonl"), [
            json!({"type": "user", "sessionId": "c1", "cwd": "/w", "message": {"role": "user", "content": "<system-reminder>x</system-reminder>"}}),
            json!({"type": "user", "sessionId": "c1", "cwd": "/w", "message": {"role": "user", "content": [{"type": "text", "text": "Fix the bug"}]}}),
            json!({"type": "assistant", "message": {"id": "m1", "content": [{"type": "text", "text": "Looking."}]}}),
            json!({"type": "assistant", "message": {"id": "m1", "content": [{"type": "tool_use", "id": "t1", "name": "Edit", "input": {"file_path": "/w/a.rs", "old_string": "a", "new_string": "b"}}]}}),
            json!({"type": "assistant", "message": {"id": "m1", "content": [{"type": "text", "text": "Done."}]}}),
            json!({"type": "user", "isSidechain": true, "message": {"content": "sub"}}),
            json!({"type": "custom-title", "customTitle": "Bug fix"}),
        ].map(|v| v.to_string()).join("\n")).unwrap();
        std::fs::write(proj.join("e1.jsonl"), json!({"type": "user", "sessionId": "e1", "cwd": "/w", "message": {"role": "user", "content": "<engram-context>\nWorkspace: A.\n</engram-context>\n\nFix it"}}).to_string()).unwrap();
        std::fs::write(day.join("rollout-x.jsonl"), [
            json!({"type": "session_meta", "payload": {"id": "x1", "cwd": "/v"}}),
            json!({"type": "response_item", "payload": {"type": "message", "role": "developer", "content": [{"type": "input_text", "text": "rules"}]}}),
            json!({"type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "<environment_context>"}, {"type": "input_text", "text": "Add tests"}]}}),
            json!({"type": "response_item", "payload": {"type": "function_call", "name": "exec", "call_id": "c", "arguments": "{\"cmd\":\"cargo test\"}"}}),
            json!({"type": "response_item", "payload": {"type": "message", "role": "assistant", "id": "a", "content": [{"type": "output_text", "text": "All pass."}]}}),
        ].map(|v| v.to_string()).join("\n")).unwrap();
        let found = scan(&dir);
        assert!(!found.iter().any(|f| f.id == "e1"), "Engram's own session is not offered");
        let c = found.iter().find(|f| f.source == "claude").unwrap();
        assert_eq!((c.id.as_str(), c.title.as_str(), c.cwd.as_str()), ("c1", "Bug fix", "/w"));
        let x = found.iter().find(|f| f.source == "codex").unwrap();
        assert_eq!((x.id.as_str(), x.title.as_str(), x.cwd.as_str()), ("x1", "Add tests", "/v"));
        let ce = claude_events(Path::new(&c.path));
        assert_eq!(ce.iter().map(|e| e.0).collect::<Vec<_>>(), ["user", "agent", "tool", "agent"]);
        assert_eq!(ce[1].1["text"], "Looking.");
        assert_eq!(ce[2].1["diffs"][0]["newText"], "b");
        let xe = codex_events(Path::new(&x.path));
        assert_eq!(xe.iter().map(|e| e.0).collect::<Vec<_>>(), ["user", "tool", "agent"]);
        assert_eq!(xe[1].1["title"], "exec: cargo test");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod real {
    /// Reads this Mac's own sessions: `cargo test real_sessions -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_sessions() {
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        let t = std::time::Instant::now();
        let found = super::scan(&home);
        println!("{} sessions in {:?}", found.len(), t.elapsed());
        for f in found.iter().filter(|f| f.source == "codex").take(3).chain(found.iter().filter(|f| f.source == "claude").take(3)) {
            let ev = super::events(&f.source, std::path::Path::new(&f.path));
            println!("{} | {} | {} | {} events", f.source, f.title, f.cwd, ev.len());
            for (k, p) in ev.iter().take(4) { println!("   {k}: {}", p.to_string().chars().take(110).collect::<String>()); }
        }
    }
}
