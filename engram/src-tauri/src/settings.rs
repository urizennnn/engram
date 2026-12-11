//! Your settings: a JSON file in the Engram folder. Connector tokens and secrets live in the
//! system keychain (macOS Keychain), never in that file.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Your name, and what Claude should call you.
    pub name: String,
    pub call_me: String,
    /// "system", "dark" (Graphite) or "light" (Paper).
    pub theme: String,
    pub connectors: Vec<Connector>,
}

/// An MCP server every session gets: by web address ("url") or a command Engram runs ("command").
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Connector {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub target: String,
    pub enabled: bool,
    /// Whether a token (url) or environment lines (command) are saved in the keychain. Filled in on load.
    #[serde(skip_deserializing)]
    pub has_secret: bool,
}

const FILE: &str = "settings.json";
const KEYCHAIN: &str = "Engram connectors";

pub fn load(root: &Path) -> Settings {
    let mut s: Settings = std::fs::read(root.join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if s.theme.is_empty() {
        s.theme = "system".into();
    }
    for c in &mut s.connectors {
        c.has_secret = secret(&c.id).is_some();
    }
    s
}

/// Checks and saves the settings. Connectors without an id get one from their name.
pub fn save(root: &Path, mut s: Settings) -> Result<Settings, String> {
    s.name = s.name.trim().into();
    s.call_me = s.call_me.trim().into();
    if !["system", "dark", "light"].contains(&s.theme.as_str()) {
        return Err(format!("Unknown theme {}", s.theme));
    }
    let mut ids = vec!["memory".to_string()]; // Engram's own memory server already uses this name.
    for c in &mut s.connectors {
        c.name = c.name.trim().into();
        c.target = c.target.trim().into();
        if c.name.is_empty() {
            return Err("Give the connector a name".into());
        }
        if c.id.is_empty() {
            c.id = crate::slug(&c.name);
        }
        if ids.contains(&c.id) {
            return Err(format!("There is already a connector called “{}”", c.name));
        }
        ids.push(c.id.clone());
        match c.kind.as_str() {
            "url" if c.target.starts_with("https://") || c.target.starts_with("http://localhost") || c.target.starts_with("http://127.0.0.1") => {}
            "url" => return Err(format!("{}: the address must start with https:// (or http://localhost)", c.name)),
            "command" if !c.target.is_empty() => {}
            "command" => return Err(format!("{}: enter the command that starts the server", c.name)),
            k => return Err(format!("Unknown connector kind {k}")),
        }
    }
    let body = serde_json::to_vec_pretty(&s).map_err(|e| e.to_string())?;
    std::fs::write(root.join(FILE), body).map_err(|e| e.to_string())?;
    Ok(load(root))
}

fn entry(id: &str) -> Option<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN, id).ok()
}

pub fn secret(id: &str) -> Option<String> {
    entry(id)?.get_password().ok().filter(|s| !s.is_empty())
}

/// Saves a connector's token or environment lines in the keychain, or removes them when `value` is None.
pub fn set_secret(id: &str, value: Option<&str>) -> Result<(), String> {
    let e = entry(id).ok_or("The keychain is not available")?;
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => e.set_password(v).map_err(|e| e.to_string()),
        None => match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err.to_string()),
        },
    }
}

/// The enabled connectors as ACP `mcpServers` entries. `secret` looks up a connector's keychain value.
pub fn mcp_servers(s: &Settings, secret: impl Fn(&str) -> Option<String>) -> Vec<Value> {
    s.connectors
        .iter()
        .filter(|c| c.enabled)
        .map(|c| match c.kind.as_str() {
            "url" => {
                let headers = secret(&c.id).map_or(vec![], |t| vec![json!({"name": "Authorization", "value": format!("Bearer {t}")})]);
                json!({"type": "http", "name": c.id, "url": c.target, "headers": headers})
            }
            // A login shell, so commands like npx and uvx are found as they are in Terminal.
            _ => {
                let env: Vec<Value> = secret(&c.id)
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|l| l.split_once('='))
                    .map(|(k, v)| json!({"name": k.trim(), "value": v.trim()}))
                    .collect();
                json!({"name": c.id, "command": "/bin/zsh", "args": ["-lc", format!("exec {}", c.target)], "env": env})
            }
        })
        .collect()
}

/// A line for the start of a session saying who you are, or nothing if you have not said.
pub fn about_you(s: &Settings) -> String {
    match (s.name.as_str(), s.call_me.as_str()) {
        ("", "") => String::new(),
        (name, "") => format!("You are working with {name}.\n\n"),
        ("", call) => format!("Call the person you are working with {call}.\n\n"),
        (name, call) => format!("You are working with {name}. Call them {call}.\n\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(name: &str, kind: &str, target: &str) -> Connector {
        Connector { name: name.into(), kind: kind.into(), target: target.into(), enabled: true, ..Default::default() }
    }

    #[test]
    fn save_checks_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("engram-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let base = Settings { theme: "light".into(), ..Default::default() };
        assert_eq!(load(&dir).theme, "system");

        let bad = |c: Connector| save(&dir, Settings { connectors: vec![c], ..base.clone() }).unwrap_err();
        assert!(bad(conn("Web", "url", "http://example.com")).contains("https://"));
        assert!(bad(conn("", "url", "https://x")).contains("name"));
        assert!(bad(conn("Memory", "url", "https://x")).contains("already"));
        assert!(save(&dir, Settings { theme: "neon".into(), ..base.clone() }).is_err());

        let s = Settings { name: " Ada ".into(), connectors: vec![conn("GitHub", "url", "https://api.githubcopilot.com/mcp/")], ..base.clone() };
        let saved = save(&dir, s).unwrap();
        assert_eq!((saved.name.as_str(), saved.connectors[0].id.as_str()), ("Ada", "github"));
        assert_eq!(load(&dir), saved);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn connectors_become_mcp_servers() {
        let mut off = conn("Off", "url", "https://off");
        off.enabled = false;
        let s = Settings {
            connectors: vec![
                Connector { id: "github".into(), ..conn("GitHub", "url", "https://api.githubcopilot.com/mcp/") },
                Connector { id: "local".into(), ..conn("Local", "command", "npx -y some-server") },
                off,
            ],
            ..Default::default()
        };
        let secret = |id: &str| match id {
            "github" => Some("tok".to_string()),
            "local" => Some("API_KEY = abc\nnot a pair".to_string()),
            _ => None,
        };
        let m = mcp_servers(&s, secret);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0]["headers"][0]["value"], "Bearer tok");
        assert_eq!(m[1]["args"][1], "exec npx -y some-server");
        assert_eq!(m[1]["env"], json!([{"name": "API_KEY", "value": "abc"}]));
        assert_eq!(about_you(&Settings { name: "Ada".into(), call_me: "boss".into(), ..Default::default() }), "You are working with Ada. Call them boss.\n\n");
    }
}
