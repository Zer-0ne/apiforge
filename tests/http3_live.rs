//! Live HTTP/3 (QUIC) integration test: local quinn + h3 server using the
//! mTLS test fixtures (server.crt signed by ca.crt for localhost/127.0.0.1).

use apiforge::http::{self, PreparedBody, PreparedRequest};
use apiforge::model::Settings;
use bytes::Buf;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mtls")
}

fn pem_der(bytes: &[u8], label: &str) -> Vec<Vec<u8>> {
    let text = String::from_utf8_lossy(bytes);
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let mut out = Vec::new();
    let mut rest = text.as_ref();
    while let Some(i) = rest.find(&begin) {
        let after = &rest[i + begin.len()..];
        let Some(j) = after.find(&end) else { break };
        let body: String = after[..j].chars().filter(|c| !c.is_whitespace()).collect();
        if let Some(der) = apiforge::auth::base64_decode(&body) {
            out.push(der);
        }
        rest = &after[j + end.len()..];
    }
    out
}

#[allow(deprecated)]
fn server_tls() -> rustls::ServerConfig {
    let dir = fixtures();
    let cert_pem = std::fs::read(dir.join("server.crt")).unwrap();
    let key_pem = std::fs::read(dir.join("server.key")).unwrap();
    let chain: Vec<rustls::pki_types::CertificateDer<'static>> = pem_der(&cert_pem, "CERTIFICATE")
        .into_iter()
        .map(rustls::pki_types::CertificateDer::from)
        .collect();
    let key_der = pem_der(&key_pem, "PRIVATE KEY")
        .into_iter()
        .chain(pem_der(&key_pem, "RSA PRIVATE KEY"))
        .next()
        .expect("server key PEM");
    let key = rustls::pki_types::PrivateKeyDer::try_from(key_der).unwrap();
    let mut tls = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .unwrap();
    tls.alpn_protocols = vec![b"h3".to_vec()];
    tls
}

async fn handle_conn(connecting: quinn::Incoming) {
    let Ok(conn) = connecting.await else { return };
    let Ok(mut h3_conn) =
        h3::server::Connection::<_, bytes::Bytes>::new(h3_quinn::Connection::new(conn)).await
    else {
        return;
    };
    loop {
        let resolver = match h3_conn.accept().await {
            Ok(Some(r)) => r,
            _ => break,
        };
        let Ok((req, mut stream)) = resolver.resolve_request().await else {
            continue;
        };
        let method = req.method().to_string();
        let path = req.uri().path().to_string();
        let mut body = Vec::new();
        let mut recv = stream.recv_data().await.ok().flatten();
        while let Some(chunk) = recv {
            body.extend_from_slice(chunk.chunk());
            recv = stream.recv_data().await.ok().flatten();
        }
        let body_text = String::from_utf8_lossy(&body);
        if path == "/start" {
            let resp = ::http::Response::builder()
                .status(302)
                .header("location", "/final")
                .body(())
                .unwrap();
            let _ = stream.send_response(resp).await;
            let _ = stream.send_data("redirecting".into()).await;
            let _ = stream.finish().await;
            continue;
        }
        let reply = format!("h3 {method} {path} {body_text}");
        let resp = ::http::Response::builder()
            .status(200)
            .header("content-type", "text/plain")
            .header("x-h3-server", "yes")
            .body(())
            .unwrap();
        let _ = stream.send_response(resp).await;
        let _ = stream.send_data(reply.into()).await;
        let _ = stream.finish().await;
    }
}

fn start_server() -> (SocketAddr, Arc<AtomicBool>) {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_t = stop.clone();
    let (tx, rx) = std::sync::mpsc::channel::<SocketAddr>();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let quic_cfg = quinn::crypto::rustls::QuicServerConfig::try_from(server_tls()).unwrap();
            let server_cfg = quinn::ServerConfig::with_crypto(Arc::new(quic_cfg));
            let endpoint =
                quinn::Endpoint::server(server_cfg, "127.0.0.1:0".parse().unwrap()).unwrap();
            let addr = endpoint.local_addr().unwrap();
            let _ = tx.send(addr);
            while !stop_t.load(Ordering::SeqCst) {
                match tokio::time::timeout(Duration::from_millis(100), endpoint.accept()).await {
                    Ok(Some(connecting)) => {
                        tokio::spawn(handle_conn(connecting));
                    }
                    Ok(None) => break,
                    Err(_) => {}
                }
            }
            endpoint.wait_idle().await;
        });
    });
    let addr = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("server addr");
    (addr, stop)
}

#[test]
fn live_http3_get_post_redirect_and_tls_modes() {
    let (addr, stop) = start_server();
    let port = addr.port();
    let ca = fixtures().join("ca.crt");

    // 1) Custom CA bundle → trusted; GET works and response headers/body parse.
    let settings = Settings {
        http3: true,
        ca_cert_path: ca.to_string_lossy().into_owned(),
        timeout_secs: 10,
        ..Settings::default()
    };
    let req = PreparedRequest {
        method: "GET".into(),
        url: format!("https://localhost:{port}/hello?x=1"),
        headers: vec![("X-Test".into(), "abc".into())],
        ..Default::default()
    };
    let resp = http::send(&req, &settings).expect("HTTP/3 GET should succeed");
    assert_eq!(resp.status, 200);
    assert_eq!(resp.status_text, "OK");
    assert!(
        resp.body_text().contains("h3 GET /hello"),
        "{}",
        resp.body_text()
    );
    assert_eq!(
        resp.header("x-h3-server"),
        Some("yes"),
        "headers: {:?}",
        resp.headers
    );
    assert_eq!(resp.content_type.as_deref(), Some("text/plain"));
    assert_eq!(
        resp.final_url,
        format!("https://localhost:{port}/hello?x=1")
    );

    // 2) POST with bytes body.
    let post = PreparedRequest {
        method: "POST".into(),
        url: format!("https://localhost:{port}/echo"),
        headers: vec![("Content-Type".into(), "text/plain".into())],
        body: PreparedBody::Bytes(b"ping-http3".to_vec()),
        ..Default::default()
    };
    let resp = http::send(&post, &settings).expect("HTTP/3 POST should succeed");
    assert_eq!(resp.status, 200);
    assert!(
        resp.body_text().contains("h3 POST /echo ping-http3"),
        "{}",
        resp.body_text()
    );

    // 3) Redirect follow (302 → GET /final).
    let redir = PreparedRequest {
        method: "GET".into(),
        url: format!("https://localhost:{port}/start"),
        ..Default::default()
    };
    let resp = http::send(&redir, &settings).expect("HTTP/3 redirect follow should succeed");
    assert_eq!(resp.status, 200);
    assert!(
        resp.body_text().contains("h3 GET /final"),
        "{}",
        resp.body_text()
    );
    assert!(resp.final_url.ends_with("/final"), "{}", resp.final_url);

    // 4) Without the CA and secure TLS, the self-signed test CA is rejected.
    let untrusted = Settings {
        http3: true,
        timeout_secs: 5,
        ..Settings::default()
    };
    let err = http::send(&req, &untrusted).expect_err("untrusted CA must fail");
    assert!(
        err.to_lowercase().contains("certificate") || err.contains("connect"),
        "{err}"
    );

    // 5) insecure_tls bypasses verification.
    let insecure = Settings {
        http3: true,
        insecure_tls: true,
        timeout_secs: 5,
        ..Settings::default()
    };
    let resp = http::send(&req, &insecure).expect("insecure_tls HTTP/3 should succeed");
    assert_eq!(resp.status, 200);

    // 6) Plain http:// falls back to HTTP/1.1 path (error only if unreachable);
    //    direct http3::send rejects it explicitly.
    let plain = PreparedRequest {
        method: "GET".into(),
        url: "http://example.invalid/".into(),
        ..Default::default()
    };
    let err = apiforge::http3::send(&plain, &settings).unwrap_err();
    assert!(err.contains("https://"), "{err}");

    stop.store(true, Ordering::SeqCst);
    // Give the server thread a moment to notice the stop flag.
    std::thread::sleep(Duration::from_millis(150));
    let _ = Duration::from_millis(1);
}
