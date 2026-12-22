//! Local mock server: serves a collection's requests (or saved examples) via HTTP.

use crate::model::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
enum Seg {
    Lit(String),
    Param,
}

/// Fault injection rule applied to matching mock requests.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct MockFault {
    /// Match method (empty = any).
    pub method: String,
    /// Substring match against the request path (empty = any).
    pub path_contains: String,
    /// Force this HTTP status (with a small JSON fault body).
    pub status: Option<u16>,
    /// Artificial latency before answering.
    pub delay_ms: u64,
    /// Close the connection without any response (simulates network failure).
    pub drop_connection: bool,
}

impl MockFault {
    pub fn matches(&self, method: &str, path: &str) -> bool {
        (self.method.trim().is_empty() || self.method.eq_ignore_ascii_case(method))
            && (self.path_contains.trim().is_empty() || path.contains(self.path_contains.trim()))
    }
}

#[derive(Clone, Debug)]
struct MockRoute {
    method: String,
    segments: Vec<Seg>,
    display_path: String,
    status: u16,
    status_text: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

pub struct MockServer {
    pub port: u16,
    pub route_list: Vec<String>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Derive the mock path template from a request URL:
/// strips scheme+host and query, turns `:param` / `{{var}}` segments into wildcards.
fn path_segments(url: &str) -> (Vec<Seg>, String) {
    let u = url.trim();
    let without_scheme = match u.find("://") {
        Some(i) => {
            let after = &u[i + 3..];
            match after.find('/') {
                Some(j) => &after[j..],
                None => "/",
            }
        }
        None => match u.find('/') {
            Some(j) => &u[j..],
            None => "/",
        },
    };
    let path = without_scheme.split('?').next().unwrap_or("/");
    let mut segs = Vec::new();
    let mut display = String::new();
    for raw in path.split('/') {
        if raw.is_empty() {
            continue;
        }
        let is_param = raw.starts_with(':') || raw.contains("{{");
        if is_param {
            segs.push(Seg::Param);
            display.push_str("/:param");
        } else {
            segs.push(Seg::Lit(raw.to_string()));
            display.push('/');
            display.push_str(raw);
        }
    }
    if display.is_empty() {
        display.push('/');
    }
    (segs, display)
}

fn build_routes(store: &Store, collection_id: &str, folder_id: Option<&str>) -> Vec<MockRoute> {
    let Some(col) = store.find_collection(collection_id) else {
        return Vec::new();
    };
    let requests = col.collect_requests_in(folder_id);
    let mut routes = Vec::new();
    for r in requests {
        let (segments, display_path) = path_segments(&r.spec.url);
        let method = r.spec.method.as_str().to_string();
        if let Some(ex) = r.examples.first() {
            routes.push(MockRoute {
                method,
                segments,
                display_path,
                status: if ex.response.status == 0 {
                    200
                } else {
                    ex.response.status
                },
                status_text: ex.response.status_text.clone(),
                headers: ex.response.headers.clone(),
                body: ex.response.body.clone().into_bytes(),
            });
        } else {
            let body = serde_json::json!({
                "mock": true,
                "request": r.spec.display_name(),
                "method": r.spec.method.as_str(),
                "path": display_path,
            })
            .to_string();
            routes.push(MockRoute {
                method,
                segments,
                display_path,
                status: 200,
                status_text: "OK".into(),
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: body.into_bytes(),
            });
        }
    }
    // Spec-driven mock data: operations from the collection's OpenAPI spec.
    if !col.openapi_spec.trim().is_empty() {
        if let Ok(ops) = crate::contract::spec_operations(&col.openapi_spec) {
            for op in ops {
                let mut segs = Vec::new();
                let mut display = String::new();
                for raw in op.path.split('/') {
                    if raw.is_empty() {
                        continue;
                    }
                    if raw.starts_with('{') && raw.ends_with('}') {
                        segs.push(Seg::Param);
                        display.push_str("/:param");
                    } else {
                        segs.push(Seg::Lit(raw.to_string()));
                        display.push('/');
                        display.push_str(raw);
                    }
                }
                if display.is_empty() {
                    display.push('/');
                }
                let dup = routes
                    .iter()
                    .any(|r| r.method == op.method && r.display_path == display);
                if dup {
                    continue;
                }
                routes.push(MockRoute {
                    method: op.method,
                    segments: segs,
                    display_path: display,
                    status: if op.status == 0 { 200 } else { op.status },
                    status_text: if (200..300).contains(&op.status) {
                        "OK".into()
                    } else {
                        "Error".into()
                    },
                    headers: vec![("Content-Type".into(), op.content_type)],
                    body: op.body.into_bytes(),
                });
            }
        }
    }
    routes
}

impl MockServer {
    /// Start serving mock routes for a collection on `127.0.0.1:port`.
    pub fn start(
        store: &Store,
        collection_id: &str,
        folder_id: Option<&str>,
        port: u16,
    ) -> Result<MockServer, String> {
        Self::start_with_faults(store, collection_id, folder_id, port, Vec::new())
    }

    /// Start the mock server with fault-injection rules applied per request.
    pub fn start_with_faults(
        store: &Store,
        collection_id: &str,
        folder_id: Option<&str>,
        port: u16,
        faults: Vec<MockFault>,
    ) -> Result<MockServer, String> {
        let routes = build_routes(store, collection_id, folder_id);
        if routes.is_empty() {
            return Err("No requests in this collection/folder to mock".into());
        }
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("Could not bind port {port}: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("socket error: {e}"))?;
        let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let routes_shared = Arc::new(routes);
        let routes_for_thread = routes_shared.clone();
        let faults = Arc::new(faults);
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                        handle_connection(stream, &routes_for_thread, &faults);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(8));
                    }
                    Err(_) => break,
                }
            }
        });
        let route_list = routes_shared
            .iter()
            .map(|r| format!("{} {} -> {}", r.method, r.display_path, r.status))
            .collect();
        Ok(MockServer {
            port: actual_port,
            route_list,
            stop,
            handle: Some(handle),
        })
    }
}

fn handle_connection(mut stream: TcpStream, routes: &[MockRoute], faults: &[MockFault]) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end;
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = find_header_end(&buf) {
                    header_end = pos + 4;
                    break;
                }
                if buf.len() > 256 * 1024 {
                    return;
                }
            }
            Err(_) => return,
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let Some(request_line) = lines.next() else {
        return;
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_uppercase();
    let target = parts.next().unwrap_or("/");
    let path = target.split('?').next().unwrap_or("/");

    // Read the body so clients don't see a reset while sending.
    let mut content_length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
            Err(_) => break,
        }
    }

    // Fault injection (delay / dropped connection / forced status).
    let active_fault = faults.iter().find(|f| f.matches(&method, path));
    if let Some(fault) = active_fault {
        if fault.delay_ms > 0 {
            thread::sleep(Duration::from_millis(fault.delay_ms.min(30_000)));
        }
        if fault.drop_connection {
            return;
        }
        if let Some(status) = fault.status {
            let reason = match status {
                400 => "Bad Request",
                401 => "Unauthorized",
                403 => "Forbidden",
                404 => "Not Found",
                429 => "Too Many Requests",
                500 => "Internal Server Error",
                502 => "Bad Gateway",
                503 => "Service Unavailable",
                504 => "Gateway Timeout",
                _ => "Fault",
            };
            let body = serde_json::json!({
                "mockFault": true,
                "status": status,
                "method": method,
                "path": path,
            })
            .to_string();
            let head = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
                if method == "HEAD" { 0 } else { body.len() }
            );
            let mut out = head.into_bytes();
            if method != "HEAD" {
                out.extend_from_slice(body.as_bytes());
            }
            let _ = stream.write_all(&out);
            let _ = stream.flush();
            return;
        }
    }

    // CORS preflight
    if method == "OPTIONS" {
        let resp = "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: *\r\nAccess-Control-Allow-Methods: GET,POST,PUT,PATCH,DELETE,OPTIONS\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(resp.as_bytes());
        let _ = stream.flush();
        return;
    }

    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let lookup_method = if method == "HEAD" {
        "GET"
    } else {
        method.as_str()
    };
    let found = routes.iter().find(|r| {
        r.method == lookup_method
            && r.segments.len() == segs.len()
            && r.segments
                .iter()
                .zip(segs.iter())
                .all(|(seg, got)| match seg {
                    Seg::Param => true,
                    Seg::Lit(lit) => lit == got,
                })
    });

    let response_bytes: Vec<u8> = match found {
        Some(route) => {
            let mut head = format!("HTTP/1.1 {} {}\r\n", route.status, route.status_text);
            let mut has_ct = false;
            for (k, v) in &route.headers {
                if k.eq_ignore_ascii_case("content-length") || k.eq_ignore_ascii_case("connection")
                {
                    continue;
                }
                if k.eq_ignore_ascii_case("content-type") {
                    has_ct = true;
                }
                head.push_str(&format!("{k}: {v}\r\n"));
            }
            if !has_ct && !route.body.is_empty() {
                head.push_str("Content-Type: application/json\r\n");
            }
            head.push_str(&format!(
                "Content-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
                if method == "HEAD" {
                    0
                } else {
                    route.body.len()
                }
            ));
            let mut out = head.into_bytes();
            if method != "HEAD" {
                out.extend_from_slice(&route.body);
            }
            out
        }
        None => {
            let body = serde_json::json!({
                "error": "No mock route matches this request",
                "method": method,
                "path": path,
                "routes": routes.iter().map(|r| format!("{} {} -> {}", r.method, r.display_path, r.status)).collect::<Vec<_>>(),
            })
            .to_string();
            let head = format!(
                "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let mut out = head.into_bytes();
            out.extend_from_slice(body.as_bytes());
            out
        }
    };
    let _ = stream.write_all(&response_bytes);
    let _ = stream.flush();
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_segments_templating() {
        let (segs, display) = path_segments("https://api.test/users/:id/posts?x=1");
        assert_eq!(display, "/users/:param/posts");
        assert_eq!(segs.len(), 3);
        let (segs2, display2) = path_segments("{{base_url}}/health");
        assert_eq!(display2, "/health");
        assert_eq!(segs2.len(), 1);
        let (_, d3) = path_segments("https://x.test");
        assert_eq!(d3, "/");
    }

    #[test]
    fn mock_server_serves_routes() {
        let mut store = Store::seed();
        store.collections[0].items = vec![Node::Request(SavedRequest {
            id: "r1".into(),
            spec: RequestSpec {
                name: "Echo".into(),
                method: Method::GET,
                url: "https://api.test/users/:id".into(),
                ..Default::default()
            },
            examples: vec![Example::new(
                "ok",
                RequestSpec::default(),
                ExampleResponse {
                    status: 201,
                    status_text: "Created".into(),
                    headers: vec![("X-Mock".into(), "yes".into())],
                    body: "{\"hello\":\"mock\"}".into(),
                    duration_ms: 0,
                    size: 0,
                },
            )],
            pinned: false,
        })];
        let server = MockServer::start(&store, &store.collections[0].id, None, 0).unwrap();
        let port = server.port;
        assert_eq!(server.route_list.len(), 1);
        // Use raw TCP to avoid extra deps in tests.
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .write_all(b"GET /users/42 HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        assert!(resp.starts_with("HTTP/1.1 201 Created"), "{resp}");
        assert!(resp.contains("X-Mock: yes"));
        assert!(resp.contains("{\"hello\":\"mock\"}"));

        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .write_all(b"DELETE /users/42 HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        assert!(resp.starts_with("HTTP/1.1 404 Not Found"), "{resp}");
    }
    #[test]
    fn mock_serves_spec_operations_and_faults() {
        let spec = r#"{
          "openapi": "3.0.3",
          "info": {"title": "Mock", "version": "1"},
          "paths": {
            "/pets/{id}": {
              "get": {
                "responses": {
                  "200": {
                    "description": "ok",
                    "content": {
                      "application/json": {
                        "schema": {
                          "type": "object",
                          "properties": {"id": {"type": "integer"}, "name": {"type": "string"}}
                        }
                      }
                    }
                  }
                }
              }
            }
          }
        }"#;
        let mut store = Store::default();
        let mut col = Collection::new("Spec API");
        col.id = "col_spec".into();
        col.openapi_spec = spec.to_string();
        store.collections.push(col);
        let fault = MockFault {
            method: "GET".into(),
            path_contains: "/pets/".into(),
            status: Some(503),
            delay_ms: 25,
            drop_connection: false,
        };
        let mut server =
            MockServer::start_with_faults(&store, "col_spec", None, 0, vec![fault]).unwrap();
        let port = server.port;
        assert!(
            server
                .route_list
                .iter()
                .any(|r| r == "GET /pets/:param -> 200"),
            "{:?}",
            server.route_list
        );
        let call = |method: &str, path: &str| -> String {
            use std::io::{Read, Write};
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                .unwrap();
            let _ = stream.write_all(
                format!("{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            );
            let mut resp = String::new();
            let _ = stream.read_to_string(&mut resp);
            resp
        };
        // Fault matches GET /pets/* -> 503 after a delay.
        let started = std::time::Instant::now();
        let resp = call("GET", "/pets/7");
        assert!(resp.starts_with("HTTP/1.1 503"), "{resp}");
        assert!(resp.contains("mockFault"), "{resp}");
        assert!(started.elapsed().as_millis() >= 20, "delay applied");
        // Other paths still work (404 since not mocked).
        let other = call("GET", "/other");
        assert!(other.starts_with("HTTP/1.1 404"), "{other}");

        // Without faults the spec route serves the sample body.
        server.stop();
        let mut server2 = MockServer::start(&store, "col_spec", None, 0).unwrap();
        let port = server2.port;
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        use std::io::{Read, Write};
        let _ = stream.write_all(b"GET /pets/7 HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
        let mut resp = String::new();
        let _ = stream.read_to_string(&mut resp);
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        assert!(resp.contains("\"name\":\"sample\""), "{resp}");

        // Drop-connection fault closes without a response.
        let drop_fault = MockFault {
            method: String::new(),
            path_contains: "/pets/".into(),
            drop_connection: true,
            ..Default::default()
        };
        server2.stop();
        let server3 =
            MockServer::start_with_faults(&store, "col_spec", None, 0, vec![drop_fault]).unwrap();
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", server3.port)).unwrap();
        let _ = stream.write_all(b"GET /pets/7 HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
        let mut resp = String::new();
        let _ = stream.read_to_string(&mut resp);
        assert!(resp.is_empty(), "expected dropped connection, got {resp:?}");
    }
}
