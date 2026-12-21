//! Server-Sent Events (text/event-stream) live reader.

use crate::http::{PreparedBody, PreparedRequest};
use crate::model::Settings;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub enum SseEvent {
    Open {
        status: u16,
        content_type: String,
    },
    Message {
        event: String,
        id: String,
        data: String,
    },
    Closed(String),
}

/// Incremental SSE parser: feed one line at a time; yields a message on the blank line.
#[derive(Default)]
pub struct SseParser {
    pub event: String,
    pub id: String,
    data: Vec<String>,
}

impl SseParser {
    /// Returns Some((event, id, data)) when the current event is complete.
    pub fn push_line(&mut self, line: &str) -> Option<(String, String, String)> {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            if self.data.is_empty() && self.event.is_empty() {
                return None;
            }
            let event = if self.event.is_empty() {
                "message".to_string()
            } else {
                std::mem::take(&mut self.event)
            };
            let id = std::mem::take(&mut self.id);
            let data = std::mem::take(&mut self.data).join("\n");
            return Some((event, id, data));
        }
        if line.starts_with(':') {
            return None; // comment / heartbeat
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => self.event = value.to_string(),
            "data" => self.data.push(value.to_string()),
            "id" => self.id = value.to_string(),
            _ => {} // retry and unknown fields are ignored
        }
        None
    }
}

/// Blocking worker: opens the request and streams SSE messages to `tx` until the
/// server closes, an error occurs, or `stop` is set.
pub fn run(
    prepared: PreparedRequest,
    settings: Settings,
    stop: Arc<AtomicBool>,
    tx: Sender<SseEvent>,
) {
    // Long timeout: we want the stream to stay open; stop flag handles shutdown.
    let client = match crate::http::build_client(&settings, 86_400) {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(SseEvent::Closed(format!("Client setup failed: {e}")));
            return;
        }
    };
    let method =
        reqwest::Method::from_bytes(prepared.method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut rb = client
        .request(method, &prepared.url)
        .header("Accept", "text/event-stream");
    for (k, v) in &prepared.headers {
        rb = rb.header(k, v);
    }
    if let PreparedBody::Bytes(b) = &prepared.body {
        rb = rb.body(b.clone());
    }
    let resp = match rb.send() {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(SseEvent::Closed(format!("Connection failed: {e}")));
            return;
        }
    };
    let status = resp.status().as_u16();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let _ = tx.send(SseEvent::Open {
        status,
        content_type: content_type.clone(),
    });
    if status == 204 {
        let _ = tx.send(SseEvent::Closed("Stream closed (204 No Content)".into()));
        return;
    }
    if !content_type.is_empty()
        && !content_type
            .to_ascii_lowercase()
            .contains("text/event-stream")
    {
        let _ = tx.send(SseEvent::Closed(format!(
            "Not an SSE stream: server returned Content-Type {content_type} (HTTP {status})"
        )));
        return;
    }
    let reader = BufReader::new(resp);
    let mut parser = SseParser::default();
    for line in reader.lines() {
        if stop.load(Ordering::Relaxed) {
            let _ = tx.send(SseEvent::Closed("Stopped".into()));
            return;
        }
        match line {
            Ok(l) => {
                if let Some((event, id, data)) = parser.push_line(&l) {
                    let _ = tx.send(SseEvent::Message { event, id, data });
                }
            }
            Err(e) => {
                let _ = tx.send(SseEvent::Closed(format!("Stream error: {e}")));
                return;
            }
        }
    }
    if stop.load(Ordering::Relaxed) {
        let _ = tx.send(SseEvent::Closed("Stopped".into()));
    } else {
        let _ = tx.send(SseEvent::Closed("Stream ended by server".into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_handles_multiline_data_comments_and_ids() {
        let mut p = SseParser::default();
        assert_eq!(p.push_line(": keepalive comment"), None);
        assert_eq!(p.push_line("event: tick"), None);
        assert_eq!(p.push_line("id: 42"), None);
        assert_eq!(p.push_line("data: line one"), None);
        assert_eq!(p.push_line("data:line two"), None);
        assert_eq!(
            p.push_line(""),
            Some(("tick".into(), "42".into(), "line one\nline two".into()))
        );
        // default event name + no id
        assert_eq!(p.push_line("data: hello"), None);
        assert_eq!(
            p.push_line(""),
            Some(("message".into(), "".into(), "hello".into()))
        );
        // blank line with no data -> nothing
        assert_eq!(p.push_line(""), None);
        assert_eq!(p.push_line("retry: 5000"), None);
        // CRLF trimming
        assert_eq!(p.push_line("data: crlf\r"), None);
        assert_eq!(
            p.push_line("\r"),
            Some(("message".into(), "".into(), "crlf".into()))
        );
    }
}
