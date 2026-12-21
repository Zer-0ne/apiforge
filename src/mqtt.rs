//! MQTT 3.1.1 client: CONNECT (optional username/password + will) / SUBSCRIBE /
//! PUBLISH (QoS 0, 1 & 2) / DISCONNECT over plain TCP, TLS (rustls) or MQTT-over-WebSocket.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

enum Transport {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
    Ws(Box<WsTransport>),
}

struct WsTransport {
    ws: tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>,
    inbuf: Vec<u8>,
    out: Vec<u8>,
}

fn io_other<E: std::fmt::Display>(e: E) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

impl Read for WsTransport {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.inbuf.is_empty() {
            match self.ws.read() {
                Ok(tungstenite::Message::Binary(b)) => self.inbuf.extend_from_slice(&b),
                Ok(tungstenite::Message::Ping(p)) => {
                    self.ws
                        .send(tungstenite::Message::Pong(p))
                        .map_err(io_other)?;
                }
                Ok(tungstenite::Message::Close(_)) => return Ok(0),
                Ok(_) => continue,
                Err(tungstenite::Error::Io(e))
                    if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut =>
                {
                    return Err(std::io::Error::new(ErrorKind::WouldBlock, "no ws data"));
                }
                Err(tungstenite::Error::ConnectionClosed)
                | Err(tungstenite::Error::AlreadyClosed) => return Ok(0),
                Err(e) => return Err(io_other(e)),
            }
        }
        let n = self.inbuf.len().min(buf.len());
        buf[..n].copy_from_slice(&self.inbuf[..n]);
        self.inbuf.drain(..n);
        Ok(n)
    }
}

impl Write for WsTransport {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.out.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        if !self.out.is_empty() {
            let bytes = std::mem::take(&mut self.out);
            self.ws
                .send(tungstenite::Message::Binary(bytes.into()))
                .map_err(io_other)?;
            self.ws.flush().map_err(io_other)?;
        }
        Ok(())
    }
}

impl Read for Transport {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Transport::Plain(s) => s.read(buf),
            Transport::Tls(s) => s.read(buf),
            Transport::Ws(s) => s.read(buf),
        }
    }
}

impl Write for Transport {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Transport::Plain(s) => s.write(buf),
            Transport::Tls(s) => s.write(buf),
            Transport::Ws(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Transport::Plain(s) => s.flush(),
            Transport::Tls(s) => s.flush(),
            Transport::Ws(s) => s.flush(),
        }
    }
}

#[derive(Clone, Default)]
pub struct MqttConnectOptions {
    pub client_id: String,
    pub tls: bool,
    pub username: String,
    pub password: String,
    pub will_topic: String,
    pub will_payload: String,
    /// MQTT over WebSocket (`/mqtt` path, Sec-WebSocket-Protocol: mqtt), ws or wss with `tls`.
    pub ws: bool,
}

pub struct MqttClient {
    stream: Transport,
    buf: Vec<u8>,
    next_pid: u16,
    /// QoS 2 outgoing pids awaiting PUBREC/PUBCOMP.
    pending_out: Vec<u16>,
    /// QoS 2 incoming publishes awaiting PUBREL (delivered exactly once on PUBREL).
    incoming_qos2: Vec<(u16, String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MqttEvent {
    ConnAck(u8),
    Publish {
        topic: String,
        payload: String,
    },
    SubAck(u8),
    PubAck,
    /// Incoming QoS 2 PUBLISH extracted by `parse_packets` (handled inside `poll`).
    IncomingQos2 {
        pid: u16,
        topic: String,
        payload: String,
    },
    PubRec(u16),
    PubRel(u16),
    PubComp(u16),
    Ping,
    Other,
}

fn enc_len(mut n: usize, out: &mut Vec<u8>) {
    loop {
        let mut b = (n % 128) as u8;
        n /= 128;
        if n > 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            break;
        }
    }
}

fn enc_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u16).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn packet(first: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![first];
    enc_len(body.len(), &mut v);
    v.extend_from_slice(body);
    v
}

/// Parse all complete packets from `buf`, draining them.
/// Returns events plus packet ids that need a PUBACK (incoming QoS 1 publishes).
fn pid_of(body: &[u8]) -> u16 {
    if body.len() >= 2 {
        u16::from_be_bytes([body[0], body[1]])
    } else {
        0
    }
}

pub fn parse_packets(buf: &mut Vec<u8>) -> (Vec<MqttEvent>, Vec<u16>) {
    let mut out = Vec::new();
    let mut acks = Vec::new();
    let mut pos = 0usize;
    while pos < buf.len() {
        let first = buf[pos];
        let mut mult = 1usize;
        let mut len = 0usize;
        let mut i = pos + 1;
        let mut complete_len = false;
        while i < buf.len() && i - pos - 1 < 4 {
            let b = buf[i];
            len += ((b & 0x7f) as usize) * mult;
            i += 1;
            if b & 0x80 == 0 {
                complete_len = true;
                break;
            }
            mult *= 128;
        }
        if !complete_len || i + len > buf.len() {
            break;
        }
        let body = &buf[i..i + len];
        match first >> 4 {
            2 => out.push(MqttEvent::ConnAck(body.get(1).copied().unwrap_or(1))),
            3 => {
                if body.len() >= 2 {
                    let tl = u16::from_be_bytes([body[0], body[1]]) as usize;
                    if 2 + tl <= body.len() {
                        let qos = (first >> 1) & 0x03;
                        let mut off = 2 + tl;
                        let mut pid = 0u16;
                        if qos > 0 && off + 2 <= body.len() {
                            pid = u16::from_be_bytes([body[off], body[off + 1]]);
                            if qos == 1 {
                                acks.push(pid);
                            }
                            off += 2;
                        }
                        let topic = String::from_utf8_lossy(&body[2..2 + tl]).into_owned();
                        let payload = if off <= body.len() {
                            String::from_utf8_lossy(&body[off..]).into_owned()
                        } else {
                            String::new()
                        };
                        if qos == 2 {
                            out.push(MqttEvent::IncomingQos2 {
                                pid,
                                topic,
                                payload,
                            });
                        } else {
                            out.push(MqttEvent::Publish { topic, payload });
                        }
                    }
                }
            }
            4 => out.push(MqttEvent::PubAck),
            5 => out.push(MqttEvent::PubRec(pid_of(body))),
            6 => out.push(MqttEvent::PubRel(pid_of(body))),
            7 => out.push(MqttEvent::PubComp(pid_of(body))),
            9 => out.push(MqttEvent::SubAck(body.last().copied().unwrap_or(0x80))),
            13 => out.push(MqttEvent::Ping),
            _ => out.push(MqttEvent::Other),
        }
        pos = i + len;
    }
    buf.drain(0..pos);
    (out, acks)
}

impl MqttClient {
    /// TCP (or TLS) connect + MQTT CONNECT (clean session, keepalive 0) + wait for CONNACK.
    #[allow(deprecated)]
    pub fn connect(host: &str, port: u16, opts: &MqttConnectOptions) -> Result<MqttClient, String> {
        let host = host
            .trim()
            .trim_start_matches("tcp://")
            .trim_end_matches('/');
        let _addr = format!("{host}:{port}");
        let transport = if opts.ws {
            let scheme = if opts.tls { "wss" } else { "ws" };
            let url = format!("{scheme}://{host}:{port}/mqtt");
            let (mut ws, _resp) = tungstenite::connect(&url)
                .map_err(|e| format!("MQTT over WebSocket connect failed ({url}): {e}"))?;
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
            Transport::Ws(Box::new(WsTransport {
                ws,
                inbuf: Vec::new(),
                out: Vec::new(),
            }))
        } else {
            let addr = format!("{host}:{port}");
            let tcp = TcpStream::connect(&addr)
                .map_err(|e| format!("Could not connect to {addr}: {e}"))?;
            tcp.set_read_timeout(Some(Duration::from_millis(120))).ok();
            tcp.set_nodelay(true).ok();
            if opts.tls {
                let _ = rustls::crypto::ring::default_provider().install_default();
                let mut roots = rustls::RootCertStore::empty();
                roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
                let cfg = rustls::ClientConfig::builder()
                    .with_root_certificates(roots)
                    .with_no_client_auth();
                let sn = rustls::pki_types::ServerName::try_from(host.to_string())
                    .map_err(|e| format!("Invalid TLS server name \"{host}\": {e}"))?;
                let conn = rustls::ClientConnection::new(Arc::new(cfg), sn)
                    .map_err(|e| format!("TLS setup failed: {e}"))?;
                Transport::Tls(Box::new(rustls::StreamOwned::new(conn, tcp)))
            } else {
                Transport::Plain(tcp)
            }
        };
        let mut flags: u8 = 0x02; // clean session
        let has_will = !opts.will_topic.trim().is_empty();
        if has_will {
            flags |= 0x04; // will flag (QoS 0, not retained)
        }
        if !opts.password.is_empty() {
            flags |= 0x40;
        }
        if !opts.username.is_empty() {
            flags |= 0x80;
        }
        let mut body = Vec::new();
        enc_str(&mut body, "MQTT");
        body.push(4); // protocol level 3.1.1
        body.push(flags);
        body.extend_from_slice(&0u16.to_be_bytes()); // keepalive 0 (no auto ping needed)
        let cid = if opts.client_id.trim().is_empty() {
            "apiforge"
        } else {
            opts.client_id.trim()
        };
        enc_str(&mut body, cid);
        if has_will {
            enc_str(&mut body, opts.will_topic.trim());
            enc_str(&mut body, &opts.will_payload);
        }
        if !opts.username.is_empty() {
            enc_str(&mut body, &opts.username);
        }
        if !opts.password.is_empty() {
            enc_str(&mut body, &opts.password);
        }
        let mut c = MqttClient {
            stream: transport,
            buf: Vec::new(),
            next_pid: 1,
            pending_out: Vec::new(),
            incoming_qos2: Vec::new(),
        };
        c.write(&packet(0x10, &body))?;
        let start = Instant::now();
        loop {
            match c.poll() {
                Ok(evs) => {
                    for ev in evs {
                        if let MqttEvent::ConnAck(rc) = ev {
                            if rc == 0 {
                                return Ok(c);
                            }
                            return Err(format!(
                                "Broker refused the connection (CONNACK code {rc})"
                            ));
                        }
                    }
                }
                Err(e) => {
                    if start.elapsed() > Duration::from_secs(6) {
                        return Err(e);
                    }
                }
            }
            if start.elapsed() > Duration::from_secs(6) {
                return Err("Timed out waiting for CONNACK".into());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.stream
            .write_all(bytes)
            .map_err(|e| format!("MQTT write failed: {e}"))
    }

    /// Non-blocking read of whatever the broker has sent; returns parsed events.
    /// Incoming QoS 1 publishes are acknowledged automatically.
    pub fn poll(&mut self) -> Result<Vec<MqttEvent>, String> {
        let mut chunk = [0u8; 4096];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err("Broker closed the connection".into()),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {
                    break
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("MQTT read failed: {e}")),
            }
        }
        let (raw_events, acks) = parse_packets(&mut self.buf);
        for pid in acks {
            let _ = self.write(&packet(0x40, &pid.to_be_bytes()));
        }
        let mut events = Vec::new();
        for ev in raw_events {
            match ev {
                MqttEvent::IncomingQos2 {
                    pid,
                    topic,
                    payload,
                } => {
                    self.incoming_qos2.push((pid, topic, payload));
                    let _ = self.write(&packet(0x50, &pid.to_be_bytes())); // PUBREC
                }
                MqttEvent::PubRel(pid) => {
                    if let Some(i) = self.incoming_qos2.iter().position(|(p, _, _)| *p == pid) {
                        let (_, topic, payload) = self.incoming_qos2.remove(i);
                        events.push(MqttEvent::Publish { topic, payload });
                    }
                    let _ = self.write(&packet(0x70, &pid.to_be_bytes())); // PUBCOMP
                }
                MqttEvent::PubRec(pid) => {
                    if self.pending_out.contains(&pid) {
                        let _ = self.write(&packet(0x62, &pid.to_be_bytes())); // PUBREL
                    }
                    events.push(MqttEvent::PubRec(pid));
                }
                MqttEvent::PubComp(pid) => {
                    self.pending_out.retain(|p| *p != pid);
                    events.push(MqttEvent::PubComp(pid));
                }
                other => events.push(other),
            }
        }
        Ok(events)
    }

    pub fn subscribe(&mut self, topic: &str, qos: u8) -> Result<(), String> {
        let pid = self.next_pid();
        let mut body = Vec::new();
        body.extend_from_slice(&pid.to_be_bytes());
        enc_str(&mut body, topic.trim());
        body.push(qos.min(2)); // requested QoS 0, 1 or 2
        let bytes = packet(0x82, &body);
        self.write(&bytes)
    }

    /// Publish with QoS 0 (fire and forget), QoS 1 (PUBACK) or QoS 2
    /// (PUBREC → PUBREL → PUBCOMP);
    /// `retain` sets the MQTT retain flag.
    pub fn publish(
        &mut self,
        topic: &str,
        payload: &str,
        qos: u8,
        retain: bool,
    ) -> Result<(), String> {
        let mut body = Vec::new();
        enc_str(&mut body, topic.trim());
        let mut first = 0x30u8;
        if qos >= 1 {
            let pid = self.next_pid();
            body.extend_from_slice(&pid.to_be_bytes());
            if qos >= 2 {
                first |= 0x04; // QoS 2
                self.pending_out.push(pid);
            } else {
                first |= 0x02; // QoS 1
            }
        }
        body.extend_from_slice(payload.as_bytes());
        if retain {
            first |= 0x01;
        }
        let bytes = packet(first, &body);
        self.write(&bytes)
    }

    fn next_pid(&mut self) -> u16 {
        let pid = self.next_pid;
        self.next_pid = if self.next_pid == 0xFFFF {
            1
        } else {
            self.next_pid + 1
        };
        pid
    }

    pub fn disconnect(&mut self) {
        let _ = self.write(&packet(0xE0, &[]));
        let _ = self.stream.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_connect_and_packets() {
        let mut body = Vec::new();
        enc_str(&mut body, "MQTT");
        assert_eq!(&body[..6], &[0, 4, b'M', b'Q', b'T', b'T']);
        let p = packet(0x10, &body);
        assert_eq!(p[0], 0x10);
        assert_eq!(p[1], 6);
        assert_eq!(p.len(), 8);
        let mut v = Vec::new();
        enc_len(200, &mut v);
        assert_eq!(v, vec![0xc8, 0x01]);
    }

    #[test]
    fn parses_publish_qos1_suback_connack() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&packet(0x20, &[0, 0]));
        buf.extend_from_slice(&packet(0x90, &[0, 1, 1]));
        let mut b = Vec::new();
        enc_str(&mut b, "a/b");
        b.extend_from_slice(&7u16.to_be_bytes());
        b.extend_from_slice(b"hello");
        buf.extend_from_slice(&packet(0x32, &b)); // QoS 1 publish, packet id 7
        buf.extend_from_slice(&[0x30, 0x10, 0x00]); // partial packet at end
        let (evs, acks) = parse_packets(&mut buf);
        assert_eq!(evs.len(), 3);
        assert_eq!(evs[0], MqttEvent::ConnAck(0));
        assert_eq!(evs[1], MqttEvent::SubAck(1));
        assert_eq!(
            evs[2],
            MqttEvent::Publish {
                topic: "a/b".into(),
                payload: "hello".into()
            }
        );
        assert_eq!(acks, vec![7]);
        assert_eq!(buf.len(), 3, "partial packet retained");
    }

    #[test]
    fn qos1_publish_has_packet_id_and_flag() {
        let mut body = Vec::new();
        enc_str(&mut body, "t");
        body.extend_from_slice(&1u16.to_be_bytes());
        body.extend_from_slice(b"x");
        let p = packet(0x32, &body);
        assert_eq!(&p[..], &[0x32, 0x06, 0x00, 0x01, b't', 0x00, 0x01, b'x']);
    }

    #[test]
    fn qos2_packets_and_parse() {
        // incoming PUBLISH qos2: topic "t", pid 7, payload "x"
        let body = [0x00, 0x01, b't', 0x00, 0x07, b'x'];
        let (evs, acks) = parse_packets(&mut packet(0x34, &body));
        assert!(acks.is_empty());
        assert_eq!(
            evs,
            vec![MqttEvent::IncomingQos2 {
                pid: 7,
                topic: "t".into(),
                payload: "x".into()
            }]
        );
        // PUBREC / PUBREL / PUBCOMP control packets
        assert_eq!(
            parse_packets(&mut packet(0x50, &7u16.to_be_bytes())).0,
            vec![MqttEvent::PubRec(7)]
        );
        assert_eq!(
            parse_packets(&mut packet(0x62, &7u16.to_be_bytes())).0,
            vec![MqttEvent::PubRel(7)]
        );
        assert_eq!(
            parse_packets(&mut packet(0x70, &7u16.to_be_bytes())).0,
            vec![MqttEvent::PubComp(7)]
        );
        // QoS 1 publish still yields a PUBACK pid
        let body1 = [0x00, 0x01, b't', 0x00, 0x09, b'y'];
        let (_, acks1) = parse_packets(&mut packet(0x32, &body1));
        assert_eq!(acks1, vec![9]);
    }
}
