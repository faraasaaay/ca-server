//! Pure-`std` `playit-ipc` v3 protocol client and JSON parser for `playitd`.
//!
//! `playitd.exe` serves newline-delimited JSON over a Windows Named Pipe
//! (`--socket-path \\.\pipe\calcite-playit-...`). When given a private pipe
//! path, `playitd` grants owner access (`D:P(A;;GA;;;SY)(A;;GA;;;OW)`), so no
//! administrator privileges are required.

use std::collections::{BTreeMap, VecDeque};

pub const IPC_VERSION: u64 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TunnelKind {
    Java,
    Bedrock,
    Other,
}

impl TunnelKind {
    pub fn label(self) -> &'static str {
        match self {
            TunnelKind::Java => "Java Edition",
            TunnelKind::Bedrock => "Bedrock Edition",
            TunnelKind::Other => "Tunnel",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayitTunnel {
    pub id: String,
    pub display_address: String,
    pub destination: String,
    pub is_disabled: bool,
    pub disabled_reason: Option<String>,
    pub kind: TunnelKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayitPendingTunnel {
    pub id: String,
    pub status_msg: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayitNotice {
    pub priority: String,
    pub message: String,
    pub resolve_link: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayitStats {
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub active_tcp: u64,
    pub active_udp: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum PlayitLifecycle {
    WaitingForSecret,
    HasInvalidSecret(String),
    DisabledOverLimit(String),
    #[default]
    Starting,
    Running,
    Stopping,
    Error(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayitSnapshot {
    pub revision: u64,
    pub lifecycle: PlayitLifecycle,
    pub tunnels: Vec<PlayitTunnel>,
    pub pending_tunnels: Vec<PlayitPendingTunnel>,
    pub notices: Vec<PlayitNotice>,
    pub account_status: String,
    pub agent_id: String,
    pub login_link: Option<String>,
    pub stats: PlayitStats,
    pub has_secret: bool,
    pub last_error: Option<String>,
    pub recent_logs: VecDeque<String>,
}

impl PlayitSnapshot {
    pub fn push_log(&mut self, line: String) {
        const MAX_LOGS: usize = 200;
        if self.recent_logs.len() >= MAX_LOGS {
            self.recent_logs.pop_front();
        }
        self.recent_logs.push_back(line);
    }

    pub fn java_tunnel(&self) -> Option<&PlayitTunnel> {
        self.tunnels.iter().find(|t| t.kind == TunnelKind::Java)
    }

    pub fn bedrock_tunnel(&self) -> Option<&PlayitTunnel> {
        self.tunnels.iter().find(|t| t.kind == TunnelKind::Bedrock)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientRequest {
    Subscribe,
    GetStatus,
    GetState,
    Stop,
    SetSecret(String),
    ResetSecret,
}

pub fn encode_request(request_id: u64, request: &ClientRequest) -> String {
    let req_json = match request {
        ClientRequest::Subscribe => r#"{"type":"subscribe"}"#.to_string(),
        ClientRequest::GetStatus => r#"{"type":"get_status"}"#.to_string(),
        ClientRequest::GetState => r#"{"type":"get_state"}"#.to_string(),
        ClientRequest::Stop => r#"{"type":"stop"}"#.to_string(),
        ClientRequest::SetSecret(secret) => {
            format!(r#"{{"type":"set_secret","secret":"{}"}}"#, json_escape(secret))
        }
        ClientRequest::ResetSecret => r#"{"type":"reset_secret"}"#.to_string(),
    };
    format!(
        r#"{{"ipc_version":{IPC_VERSION},"request_id":{request_id},"request":{req_json}}}"#
    )
}

pub fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Classify a Playit tunnel into Java Edition, Bedrock Edition, or Other
/// based on its local destination port and public display address.
pub fn classify_tunnel(display_address: &str, destination: &str) -> TunnelKind {
    let dest_port = destination
        .trim()
        .rsplit_once(':')
        .map(|(_, p)| p.trim())
        .unwrap_or("");
    let disp_lower = display_address.to_ascii_lowercase();
    let disp_port = disp_lower
        .rsplit_once(':')
        .map(|(_, p)| p.trim())
        .unwrap_or("");

    if dest_port == "19132" || disp_port == "19132" {
        return TunnelKind::Bedrock;
    }
    if dest_port == "25565" || disp_port == "25565" || disp_lower.contains(".joinmc.link") {
        return TunnelKind::Java;
    }
    if disp_lower.contains(".ply.gg") {
        return TunnelKind::Bedrock;
    }
    TunnelKind::Other
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerMessage {
    Hello {
        ipc_version: u64,
    },
    SubscribeSnapshot(LifecycleAndStats),
    Lifecycle(LifecyclePayload),
    Status {
        has_secret: bool,
        last_error: Option<String>,
    },
    Stats(PlayitStats),
    Log(String),
    CommandAck {
        request_id: u64,
        accepted: bool,
        message: Option<String>,
    },
    Error {
        request_id: u64,
        message: String,
    },
    Ignored,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LifecyclePayload {
    pub lifecycle: PlayitLifecycle,
    pub tunnels: Option<Vec<PlayitTunnel>>,
    pub pending_tunnels: Option<Vec<PlayitPendingTunnel>>,
    pub notices: Option<Vec<PlayitNotice>>,
    pub account_status: Option<String>,
    pub agent_id: Option<String>,
    pub login_link: Option<Option<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LifecycleAndStats {
    pub has_secret: bool,
    pub last_error: Option<String>,
    pub lifecycle: LifecyclePayload,
    pub stats: PlayitStats,
}

impl PlayitSnapshot {
    pub fn apply_message(&mut self, msg: ServerMessage) -> bool {
        match msg {
            ServerMessage::SubscribeSnapshot(snap) => {
                self.has_secret = snap.has_secret;
                self.last_error = snap.last_error;
                self.stats = snap.stats;
                self.apply_lifecycle(snap.lifecycle);
                self.revision += 1;
                true
            }
            ServerMessage::Lifecycle(payload) => {
                self.apply_lifecycle(payload);
                self.revision += 1;
                true
            }
            ServerMessage::Status {
                has_secret,
                last_error,
            } => {
                let changed = self.has_secret != has_secret || self.last_error != last_error;
                self.has_secret = has_secret;
                self.last_error = last_error;
                if changed {
                    self.revision += 1;
                }
                changed
            }
            ServerMessage::Stats(stats) => {
                if self.stats != stats {
                    self.stats = stats;
                    self.revision += 1;
                    true
                } else {
                    false
                }
            }
            ServerMessage::Log(line) => {
                self.push_log(line);
                self.revision += 1;
                true
            }
            ServerMessage::Error { message, .. } => {
                self.last_error = Some(message);
                self.revision += 1;
                true
            }
            ServerMessage::Hello { .. }
            | ServerMessage::CommandAck { .. }
            | ServerMessage::Ignored => false,
        }
    }

    fn apply_lifecycle(&mut self, payload: LifecyclePayload) {
        self.lifecycle = payload.lifecycle;
        if let Some(tunnels) = payload.tunnels {
            self.tunnels = tunnels;
        }
        if let Some(pending) = payload.pending_tunnels {
            self.pending_tunnels = pending;
        }
        if let Some(notices) = payload.notices {
            self.notices = notices;
        }
        if let Some(status) = payload.account_status {
            self.account_status = status;
        }
        if let Some(agent_id) = payload.agent_id {
            self.agent_id = agent_id;
        }
        if let Some(login_link) = payload.login_link {
            self.login_link = login_link;
        }
    }
}

pub fn parse_server_envelope(line: &str) -> Result<ServerMessage, String> {
    let root = parse_json(line.trim())?;
    let kind = root
        .get_str("message_kind")
        .ok_or_else(|| "missing message_kind".to_string())?;
    let data = root
        .get("data")
        .ok_or_else(|| "missing data".to_string())?;

    match kind {
        "hello" => {
            let ipc_version = data
                .get("protocol")
                .and_then(|p| p.get_u64("ipc_version"))
                .unwrap_or(0);
            Ok(ServerMessage::Hello { ipc_version })
        }
        "response" => {
            let request_id = data.get_u64("request_id").unwrap_or(0);
            let Some(resp) = data.get("response") else {
                return Ok(ServerMessage::Ignored);
            };
            let resp_type = resp.get_str("type").unwrap_or("");
            let resp_data = resp.get("data");
            match resp_type {
                "subscribe" => {
                    let snap = resp_data
                        .and_then(|d| d.get("snapshot"))
                        .ok_or_else(|| "missing subscribe snapshot".to_string())?;
                    let (has_secret, last_error) = snap
                        .get("status")
                        .map(parse_status_fields)
                        .unwrap_or((false, None));
                    let lifecycle = snap
                        .get("lifecycle")
                        .map(parse_lifecycle)
                        .unwrap_or_else(|| LifecyclePayload {
                            lifecycle: PlayitLifecycle::Starting,
                            tunnels: None,
                            pending_tunnels: None,
                            notices: None,
                            account_status: None,
                            agent_id: None,
                            login_link: None,
                        });
                    let stats = snap.get("stats").map(parse_stats).unwrap_or_default();
                    Ok(ServerMessage::SubscribeSnapshot(LifecycleAndStats {
                        has_secret,
                        last_error,
                        lifecycle,
                        stats,
                    }))
                }
                "status" => {
                    let (has_secret, last_error) = resp_data
                        .map(parse_status_fields)
                        .unwrap_or((false, None));
                    Ok(ServerMessage::Status {
                        has_secret,
                        last_error,
                    })
                }
                "state" => {
                    let lifecycle = resp_data
                        .map(parse_lifecycle)
                        .ok_or_else(|| "missing state payload".to_string())?;
                    Ok(ServerMessage::Lifecycle(lifecycle))
                }
                "stop" | "set_secret" | "reset_secret" => {
                    let accepted = resp_data
                        .and_then(|d| d.get_bool("accepted"))
                        .unwrap_or(false);
                    let message = resp_data
                        .and_then(|d| d.get_str("message"))
                        .map(str::to_string);
                    Ok(ServerMessage::CommandAck {
                        request_id,
                        accepted,
                        message,
                    })
                }
                "error" => {
                    let message = resp_data
                        .and_then(|d| d.get_str("message"))
                        .unwrap_or("Playit IPC error")
                        .to_string();
                    Ok(ServerMessage::Error {
                        request_id,
                        message,
                    })
                }
                _ => Ok(ServerMessage::Ignored),
            }
        }
        "event" => {
            let Some(event) = data.get("event") else {
                return Ok(ServerMessage::Ignored);
            };
            let event_type = event.get_str("type").unwrap_or("");
            let event_data = event.get("data");
            match event_type {
                "status" => {
                    let (has_secret, last_error) = event_data
                        .map(parse_status_fields)
                        .unwrap_or((false, None));
                    Ok(ServerMessage::Status {
                        has_secret,
                        last_error,
                    })
                }
                "lifecycle" => {
                    let payload = event_data
                        .map(parse_lifecycle)
                        .ok_or_else(|| "missing lifecycle event data".to_string())?;
                    Ok(ServerMessage::Lifecycle(payload))
                }
                "stats" => {
                    let stats = event_data.map(parse_stats).unwrap_or_default();
                    Ok(ServerMessage::Stats(stats))
                }
                "log" => {
                    if let Some(entry) = event_data {
                        let level = entry.get_str("level").unwrap_or("info").to_uppercase();
                        let target = entry.get_str("target").unwrap_or("playit");
                        let msg = entry.get_str("message").unwrap_or("");
                        Ok(ServerMessage::Log(format!("[{level}] {target}: {msg}")))
                    } else {
                        Ok(ServerMessage::Ignored)
                    }
                }
                _ => Ok(ServerMessage::Ignored),
            }
        }
        _ => Ok(ServerMessage::Ignored),
    }
}

fn parse_status_fields(v: &JsonValue) -> (bool, Option<String>) {
    let has_secret = v.get_bool("has_secret").unwrap_or(false);
    let last_error = v
        .get("last_error")
        .and_then(|e| e.get_str("message"))
        .map(str::to_string);
    (has_secret, last_error)
}

fn parse_stats(v: &JsonValue) -> PlayitStats {
    PlayitStats {
        bytes_in: v.get_u64("bytes_in").unwrap_or(0),
        bytes_out: v.get_u64("bytes_out").unwrap_or(0),
        active_tcp: v.get_u64("active_tcp").unwrap_or(0),
        active_udp: v.get_u64("active_udp").unwrap_or(0),
    }
}

fn parse_lifecycle(v: &JsonValue) -> LifecyclePayload {
    let state = v.get_str("state").unwrap_or("starting");
    let data = v.get("data");
    match state {
        "waiting_for_secret" => LifecyclePayload {
            lifecycle: PlayitLifecycle::WaitingForSecret,
            tunnels: Some(Vec::new()),
            pending_tunnels: Some(Vec::new()),
            notices: Some(Vec::new()),
            account_status: None,
            agent_id: None,
            login_link: None,
        },
        "has_invalid_secret" => {
            let msg = data
                .and_then(|d| d.get_str("message"))
                .unwrap_or("Invalid Playit secret.")
                .to_string();
            LifecyclePayload {
                lifecycle: PlayitLifecycle::HasInvalidSecret(msg),
                tunnels: Some(Vec::new()),
                pending_tunnels: None,
                notices: None,
                account_status: None,
                agent_id: None,
                login_link: None,
            }
        }
        "disabled_over_limit" => {
            let msg = data
                .and_then(|d| d.get_str("message"))
                .unwrap_or("Agent disabled over account limit.")
                .to_string();
            LifecyclePayload {
                lifecycle: PlayitLifecycle::DisabledOverLimit(msg),
                tunnels: None,
                pending_tunnels: None,
                notices: None,
                account_status: None,
                agent_id: None,
                login_link: None,
            }
        }
        "starting" => LifecyclePayload {
            lifecycle: PlayitLifecycle::Starting,
            tunnels: None,
            pending_tunnels: None,
            notices: None,
            account_status: None,
            agent_id: None,
            login_link: None,
        },
        "stopping" => LifecyclePayload {
            lifecycle: PlayitLifecycle::Stopping,
            tunnels: None,
            pending_tunnels: None,
            notices: None,
            account_status: None,
            agent_id: None,
            login_link: None,
        },
        "error" => {
            let msg = data
                .and_then(|d| d.get_str("message"))
                .unwrap_or("Playit daemon error.")
                .to_string();
            LifecyclePayload {
                lifecycle: PlayitLifecycle::Error(msg),
                tunnels: None,
                pending_tunnels: None,
                notices: None,
                account_status: None,
                agent_id: None,
                login_link: None,
            }
        }
        "running" => {
            let tunnels = data
                .and_then(|d| d.get_array("tunnels"))
                .map(|arr| {
                    arr.iter()
                        .filter_map(|t| {
                            let id = t.get_str("id").unwrap_or("").to_string();
                            let display_address = t.get_str("display_address")?.to_string();
                            let destination = t.get_str("destination").unwrap_or("").to_string();
                            let is_disabled = t.get_bool("is_disabled").unwrap_or(false);
                            let disabled_reason =
                                t.get_str("disabled_reason").map(str::to_string);
                            let kind = classify_tunnel(&display_address, &destination);
                            Some(PlayitTunnel {
                                id,
                                display_address,
                                destination,
                                is_disabled,
                                disabled_reason,
                                kind,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let pending_tunnels = data
                .and_then(|d| d.get_array("pending_tunnels"))
                .map(|arr| {
                    arr.iter()
                        .filter_map(|p| {
                            Some(PlayitPendingTunnel {
                                id: p.get_str("id")?.to_string(),
                                status_msg: p.get_str("status_msg").unwrap_or("").to_string(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let notices = data
                .and_then(|d| d.get_array("notices"))
                .map(|arr| {
                    arr.iter()
                        .filter_map(|n| {
                            Some(PlayitNotice {
                                priority: n.get_str("priority").unwrap_or("").to_string(),
                                message: n.get_str("message")?.to_string(),
                                resolve_link: n.get_str("resolve_link").map(str::to_string),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let account_status = data
                .and_then(|d| d.get_str("account_status"))
                .map(str::to_string);
            let agent_id = data.and_then(|d| d.get_str("agent_id")).map(str::to_string);
            let login_link = data.map(|d| d.get_str("login_link").map(str::to_string));

            LifecyclePayload {
                lifecycle: PlayitLifecycle::Running,
                tunnels: Some(tunnels),
                pending_tunnels: Some(pending_tunnels),
                notices: Some(notices),
                account_status,
                agent_id,
                login_link,
            }
        }
        _ => LifecyclePayload {
            lifecycle: PlayitLifecycle::Starting,
            tunnels: None,
            pending_tunnels: None,
            notices: None,
            account_status: None,
            agent_id: None,
            login_link: None,
        },
    }
}

/// Parse `POST https://api.playit.gg/claim/setup` response.
pub fn parse_claim_setup_response(json_text: &str) -> Result<String, String> {
    let root = parse_json(json_text.trim())?;
    let status = root.get_str("status").unwrap_or("");
    match status {
        "success" => root
            .get_str("data")
            .map(str::to_string)
            .ok_or_else(|| "Missing claim setup data".to_string()),
        "fail" => {
            let reason = root.get_str("data").unwrap_or("Claim setup failed");
            Err(reason.to_string())
        }
        "error" => {
            let msg = root
                .get("data")
                .and_then(|d| d.get_str("message"))
                .unwrap_or("Playit API error");
            Err(msg.to_string())
        }
        other => Err(format!("Unexpected claim setup status: {other}")),
    }
}

/// Parse `POST https://api.playit.gg/claim/exchange` response.
/// Returns `Ok(Some(secret))` when approved, `Ok(None)` when still waiting.
pub fn parse_claim_exchange_response(json_text: &str) -> Result<Option<String>, String> {
    let root = parse_json(json_text.trim())?;
    let status = root.get_str("status").unwrap_or("");
    match status {
        "success" => {
            let secret = root
                .get("data")
                .and_then(|d| d.get_str("secret_key"))
                .ok_or_else(|| "Missing secret_key in exchange response".to_string())?;
            Ok(Some(secret.to_string()))
        }
        "fail" => Ok(None),
        "error" => {
            let msg = root
                .get("data")
                .and_then(|d| d.get_str("message"))
                .unwrap_or("Playit exchange API error");
            Err(msg.to_string())
        }
        other => Err(format!("Unexpected claim exchange status: {other}")),
    }
}

// ---------------------------------------------------------------------------
// Minimal pure-std JSON parser
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Object(map) => map.get(key),
            _ => None,
        }
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            JsonValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match self.get(key)? {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn get_u64(&self, key: &str) -> Option<u64> {
        match self.get(key)? {
            JsonValue::Number(n) if n.is_finite() && *n >= 0.0 => Some(*n as u64),
            _ => None,
        }
    }

    pub fn get_array(&self, key: &str) -> Option<&[JsonValue]> {
        match self.get(key)? {
            JsonValue::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }
}

pub fn parse_json(input: &str) -> Result<JsonValue, String> {
    let mut parser = JsonParser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    let val = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err("Trailing characters after JSON".to_string());
    }
    Ok(val)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        let b = self.peek().ok_or_else(|| "Unexpected end of JSON".to_string())?;
        match b {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(JsonValue::String),
            b't' => self.expect_bytes(b"true", JsonValue::Bool(true)),
            b'f' => self.expect_bytes(b"false", JsonValue::Bool(false)),
            b'n' => self.expect_bytes(b"null", JsonValue::Null),
            b'-' | b'0'..=b'9' => self.parse_number(),
            other => Err(format!("Unexpected JSON byte: 0x{other:02x}")),
        }
    }

    fn expect_bytes(&mut self, lit: &[u8], val: JsonValue) -> Result<JsonValue, String> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(val)
        } else {
            Err("Invalid JSON literal".to_string())
        }
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-') {
                self.pos += 1;
            } else {
                break;
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "Invalid UTF-8 in number".to_string())?;
        let n = s
            .parse::<f64>()
            .map_err(|e| format!("Invalid JSON number '{s}': {e}"))?;
        Ok(JsonValue::Number(n))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err("Expected '\"'".to_string());
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = self.peek().ok_or_else(|| "Unterminated escape".to_string())?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code)
                            && self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u")
                        {
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            let combined =
                                0x10000 + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
                            if let Some(ch) = char::from_u32(combined) {
                                out.push(ch);
                            }
                        } else if let Some(ch) = char::from_u32(u32::from(code)) {
                            out.push(ch);
                        }
                    }
                    _ => return Err("Invalid escape sequence".to_string()),
                }
            } else {
                let rest = std::str::from_utf8(&self.bytes[self.pos..])
                    .map_err(|_| "Invalid UTF-8 in string".to_string())?;
                let ch = rest.chars().next().ok_or_else(|| "Unexpected EOF".to_string())?;
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err("Unterminated JSON string".to_string())
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| "Truncated \\u escape".to_string())?;
        let s = std::str::from_utf8(slice).map_err(|_| "Invalid \\u escape".to_string())?;
        let code = u16::from_str_radix(s, 16).map_err(|_| "Invalid hex in \\u".to_string())?;
        self.pos += 4;
        Ok(code)
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => return Err("Expected ',' or ']' in array".to_string()),
            }
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.pos += 1; // '{'
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err("Expected ':' after object key".to_string());
            }
            self.pos += 1;
            let val = self.parse_value()?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(map));
                }
                _ => return Err("Expected ',' or '}' in object".to_string()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hello_envelope() {
        let line = r#"{"message_kind":"hello","data":{"protocol":{"ipc_version":3,"capabilities":["stream_events"]}}}"#;
        assert_eq!(
            parse_server_envelope(line).unwrap(),
            ServerMessage::Hello { ipc_version: 3 }
        );
    }

    #[test]
    fn parses_running_lifecycle_with_java_and_bedrock_tunnels() {
        let line = r#"{
            "message_kind": "event",
            "data": {
                "ipc_version": 3,
                "event": {
                    "type": "lifecycle",
                    "data": {
                        "state": "running",
                        "data": {
                            "version": "1.0.10",
                            "account_status": "verified",
                            "agent_id": "agent-1",
                            "login_link": null,
                            "start_time": 12345,
                            "tunnels": [
                                {
                                    "id": "t1",
                                    "display_address": "cool-craft.gl.joinmc.link",
                                    "destination": "127.0.0.1:25565",
                                    "is_disabled": false,
                                    "disabled_reason": null
                                },
                                {
                                    "id": "t2",
                                    "display_address": "cool-craft.gl.at.ply.gg:19132",
                                    "destination": "127.0.0.1:19132",
                                    "is_disabled": false,
                                    "disabled_reason": null
                                }
                            ],
                            "pending_tunnels": [],
                            "notices": []
                        }
                    }
                }
            }
        }"#;
        let msg = parse_server_envelope(line).unwrap();
        let mut snap = PlayitSnapshot::default();
        assert!(snap.apply_message(msg));
        assert_eq!(snap.lifecycle, PlayitLifecycle::Running);
        assert_eq!(
            snap.java_tunnel().map(|t| t.display_address.as_str()),
            Some("cool-craft.gl.joinmc.link")
        );
        assert_eq!(
            snap.bedrock_tunnel().map(|t| t.display_address.as_str()),
            Some("cool-craft.gl.at.ply.gg:19132")
        );
    }

    #[test]
    fn parses_subscribe_snapshot_and_stats() {
        let sub = r#"{"message_kind":"response","data":{"ipc_version":3,"request_id":1,"response":{"type":"subscribe","data":{"protocol":{"ipc_version":3,"capabilities":[]},"snapshot":{"status":{"phase":"waiting_for_secret","pid":123,"uptime_secs":1,"version":"1.0","socket_path":"\\\\.\\pipe\\test","secret_path":null,"has_secret":false,"protocol":{"ipc_version":3,"capabilities":[]},"last_error":null},"lifecycle":{"state":"waiting_for_secret"},"stats":{"bytes_in":100,"bytes_out":250,"active_tcp":2,"active_udp":1}}}}}}"#;
        let mut snap = PlayitSnapshot::default();
        assert!(snap.apply_message(parse_server_envelope(sub).unwrap()));
        assert_eq!(snap.lifecycle, PlayitLifecycle::WaitingForSecret);
        assert_eq!(snap.stats.bytes_in, 100);
        assert_eq!(snap.stats.active_udp, 1);
    }

    #[test]
    fn parses_claim_setup_and_exchange() {
        assert_eq!(
            parse_claim_setup_response(r#"{"status":"success","data":"UserAccepted"}"#).unwrap(),
            "UserAccepted"
        );
        assert_eq!(
            parse_claim_exchange_response(r#"{"status":"fail","data":"WaitingForUser"}"#).unwrap(),
            None
        );
        assert_eq!(
            parse_claim_exchange_response(r#"{"status":"success","data":{"secret_key":"abcdef1234"}}"#)
                .unwrap()
                .as_deref(),
            Some("abcdef1234")
        );
    }

    #[test]
    fn encodes_ipc_requests() {
        assert_eq!(
            encode_request(1, &ClientRequest::Subscribe),
            r#"{"ipc_version":3,"request_id":1,"request":{"type":"subscribe"}}"#
        );
        assert_eq!(
            encode_request(2, &ClientRequest::SetSecret("abc".into())),
            r#"{"ipc_version":3,"request_id":2,"request":{"type":"set_secret","secret":"abc"}}"#
        );
    }
}
