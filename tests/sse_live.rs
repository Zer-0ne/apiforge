use apiforge::http::{PreparedBody, PreparedRequest};
use apiforge::model::Settings;
use apiforge::sse::{self, SseEvent};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;

#[test]
fn live_sse_stream_receives_events_from_tcp_server() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = [0u8; 2048];
        let _ = sock.read(&mut buf);
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
        sock.write_all(head.as_bytes()).unwrap();
        sock.flush().unwrap();
        let chunks = [
            ": keepalive\n\n",
            "event: tick\nid: 1\ndata: {\"n\":1}\n\n",
            "data: plain message\n\n",
            "data: line one\ndata: line two\n\n",
        ];
        for c in chunks {
            sock.write_all(c.as_bytes()).unwrap();
            sock.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    });

    let prepared = PreparedRequest {
        method: "GET".into(),
        url: format!("http://{addr}/events"),
        headers: vec![("Accept".into(), "text/event-stream".into())],
        body: PreparedBody::None,
        digest: None,
        ntlm: None,
        body_preview: String::new(),
    };
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_c = stop.clone();
    let h = std::thread::spawn(move || sse::run(prepared, Settings::default(), stop_c, tx));

    let mut open_status = 0u16;
    let mut messages: Vec<(String, String, String)> = Vec::new();
    let mut closed = String::new();
    for ev in rx.iter().take(20) {
        match ev {
            SseEvent::Open {
                status,
                content_type,
            } => {
                open_status = status;
                assert!(content_type.contains("text/event-stream"));
            }
            SseEvent::Message { event, id, data } => messages.push((event, id, data)),
            SseEvent::Closed(reason) => {
                closed = reason;
                break;
            }
        }
    }
    h.join().unwrap();
    server.join().unwrap();
    assert_eq!(open_status, 200);
    assert_eq!(
        messages,
        vec![
            ("tick".into(), "1".into(), "{\"n\":1}".into()),
            ("message".into(), "".into(), "plain message".into()),
            ("message".into(), "".into(), "line one\nline two".into()),
        ]
    );
    assert_eq!(closed, "Stream ended by server");
    assert!(!stop.load(Ordering::Relaxed));
}

#[test]
fn sse_reports_non_stream_content_type() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = [0u8; 2048];
        let _ = sock.read(&mut buf);
        let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
        let _ = sock.write_all(resp.as_bytes());
    });
    let prepared = PreparedRequest {
        method: "GET".into(),
        url: format!("http://{addr}/not-sse"),
        headers: vec![],
        body: PreparedBody::None,
        digest: None,
        ntlm: None,
        body_preview: String::new(),
    };
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    sse::run(prepared, Settings::default(), stop, tx);
    let events: Vec<SseEvent> = rx.iter().collect();
    assert!(matches!(events[0], SseEvent::Open { status: 200, .. }));
    match events.last().unwrap() {
        SseEvent::Closed(reason) => assert!(reason.contains("Not an SSE stream"), "{reason}"),
        other => panic!("expected Closed, got {other:?}"),
    }
}
