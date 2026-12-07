//! Umbriel compositor IPC client.
//!
//! Protocol (reverse-engineered from umbriel 0.1.0):
//! - Unix socket at `$XDG_RUNTIME_DIR/umbriel-{WAYLAND_DISPLAY}.sock`
//! - Newline-delimited JSON, one connection per request (subscribe stays open)
//! - Query:    `{"cmd":"windows"}`               → `{"ok": ...}` or `{"err": "..."}`
//! - Action:   `{"cmd":"action","action":"window-focus","window":"<id>",...}`
//! - Subscribe:`{"cmd":"subscribe","events":["windows","workspaces"]}`
//!             → stream of `{"event":"windows","data":[...]}` snapshot lines

use anyhow::{anyhow, Context, Result};
use log::{debug, warn};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

/// A Umbriel window (modeled from the observed JSON payload).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Window {
    pub id: String,
    #[serde(default)]
    pub app_id: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub visible: bool,
    #[serde(default)]
    pub floating: bool,
    #[serde(default)]
    pub fullscreen: bool,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default)]
    pub minimized: bool,
    #[serde(default)]
    pub urgent: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub xwayland: bool,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub workspace: String,
    #[serde(default)]
    pub output: String,
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    #[serde(default)]
    pub w: u32,
    #[serde(default)]
    pub h: u32,
    #[serde(default)]
    pub column: i32,
    #[serde(default)]
    pub row: i32,
    #[serde(default)]
    pub scratchpad: String,
    #[serde(default)]
    pub parent: String,
    #[serde(default)]
    pub xdg_tag: String,
}

/// A Umbriel workspace.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Workspace {
    /// e.g. "HDMI-A-1:3"
    pub id: String,
    #[serde(default)]
    pub index: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub named: bool,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub focused_window: String,
    #[serde(default)]
    pub occupied: bool,
    #[serde(default)]
    pub window_count: u32,
    #[serde(default)]
    pub output: String,
    #[serde(default)]
    pub layout: String,
    #[serde(default)]
    pub urgent: bool,
}

#[derive(Clone)]
pub struct UmbrielClient {
    socket_path: Arc<PathBuf>,
    launch_token: Arc<Option<String>>,
}

impl UmbrielClient {
    /// Create a client, resolving the socket path from the environment.
    pub fn new() -> Result<Self> {
        let runtime_dir = std::env::var("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR not set")?;
        let wayland_display =
            std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-0".into());
        let socket_path =
            PathBuf::from(runtime_dir).join(format!("umbriel-{}.sock", wayland_display));
        let launch_token = std::env::var("UMBRIEL_LAUNCH_TOKEN").ok();
        Ok(Self {
            socket_path: Arc::new(socket_path),
            launch_token: Arc::new(launch_token),
        })
    }

    pub fn socket_path(&self) -> &PathBuf {
        &self.socket_path
    }

    async fn connect(&self) -> Result<UnixStream> {
        UnixStream::connect(self.socket_path.as_path())
            .await
            .with_context(|| format!("failed to connect to umbriel socket {:?}", self.socket_path))
    }

    /// Send one JSON command line and read the single JSON response line.
    async fn roundtrip(&self, request: Value) -> Result<Value> {
        let mut stream = self.connect().await?;
        let mut line = serde_json::to_string(&request)?;
        line.push('\n');
        stream.write_all(line.as_bytes()).await?;

        let mut reader = BufReader::new(stream);
        let mut response_line = String::new();
        reader.read_line(&mut response_line).await?;
        if response_line.is_empty() {
            anyhow::bail!("umbriel closed connection without a response");
        }
        let value: Value = serde_json::from_str(response_line.trim())
            .with_context(|| format!("invalid JSON from umbriel: {}", response_line.trim()))?;
        if let Some(err) = value.get("err") {
            anyhow::bail!("umbriel error: {}", err.as_str().unwrap_or("unknown"));
        }
        Ok(value.get("ok").cloned().unwrap_or(Value::Null))
    }

    /// Send a plain `{"cmd": "<cmd>"}` query.
    pub async fn query(&self, cmd: &str) -> Result<Value> {
        self.roundtrip(json!({ "cmd": cmd })).await
    }

    pub async fn get_windows(&self) -> Result<Vec<Window>> {
        let ok = self.query("windows").await?;
        serde_json::from_value(ok).context("failed to parse windows list")
    }

    pub async fn get_workspaces(&self) -> Result<Vec<Workspace>> {
        let ok = self.query("workspaces").await?;
        serde_json::from_value(ok).context("failed to parse workspaces list")
    }

    /// Currently focused window (compositor-global), if any.
    #[allow(dead_code)]
    pub async fn get_focused_window(&self) -> Result<Option<Window>> {
        let ok = self.query("focused-window").await?;
        if ok.is_null() {
            return Ok(None);
        }
        let window = serde_json::from_value(ok).context("failed to parse focused window")?;
        Ok(Some(window))
    }

    /// Send a compositor action. Extra arguments are flattened into the request.
    #[allow(dead_code)]
    pub async fn action(&self, action: &str, args: Map<String, Value>) -> Result<()> {
        let mut map = Map::new();
        map.insert("cmd".into(), json!("action"));
        map.insert("action".into(), json!(action));
        if let Some(token) = self.launch_token.as_ref() {
            map.insert("launch_token".into(), json!(token));
        }
        for (k, v) in args {
            map.insert(k, v);
        }
        self.roundtrip(Value::Object(map)).await?;
        Ok(())
    }

    /// Open a subscription connection for the given events.
    ///
    /// Each line read is a `{"event":..., "data":...}` JSON object.
    /// The caller owns reconnection. The returned `Subscription` keeps the
    /// write half alive so the socket stays open.
    pub async fn subscribe(&self, events: &[&str]) -> Result<Subscription> {
        let stream = self.connect().await?;
        let (read_half, mut write_half) = stream.into_split();

        let mut request = Map::new();
        request.insert("cmd".into(), json!("subscribe"));
        request.insert(
            "events".into(),
            json!(events.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
        );
        if let Some(token) = self.launch_token.as_ref() {
            request.insert("launch_token".into(), json!(token));
        }
        let mut line = serde_json::to_string(&Value::Object(request))?;
        line.push('\n');
        write_half.write_all(line.as_bytes()).await?;

        let reader = BufReader::new(read_half);
        debug!("subscribed to umbriel events: {:?}", events);
        Ok(Subscription {
            lines: reader.lines(),
            _write_half: write_half,
        })
    }
}

/// An open subscription. Holds the write half so the connection stays alive.
pub struct Subscription {
    pub lines: tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    _write_half: tokio::net::unix::OwnedWriteHalf,
}

/// A single event line from the subscription stream.
#[derive(Debug)]
pub enum UmbrielEvent {
    Windows(Vec<Window>),
    Workspaces(Vec<Workspace>),
    /// Some other event we don't model yet (theme, outputs, ...).
    #[allow(dead_code)]
    Other {
        event: String,
        raw: Value,
    },
}

impl UmbrielEvent {
    pub fn parse(line: &str) -> Result<Self> {
        let value: Value = serde_json::from_str(line)
            .with_context(|| format!("invalid event JSON: {}", &line[..line.len().min(120)]))?;
        if let Some(err) = value.get("err") {
            anyhow::bail!("umbriel subscription error: {}", err);
        }
        let event = value
            .get("event")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let data = value.get("data").cloned().unwrap_or(Value::Null);
        match event.as_str() {
            "windows" => {
                let windows: Vec<Window> =
                    serde_json::from_value(data).context("failed to parse windows snapshot")?;
                Ok(UmbrielEvent::Windows(windows))
            }
            "workspaces" => {
                let workspaces: Vec<Workspace> =
                    serde_json::from_value(data).context("failed to parse workspaces snapshot")?;
                Ok(UmbrielEvent::Workspaces(workspaces))
            }
            other => {
                if other.is_empty() {
                    warn!("umbriel event line missing 'event' field");
                }
                Ok(UmbrielEvent::Other {
                    event: other.to_string(),
                    raw: value,
                })
            }
        }
    }
}

/// Convenience: did this error come from umbriel being unavailable?
#[allow(dead_code)]
pub fn is_connect_error(err: &anyhow::Error) -> bool {
    err.chain().any(|e| {
        e.downcast_ref::<std::io::Error>()
            .map(|io| {
                matches!(
                    io.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                )
            })
            .unwrap_or(false)
    })
}

/// Helper for the odd anyhow!() usage warning suppression.
#[allow(dead_code)]
fn _unused() {
    let _ = anyhow!("");
}
