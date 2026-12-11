//! Workspace and product memory: Markdown notes on disk, plus a tiny stdio MCP server
//! (`engram mcp-memory <workspace_dir> <product_dir>`) that agents use to read and write them.
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

#[derive(serde::Serialize)]
pub struct Note {
    pub scope: &'static str,
    pub name: String,
    pub content: String,
}

pub fn memory_dir(dir: &str) -> PathBuf {
    Path::new(dir).join("memory")
}

/// All notes for a workspace and product, workspace first.
pub fn notes(ws_dir: &str, product_dir: &str) -> Vec<Note> {
    let mut out = vec![];
    for (scope, dir) in [("workspace", ws_dir), ("product", product_dir)] {
        // A session with no product yet passes an empty product dir.
        if dir.is_empty() {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(memory_dir(dir)) else { continue };
        let mut files: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md")).collect();
        files.sort();
        for p in files {
            if let Ok(content) = std::fs::read_to_string(&p) {
                out.push(Note { scope, name: p.file_name().unwrap().to_string_lossy().into(), content });
            }
        }
    }
    out
}

/// A note name the agent gave us, made safe: one plain file name ending in .md, no paths.
pub fn safe_name(name: &str) -> Option<String> {
    let n = name.trim();
    let ok = !n.is_empty()
        && n.len() <= 80
        && !n.starts_with('.')
        && n.chars().all(|c| c.is_ascii_alphanumeric() || " _.-".contains(c));
    ok.then(|| if n.ends_with(".md") { n.to_string() } else { format!("{n}.md") })
}

/// The context block put in front of a session's first prompt.
pub fn context_block(ws_name: &str, product_name: Option<&str>, parent: Option<&str>, ws_dir: &str, product_dir: &str) -> String {
    let mut s = match product_name {
        Some(p) => format!("<engram-context>\nWorkspace: {ws_name}. Product: {p}.\n"),
        None => format!("<engram-context>\nWorkspace: {ws_name}. This session is not in a product folder yet: you are in a scratch folder, so save memory with scope \"workspace\" only.\n"),
    };
    if let Some(p) = parent {
        s += &format!("This is a sub-session of the session \"{p}\". Stay within the task below.\n");
    }
    s += "This workspace keeps memory as Markdown notes. Before writing code, check them (memory_list, memory_read, memory_search) and reuse what is already decided or built. When you learn something durable (a convention, a decision, where something lives), save it with memory_write: scope \"product\" for this product, \"workspace\" for everything in the workspace.\n";
    let notes = notes(ws_dir, product_dir);
    if notes.is_empty() {
        s += "There are no notes yet.\n";
    } else {
        let mut budget = 6000usize;
        s += "Current notes:\n";
        for n in notes {
            let body = if n.content.len() <= budget { n.content.clone() } else { "(long note: use memory_read)".into() };
            budget = budget.saturating_sub(body.len());
            s += &format!("--- {}/{} ---\n{}\n", n.scope, n.name, body.trim_end());
        }
    }
    s + "</engram-context>\n\n"
}

fn tools() -> Value {
    let scope = json!({"type": "string", "enum": ["workspace", "product"]});
    json!([
        {"name": "memory_list", "description": "List this workspace's and product's memory notes with their first line.",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "memory_read", "description": "Read one memory note.",
         "inputSchema": {"type": "object", "properties": {"scope": scope, "name": {"type": "string"}}, "required": ["scope", "name"]}},
        {"name": "memory_search", "description": "Find lines in memory notes containing the text (case-insensitive).",
         "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"]}},
        {"name": "memory_write", "description": "Create, replace or append to a memory note. Keep notes short and factual.",
         "inputSchema": {"type": "object", "properties": {"scope": scope, "name": {"type": "string", "description": "File name, e.g. conventions.md"},
           "content": {"type": "string"}, "append": {"type": "boolean", "description": "Append instead of replacing"}},
           "required": ["scope", "name", "content"]}}
    ])
}

pub fn call(ws_dir: &str, product_dir: &str, name: &str, a: &Value) -> Result<String, String> {
    let dir_for = |scope: &str| match scope {
        "workspace" => Ok(memory_dir(ws_dir)),
        "product" if product_dir.is_empty() => Err("This session has no product yet: use scope \"workspace\"".to_string()),
        "product" => Ok(memory_dir(product_dir)),
        _ => Err("scope must be \"workspace\" or \"product\"".to_string()),
    };
    let arg = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match name {
        "memory_list" => {
            let all = notes(ws_dir, product_dir);
            if all.is_empty() {
                return Ok("No notes yet.".into());
            }
            Ok(all.iter().map(|n| format!("{}/{} — {}", n.scope, n.name, n.content.lines().next().unwrap_or(""))).collect::<Vec<_>>().join("\n"))
        }
        "memory_read" => {
            let file = safe_name(&arg("name")).ok_or("invalid note name")?;
            std::fs::read_to_string(dir_for(&arg("scope"))?.join(&file)).map_err(|_| format!("no note {file}"))
        }
        "memory_search" => {
            let q = arg("query").to_lowercase();
            if q.is_empty() {
                return Err("query is empty".into());
            }
            let hits: Vec<String> = notes(ws_dir, product_dir)
                .iter()
                .flat_map(|n| {
                    n.content.lines().enumerate().filter(|(_, l)| l.to_lowercase().contains(&q)).map(move |(i, l)| format!("{}/{}:{}: {}", n.scope, n.name, i + 1, l))
                })
                .take(50)
                .collect();
            Ok(if hits.is_empty() { "No matches.".into() } else { hits.join("\n") })
        }
        // Not offered to agents (absent from tools()): only the app's memory editor deletes notes.
        "memory_delete" => {
            let file = safe_name(&arg("name")).ok_or("invalid note name")?;
            std::fs::remove_file(dir_for(&arg("scope"))?.join(&file)).map_err(|_| format!("no note {file}"))?;
            Ok(format!("Deleted {}/{file}", arg("scope")))
        }
        "memory_write" => {
            let file = safe_name(&arg("name")).ok_or("invalid note name: use letters, digits, spaces, _ . -")?;
            let dir = dir_for(&arg("scope"))?;
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let path = dir.join(&file);
            let mut body = arg("content");
            if a.get("append").and_then(Value::as_bool).unwrap_or(false) {
                let old = std::fs::read_to_string(&path).unwrap_or_default();
                body = if old.is_empty() { body } else { format!("{}\n{}", old.trim_end(), body) };
            }
            std::fs::write(&path, body).map_err(|e| e.to_string())?;
            Ok(format!("Saved {}/{file}", arg("scope")))
        }
        _ => Err(format!("unknown tool {name}")),
    }
}

/// Run the MCP server on stdin/stdout until stdin closes.
pub fn serve(ws_dir: &str, product_dir: &str) {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = msg.get("id").cloned() else { continue }; // notifications need no answer
        let method = msg["method"].as_str().unwrap_or("");
        let reply = match method {
            "initialize" => json!({"result": {
                "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "engram-memory", "version": env!("CARGO_PKG_VERSION")}}}),
            "ping" => json!({"result": {}}),
            "tools/list" => json!({"result": {"tools": tools()}}),
            "tools/call" => {
                let p = &msg["params"];
                let tool = p["name"].as_str().unwrap_or("");
                let r = if tool == "memory_delete" { Err("unknown tool memory_delete".to_string()) } else { call(ws_dir, product_dir, tool, &p["arguments"]) };
                let (text, err) = match r { Ok(t) => (t, false), Err(e) => (e, true) };
                json!({"result": {"content": [{"type": "text", "text": text}], "isError": err}})
            }
            _ => json!({"error": {"code": -32601, "message": format!("method not found: {method}")}}),
        };
        let mut reply = reply;
        reply["jsonrpc"] = json!("2.0");
        reply["id"] = id;
        if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_sanitised() {
        assert_eq!(safe_name("conventions").as_deref(), Some("conventions.md"));
        assert_eq!(safe_name("api notes.md").as_deref(), Some("api notes.md"));
        assert!(safe_name("../secrets").is_none());
        assert!(safe_name("a/b").is_none());
        assert!(safe_name(".hidden").is_none());
        assert!(safe_name("").is_none());
    }

    #[test]
    fn write_read_search() {
        let root = std::env::temp_dir().join(format!("engram-mem-test-{}", std::process::id()));
        let (w, p) = (root.join("ws"), root.join("ws/prod"));
        let (w, p) = (w.to_str().unwrap(), p.to_str().unwrap());
        call(w, p, "memory_write", &json!({"scope": "product", "name": "db", "content": "We use Drizzle"})).unwrap();
        call(w, p, "memory_write", &json!({"scope": "product", "name": "db", "content": "not Prisma", "append": true})).unwrap();
        assert_eq!(call(w, p, "memory_read", &json!({"scope": "product", "name": "db.md"})).unwrap(), "We use Drizzle\nnot Prisma");
        assert!(call(w, p, "memory_search", &json!({"query": "prisma"})).unwrap().contains("product/db.md:2"));
        assert!(call(w, p, "memory_write", &json!({"scope": "product", "name": "../x", "content": "x"})).is_err());
        assert!(context_block("Acme", Some("Billing"), None, w, p).contains("We use Drizzle"));
        std::fs::remove_dir_all(root).ok();
    }
}
