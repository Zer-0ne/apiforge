//! GraphQL subscriptions over WebSocket using the `graphql-transport-ws` sub-protocol.

use std::time::{Duration, Instant};

pub struct GqlWsClient {
    ws: tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GqlWsEvent {
    Next(String),
    Error(String),
    Complete,
    Other(String),
}

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// `http(s)://` endpoints are mapped to `ws(s)://`; other URLs pass through.
pub fn ws_url_from_http(url: &str) -> String {
    let u = url.trim();
    if let Some(r) = u.strip_prefix("https://") {
        format!("wss://{r}")
    } else if let Some(r) = u.strip_prefix("http://") {
        format!("ws://{r}")
    } else {
        u.to_string()
    }
}

impl GqlWsClient {
    /// Opens the WebSocket (sub-protocol `graphql-transport-ws`) and performs the
    /// `connection_init` / `connection_ack` handshake.
    pub fn connect(url: &str, headers: &[(String, String)]) -> Result<GqlWsClient, String> {
        use tungstenite::client::IntoClientRequest;
        let ws_url = ws_url_from_http(url);
        if ws_url.is_empty() {
            return Err("GraphQL subscriptions: endpoint URL is empty".into());
        }
        let mut req = ws_url
            .as_str()
            .into_client_request()
            .map_err(|e| format!("Invalid WebSocket URL \"{ws_url}\": {e}"))?;
        req.headers_mut().insert(
            "Sec-WebSocket-Protocol",
            tungstenite::http::HeaderValue::from_static("graphql-transport-ws"),
        );
        for (k, v) in headers {
            if let (Ok(name), Ok(val)) = (
                tungstenite::http::header::HeaderName::from_bytes(k.as_bytes()),
                tungstenite::http::HeaderValue::from_str(v),
            ) {
                req.headers_mut().insert(name, val);
            }
        }
        let (mut ws, _resp) = tungstenite::connect(req)
            .map_err(|e| format!("GraphQL WS connect failed ({ws_url}): {e}"))?;
        match ws.get_mut() {
            tungstenite::stream::MaybeTlsStream::Plain(t) => {
                t.set_read_timeout(Some(Duration::from_millis(120))).ok();
                t.set_nodelay(true).ok();
            }
            tungstenite::stream::MaybeTlsStream::Rustls(t) => {
                let tcp = t.get_mut();
                tcp.set_read_timeout(Some(Duration::from_millis(120))).ok();
                tcp.set_nodelay(true).ok();
            }
            _ => {}
        }
        ws.send(tungstenite::Message::Text(
            "{\"type\":\"connection_init\",\"payload\":{}}".into(),
        ))
        .map_err(|e| format!("connection_init send failed: {e}"))?;
        let start = Instant::now();
        loop {
            match ws.read() {
                Ok(tungstenite::Message::Text(t)) => {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) {
                        match v.get("type").and_then(|x| x.as_str()).unwrap_or("") {
                            "connection_ack" => break,
                            "ping" => {
                                let pong = serde_json::json!({
                                    "type": "pong",
                                    "payload": v.get("payload").cloned().unwrap_or(serde_json::Value::Null)
                                });
                                ws.send(tungstenite::Message::Text(pong.to_string().into()))
                                    .map_err(|e| format!("pong send failed: {e}"))?;
                            }
                            "connection_error" | "error" => {
                                return Err(format!(
                                    "Server rejected connection_init: {}",
                                    v.get("payload").unwrap_or(&serde_json::Value::Null)
                                ));
                            }
                            _ => {}
                        }
                    }
                }
                Ok(tungstenite::Message::Ping(p)) => {
                    ws.send(tungstenite::Message::Pong(p))
                        .map_err(|e| format!("pong send failed: {e}"))?;
                }
                Ok(tungstenite::Message::Close(_)) => {
                    return Err("Server closed WebSocket before connection_ack".into())
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    if start.elapsed() > Duration::from_secs(8) {
                        return Err("Timed out waiting for connection_ack".into());
                    }
                }
                Err(e) => return Err(format!("WS read failed: {e}")),
            }
        }
        Ok(GqlWsClient { ws })
    }

    /// Sends a `subscribe` operation with the given GraphQL document and JSON variables.
    pub fn subscribe(&mut self, query: &str, variables_json: &str) -> Result<(), String> {
        if query.trim().is_empty() {
            return Err("Subscription query is empty".into());
        }
        let vars: serde_json::Value = if variables_json.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(variables_json)
                .map_err(|e| format!("Variables are not valid JSON: {e}"))?
        };
        let msg = serde_json::json!({
            "id": "1",
            "type": "subscribe",
            "payload": { "query": query, "variables": vars }
        });
        self.ws
            .send(tungstenite::Message::Text(msg.to_string().into()))
            .map_err(|e| format!("subscribe send failed: {e}"))
    }

    /// Non-blocking poll; returns whatever events arrived within the read timeout.
    pub fn poll(&mut self) -> Result<Vec<GqlWsEvent>, String> {
        let mut out = Vec::new();
        loop {
            match self.ws.read() {
                Ok(tungstenite::Message::Text(t)) => {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) {
                        let ty = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
                        let pretty_payload = || {
                            let p = v.get("payload").cloned().unwrap_or(serde_json::Value::Null);
                            serde_json::to_string_pretty(&p).unwrap_or_else(|_| p.to_string())
                        };
                        match ty {
                            "next" => out.push(GqlWsEvent::Next(pretty_payload())),
                            "error" => out.push(GqlWsEvent::Error(pretty_payload())),
                            "complete" => {
                                out.push(GqlWsEvent::Complete);
                                return Ok(out);
                            }
                            "ping" => {
                                let pong = serde_json::json!({
                                    "type": "pong",
                                    "payload": v.get("payload").cloned().unwrap_or(serde_json::Value::Null)
                                });
                                self.ws
                                    .send(tungstenite::Message::Text(pong.to_string().into()))
                                    .map_err(|e| format!("pong send failed: {e}"))?;
                            }
                            "pong" | "ka" => {}
                            other => out.push(GqlWsEvent::Other(other.to_string())),
                        }
                    }
                }
                Ok(tungstenite::Message::Ping(p)) => {
                    self.ws.send(tungstenite::Message::Pong(p)).map_err(err)?;
                }
                Ok(tungstenite::Message::Close(_)) => {
                    return Err("Server closed the subscription".into())
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    break;
                }
                Err(tungstenite::Error::ConnectionClosed)
                | Err(tungstenite::Error::AlreadyClosed) => {
                    return Err("Server closed the connection".into())
                }
                Err(e) => return Err(format!("WS read failed: {e}")),
            }
        }
        Ok(out)
    }

    /// Sends `complete` and closes the WebSocket.
    pub fn close(&mut self) {
        let msg = serde_json::json!({ "id": "1", "type": "complete" });
        let _ = self
            .ws
            .send(tungstenite::Message::Text(msg.to_string().into()));
        let _ = self.ws.close(None);
        let _ = self.ws.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_http_schemes_to_ws() {
        assert_eq!(
            ws_url_from_http("http://localhost:4000/graphql"),
            "ws://localhost:4000/graphql"
        );
        assert_eq!(
            ws_url_from_http("https://api.example.com/graphql"),
            "wss://api.example.com/graphql"
        );
        assert_eq!(
            ws_url_from_http("wss://already.example/graphql"),
            "wss://already.example/graphql"
        );
        assert_eq!(ws_url_from_http("  ws://x/y  "), "ws://x/y");
    }

    #[test]
    fn live_handshake_subscribe_and_events() {
        use tungstenite::Message;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept_hdr(
                stream,
                |req: &tungstenite::handshake::server::Request,
                 mut resp: tungstenite::handshake::server::Response| {
                    let proto = req
                        .headers()
                        .get("sec-websocket-protocol")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    assert_eq!(proto, "graphql-transport-ws");
                    assert_eq!(
                        req.headers()
                            .get("authorization")
                            .and_then(|v| v.to_str().ok()),
                        Some("Bearer test-token")
                    );
                    resp.headers_mut().insert(
                        tungstenite::http::header::HeaderName::from_static(
                            "sec-websocket-protocol",
                        ),
                        tungstenite::http::HeaderValue::from_static("graphql-transport-ws"),
                    );
                    Ok(resp)
                },
            )
            .unwrap();
            let init = ws.read().unwrap().into_text().unwrap();
            assert!(init.contains("connection_init"), "{init}");
            ws.send(Message::Text("{\"type\":\"connection_ack\"}".into()))
                .unwrap();
            let sub = ws.read().unwrap().into_text().unwrap();
            assert!(sub.contains("\"subscribe\""), "{sub}");
            assert!(sub.contains("\"query\":\"subscription { tick }\""), "{sub}");
            ws.send(Message::Text(
                "{\"type\":\"next\",\"id\":\"1\",\"payload\":{\"data\":{\"tick\":1}}}".into(),
            ))
            .unwrap();
            // protocol ping must be answered with pong (client handles while polling)
            ws.send(Message::Text("{\"type\":\"ping\"}".into()))
                .unwrap();
            let pong = ws.read().unwrap().into_text().unwrap();
            assert!(pong.contains("\"pong\""), "{pong}");
            ws.send(Message::Text(
                "{\"type\":\"next\",\"id\":\"1\",\"payload\":{\"data\":{\"tick\":2}}}".into(),
            ))
            .unwrap();
            ws.send(Message::Text("{\"type\":\"complete\",\"id\":\"1\"}".into()))
                .unwrap();
        });
        let mut c = GqlWsClient::connect(
            &format!("http://{addr}/graphql"),
            &[("Authorization".into(), "Bearer test-token".into())],
        )
        .unwrap();
        c.subscribe("subscription { tick }", "{}").unwrap();
        let mut log = Vec::new();
        let mut complete = false;
        for _ in 0..80 {
            let evs = c.poll().unwrap();
            for ev in evs {
                if ev == GqlWsEvent::Complete {
                    complete = true;
                }
                log.push(ev);
            }
            if complete {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        server.join().unwrap();
        assert!(
            log.iter()
                .any(|e| matches!(e, GqlWsEvent::Next(s) if s.contains("\"tick\": 1"))),
            "{log:?}"
        );
        assert!(
            log.iter()
                .any(|e| matches!(e, GqlWsEvent::Next(s) if s.contains("\"tick\": 2"))),
            "{log:?}"
        );
        assert!(complete);
    }
}
