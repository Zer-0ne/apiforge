//! Local recording HTTP forward proxy ("interceptor").
//!
//! Listens on 127.0.0.1 and accepts plain-HTTP forward-proxy requests
//! (absolute-form `GET http://host/path HTTP/1.1`). Each request is forwarded
//! through a dedicated `reqwest::blocking` client built with `.no_proxy()` so
//! it can never loop back through the app's own configured proxy. Request and
//! response metadata plus a truncated response preview are recorded into a
//! shared capture buffer for the UI.
//!
//! Limitations (by design, reported clearly to clients):
//! - `CONNECT` (HTTPS tunneling) is not supported → 501.
//! - Chunked request bodies are not supported → 501.
//! - Only plain `http://` targets are forwarded; `https://` absolute-form
//!   requests get a 501 explaining that HTTPS needs CONNECT.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Maximum number of entries kept in the capture buffer (oldest dropped first).
pub const MAX_CAPTURE_ENTRIES: usize = 500;
/// Response preview truncation limit (~4 KB).
pub const PREVIEW_LIMIT: usize = 4096;
/// Maximum request head size accepted from a client.
const MAX_HEAD_BYTES: usize = 64 * 1024;
/// Maximum request body size forwarded.
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
/// Maximum number of header lines accepted.
const MAX_HEADER_LINES: usize = 200;

/// Shared capture buffer populated by the proxy and read by the UI.
pub type Capture = Arc<Mutex<Vec<ProxyEntry>>>;

/// Create a fresh empty capture buffer.
pub fn new_capture() -> Capture {
    Arc::new(Mutex::new(Vec::new()))
}

#[derive(Clone, Debug)]
pub struct ProxyEntry {
    pub id: u64,
    pub timestamp_ms: u64,
    pub method: String,
    pub url: String,
    pub status: u16,
    pub content_type: String,
    pub duration_ms: u64,
    pub size_bytes: usize,
    pub request_headers: Vec<(String, String)>,
    pub response_headers: Vec<(String, String)>,
    pub response_preview: String,
}

/// Append an entry to the capture, trimming the oldest entries past the cap.
/// Never called while holding any other lock or doing blocking I/O.
pub fn push_entry(capture: &Capture, entry: ProxyEntry) {
    if let Ok(mut guard) = capture.lock() {
        guard.push(entry);
        if guard.len() > MAX_CAPTURE_ENTRIES {
            let excess = guard.len() - MAX_CAPTURE_ENTRIES;
            guard.drain(0..excess);
        }
    }
}

fn next_id() -> u64 {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn truncate_preview(body: &[u8]) -> String {
    if body.len() <= PREVIEW_LIMIT {
        String::from_utf8_lossy(body).into_owned()
    } else {
        let mut s = String::from_utf8_lossy(&body[..PREVIEW_LIMIT]).into_owned();
        s.push('…');
        s
    }
}

fn is_hop_by_hop(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "connection"
            | "proxy-connection"
            | "keep-alive"
            | "transfer-encoding"
            | "upgrade"
            | "te"
            | "trailer"
            | "proxy-authenticate"
            | "proxy-authorization"
    )
}

/// Header names listed in the `Connection` header are also hop-by-hop.
fn connection_tokens(headers: &[(String, String)]) -> Vec<String> {
    let mut tokens = Vec::new();
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("connection") {
            for tok in v.split(',') {
                let t = tok.trim();
                if !t.is_empty() {
                    tokens.push(t.to_ascii_lowercase());
                }
            }
        }
    }
    tokens
}

fn is_hop_by_hop_with(name: &str, extra: &[String]) -> bool {
    is_hop_by_hop(name) || extra.iter().any(|t| t.eq_ignore_ascii_case(name))
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// Handle returned by `ProxyHandle::start`. Stopping (or dropping) closes the
/// listener and joins the accept thread.
pub struct ProxyHandle {
    pub port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl ProxyHandle {
    /// Bind 127.0.0.1:`port` (0 picks a free port) and start accepting.
    pub fn start(port: u16, capture: Capture) -> Result<ProxyHandle, String> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("Could not bind 127.0.0.1:{port}: {e}"))?;
        let local = listener
            .local_addr()
            .map_err(|e| format!("Could not read listener address: {e}"))?;
        let actual_port = local.port();
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("ApiForge-Proxy/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| format!("Could not build proxy HTTP client: {e}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let handle = thread::Builder::new()
            .name("apiforge-proxy".into())
            .spawn(move || accept_loop(listener, client, capture, stop_thread))
            .map_err(|e| format!("Could not start proxy thread: {e}"))?;
        Ok(ProxyHandle {
            port: actual_port,
            stop,
            handle: Some(handle),
        })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the blocking accept() with a throwaway connection.
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(200));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for ProxyHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept_loop(
    listener: TcpListener,
    client: reqwest::blocking::Client,
    capture: Capture,
    stop: Arc<AtomicBool>,
) {
    loop {
        match listener.accept() {
            Ok((stream, _peer)) => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let cap = capture.clone();
                let cli = client.clone();
                let _ = thread::Builder::new()
                    .name("apiforge-proxy-conn".into())
                    .spawn(move || {
                        let _ = handle_connection(stream, &cli, &cap);
                    });
            }
            Err(_) => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
    // `listener` drops here, so the port is released before `stop()` joins.
}

struct RequestHead {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

fn read_head(reader: &mut BufReader<TcpStream>) -> Result<RequestHead, String> {
    let mut lines: Vec<String> = Vec::new();
    let mut total = 0usize;
    loop {
        let mut buf = Vec::new();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| format!("Failed to read request head: {e}"))?;
        if n == 0 {
            return Err("Connection closed before request head".into());
        }
        total += n;
        if total > MAX_HEAD_BYTES {
            return Err("Request headers too large".into());
        }
        let line = String::from_utf8_lossy(&buf);
        let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
        if trimmed.is_empty() {
            break;
        }
        lines.push(trimmed);
        if lines.len() > MAX_HEADER_LINES {
            return Err("Too many request headers".into());
        }
    }
    let Some(first) = lines.first() else {
        return Err("Empty request".into());
    };
    let mut parts = first.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| "Missing request method".to_string())?
        .to_string();
    let target = parts
        .next()
        .ok_or_else(|| "Missing request target".to_string())?
        .to_string();
    let _version = parts.next().unwrap_or("HTTP/1.1");
    let mut headers = Vec::new();
    for line in lines.iter().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim();
            if k.is_empty() {
                continue;
            }
            headers.push((k.to_string(), v.trim().to_string()));
        }
    }
    Ok(RequestHead {
        method,
        target,
        headers,
    })
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        404 => "Not Found",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        _ => "OK",
    }
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> Result<(), String> {
    let mut out = Vec::with_capacity(body.len() + 160);
    out.extend_from_slice(format!("HTTP/1.1 {} {}\r\n", status, reason_phrase(status)).as_bytes());
    out.extend_from_slice(format!("Content-Type: {content_type}\r\n").as_bytes());
    out.extend_from_slice(format!("Content-Length: {}\r\n", body.len()).as_bytes());
    out.extend_from_slice(b"Connection: close\r\n\r\n");
    out.extend_from_slice(body);
    stream
        .write_all(&out)
        .and_then(|_| stream.flush())
        .map_err(|e| format!("Failed to write response: {e}"))
}

fn simple_error(
    stream: &mut TcpStream,
    capture: &Capture,
    head: &RequestHead,
    url: &str,
    status: u16,
    message: &str,
    started: Instant,
) {
    let body = format!("{message}\n");
    let _ = write_response(stream, status, "text/plain; charset=utf-8", body.as_bytes());
    push_entry(
        capture,
        ProxyEntry {
            id: next_id(),
            timestamp_ms: now_ms(),
            method: head.method.clone(),
            url: url.to_string(),
            status,
            content_type: "text/plain; charset=utf-8".into(),
            duration_ms: started.elapsed().as_millis() as u64,
            size_bytes: body.len(),
            request_headers: head.headers.clone(),
            response_headers: vec![
                ("Content-Type".into(), "text/plain; charset=utf-8".into()),
                ("Content-Length".into(), body.len().to_string()),
            ],
            response_preview: body,
        },
    );
}

fn handle_connection(
    stream: TcpStream,
    client: &reqwest::blocking::Client,
    capture: &Capture,
) -> Result<(), String> {
    let started = Instant::now();
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let mut reader = BufReader::new(stream);

    let head = match read_head(&mut reader) {
        Ok(h) => h,
        Err(e) => {
            let stream = reader.get_mut();
            let _ = write_response(
                stream,
                400,
                "text/plain; charset=utf-8",
                format!("Bad request: {e}\n").as_bytes(),
            );
            return Ok(());
        }
    };

    // CONNECT → HTTPS tunneling is explicitly unsupported.
    if head.method.eq_ignore_ascii_case("CONNECT") {
        let stream = reader.get_mut();
        simple_error(
            stream,
            capture,
            &head,
            &head.target,
            501,
            "HTTPS tunneling (CONNECT) is not supported by the ApiForge local proxy. Only plain http:// requests can be intercepted.",
            started,
        );
        return Ok(());
    }

    // Resolve the absolute-form target; origin-form falls back to Host.
    let url = if head.target.starts_with("http://") {
        head.target.clone()
    } else if head.target.starts_with("https://") {
        let stream = reader.get_mut();
        simple_error(
            stream,
            capture,
            &head,
            &head.target,
            501,
            "HTTPS requests are not supported by the ApiForge local proxy. Only plain http:// requests can be intercepted.",
            started,
        );
        return Ok(());
    } else if head.target.starts_with('/') {
        match header(&head.headers, "host") {
            Some(host) if !host.trim().is_empty() => {
                format!("http://{}{}", host.trim(), head.target)
            }
            _ => {
                let stream = reader.get_mut();
                simple_error(
                    stream,
                    capture,
                    &head,
                    &head.target,
                    400,
                    "Origin-form request is missing a Host header.",
                    started,
                );
                return Ok(());
            }
        }
    } else {
        let stream = reader.get_mut();
        simple_error(
            stream,
            capture,
            &head,
            &head.target,
            400,
            "Unsupported request target (expected absolute http:// URL or origin-form path).",
            started,
        );
        return Ok(());
    };

    // Request body: Content-Length only; reject chunked clearly.
    let te = header(&head.headers, "transfer-encoding");
    if let Some(te_val) = te {
        if te_val.to_ascii_lowercase().contains("chunked") {
            let stream = reader.get_mut();
            simple_error(
                stream,
                capture,
                &head,
                &url,
                501,
                "Chunked request bodies are not supported by the ApiForge local proxy. Send a Content-Length body instead.",
                started,
            );
            return Ok(());
        }
    }
    let body = if let Some(cl) = header(&head.headers, "content-length") {
        match cl.trim().parse::<usize>() {
            Ok(len) if len <= MAX_BODY_BYTES => {
                let mut buf = vec![0u8; len];
                if let Err(e) = reader.read_exact(&mut buf) {
                    let stream = reader.get_mut();
                    let _ = write_response(
                        stream,
                        400,
                        "text/plain; charset=utf-8",
                        format!("Could not read request body: {e}\n").as_bytes(),
                    );
                    return Ok(());
                }
                buf
            }
            Ok(_) => {
                let stream = reader.get_mut();
                simple_error(
                    stream,
                    capture,
                    &head,
                    &url,
                    413,
                    "Request body exceeds the proxy limit (64 MB).",
                    started,
                );
                return Ok(());
            }
            Err(_) => {
                let stream = reader.get_mut();
                simple_error(
                    stream,
                    capture,
                    &head,
                    &url,
                    400,
                    "Invalid Content-Length header.",
                    started,
                );
                return Ok(());
            }
        }
    } else {
        Vec::new()
    };

    // Build the forwarded request: strip hop-by-hop, Host, Content-Length,
    // Accept-Encoding (let reqwest negotiate + transparently decode) and Expect.
    let req_extra = connection_tokens(&head.headers);
    let mut forwarded: Vec<(String, String)> = Vec::new();
    for (k, v) in &head.headers {
        let lower = k.to_ascii_lowercase();
        if is_hop_by_hop_with(k, &req_extra)
            || matches!(
                lower.as_str(),
                "host" | "content-length" | "accept-encoding" | "expect"
            )
        {
            continue;
        }
        forwarded.push((k.clone(), v.clone()));
    }

    let method = match reqwest::Method::from_bytes(head.method.as_bytes()) {
        Ok(m) => m,
        Err(_) => {
            let stream = reader.get_mut();
            simple_error(
                stream,
                capture,
                &head,
                &url,
                400,
                "Invalid HTTP method.",
                started,
            );
            return Ok(());
        }
    };

    let mut builder = client.request(method, &url);
    for (k, v) in &forwarded {
        builder = builder.header(k.as_str(), v.as_str());
    }
    if !body.is_empty() {
        builder = builder.body(body);
    }
    let result = builder.send();
    let stream = reader.get_mut();
    match result {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let reason = resp.status().canonical_reason().unwrap_or("");
            let mut resp_headers: Vec<(String, String)> = Vec::new();
            for (name, value) in resp.headers() {
                resp_headers.push((
                    name.as_str().to_string(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                ));
            }
            let resp_body = match resp.bytes() {
                Ok(b) => b.to_vec(),
                Err(e) => {
                    simple_error(
                        stream,
                        capture,
                        &head,
                        &url,
                        502,
                        &format!("ApiForge proxy could not read the origin response: {e}"),
                        started,
                    );
                    return Ok(());
                }
            };
            let content_type = header(&resp_headers, "content-type")
                .unwrap_or("")
                .to_string();
            let resp_extra = connection_tokens(&resp_headers);
            // Response headers sent back: strip hop-by-hop, Content-Length and
            // Content-Encoding (reqwest already decoded the body).
            let mut send_headers: Vec<(String, String)> = Vec::new();
            for (k, v) in &resp_headers {
                let lower = k.to_ascii_lowercase();
                if is_hop_by_hop_with(k, &resp_extra)
                    || matches!(lower.as_str(), "content-length" | "content-encoding")
                {
                    continue;
                }
                send_headers.push((k.clone(), v.clone()));
            }
            send_headers.push(("Content-Length".into(), resp_body.len().to_string()));
            send_headers.push(("Connection".into(), "close".into()));

            let mut out = Vec::with_capacity(resp_body.len() + 512);
            out.extend_from_slice(format!("HTTP/1.1 {} {}\r\n", status, reason).as_bytes());
            for (k, v) in &send_headers {
                out.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
            }
            out.extend_from_slice(b"\r\n");
            out.extend_from_slice(&resp_body);
            let _ = stream.write_all(&out).and_then(|_| stream.flush());

            let duration_ms = started.elapsed().as_millis() as u64;
            let entry = ProxyEntry {
                id: next_id(),
                timestamp_ms: now_ms(),
                method: head.method,
                url,
                status,
                content_type,
                duration_ms,
                size_bytes: resp_body.len(),
                request_headers: head.headers,
                response_headers: send_headers,
                response_preview: truncate_preview(&resp_body),
            };
            push_entry(capture, entry);
        }
        Err(e) => {
            simple_error(
                stream,
                capture,
                &head,
                &url,
                502,
                &format!("ApiForge proxy could not reach origin: {e}"),
                started,
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Tiny origin server: echoes "METHOD PATH BODY" as JSON-ish text.
    struct Origin {
        port: u16,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl Origin {
        fn start() -> Origin {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_t = stop.clone();
            let handle = thread::spawn(move || {
                while !stop_t.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = handle_origin(stream);
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Origin {
                port,
                stop,
                handle: Some(handle),
            }
        }

        fn base(&self) -> String {
            format!("http://127.0.0.1:{}", self.port)
        }
    }

    impl Drop for Origin {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn handle_origin(stream: TcpStream) -> std::io::Result<()> {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut reader = BufReader::new(stream);
        let mut lines = Vec::new();
        loop {
            let mut buf = Vec::new();
            let n = reader.read_until(b'\n', &mut buf)?;
            if n == 0 {
                return Ok(());
            }
            let line = String::from_utf8_lossy(&buf).trim().to_string();
            if line.is_empty() {
                break;
            }
            lines.push(line);
        }
        let first = lines.first().cloned().unwrap_or_default();
        let mut parts = first.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("").to_string();
        let mut content_length = 0usize;
        let mut header_x = String::new();
        for l in lines.iter().skip(1) {
            if let Some((k, v)) = l.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse().unwrap_or(0);
                }
                if k.trim().eq_ignore_ascii_case("x-test") {
                    header_x = v.trim().to_string();
                }
            }
        }
        let mut body = vec![0u8; content_length];
        if content_length > 0 {
            reader.read_exact(&mut body)?;
        }
        let body_text = String::from_utf8_lossy(&body);
        let reply_body = format!(
            "{{\"method\":\"{}\",\"path\":\"{}\",\"body\":\"{}\",\"xtest\":\"{}\"}}",
            method,
            path,
            body_text.replace('"', "\\\""),
            header_x
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-Origin: yes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            reply_body.len(),
            reply_body
        );
        let stream = reader.get_mut();
        stream.write_all(resp.as_bytes())?;
        stream.flush()?;
        Ok(())
    }

    fn raw_request(port: u16, req: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        resp
    }

    #[test]
    fn get_through_proxy_returns_origin_body_and_records_entry() {
        let origin = Origin::start();
        let capture = new_capture();
        let proxy = ProxyHandle::start(0, capture.clone()).unwrap();
        let req = format!(
            "GET {}/hello?x=1 HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Test: abc\r\nConnection: close\r\n\r\n",
            origin.base(),
            origin.port
        );
        let resp = raw_request(proxy.port, &req);
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
        assert!(
            resp.to_ascii_lowercase().contains("x-origin: yes"),
            "{resp}"
        );
        assert!(resp.contains("\"method\":\"GET\""), "{resp}");
        assert!(resp.contains("\"path\":\"/hello?x=1\""), "{resp}");
        assert!(resp.contains("\"xtest\":\"abc\""), "{resp}");

        let entries = capture.lock().unwrap().clone();
        assert_eq!(entries.len(), 1);
        let e = &entries[0];
        assert_eq!(e.method, "GET");
        assert_eq!(e.url, format!("{}/hello?x=1", origin.base()));
        assert_eq!(e.status, 200);
        assert_eq!(e.content_type, "application/json");
        assert!(e.size_bytes > 0);
        assert!(e
            .request_headers
            .iter()
            .any(|(k, v)| k == "X-Test" && v == "abc"));
        assert!(e
            .response_headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("x-origin") && v == "yes"));
        assert!(
            e.response_preview.contains("\"method\":\"GET\""),
            "{}",
            e.response_preview
        );
        assert!(!e.response_preview.is_empty());
    }

    #[test]
    fn post_body_is_forwarded_and_recorded() {
        let origin = Origin::start();
        let capture = new_capture();
        let proxy = ProxyHandle::start(0, capture.clone()).unwrap();
        let body = "{\"name\":\"apiforge\"}";
        let req = format!(
            "POST {}/items HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            origin.base(),
            origin.port,
            body.len(),
            body
        );
        let resp = raw_request(proxy.port, &req);
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
        assert!(resp.contains("\"method\":\"POST\""), "{resp}");
        assert!(resp.contains("\"path\":\"/items\""), "{resp}");
        assert!(resp.contains("apiforge"), "{resp}");

        let entries = capture.lock().unwrap().clone();
        assert_eq!(entries.len(), 1);
        let e = &entries[0];
        assert_eq!(e.method, "POST");
        assert_eq!(e.status, 200);
        assert!(e
            .request_headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v == "application/json"));
        assert!(
            e.response_preview.contains("apiforge"),
            "{}",
            e.response_preview
        );
    }

    #[test]
    fn capture_starts_empty_and_is_capped() {
        // "none": fresh capture has no entries.
        let capture = new_capture();
        assert!(capture.lock().unwrap().is_empty());

        // "max": pushing past MAX_CAPTURE_ENTRIES drops the oldest entries.
        for i in 0..(MAX_CAPTURE_ENTRIES + 5) {
            push_entry(
                &capture,
                ProxyEntry {
                    id: i as u64,
                    timestamp_ms: i as u64,
                    method: "GET".into(),
                    url: format!("http://example.test/{i}"),
                    status: 200,
                    content_type: "text/plain".into(),
                    duration_ms: 1,
                    size_bytes: 0,
                    request_headers: Vec::new(),
                    response_headers: Vec::new(),
                    response_preview: String::new(),
                },
            );
        }
        let entries = capture.lock().unwrap().clone();
        assert_eq!(entries.len(), MAX_CAPTURE_ENTRIES);
        assert_eq!(entries.first().unwrap().id, 5);
        assert_eq!(entries.last().unwrap().id, (MAX_CAPTURE_ENTRIES + 4) as u64);
    }

    #[test]
    fn preview_is_truncated_around_4kb() {
        let small = truncate_preview(b"hello");
        assert_eq!(small, "hello");
        let big = vec![b'a'; PREVIEW_LIMIT + 5000];
        let p = truncate_preview(&big);
        assert!(p.ends_with('…'));
        assert!(p.len() <= PREVIEW_LIMIT + '…'.len_utf8());
        assert!(p.len() >= PREVIEW_LIMIT);
    }

    #[test]
    fn stop_closes_listener() {
        let origin = Origin::start();
        let capture = new_capture();
        let mut proxy = ProxyHandle::start(0, capture.clone()).unwrap();
        let port = proxy.port;
        let req = format!(
            "GET {}/ HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            origin.base(),
            origin.port
        );
        let resp = raw_request(port, &req);
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
        proxy.stop();
        let err = TcpStream::connect(("127.0.0.1", port)).unwrap_err();
        assert!(
            matches!(
                err.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::TimedOut
            ),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn connect_returns_501() {
        let capture = new_capture();
        let proxy = ProxyHandle::start(0, capture.clone()).unwrap();
        let resp = raw_request(
            proxy.port,
            "CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\n\r\n",
        );
        assert!(resp.starts_with("HTTP/1.1 501 Not Implemented"), "{resp}");
        assert!(resp.contains("CONNECT"), "{resp}");
        let entries = capture.lock().unwrap().clone();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].method, "CONNECT");
        assert_eq!(entries[0].status, 501);
    }

    #[test]
    fn malformed_request_does_not_kill_accept_loop() {
        let origin = Origin::start();
        let capture = new_capture();
        let proxy = ProxyHandle::start(0, capture.clone()).unwrap();
        let bad = raw_request(proxy.port, "GARBAGE\r\n\r\n");
        assert!(bad.starts_with("HTTP/1.1 400 Bad Request"), "{bad}");
        // Proxy still serves valid requests afterwards.
        let req = format!(
            "GET {}/after HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            origin.base(),
            origin.port
        );
        let resp = raw_request(proxy.port, &req);
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
        assert!(resp.contains("/after"), "{resp}");
    }

    #[test]
    fn chunked_request_body_is_rejected_clearly() {
        let origin = Origin::start();
        let capture = new_capture();
        let proxy = ProxyHandle::start(0, capture.clone()).unwrap();
        let req = format!(
            "POST {}/chunk HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
            origin.base(),
            origin.port
        );
        let resp = raw_request(proxy.port, &req);
        assert!(resp.starts_with("HTTP/1.1 501 Not Implemented"), "{resp}");
        assert!(resp.contains("Chunked"), "{resp}");
        let entries = capture.lock().unwrap().clone();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].status, 501);
    }

    #[test]
    fn unreachable_origin_returns_502_and_records() {
        // Bind then drop a listener to get a port that refuses connections.
        let tmp = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let dead_port = tmp.local_addr().unwrap().port();
        drop(tmp);
        let capture = new_capture();
        let proxy = ProxyHandle::start(0, capture.clone()).unwrap();
        let req = format!(
            "GET http://127.0.0.1:{dead_port}/nope HTTP/1.1\r\nHost: 127.0.0.1:{dead_port}\r\nConnection: close\r\n\r\n"
        );
        let resp = raw_request(proxy.port, &req);
        assert!(resp.starts_with("HTTP/1.1 502 Bad Gateway"), "{resp}");
        let entries = capture.lock().unwrap().clone();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].status, 502);
    }
}
