//! HTTP/3 (QUIC) request execution.
//!
//! Uses `quinn` for the QUIC transport and `h3` for the HTTP/3 framing. The TLS
//! configuration honours the same Settings as the HTTP/1.1 path: custom CA
//! bundle, mTLS client cert/key, `insecure_tls`, follow-redirects and timeout.
//! (QUIC cannot use an HTTP proxy, so `Settings.proxy` is ignored here.)

use crate::http::{HttpResponse, PreparedBody, PreparedRequest};
use crate::model::Settings;
use bytes::Buf;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Parse all PEM blocks with the given label into DER byte vectors.
fn pem_blocks(pem_bytes: &[u8], label: &str) -> Vec<Vec<u8>> {
    let text = String::from_utf8_lossy(pem_bytes);
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let mut out = Vec::new();
    let mut rest = text.as_ref();
    while let Some(i) = rest.find(&begin) {
        let after = &rest[i + begin.len()..];
        let Some(j) = after.find(&end) else { break };
        let body: String = after[..j].chars().filter(|c| !c.is_whitespace()).collect();
        if let Some(der) = crate::auth::base64_decode(&body) {
            out.push(der);
        }
        rest = &after[j + end.len()..];
    }
    out
}

fn load_cert_chain(path: &str) -> Result<Vec<rustls::pki_types::CertificateDer<'static>>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("HTTP/3: could not read {path}: {e}"))?;
    let mut chain = Vec::new();
    for label in ["CERTIFICATE", "TRUSTED CERTIFICATE"] {
        for der in pem_blocks(&bytes, label) {
            chain.push(rustls::pki_types::CertificateDer::from(der));
        }
    }
    if chain.is_empty() {
        return Err(format!("HTTP/3: no PEM certificates found in {path}"));
    }
    Ok(chain)
}

fn load_private_key(path: &str) -> Result<rustls::pki_types::PrivateKeyDer<'static>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("HTTP/3: could not read {path}: {e}"))?;
    for label in [
        "PRIVATE KEY",
        "RSA PRIVATE KEY",
        "EC PRIVATE KEY",
        "ENCRYPTED PRIVATE KEY",
    ] {
        if let Some(der) = pem_blocks(&bytes, label).into_iter().next() {
            let key = rustls::pki_types::PrivateKeyDer::try_from(der)
                .map_err(|e| format!("HTTP/3: unsupported private key in {path}: {e}"))?;
            return Ok(key);
        }
    }
    Err(format!("HTTP/3: no PEM private key found in {path}"))
}

#[derive(Debug)]
struct NoCertVerifier(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for NoCertVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn build_tls(settings: &Settings) -> Result<rustls::ClientConfig, String> {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let ca_path = settings.ca_cert_path.trim();
    if !ca_path.is_empty() {
        for cert in load_cert_chain(ca_path).map_err(|e| format!("CA certificate: {e}"))? {
            roots
                .add(cert)
                .map_err(|e| format!("HTTP/3: invalid CA certificate: {e}"))?;
        }
    }
    let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("HTTP/3: TLS provider error: {e}"))?
        .with_root_certificates(roots);
    let cert_path = settings.client_cert_path.trim();
    let key_path = settings.client_key_path.trim();
    let mut cfg = if !cert_path.is_empty() || !key_path.is_empty() {
        if cert_path.is_empty() || key_path.is_empty() {
            return Err("HTTP/3: provide both a client certificate and a client key".into());
        }
        let chain = load_cert_chain(cert_path).map_err(|e| format!("client certificate: {e}"))?;
        let key = load_private_key(key_path).map_err(|e| format!("client key: {e}"))?;
        builder
            .with_client_auth_cert(chain, key)
            .map_err(|e| format!("HTTP/3: invalid client certificate/key: {e}"))?
    } else {
        builder.with_no_client_auth()
    };
    if settings.insecure_tls {
        cfg.dangerous()
            .set_certificate_verifier(Arc::new(NoCertVerifier(provider)));
    }
    cfg.alpn_protocols = vec![b"h3".to_vec()];
    Ok(cfg)
}

struct RawResponse {
    status: u16,
    status_text: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn resolve(host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
    let addrs = if host.contains(':') && !host.starts_with('[') {
        // IPv6 literal needs brackets for ToSocketAddrs on (&str, u16).
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    addrs
        .to_socket_addrs()
        .map(|it| it.collect())
        .map_err(|e| format!("HTTP/3: could not resolve {addrs}: {e}"))
}

async fn request_once(
    settings: &Settings,
    url: &reqwest::Url,
    method: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<RawResponse, String> {
    let host = url
        .host_str()
        .ok_or_else(|| "HTTP/3: URL has no host".to_string())?;
    let port = url.port().unwrap_or(443);

    let tls = build_tls(settings)?;
    let quic_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(tls)
        .map_err(|e| format!("HTTP/3: QUIC TLS config error: {e}"))?;
    let mut client_cfg = quinn::ClientConfig::new(Arc::new(quic_crypto));
    let mut transport = quinn::TransportConfig::default();
    transport.max_idle_timeout(Some(
        Duration::from_secs(settings.timeout_secs.max(1))
            .try_into()
            .map_err(|e| format!("HTTP/3: invalid timeout: {e}"))?,
    ));
    client_cfg.transport_config(Arc::new(transport));

    let bind: SocketAddr = if host.contains(':') {
        "[::]:0".parse().unwrap()
    } else {
        "0.0.0.0:0".parse().unwrap()
    };
    let mut endpoint =
        quinn::Endpoint::client(bind).map_err(|e| format!("HTTP/3: UDP bind failed: {e}"))?;
    endpoint.set_default_client_config(client_cfg);

    let mut last_err = String::new();
    let mut connection = None;
    for addr in resolve(host, port)? {
        match endpoint.connect(addr, host) {
            Ok(connecting) => match connecting.await {
                Ok(conn) => {
                    connection = Some(conn);
                    break;
                }
                Err(e) => last_err = format!("{addr}: {e}"),
            },
            Err(e) => last_err = format!("{addr}: {e}"),
        }
    }
    let connection = connection
        .ok_or_else(|| format!("HTTP/3: could not connect to {host}:{port} — {last_err}"))?;

    let (mut driver, mut send_request) = h3::client::new(h3_quinn::Connection::new(connection))
        .await
        .map_err(|e| format!("HTTP/3: connection setup failed: {e}"))?;
    let drive = tokio::spawn(async move {
        let _ = driver.wait_idle().await;
    });

    let mut builder = http::Request::builder()
        .method(
            http::Method::from_bytes(method.as_bytes())
                .map_err(|e| format!("HTTP/3: invalid method {method}: {e}"))?,
        )
        .uri(url.as_str());
    for (k, v) in headers {
        let lower = k.to_ascii_lowercase();
        if lower == "host" || lower == "content-length" {
            continue;
        }
        builder = builder.header(k.as_str(), v.as_str());
    }
    let req = builder
        .body(())
        .map_err(|e| format!("HTTP/3: invalid request: {e}"))?;
    let mut stream = send_request
        .send_request(req)
        .await
        .map_err(|e| format!("HTTP/3: send_request failed: {e}"))?;
    if !body.is_empty() {
        stream
            .send_data(bytes::Bytes::copy_from_slice(body))
            .await
            .map_err(|e| format!("HTTP/3: sending body failed: {e}"))?;
    }
    stream
        .finish()
        .await
        .map_err(|e| format!("HTTP/3: finishing request failed: {e}"))?;
    let resp = stream
        .recv_response()
        .await
        .map_err(|e| format!("HTTP/3: no response: {e}"))?;
    let status = resp.status().as_u16();
    let status_text = resp.status().canonical_reason().unwrap_or("").to_string();
    let resp_headers: Vec<(String, String)> = resp
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_string(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        })
        .collect();
    let mut resp_body = Vec::new();
    while let Some(chunk) = stream
        .recv_data()
        .await
        .map_err(|e| format!("HTTP/3: reading body failed: {e}"))?
    {
        let data = chunk.chunk();
        resp_body.extend_from_slice(data);
    }
    drop(stream);
    drop(send_request);
    drive.abort();
    Ok(RawResponse {
        status,
        status_text,
        headers: resp_headers,
        body: resp_body,
    })
}

/// Execute a prepared request over HTTP/3 (QUIC). Call from a worker thread.
pub fn send(prepared: &PreparedRequest, settings: &Settings) -> Result<HttpResponse, String> {
    let url = reqwest::Url::parse(&prepared.url)
        .map_err(|e| format!("HTTP/3: invalid URL {}: {e}", prepared.url))?;
    if url.scheme() != "https" {
        return Err("HTTP/3 requires an https:// URL (QUIC is TLS-only)".into());
    }
    let body: Vec<u8> =
        match &prepared.body {
            PreparedBody::None => Vec::new(),
            PreparedBody::Bytes(b) => b.clone(),
            PreparedBody::Multipart(_) => return Err(
                "HTTP/3: multipart bodies are not supported over QUIC — send a raw or form body"
                    .into(),
            ),
        };
    let started = Instant::now();
    let timeout = Duration::from_secs(settings.timeout_secs.max(1));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("HTTP/3: could not start async runtime: {e}"))?;
    let outcome = rt.block_on(async {
        tokio::time::timeout(timeout, async {
            let mut current_url = url.clone();
            let mut method = prepared.method.clone();
            let mut body = body;
            let mut redirects = 0usize;
            loop {
                let r =
                    request_once(settings, &current_url, &method, &prepared.headers, &body).await?;
                if settings.follow_redirects
                    && matches!(r.status, 301 | 302 | 303 | 307 | 308)
                    && redirects < 10
                {
                    if let Some((_, loc)) = r
                        .headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("location"))
                    {
                        let next = current_url
                            .join(loc.trim())
                            .map_err(|e| format!("HTTP/3: bad redirect Location {loc}: {e}"))?;
                        if next.scheme() != "https" {
                            return Err(format!(
                                "HTTP/3: redirect to non-https URL not followed: {next}"
                            ));
                        }
                        if r.status == 303
                            || (matches!(r.status, 301 | 302)
                                && method.eq_ignore_ascii_case("POST"))
                        {
                            method = "GET".into();
                            body.clear();
                        }
                        redirects += 1;
                        current_url = next;
                        continue;
                    }
                }
                return Ok::<(RawResponse, String), String>((r, current_url.to_string()));
            }
        })
        .await
        .map_err(|_| {
            format!(
                "HTTP/3 request timed out after {}s",
                settings.timeout_secs.max(1)
            )
        })?
    });
    let (raw, final_url) = outcome?;
    let elapsed = started.elapsed();

    // Reuse the shared spill helper so large HTTP/3 bodies stream to disk too.
    let dest_path = crate::http::unique_download_path("response", "bin");
    let mut cursor = std::io::Cursor::new(&raw.body[..]);
    let (stored_body, body_file, size) = crate::http::read_body_with_spill(
        &mut cursor,
        Some(raw.body.len() as u64),
        settings.stream_threshold_bytes,
        &dest_path,
    )
    .map_err(|e| format!("HTTP/3: could not store response body: {e}"))?;
    let mut out = HttpResponse {
        status: raw.status,
        status_text: raw.status_text,
        headers: raw.headers,
        body: stored_body,
        duration_ms: elapsed.as_millis() as u64,
        size,
        final_url,
        content_type: None,
        body_file,
    };
    out.content_type = out
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.clone());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mtls")
    }

    #[test]
    fn pem_blocks_and_tls_config_from_fixtures() {
        let dir = fixtures();
        let ca = std::fs::read(dir.join("ca.crt")).unwrap();
        let certs = pem_blocks(&ca, "CERTIFICATE");
        assert_eq!(certs.len(), 1);
        assert!(pem_blocks(&ca, "PRIVATE KEY").is_empty());

        let chain = load_cert_chain(&dir.join("client.crt").to_string_lossy()).unwrap();
        assert!(!chain.is_empty());
        let key = load_private_key(&dir.join("client.key").to_string_lossy()).unwrap();
        assert!(matches!(
            key,
            rustls::pki_types::PrivateKeyDer::Pkcs8(_)
                | rustls::pki_types::PrivateKeyDer::Pkcs1(_)
                | rustls::pki_types::PrivateKeyDer::Sec1(_)
        ));

        let s = Settings {
            ca_cert_path: dir.join("ca.crt").to_string_lossy().into(),
            client_cert_path: dir.join("client.crt").to_string_lossy().into(),
            client_key_path: dir.join("client.key").to_string_lossy().into(),
            insecure_tls: true,
            ..Settings::default()
        };
        let tls = build_tls(&s).unwrap();
        assert_eq!(tls.alpn_protocols, vec![b"h3".to_vec()]);

        let bad = Settings {
            client_cert_path: dir.join("client.crt").to_string_lossy().into(),
            client_key_path: String::new(),
            ..Settings::default()
        };
        let err = build_tls(&bad).unwrap_err();
        assert!(err.contains("both"), "{err}");

        let missing = Settings {
            ca_cert_path: "/definitely/missing/ca.pem".into(),
            ..Settings::default()
        };
        assert!(build_tls(&missing).is_err());
    }

    #[test]
    fn send_rejects_plain_http_and_multipart() {
        let mut req = PreparedRequest {
            method: "GET".into(),
            url: "http://example.com/".into(),
            ..Default::default()
        };
        let s = Settings::default();
        let err = send(&req, &s).unwrap_err();
        assert!(err.contains("https://"), "{err}");

        req.url = "https://example.com/".into();
        req.body = PreparedBody::Multipart(vec![crate::http::PreparedPart {
            name: "a".into(),
            text: Some("b".into()),
            file: None,
            content_type: None,
        }]);
        let err = send(&req, &s).unwrap_err();
        assert!(err.contains("multipart"), "{err}");
    }
}
