//! Live NTLMv2 integration test: a minimal local HTTP server that speaks the
//! NTLM NEGOTIATE / CHALLENGE / AUTHENTICATE handshake over a persistent TCP
//! connection and verifies the client's NTLMv2 proof, driven through
//! ApiForge's real prepare + send path.

use apiforge::auth;
use apiforge::http;
use apiforge::model::{Auth, Method, RequestSpec, Settings, VarBag};
use hmac::{Hmac, KeyInit, Mac};
use md5::Md5;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const USER: &str = "alice";
const DOMAIN: &str = "CORP";
const PASSWORD: &str = "Password";
const SERVER_CHALLENGE: [u8; 8] = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];

fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

fn hmac_md5(key: &[u8], data: &[u8]) -> [u8; 16] {
    let mut m = <Hmac<Md5> as KeyInit>::new_from_slice(key).expect("HMAC-MD5 accepts any key");
    m.update(data);
    let out = m.finalize().into_bytes();
    let mut buf = [0u8; 16];
    buf.copy_from_slice(&out);
    buf
}

fn le16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([*b.get(o).unwrap_or(&0), *b.get(o + 1).unwrap_or(&0)])
}

fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([
        *b.get(o).unwrap_or(&0),
        *b.get(o + 1).unwrap_or(&0),
        *b.get(o + 2).unwrap_or(&0),
        *b.get(o + 3).unwrap_or(&0),
    ])
}

/// Build a Type 2 (CHALLENGE) message with a server challenge and target info.
fn build_type2() -> Vec<u8> {
    let target_name = utf16le("APIFORGE");
    let mut av = Vec::new();
    let mut push_av = |id: u16, value: &[u8]| {
        av.extend_from_slice(&id.to_le_bytes());
        av.extend_from_slice(&(value.len() as u16).to_le_bytes());
        av.extend_from_slice(value);
    };
    push_av(2, &utf16le(DOMAIN)); // NbDomainName
    push_av(1, &utf16le("SERVER")); // NbComputerName
    push_av(4, &utf16le("corp.example")); // DnsDomainName
    push_av(3, &utf16le("server.corp.example")); // DnsComputerName
    let filetime: u64 = 133_000_000_000_000_000;
    push_av(7, &filetime.to_le_bytes()); // Timestamp
    av.extend_from_slice(&0u16.to_le_bytes()); // MsvAvEOL
    av.extend_from_slice(&0u16.to_le_bytes());

    let flags: u32 = 0xA088_8201; // Unicode, NTLM, AlwaysSign, ExtSessionSec, TargetInfo, 128, 56
    let target_name_off = 48u32;
    let target_info_off = 48 + target_name.len() as u32;

    let mut msg = b"NTLMSSP\0".to_vec();
    msg.extend_from_slice(&2u32.to_le_bytes());
    // TargetName security buffer
    msg.extend_from_slice(&(target_name.len() as u16).to_le_bytes());
    msg.extend_from_slice(&(target_name.len() as u16).to_le_bytes());
    msg.extend_from_slice(&target_name_off.to_le_bytes());
    msg.extend_from_slice(&flags.to_le_bytes());
    msg.extend_from_slice(&SERVER_CHALLENGE);
    msg.extend_from_slice(&[0u8; 8]); // reserved
                                      // TargetInfo security buffer
    msg.extend_from_slice(&(av.len() as u16).to_le_bytes());
    msg.extend_from_slice(&(av.len() as u16).to_le_bytes());
    msg.extend_from_slice(&target_info_off.to_le_bytes());
    msg.extend_from_slice(&target_name);
    msg.extend_from_slice(&av);
    assert_eq!(msg.len(), target_info_off as usize + av.len());
    msg
}

fn secbuf(msg: &[u8], off: usize) -> Option<Vec<u8>> {
    let len = le16(msg, off) as usize;
    let start = le32(msg, off + 4) as usize;
    let end = start.checked_add(len)?;
    if end > msg.len() {
        return None;
    }
    Some(msg[start..end].to_vec())
}

/// Verify a Type 3 message's NTLMv2 proof. Returns Ok(username) on success.
fn verify_type3(msg: &[u8], password: &str, domain: &str) -> Result<String, String> {
    if msg.len() < 64 || &msg[..8] != b"NTLMSSP\0" || le32(msg, 8) != 3 {
        return Err("not a Type 3 message".into());
    }
    let lm_resp = secbuf(msg, 12).ok_or("bad LM security buffer")?;
    let nt_resp = secbuf(msg, 20).ok_or("bad NT security buffer")?;
    let dom_bytes = secbuf(msg, 28).ok_or("bad domain security buffer")?;
    let usr_bytes = secbuf(msg, 36).ok_or("bad user security buffer")?;
    let (user_chunks, _) = usr_bytes.as_chunks::<2>();
    let user = String::from_utf16_lossy(
        &user_chunks
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect::<Vec<_>>(),
    );
    let (dom_chunks, _) = dom_bytes.as_chunks::<2>();
    let parsed_domain = String::from_utf16_lossy(
        &dom_chunks
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect::<Vec<_>>(),
    );
    if !user.eq_ignore_ascii_case(USER) {
        return Err(format!("unexpected user {user:?}"));
    }
    if !parsed_domain.eq_ignore_ascii_case(domain) {
        return Err(format!("unexpected domain {parsed_domain:?}"));
    }
    if nt_resp.len() < 16 + 8 || lm_resp.len() < 24 {
        return Err("NTLMv2 responses too short".into());
    }

    // NTLMv2 hash = HMAC-MD5(MD4(UTF-16LE(password)), UTF-16LE(UPPER(user) + domain))
    let nt_hash = auth::md4(&utf16le(password));
    let mut identity = utf16le(&user.to_uppercase());
    identity.extend_from_slice(&utf16le(&parsed_domain));
    let response_key_nt = hmac_md5(&nt_hash, &identity);

    // NTProofStr = HMAC-MD5(ResponseKeyNT, ServerChallenge || blob)
    let blob = &nt_resp[16..];
    let mut proof_in = SERVER_CHALLENGE.to_vec();
    proof_in.extend_from_slice(blob);
    let expected_proof = hmac_md5(&response_key_nt, &proof_in);
    if nt_resp[..16] != expected_proof {
        return Err("NTProofStr mismatch (bad password or malformed NTLMv2 blob)".into());
    }
    if blob.len() < 28 || blob[0] != 0x01 || blob[1] != 0x01 {
        return Err("malformed NTLMv2 client blob".into());
    }
    let client_challenge = &blob[16..24];
    // LMv2 response: HMAC-MD5(ResponseKeyNT, ServerChallenge || ClientChallenge) || ClientChallenge
    let mut lm_in = SERVER_CHALLENGE.to_vec();
    lm_in.extend_from_slice(client_challenge);
    let expected_lm = hmac_md5(&response_key_nt, &lm_in);
    if lm_resp[..16] != expected_lm {
        return Err("LMv2 response mismatch".into());
    }
    if lm_resp[16..24] != *client_challenge {
        return Err("LMv2 client challenge does not match blob".into());
    }
    Ok(user)
}

struct ParsedRequest {
    headers: HashMap<String, String>,
    _body: Vec<u8>,
}

/// Read one full HTTP request from `pending` (reading from `sock` as needed).
/// Returns None on EOF/timeout/no complete request.
fn read_request(
    sock: &mut TcpStream,
    pending: &mut Vec<u8>,
    stop: &AtomicBool,
) -> Option<ParsedRequest> {
    loop {
        if let Some(pos) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&pending[..pos]).into_owned();
            let mut lines = head.lines();
            let _request_line = lines.next()?;
            let mut headers = HashMap::new();
            for line in lines {
                if let Some((k, v)) = line.split_once(':') {
                    headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                }
            }
            let content_len: usize = headers
                .get("content-length")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let total = pos + 4 + content_len;
            if pending.len() < total {
                // need more body bytes
            } else {
                let body = pending[pos + 4..total].to_vec();
                pending.drain(..total);
                return Some(ParsedRequest {
                    headers,
                    _body: body,
                });
            }
        }
        let mut buf = [0u8; 4096];
        match sock.read(&mut buf) {
            Ok(0) => return None,
            Ok(n) => pending.extend_from_slice(&buf[..n]),
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                if stop.load(Ordering::SeqCst) {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
}

fn write_response(
    sock: &mut TcpStream,
    status: u16,
    reason: &str,
    www_auth: Option<&str>,
    body: &str,
) {
    let mut resp = format!("HTTP/1.1 {status} {reason}\r\n");
    resp.push_str("Content-Type: text/plain\r\n");
    resp.push_str(&format!("Content-Length: {}\r\n", body.len()));
    if let Some(www) = www_auth {
        resp.push_str(&format!("WWW-Authenticate: {www}\r\n"));
    }
    resp.push_str("Connection: keep-alive\r\n\r\n");
    resp.push_str(body);
    let _ = sock.write_all(resp.as_bytes());
    let _ = sock.flush();
}

fn handle_connection(mut sock: TcpStream, stop: Arc<AtomicBool>, events: Arc<Mutex<Vec<String>>>) {
    let _ = sock.set_read_timeout(Some(Duration::from_millis(100)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(5)));
    let type2 = build_type2();
    let type2_b64 = auth::base64_encode(&type2);
    let mut pending = Vec::new();
    while !stop.load(Ordering::SeqCst) {
        let Some(req) = read_request(&mut sock, &mut pending, &stop) else {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            continue;
        };
        let authz = req.headers.get("authorization").cloned();
        match authz.as_deref() {
            None => {
                events.lock().unwrap().push("no-auth".into());
                write_response(&mut sock, 401, "Unauthorized", Some("NTLM"), "");
            }
            Some(v) if v.len() >= 5 && v[..5].eq_ignore_ascii_case("NTLM ") => {
                let token = v[5..].trim();
                let Some(bytes) = auth::base64_decode(token) else {
                    events.lock().unwrap().push("bad-b64".into());
                    write_response(&mut sock, 400, "Bad Request", None, "bad base64");
                    continue;
                };
                let msg_type = if bytes.len() >= 12 && &bytes[..8] == b"NTLMSSP\0" {
                    le32(&bytes, 8)
                } else {
                    0
                };
                match msg_type {
                    1 => {
                        events.lock().unwrap().push("type1".into());
                        write_response(
                            &mut sock,
                            401,
                            "Unauthorized",
                            Some(&format!("NTLM {type2_b64}")),
                            "",
                        );
                    }
                    3 => match verify_type3(&bytes, PASSWORD, DOMAIN) {
                        Ok(user) => {
                            events.lock().unwrap().push(format!("type3-ok:{user}"));
                            write_response(&mut sock, 200, "OK", None, "ntlm-ok");
                        }
                        Err(reason) => {
                            events.lock().unwrap().push(format!("type3-bad:{reason}"));
                            write_response(&mut sock, 401, "Unauthorized", Some("NTLM"), "");
                        }
                    },
                    _ => {
                        events.lock().unwrap().push("bad-type".into());
                        write_response(&mut sock, 400, "Bad Request", None, "bad ntlm type");
                    }
                }
            }
            Some(_) => {
                events.lock().unwrap().push("other-auth".into());
                write_response(&mut sock, 401, "Unauthorized", Some("NTLM"), "");
            }
        }
    }
}

struct NtlmServer {
    port: u16,
    stop: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<String>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl NtlmServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let events = Arc::new(Mutex::new(Vec::new()));
        let stop_c = stop.clone();
        let events_c = events.clone();
        let handle = std::thread::spawn(move || {
            let mut conns = Vec::new();
            while !stop_c.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((sock, _)) => {
                        let stop = stop_c.clone();
                        let events = events_c.clone();
                        conns.push(std::thread::spawn(move || {
                            handle_connection(sock, stop, events)
                        }));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
            for h in conns {
                let _ = h.join();
            }
        });
        NtlmServer {
            port,
            stop,
            events,
            handle: Some(handle),
        }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/secret", self.port)
    }

    fn take_events(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }
}

impl Drop for NtlmServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn ntlm_settings() -> Settings {
    Settings {
        timeout_secs: 5,
        ..Settings::default()
    }
}

fn prepared_with_ntlm(
    url: &str,
    username: &str,
    password: &str,
    domain: &str,
) -> http::PreparedRequest {
    let spec = RequestSpec {
        method: Method::GET,
        url: url.to_string(),
        auth: Auth::Ntlm {
            username: username.into(),
            password: password.into(),
            domain: domain.into(),
        },
        ..Default::default()
    };
    let auth = Auth::Ntlm {
        username: username.into(),
        password: password.into(),
        domain: domain.into(),
    };
    http::prepare(&spec, &auth, &VarBag::default(), None, &Settings::default())
        .expect("prepare NTLM request")
}

#[test]
fn live_ntlmv2_handshake_succeeds_and_verifies_proof() {
    let server = NtlmServer::start();
    let prepared = prepared_with_ntlm(&server.url(), USER, PASSWORD, DOMAIN);
    let resp = http::send(&prepared, &ntlm_settings()).expect("NTLM send");
    assert_eq!(resp.status, 200, "body: {}", resp.body_text());
    assert_eq!(resp.body_text(), "ntlm-ok");
    let events = server.take_events();
    assert!(events.iter().any(|e| e == "type1"), "events: {events:?}");
    assert!(
        events.iter().any(|e| e.starts_with("type3-ok:")),
        "events: {events:?}"
    );
}

#[test]
fn live_ntlmv2_rejects_wrong_password() {
    let server = NtlmServer::start();
    let prepared = prepared_with_ntlm(&server.url(), USER, "WrongPassword", DOMAIN);
    let result = http::send(&prepared, &ntlm_settings());
    match result {
        Ok(resp) => {
            assert_eq!(resp.status, 401, "body: {}", resp.body_text());
        }
        Err(e) => {
            // A connection-level failure is also an acceptable rejection, but the
            // server should normally answer 401 after the Type 3 proof fails.
            assert!(!e.is_empty());
        }
    }
    let events = server.take_events();
    assert!(
        events.iter().any(|e| e.starts_with("type3-bad:")),
        "events: {events:?}"
    );
}

#[test]
fn live_ntlm_server_challenges_unauthenticated_request() {
    let server = NtlmServer::start();
    let spec = RequestSpec {
        method: Method::GET,
        url: server.url(),
        auth: Auth::None,
        ..Default::default()
    };
    let prepared = http::prepare(
        &spec,
        &Auth::None,
        &VarBag::default(),
        None,
        &Settings::default(),
    )
    .unwrap();
    let resp = http::send(&prepared, &ntlm_settings()).expect("plain send");
    assert_eq!(resp.status, 401);
    assert_eq!(resp.header("WWW-Authenticate"), Some("NTLM"));
    let events = server.take_events();
    assert!(events.iter().any(|e| e == "no-auth"), "events: {events:?}");
}
