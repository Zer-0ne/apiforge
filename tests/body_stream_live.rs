//! Live local-TCP tests for large-body streaming to disk and binary save-to-file.

use apiforge::http::{self, HttpResponse, PreparedBody, PreparedRequest};
use apiforge::model::Settings;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::OnceLock;

fn test_home() -> &'static PathBuf {
    static HOME: OnceLock<PathBuf> = OnceLock::new();
    HOME.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!(
            "apiforge-stream-live-{}-{}",
            std::process::id(),
            apiforge::model::now_millis()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("APIFORGE_HOME", &dir);
        dir
    })
}

fn prepared(addr: std::net::SocketAddr) -> PreparedRequest {
    PreparedRequest {
        method: "GET".into(),
        url: format!("http://{addr}/blob"),
        headers: vec![],
        body: PreparedBody::None,
        digest: None,
        ntlm: None,
        body_preview: String::new(),
    }
}

fn body_bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| seed.wrapping_add((i % 251) as u8))
        .collect()
}

/// Spawn a one-shot HTTP server that replies with `body` (with or without Content-Length).
fn serve_once(body: Vec<u8>, content_length: bool) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = sock.read(&mut buf);
        let mut head =
            String::from("HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n");
        if content_length {
            head.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        head.push_str("Connection: close\r\n\r\n");
        sock.write_all(head.as_bytes()).unwrap();
        sock.write_all(&body).unwrap();
        let _ = sock.flush();
    });
    addr
}

#[test]
fn live_send_streams_known_content_length_body_to_disk() {
    let home = test_home();
    let body = body_bytes(5000, 3);
    let addr = serve_once(body.clone(), true);
    let settings = Settings {
        stream_threshold_bytes: 512,
        timeout_secs: 10,
        ..Settings::default()
    };
    let resp: HttpResponse = http::send(&prepared(addr), &settings).unwrap();
    let file = resp.body_file.clone().expect("body_file should be set");
    // The leading 1 MiB prefix stays in memory for scripts/saved examples
    // while the full body lives on disk.
    assert_eq!(resp.body, body);
    assert_eq!(std::fs::read(&file).unwrap(), body);
    assert_eq!(resp.size, body.len());
    let path = PathBuf::from(&file);
    assert!(
        path.starts_with(home.join("downloads")),
        "spill file should live under <data_dir>/downloads: {file}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), body);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn live_send_spills_unknown_length_body_mid_stream() {
    let home = test_home();
    let body = body_bytes(4096, 11);
    let addr = serve_once(body.clone(), false);
    let settings = Settings {
        stream_threshold_bytes: 1024,
        timeout_secs: 10,
        ..Settings::default()
    };
    let resp = http::send(&prepared(addr), &settings).unwrap();
    let file = resp.body_file.clone().expect("body_file should be set");
    assert_eq!(resp.body, body);
    assert_eq!(resp.size, body.len());
    let path = PathBuf::from(&file);
    assert!(path.starts_with(home.join("downloads")));
    assert_eq!(std::fs::read(&path).unwrap(), body);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn live_send_keeps_small_body_in_memory() {
    let _ = test_home();
    let body = body_bytes(200, 5);
    let addr = serve_once(body.clone(), true);
    let settings = Settings {
        stream_threshold_bytes: 4096,
        timeout_secs: 10,
        ..Settings::default()
    };
    let resp = http::send(&prepared(addr), &settings).unwrap();
    assert!(resp.body_file.is_none());
    assert_eq!(resp.body, body);
    assert_eq!(resp.size, body.len());
}

#[test]
fn live_send_never_streams_when_threshold_zero() {
    let _ = test_home();
    let body = body_bytes(3000, 7);
    let addr = serve_once(body.clone(), true);
    let settings = Settings {
        stream_threshold_bytes: 0,
        timeout_secs: 10,
        ..Settings::default()
    };
    let resp = http::send(&prepared(addr), &settings).unwrap();
    assert!(resp.body_file.is_none());
    assert_eq!(resp.body, body);
}

#[test]
fn binary_save_writes_file_under_downloads_with_exact_bytes() {
    let home = test_home();
    let png = b"\x89PNG\r\n\x1a\npayload\x00\xff\xfe".to_vec();
    let resp = HttpResponse {
        status: 200,
        status_text: "OK".into(),
        headers: vec![("Content-Type".into(), "image/png".into())],
        body: png.clone(),
        duration_ms: 1,
        size: png.len(),
        final_url: "http://localhost/".into(),
        content_type: Some("image/png".into()),
        body_file: None,
    };
    let path = http::save_response_to_downloads(&resp).unwrap();
    assert!(path.starts_with(home.join("downloads")));
    assert_eq!(path.extension().unwrap(), "png");
    assert_eq!(std::fs::read(&path).unwrap(), png);
    let _ = std::fs::remove_file(&path);
}
