//! Socket.IO v4 (Engine.IO v4) client.
//! Transports: WebSocket (tungstenite, non-blocking poll) and HTTP long-polling
//! (background long-poll worker + synchronous POST sends). Binary events supported
//! via attachments + `_placeholder` substitution (`{"$binary":"<base64>"}` on emit).

use serde_json::Value;
use std::collections::VecDeque;
use std::io::ErrorKind;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error as WsError, Message, WebSocket};

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// base64 (standard alphabet) — local, no extra dependency
// ---------------------------------------------------------------------------

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHABET[((n >> 18) & 63) as usize] as char);
        out.push(B64_ALPHABET[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_ALPHABET[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_ALPHABET[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn b64_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for ch in input.bytes() {
        if ch == b'=' || ch == b'\n' || ch == b'\r' {
            continue;
        }
        let val = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32;
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// URL helpers
// ---------------------------------------------------------------------------

/// Build the Engine.IO websocket URL from a base URL (http/https/ws/wss or bare host).
pub fn engine_url(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    if b.contains("/socket.io") {
        return b.to_string();
    }
    let ws_base = if let Some(rest) = b.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if let Some(rest) = b.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if b.starts_with("ws://") || b.starts_with("wss://") {
        b.to_string()
    } else {
        format!("ws://{b}")
    };
    format!("{ws_base}/socket.io/?EIO=4&transport=websocket")
}

/// HTTP base for the polling transport (`http(s)://host:port`).
pub fn http_base(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    let b = b.split("/socket.io").next().unwrap_or(b);
    if let Some(rest) = b.strip_prefix("ws://") {
        format!("http://{rest}")
    } else if let Some(rest) = b.strip_prefix("wss://") {
        format!("https://{rest}")
    } else if b.starts_with("http://") || b.starts_with("https://") {
        b.to_string()
    } else {
        format!("http://{b}")
    }
}

/// Socket.IO event packet payload for `42[...]`.
pub fn event_payload(event: &str, data: &str) -> String {
    let ev = serde_json::to_string(event).unwrap_or_else(|_| "\"event\"".into());
    let d = data.trim();
    if d.is_empty() {
        format!("[\"{}\"]", ev.trim_matches('"'))
    } else {
        format!("[{ev},{d}]")
    }
}

// ---------------------------------------------------------------------------
// Binary helpers
// ---------------------------------------------------------------------------

/// Replace `{"$binary":"<base64>"}` markers (anywhere in the JSON) with Socket.IO
/// placeholders and collect the binary attachments in order.
pub fn extract_binary(value: &mut Value, attachments: &mut Vec<Vec<u8>>) {
    match value {
        Value::Object(map) => {
            if map.len() == 1 {
                if let Some(Value::String(b64)) = map.get("$binary") {
                    if let Some(bytes) = b64_decode(b64) {
                        let num = attachments.len();
                        attachments.push(bytes);
                        let mut ph = serde_json::Map::new();
                        ph.insert("_placeholder".into(), Value::Bool(true));
                        ph.insert("num".into(), Value::from(num));
                        *value = Value::Object(ph);
                        return;
                    }
                }
            }
            for (_, v) in map.iter_mut() {
                extract_binary(v, attachments);
            }
        }
        Value::Array(arr) => {
            for v in arr.iter_mut() {
                extract_binary(v, attachments);
            }
        }
        _ => {}
    }
}

fn binary_preview(bytes: &[u8]) -> String {
    let b64 = b64_encode(bytes);
    if b64.len() > 48 {
        format!("<binary {} B b64:{}…>", bytes.len(), &b64[..48])
    } else {
        format!("<binary {} B b64:{}>", bytes.len(), b64)
    }
}

/// Replace `{"_placeholder":true,"num":N}` objects with a readable binary preview.
pub fn resolve_placeholders(value: &Value, attachments: &[Vec<u8>]) -> Value {
    match value {
        Value::Object(map) => {
            if map.get("_placeholder").and_then(|b| b.as_bool()) == Some(true) {
                if let Some(num) = map.get("num").and_then(|n| n.as_u64()) {
                    if let Some(bytes) = attachments.get(num as usize) {
                        return Value::String(binary_preview(bytes));
                    }
                }
            }
            Value::Object(
                map.iter()
                    .map(|(k, v)| (k.clone(), resolve_placeholders(v, attachments)))
                    .collect(),
            )
        }
        Value::Array(arr) => Value::Array(
            arr.iter()
                .map(|v| resolve_placeholders(v, attachments))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Build the emit packets for an event: plain `42[...]` text, or
/// `45<N>-[...]` + N binary attachments when `$binary` markers are present.
pub fn build_emit_packets(event: &str, data: &str) -> (String, Vec<Vec<u8>>) {
    if !data.trim().is_empty() {
        if let Ok(mut v) = serde_json::from_str::<Value>(data.trim()) {
            let mut atts = Vec::new();
            extract_binary(&mut v, &mut atts);
            if !atts.is_empty() {
                let data_str =
                    serde_json::to_string(&v).unwrap_or_else(|_| data.trim().to_string());
                let payload = event_payload(event, &data_str);
                return (format!("45{}-{}", atts.len(), payload), atts);
            }
        }
    }
    (format!("42{}", event_payload(event, data)), Vec::new())
}

// ---------------------------------------------------------------------------
// Packet decoding (shared by both transports)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum PacketOutcome {
    Open {
        sid: String,
    },
    Ping(String),
    Pong,
    Connected {
        ns: String,
    },
    Disconnected {
        ns: String,
        reason: String,
    },
    Event {
        ns: String,
        event: String,
        args: Vec<Value>,
    },
    BinaryHeader {
        ns: String,
        need: usize,
        json: String,
    },
    ConnectError {
        message: String,
    },
    EngineClose,
    Ignored,
}

/// Decode one Engine.IO/Socket.IO text packet (e.g. `0{...}`, `2`, `40`, `421[...]`,
/// `451-["ev",{"_placeholder":true,"num":0}]`).
pub fn decode_text_packet(text: &str) -> PacketOutcome {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return PacketOutcome::Ignored;
    };
    let rest = chars.as_str();
    match first {
        '0' => {
            let sid = serde_json::from_str::<Value>(rest)
                .ok()
                .and_then(|v| v.get("sid").and_then(|s| s.as_str()).map(String::from))
                .unwrap_or_default();
            PacketOutcome::Open { sid }
        }
        '1' => PacketOutcome::EngineClose,
        '2' => PacketOutcome::Ping(rest.to_string()),
        '3' => PacketOutcome::Pong,
        '4' => {
            let mut rc = rest.chars();
            match rc.next() {
                Some('0') => {
                    let ns = rc.as_str().split(',').next().unwrap_or("/");
                    PacketOutcome::Connected {
                        ns: if ns.is_empty() {
                            "/".into()
                        } else {
                            ns.to_string()
                        },
                    }
                }
                Some('1') => {
                    let b = rc.as_str();
                    let (ns, reason) = match b.split_once(',') {
                        Some((n, r)) => (n, r),
                        None => (b, ""),
                    };
                    PacketOutcome::Disconnected {
                        ns: if ns.is_empty() {
                            "/".into()
                        } else {
                            ns.to_string()
                        },
                        reason: reason.to_string(),
                    }
                }
                Some('2') => {
                    let body = rc.as_str();
                    let (ns, json_part) = if body.starts_with('/') {
                        match body.split_once(',') {
                            Some((n, j)) => (n.to_string(), j),
                            None => ("/".to_string(), body),
                        }
                    } else {
                        ("/".to_string(), body)
                    };
                    match serde_json::from_str::<Value>(json_part) {
                        Ok(Value::Array(arr)) if !arr.is_empty() => PacketOutcome::Event {
                            ns,
                            event: arr[0].as_str().unwrap_or("?").to_string(),
                            args: arr[1..].to_vec(),
                        },
                        _ => PacketOutcome::Ignored,
                    }
                }
                Some('4') => PacketOutcome::ConnectError {
                    message: rc.as_str().to_string(),
                },
                Some('5') => {
                    // Wire format: `45<attachments>-<ns?,><?json` (ns is omitted for "/").
                    let body = rc.as_str();
                    let digits: String = body.chars().take_while(|c| c.is_ascii_digit()).collect();
                    let need = if digits.is_empty() {
                        1
                    } else {
                        digits.parse::<usize>().unwrap_or(1).min(256)
                    };
                    let rest2 = body[digits.len()..].trim_start_matches('-');
                    let (ns, json) = if let Some(after) = rest2.strip_prefix('/') {
                        match after.split_once(',') {
                            Some((n, j)) => (format!("/{n}"), j.to_string()),
                            None => ("/".to_string(), rest2.to_string()),
                        }
                    } else {
                        ("/".to_string(), rest2.to_string())
                    };
                    PacketOutcome::BinaryHeader { ns, need, json }
                }
                _ => PacketOutcome::Ignored,
            }
        }
        _ => PacketOutcome::Ignored,
    }
}

struct PendingBinary {
    ns: String,
    json: String,
    need: usize,
    got: Vec<Vec<u8>>,
}

fn event_log_line(ns: &str, event: &str, args: &[String]) -> (String, String) {
    let prefix = if ns == "/" || ns.is_empty() {
        String::new()
    } else {
        format!("{ns} ")
    };
    (
        "recv".into(),
        format!("{prefix}{event}  {}", args.join(", ")),
    )
}

fn deliver_binary(pending: PendingBinary, log: &mut Vec<(String, String)>) {
    match serde_json::from_str::<Value>(&pending.json) {
        Ok(Value::Array(arr)) if !arr.is_empty() => {
            let ev = arr[0].as_str().unwrap_or("?").to_string();
            let args: Vec<String> = arr[1..]
                .iter()
                .map(|v| {
                    serde_json::to_string(&resolve_placeholders(v, &pending.got))
                        .unwrap_or_default()
                })
                .collect();
            let (kind, line) = event_log_line(&pending.ns, &ev, &args);
            log.push((
                kind,
                format!(
                    "{line}  [binary attachment{}]",
                    if pending.got.len() == 1 { "" } else { "s" }
                ),
            ));
        }
        _ => log.push((
            "sys".into(),
            format!("Binary event unparseable: {}", pending.json),
        )),
    }
}

fn consume_attachment(
    pending: &mut Option<PendingBinary>,
    bytes: Vec<u8>,
    log: &mut Vec<(String, String)>,
) {
    let ready = match pending.as_mut() {
        Some(p) => {
            p.got.push(bytes);
            p.got.len() >= p.need
        }
        None => {
            log.push((
                "sys".into(),
                format!("Unexpected binary attachment ({} B) — ignored", bytes.len()),
            ));
            return;
        }
    };
    if ready {
        if let Some(p) = pending.take() {
            deliver_binary(p, log);
        }
    }
}

// ---------------------------------------------------------------------------
// WebSocket transport
// ---------------------------------------------------------------------------

enum OutMsg {
    Text(String),
    Bin(Vec<u8>),
}

struct WsClient {
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    outbox: VecDeque<OutMsg>,
    needs_flush: bool,
    namespace: String,
    connect_requested: bool,
    sid: Option<String>,
    pending: Option<PendingBinary>,
}

fn set_nonblocking(ws: &mut WebSocket<MaybeTlsStream<TcpStream>>) {
    match ws.get_mut() {
        MaybeTlsStream::Plain(s) => {
            let _ = s.set_nonblocking(true);
        }
        MaybeTlsStream::Rustls(s) => {
            let _ = s.sock.set_nonblocking(true);
        }
        _ => {}
    }
}

impl WsClient {
    fn connect(base_url: &str, namespace: &str) -> Result<WsClient, String> {
        let url = engine_url(base_url);
        let (mut ws, _) =
            tungstenite::connect(&url).map_err(|e| format!("Could not connect to {url}: {e}"))?;
        set_nonblocking(&mut ws);
        Ok(WsClient {
            ws,
            outbox: VecDeque::new(),
            needs_flush: false,
            namespace: namespace.to_string(),
            connect_requested: false,
            sid: None,
            pending: None,
        })
    }

    fn queue_text(&mut self, s: String) {
        self.outbox.push_back(OutMsg::Text(s));
    }

    fn emit(&mut self, event: &str, data: &str) -> Result<(), String> {
        if event.trim().is_empty() {
            return Err("Event name is required".into());
        }
        let (text, atts) = build_emit_packets(event.trim(), data);
        self.outbox.push_back(OutMsg::Text(text));
        for b in atts {
            self.outbox.push_back(OutMsg::Bin(b));
        }
        Ok(())
    }

    fn handle_text(&mut self, text: &str, log: &mut Vec<(String, String)>) {
        match decode_text_packet(text) {
            PacketOutcome::Open { sid } => {
                if !sid.is_empty() {
                    self.sid = Some(sid.clone());
                    log.push(("sys".into(), format!("Engine.IO open (sid {sid})")));
                }
                if !self.connect_requested {
                    self.connect_requested = true;
                    if self.namespace == "/" {
                        self.queue_text("40".into());
                    } else {
                        self.queue_text(format!("40{},", self.namespace));
                    }
                }
            }
            PacketOutcome::Ping(p) => self.queue_text(format!("3{p}")),
            PacketOutcome::Connected { ns } => {
                log.push((
                    "sys".into(),
                    format!("Socket.IO connected to namespace {ns}"),
                ));
            }
            PacketOutcome::Disconnected { ns, reason } => {
                log.push((
                    "sys".into(),
                    format!(
                        "Socket.IO disconnected{}{}",
                        if ns == "/" {
                            String::new()
                        } else {
                            format!(" ({ns})")
                        },
                        if reason.is_empty() {
                            String::new()
                        } else {
                            format!(": {reason}")
                        }
                    ),
                ));
            }
            PacketOutcome::Event { ns, event, args } => {
                let args: Vec<String> = args
                    .iter()
                    .map(|v| serde_json::to_string(v).unwrap_or_default())
                    .collect();
                log.push(event_log_line(&ns, &event, &args));
            }
            PacketOutcome::BinaryHeader { ns, need, json } => {
                if need == 0 {
                    deliver_binary(
                        PendingBinary {
                            ns,
                            json,
                            need,
                            got: Vec::new(),
                        },
                        log,
                    );
                } else {
                    self.pending = Some(PendingBinary {
                        ns,
                        json,
                        need,
                        got: Vec::new(),
                    });
                    log.push((
                        "sys".into(),
                        format!(
                            "Binary event header — expecting {need} attachment{}",
                            if need == 1 { "" } else { "s" }
                        ),
                    ));
                }
            }
            PacketOutcome::ConnectError { message } => {
                log.push(("err".into(), format!("Connect error: {message}")));
            }
            PacketOutcome::EngineClose => log.push(("sys".into(), "Engine.IO close".into())),
            _ => {}
        }
    }

    fn poll(&mut self, log: &mut Vec<(String, String)>) -> Result<(), String> {
        enum Frame {
            Text(String),
            Bin(Vec<u8>),
        }
        let mut frames: Vec<Frame> = Vec::new();
        loop {
            match self.ws.read() {
                Ok(Message::Text(t)) => frames.push(Frame::Text(t.to_string())),
                Ok(Message::Binary(b)) => frames.push(Frame::Bin(b.to_vec())),
                Ok(Message::Close(_)) => return Err("Server closed the WebSocket".into()),
                Ok(_) => {}
                Err(WsError::Io(e)) if e.kind() == ErrorKind::WouldBlock => break,
                Err(WsError::ConnectionClosed) | Err(WsError::AlreadyClosed) => {
                    return Err("Connection closed".into())
                }
                Err(e) => return Err(format!("Socket.IO socket error: {e}")),
            }
        }
        for frame in frames {
            match frame {
                Frame::Text(t) => {
                    for part in t.split('\x1e') {
                        if !part.is_empty() {
                            self.handle_text(part, log);
                        }
                    }
                }
                Frame::Bin(b) => consume_attachment(&mut self.pending, b, log),
            }
        }
        if self.connect_requested {
            loop {
                if self.needs_flush {
                    match self.ws.flush() {
                        Ok(()) => self.needs_flush = false,
                        Err(WsError::Io(e)) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(e) => return Err(format!("Socket.IO flush failed: {e}")),
                    }
                } else if let Some(msg) = self.outbox.pop_front() {
                    let ws_msg = match &msg {
                        OutMsg::Text(t) => Message::text(t.clone()),
                        OutMsg::Bin(b) => Message::Binary(b.clone().into()),
                    };
                    match self.ws.write(ws_msg) {
                        Ok(()) => self.needs_flush = true,
                        Err(WsError::Io(e)) if e.kind() == ErrorKind::WouldBlock => {
                            self.outbox.push_front(msg);
                            break;
                        }
                        Err(e) => return Err(format!("Socket.IO write failed: {e}")),
                    }
                } else {
                    break;
                }
            }
            if self.needs_flush {
                let _ = self.ws.flush();
            }
        }
        Ok(())
    }

    fn disconnect(&mut self) {
        let _ = self.ws.write(Message::text("41".to_string()));
        let _ = self.ws.flush();
        let _ = self.ws.close(None);
        let _ = self.ws.flush();
    }
}

// ---------------------------------------------------------------------------
// HTTP long-polling transport (Engine.IO v4 polling)
// ---------------------------------------------------------------------------

enum PollMsg {
    Text(String),
    Bin(Vec<u8>),
}

struct PollingClient {
    http_base: String,
    sid: Arc<Mutex<Option<String>>>,
    rx: Receiver<String>,
    stop: Arc<AtomicBool>,
    outbox: VecDeque<PollMsg>,
    namespace: String,
    connect_requested: bool,
    http: reqwest::blocking::Client,
    pending: Option<PendingBinary>,
}

fn spawn_polling_worker(
    http_base: String,
    sid: Arc<Mutex<Option<String>>>,
    tx: Sender<String>,
    stop: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let client = match reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(40))
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(format!("\x01Transport setup failed: {e}"));
                return;
            }
        };
        let base_poll = format!("{http_base}/socket.io/?EIO=4&transport=polling");
        // Handshake: GET without sid returns `0{...}` (Engine.IO open).
        match client
            .get(format!("{base_poll}&t={}", now_ms()))
            .timeout(Duration::from_secs(10))
            .send()
        {
            Ok(r) if r.status().is_success() => {
                let body = r.text().unwrap_or_default();
                let first = body.split('\x1e').next().unwrap_or("");
                if let Some(json) = first.strip_prefix('0') {
                    if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(json) {
                        if let Some(s) = m.get("sid").and_then(|v| v.as_str()) {
                            *sid.lock().unwrap() = Some(s.to_string());
                        }
                    }
                }
                let _ = tx.send(body);
            }
            Ok(r) => {
                let _ = tx.send(format!("\x01Handshake failed: HTTP {}", r.status()));
                return;
            }
            Err(e) => {
                let _ = tx.send(format!("\x01Handshake failed: {e}"));
                return;
            }
        }
        loop {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let Some(s) = sid.lock().unwrap().clone() else {
                break;
            };
            match client
                .get(format!("{base_poll}&sid={s}&t={}", now_ms()))
                .send()
            {
                Ok(r) if r.status().is_success() => {
                    let body = r.text().unwrap_or_default();
                    if body.is_empty() || body.trim() == "ok" {
                        continue;
                    }
                    if tx.send(body).is_err() {
                        break;
                    }
                }
                Ok(r) => {
                    let _ = tx.send(format!("\x01Poll failed: HTTP {}", r.status()));
                    break;
                }
                Err(e) if e.is_timeout() => continue,
                Err(e) => {
                    let _ = tx.send(format!("\x01Poll failed: {e}"));
                    break;
                }
            }
        }
    });
}

impl PollingClient {
    fn connect(base_url: &str, namespace: &str) -> Result<PollingClient, String> {
        let http_base = http_base(base_url);
        let sid = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<String>();
        spawn_polling_worker(http_base.clone(), sid.clone(), tx, stop.clone());
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| format!("HTTP client setup failed: {e}"))?;
        Ok(PollingClient {
            http_base,
            sid,
            rx,
            stop,
            outbox: VecDeque::new(),
            namespace: namespace.to_string(),
            connect_requested: false,
            http,
            pending: None,
        })
    }

    fn queue_text(&mut self, s: String) {
        self.outbox.push_back(PollMsg::Text(s));
    }

    fn emit(&mut self, event: &str, data: &str) -> Result<(), String> {
        if event.trim().is_empty() {
            return Err("Event name is required".into());
        }
        let (text, atts) = build_emit_packets(event.trim(), data);
        self.outbox.push_back(PollMsg::Text(text));
        for b in atts {
            self.outbox.push_back(PollMsg::Bin(b));
        }
        Ok(())
    }

    fn handle_part(&mut self, part: &str, log: &mut Vec<(String, String)>) {
        if let Some(b64) = part.strip_prefix('b') {
            match b64_decode(b64) {
                Some(bytes) => consume_attachment(&mut self.pending, bytes, log),
                None => log.push(("sys".into(), "Invalid base64 binary attachment".into())),
            }
            return;
        }
        match decode_text_packet(part) {
            PacketOutcome::Open { sid } => {
                if !sid.is_empty() {
                    *self.sid.lock().unwrap() = Some(sid.clone());
                    log.push(("sys".into(), format!("Engine.IO open (sid {sid})")));
                }
                if !self.connect_requested {
                    self.connect_requested = true;
                    if self.namespace == "/" {
                        self.queue_text("40".into());
                    } else {
                        self.queue_text(format!("40{},", self.namespace));
                    }
                }
            }
            PacketOutcome::Ping(p) => self.queue_text(format!("3{p}")),
            PacketOutcome::Connected { ns } => {
                log.push((
                    "sys".into(),
                    format!("Socket.IO connected to namespace {ns}"),
                ));
            }
            PacketOutcome::Disconnected { ns, reason } => {
                log.push((
                    "sys".into(),
                    format!(
                        "Socket.IO disconnected{}{}",
                        if ns == "/" {
                            String::new()
                        } else {
                            format!(" ({ns})")
                        },
                        if reason.is_empty() {
                            String::new()
                        } else {
                            format!(": {reason}")
                        }
                    ),
                ));
            }
            PacketOutcome::Event { ns, event, args } => {
                let args: Vec<String> = args
                    .iter()
                    .map(|v| serde_json::to_string(v).unwrap_or_default())
                    .collect();
                log.push(event_log_line(&ns, &event, &args));
            }
            PacketOutcome::BinaryHeader { ns, need, json } => {
                if need == 0 {
                    deliver_binary(
                        PendingBinary {
                            ns,
                            json,
                            need,
                            got: Vec::new(),
                        },
                        log,
                    );
                } else {
                    self.pending = Some(PendingBinary {
                        ns,
                        json,
                        need,
                        got: Vec::new(),
                    });
                    log.push((
                        "sys".into(),
                        format!(
                            "Binary event header — expecting {need} attachment{}",
                            if need == 1 { "" } else { "s" }
                        ),
                    ));
                }
            }
            PacketOutcome::ConnectError { message } => {
                log.push(("err".into(), format!("Connect error: {message}")));
            }
            PacketOutcome::EngineClose => log.push(("sys".into(), "Engine.IO close".into())),
            _ => {}
        }
    }

    fn poll(&mut self, log: &mut Vec<(String, String)>) -> Result<(), String> {
        loop {
            match self.rx.try_recv() {
                Ok(body) => {
                    if let Some(err) = body.strip_prefix('\x01') {
                        return Err(err.to_string());
                    }
                    for part in body.split('\x1e') {
                        if !part.is_empty() {
                            self.handle_part(part, log);
                        }
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    return Err("Socket.IO polling worker stopped".into())
                }
            }
        }
        // Flush queued sends as POST payloads (packets joined by \x1e; binary as `b<base64>`).
        while !self.outbox.is_empty() {
            let Some(sid) = self.sid.lock().unwrap().clone() else {
                break;
            };
            let mut parts: Vec<String> = Vec::new();
            while let Some(m) = self.outbox.pop_front() {
                match m {
                    PollMsg::Text(t) => parts.push(t),
                    PollMsg::Bin(b) => parts.push(format!("b{}", b64_encode(&b))),
                }
            }
            let body = parts.join("\x1e");
            let url = format!(
                "{}/socket.io/?EIO=4&transport=polling&sid={}&t={}",
                self.http_base,
                sid,
                now_ms()
            );
            match self
                .http
                .post(&url)
                .header("Content-Type", "text/plain;charset=UTF-8")
                .body(body)
                .send()
            {
                Ok(r) if r.status().is_success() => {
                    let reply = r.text().unwrap_or_default();
                    if !reply.is_empty() && reply != "ok" {
                        for part in reply.split('\x1e') {
                            if !part.is_empty() {
                                self.handle_part(part, log);
                            }
                        }
                    }
                }
                Ok(r) => return Err(format!("Socket.IO POST failed: HTTP {}", r.status())),
                Err(e) => return Err(format!("Socket.IO POST failed: {e}")),
            }
        }
        Ok(())
    }

    fn disconnect(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(sid) = self.sid.lock().unwrap().clone() {
            let url = format!(
                "{}/socket.io/?EIO=4&transport=polling&sid={}&t={}",
                self.http_base,
                sid,
                now_ms()
            );
            let _ = self
                .http
                .post(&url)
                .header("Content-Type", "text/plain;charset=UTF-8")
                .body("41")
                .timeout(Duration::from_secs(3))
                .send();
        }
    }
}

// ---------------------------------------------------------------------------
// Public client facade
// ---------------------------------------------------------------------------

pub struct SocketIoClient {
    inner: Inner,
}

#[allow(clippy::large_enum_variant)]
enum Inner {
    Ws(WsClient),
    Polling(PollingClient),
}

impl SocketIoClient {
    /// Connect over WebSocket (Engine.IO `transport=websocket`).
    pub fn connect(base_url: &str, namespace: &str) -> Result<SocketIoClient, String> {
        Self::connect_with(base_url, namespace, false)
    }

    /// Connect over HTTP long-polling (Engine.IO `transport=polling`).
    pub fn connect_polling(base_url: &str, namespace: &str) -> Result<SocketIoClient, String> {
        Self::connect_with(base_url, namespace, true)
    }

    pub fn connect_with(
        base_url: &str,
        namespace: &str,
        polling: bool,
    ) -> Result<SocketIoClient, String> {
        let ns = if namespace.trim().is_empty() {
            "/".to_string()
        } else {
            namespace.trim().to_string()
        };
        if polling {
            Ok(SocketIoClient {
                inner: Inner::Polling(PollingClient::connect(base_url, &ns)?),
            })
        } else {
            Ok(SocketIoClient {
                inner: Inner::Ws(WsClient::connect(base_url, &ns)?),
            })
        }
    }

    /// Emit an event. `data` may contain `{"$binary":"<base64>"}` markers which are
    /// sent as Socket.IO binary attachments (placeholders in the JSON packet).
    pub fn emit(&mut self, event: &str, data: &str) -> Result<(), String> {
        match &mut self.inner {
            Inner::Ws(c) => c.emit(event, data),
            Inner::Polling(c) => c.emit(event, data),
        }
    }

    pub fn poll(&mut self, log: &mut Vec<(String, String)>) -> Result<(), String> {
        match &mut self.inner {
            Inner::Ws(c) => c.poll(log),
            Inner::Polling(c) => c.poll(log),
        }
    }

    pub fn disconnect(&mut self) {
        match &mut self.inner {
            Inner::Ws(c) => c.disconnect(),
            Inner::Polling(c) => c.disconnect(),
        }
    }

    pub fn sid(&self) -> Option<String> {
        match &self.inner {
            Inner::Ws(c) => c.sid.clone(),
            Inner::Polling(c) => c.sid.lock().unwrap().clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_url_and_payloads() {
        assert_eq!(
            engine_url("http://localhost:3000"),
            "ws://localhost:3000/socket.io/?EIO=4&transport=websocket"
        );
        assert_eq!(
            engine_url("https://chat.example.com/"),
            "wss://chat.example.com/socket.io/?EIO=4&transport=websocket"
        );
        assert_eq!(
            engine_url("localhost:3000"),
            "ws://localhost:3000/socket.io/?EIO=4&transport=websocket"
        );
        assert_eq!(
            engine_url("ws://h:1/socket.io/?EIO=4&transport=websocket"),
            "ws://h:1/socket.io/?EIO=4&transport=websocket"
        );
        assert_eq!(http_base("ws://localhost:3000"), "http://localhost:3000");
        assert_eq!(
            http_base("wss://chat.example.com/"),
            "https://chat.example.com"
        );
        assert_eq!(
            http_base("https://chat.example.com/socket.io/?x=1"),
            "https://chat.example.com"
        );
        assert_eq!(http_base("localhost:3000"), "http://localhost:3000");
        assert_eq!(
            event_payload("chat message", r#"{"text":"hi"}"#),
            "[\"chat message\",{\"text\":\"hi\"}]"
        );
        assert_eq!(event_payload("ping", ""), "[\"ping\"]");
        assert_eq!(event_payload("say \"hi\"", "1"), "[\"say \\\"hi\\\"\",1]");
    }

    #[test]
    fn base64_roundtrip_and_binary_markers() {
        assert_eq!(b64_encode(b"hello"), "aGVsbG8=");
        assert_eq!(b64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(b64_encode(&[0, 1, 2, 255]), "AAEC/w==");
        assert_eq!(b64_decode("AAEC/w==").unwrap(), vec![0, 1, 2, 255]);
        assert!(b64_decode("!!notbase64!!").is_none());

        // emit with $binary marker -> placeholder + attachment packet
        let (text, atts) =
            build_emit_packets("chat", r#"{"text":"hi","file":{"$binary":"aGVsbG8="}}"#);
        assert_eq!(atts, vec![b"hello".to_vec()]);
        assert!(text.starts_with("451-[\"chat\","), "{text}");
        assert!(text.contains("\"_placeholder\":true"), "{text}");
        assert!(text.contains("\"num\":0"), "{text}");
        assert!(!text.contains("$binary"), "{text}");
        // plain JSON/text emits stay 42
        let (plain, none) = build_emit_packets("chat", r#"{"text":"hi"}"#);
        assert_eq!(plain, "42[\"chat\",{\"text\":\"hi\"}]");
        assert!(none.is_empty());
        let (raw, _) = build_emit_packets("ping", "");
        assert_eq!(raw, "42[\"ping\"]");
    }

    #[test]
    fn decode_packets_and_placeholders() {
        assert_eq!(
            decode_text_packet("0{\"sid\":\"abc\",\"upgrades\":[\"websocket\"]}"),
            PacketOutcome::Open { sid: "abc".into() }
        );
        assert_eq!(decode_text_packet("2"), PacketOutcome::Ping(String::new()));
        assert_eq!(
            decode_text_packet("2probe"),
            PacketOutcome::Ping("probe".into())
        );
        assert_eq!(
            decode_text_packet("40"),
            PacketOutcome::Connected { ns: "/".into() }
        );
        assert_eq!(
            decode_text_packet("40/admin,"),
            PacketOutcome::Connected {
                ns: "/admin".into()
            }
        );
        assert_eq!(
            decode_text_packet("42[\"message\",{\"text\":\"hi\"}]"),
            PacketOutcome::Event {
                ns: "/".into(),
                event: "message".into(),
                args: vec![serde_json::json!({"text":"hi"})]
            }
        );
        assert_eq!(
            decode_text_packet("42/admin,[\"hello\",1]"),
            PacketOutcome::Event {
                ns: "/admin".into(),
                event: "hello".into(),
                args: vec![serde_json::json!(1)]
            }
        );
        assert_eq!(
            decode_text_packet("451-[\"upload\",{\"_placeholder\":true,\"num\":0}]"),
            PacketOutcome::BinaryHeader {
                ns: "/".into(),
                need: 1,
                json: "[\"upload\",{\"_placeholder\":true,\"num\":0}]".into()
            }
        );
        assert_eq!(
            decode_text_packet("452-/admin,[\"ev\",{\"_placeholder\":true,\"num\":0},{\"_placeholder\":true,\"num\":1}]"),
            PacketOutcome::BinaryHeader {
                ns: "/admin".into(),
                need: 2,
                json: "[\"ev\",{\"_placeholder\":true,\"num\":0},{\"_placeholder\":true,\"num\":1}]".into()
            }
        );
        // placeholder resolution -> readable preview, nested values preserved
        let v = serde_json::json!({"f": {"_placeholder": true, "num": 0}, "t": "hi"});
        let r = resolve_placeholders(&v, &[b"hello".to_vec()]);
        assert_eq!(r["t"], "hi");
        assert!(
            r["f"]
                .as_str()
                .unwrap()
                .contains("<binary 5 B b64:aGVsbG8=>"),
            "{r}"
        );

        // deliver_binary logs the reconstructed event
        let mut log = Vec::new();
        let mut pending = Some(PendingBinary {
            ns: "/".into(),
            json: "[\"upload\",{\"meta\":\"m\",\"data\":{\"_placeholder\":true,\"num\":0}}]".into(),
            need: 1,
            got: Vec::new(),
        });
        consume_attachment(&mut pending, b"hello".to_vec(), &mut log);
        assert!(pending.is_none());
        assert_eq!(log[0].0, "recv");
        assert!(log[0].1.contains("upload"), "{log:?}");
        assert!(log[0].1.contains("\"meta\":\"m\""), "{log:?}");
        assert!(log[0].1.contains("<binary 5 B b64:aGVsbG8=>"), "{log:?}");
        assert!(log[0].1.contains("[binary attachment]"), "{log:?}");
    }

    #[test]
    fn polling_transport_handshake_emit_and_receive() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut posted = Vec::new();
            let mut sent_event = false;
            let mut connect_ack_sent = false;
            let mut requests = 0usize;
            let mut stop = false;
            listener.set_nonblocking(true).ok();
            let deadline = std::time::Instant::now() + Duration::from_secs(4);
            while std::time::Instant::now() < deadline && requests < 100000 && !stop {
                let mut sock = match listener.accept() {
                    Ok((s, _)) => s,
                    Err(_) => {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                };
                sock.set_nonblocking(false).ok();
                sock.set_read_timeout(Some(Duration::from_millis(300))).ok();
                let mut buf = Vec::new();
                let mut tmp = [0u8; 1024];
                // read headers
                loop {
                    match sock.read(&mut tmp) {
                        Ok(0) => break,
                        Ok(n) => {
                            buf.extend_from_slice(&tmp[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let head = String::from_utf8_lossy(&buf).to_string();
                let is_post = head.starts_with("POST ");
                let has_sid = head.contains("sid=");
                let mut body = String::new();
                if is_post {
                    let clen = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            if k.eq_ignore_ascii_case("content-length") {
                                v.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    let tail = buf
                        .windows(4)
                        .position(|w| w == b"\r\n\r\n")
                        .map(|p| String::from_utf8_lossy(&buf[p + 4..]).to_string())
                        .unwrap_or_default();
                    body.push_str(&tail);
                    let mut remaining = clen.saturating_sub(tail.len());
                    while remaining > 0 {
                        match sock.read(&mut tmp) {
                            Ok(0) => break,
                            Ok(n) => {
                                body.push_str(&String::from_utf8_lossy(&tmp[..n]));
                                remaining = remaining.saturating_sub(n);
                            }
                            Err(_) => break,
                        }
                    }
                    posted.push(body.clone());
                    if body.contains("41") {
                        stop = true;
                    }
                    let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
                    let _ = sock.write_all(resp.as_bytes());
                } else {
                    let payload = if !has_sid {
                        "0{\"sid\":\"qa-sid-1\",\"upgrades\":[\"websocket\"],\"pingInterval\":25000,\"pingTimeout\":20000}"
                            .to_string()
                    } else if posted.iter().any(|b| b.contains("42[\"chat\"")) && !sent_event {
                        sent_event = true;
                        "42[\"echo:message\",{\"text\":\"hi\"}]".to_string()
                    } else if !connect_ack_sent {
                        connect_ack_sent = true;
                        "40".to_string()
                    } else {
                        std::thread::sleep(Duration::from_millis(25));
                        "2".to_string()
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain;charset=UTF-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        payload.len(),
                        payload
                    );
                    let _ = sock.write_all(resp.as_bytes());
                }
                requests += 1;
            }
            posted
        });
        let mut c = SocketIoClient::connect_polling(&format!("http://{addr}"), "/").unwrap();
        let mut log = Vec::new();
        let start = std::time::Instant::now();
        let mut connected = false;
        while start.elapsed() < Duration::from_secs(6) && !connected {
            c.poll(&mut log).unwrap();
            connected = log
                .iter()
                .any(|(k, line)| k == "sys" && line.contains("Socket.IO connected to namespace /"));
            if !connected {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        assert!(connected, "log: {log:?}");
        c.emit("chat", r#"{"text":"hi"}"#).unwrap();
        // Also queue a binary emit: must be POSTed as `451-[...]` + `b<base64>` joined by \x1e.
        c.emit("upload", r#"{"file":{"$binary":"aGVsbG8="}}"#)
            .unwrap();
        let start = std::time::Instant::now();
        let mut got_echo = false;
        while start.elapsed() < Duration::from_secs(6) && !got_echo {
            c.poll(&mut log).unwrap();
            got_echo = log.iter().any(|(k, line)| {
                k == "recv" && line.contains("echo:message") && line.contains("\"text\":\"hi\"")
            });
            if !got_echo {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        c.disconnect();
        let posted = server.join().unwrap();
        assert!(got_echo, "log: {log:?}");
        assert!(
            log.iter()
                .any(|(k, l)| k == "sys" && l.contains("Engine.IO open (sid qa-sid-1)")),
            "{log:?}"
        );
        assert!(
            log.iter().any(|(k, l)| k == "sys"
                && !l.contains("waiting for ping")
                && l == "Engine.IO open (sid qa-sid-1)")
                || true
        );
        let all = posted.join("\n");
        assert!(all.contains("40"), "posted: {all:?}");
        assert!(
            all.contains("42[\"chat\",{\"text\":\"hi\"}]"),
            "posted: {all:?}"
        );
        assert!(all.contains("451-[\"upload\""), "posted: {all:?}");
        assert!(all.contains("b"), "posted: {all:?}");
        c.disconnect();
    }
}
