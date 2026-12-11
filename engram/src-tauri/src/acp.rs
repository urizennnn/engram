//! Minimal ACP (Agent Client Protocol) client: JSON-RPC 2.0 over an agent process's stdio.
//! We advertise no fs/terminal capabilities, so the agent uses its own tools and only asks us
//! for permission (`session/request_permission`).
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, Mutex};

pub enum Incoming {
    Notification { method: String, params: Value },
    Request { id: Value, method: String, params: Value },
    Exited,
}

type Pending = Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>;

pub struct Agent {
    stdin: Mutex<ChildStdin>,
    pending: Arc<Pending>,
    next: AtomicU64,
    /// The agent's own session id, once session/new or session/resume has answered.
    pub acp_id: std::sync::Mutex<String>,
    _child: Child,
}

impl Agent {
    pub async fn spawn(command: &str, on_msg: impl Fn(Incoming) + Send + Sync + 'static) -> std::io::Result<Arc<Agent>> {
        // shortcut: runs through a zsh login shell so GUI launches get the user's PATH (npx); macOS/Linux only, revisit for Windows.
        let mut child = Command::new("/bin/zsh")
            .args(["-lc", &format!("exec {command}")])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let pending: Arc<Pending> = Arc::default();
        let agent = Arc::new(Agent {
            stdin: Mutex::new(stdin),
            pending: pending.clone(),
            next: AtomicU64::new(1),
            acp_id: Default::default(),
            _child: child,
        });
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                let method = msg.get("method").and_then(Value::as_str).map(str::to_string);
                match (msg.get("id").cloned(), method) {
                    (Some(id), Some(method)) => on_msg(Incoming::Request { id, method, params: msg["params"].clone() }),
                    (None, Some(method)) => on_msg(Incoming::Notification { method, params: msg["params"].clone() }),
                    (Some(id), None) => {
                        let Some(n) = id.as_u64() else { continue };
                        if let Some(tx) = pending.lock().await.remove(&n) {
                            let _ = tx.send(result_of(&msg));
                        }
                    }
                    _ => {}
                }
            }
            // Agent gone: fail whatever is still waiting.
            for (_, tx) in pending.lock().await.drain() {
                let _ = tx.send(Err("the agent process exited".into()));
            }
            on_msg(Incoming::Exited);
        });
        Ok(agent)
    }

    async fn write(&self, msg: Value) -> Result<(), String> {
        let mut s = self.stdin.lock().await;
        s.write_all(format!("{msg}\n").as_bytes()).await.map_err(|e| e.to_string())?;
        s.flush().await.map_err(|e| e.to_string())
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        self.write(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).await?;
        rx.await.map_err(|_| "the agent process exited".to_string())?
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.write(json!({"jsonrpc": "2.0", "method": method, "params": params})).await
    }

    pub async fn respond(&self, id: Value, result: Value) -> Result<(), String> {
        self.write(json!({"jsonrpc": "2.0", "id": id, "result": result})).await
    }

    pub async fn respond_error(&self, id: Value, message: &str) -> Result<(), String> {
        self.write(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": message}})).await
    }

    pub fn session_id(&self) -> String {
        self.acp_id.lock().unwrap().clone()
    }
}

fn result_of(msg: &Value) -> Result<Value, String> {
    match msg.get("error") {
        Some(e) => Err(e["message"].as_str().unwrap_or("agent error").to_string()),
        None => Ok(msg["result"].clone()),
    }
}
