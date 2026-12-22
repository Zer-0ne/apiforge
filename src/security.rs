//! Local security toolkit: JWT inspector/forger, response-header audit, secret
//! leak scanner + redaction, and TLS certificate expiry inspection.

use std::sync::Arc;
use std::time::Duration;

pub const SECURITY_HEADERS: [(&str, &str); 6] = [
    (
        "strict-transport-security",
        "HSTS missing — HTTPS responses should set Strict-Transport-Security",
    ),
    (
        "content-security-policy",
        "CSP missing — no Content-Security-Policy header (or frame-ancestors)",
    ),
    (
        "x-content-type-options",
        "X-Content-Type-Options missing — should be nosniff",
    ),
    (
        "x-frame-options",
        "X-Frame-Options missing — consider DENY/SAMEORIGIN (or CSP frame-ancestors)",
    ),
    (
        "referrer-policy",
        "Referrer-Policy missing — consider strict-origin-when-cross-origin",
    ),
    (
        "permissions-policy",
        "Permissions-Policy missing — restrict browser features explicitly",
    ),
];

// ---------------------------------------------------------------------------
// JWT
// ---------------------------------------------------------------------------

fn b64url_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for ch in input.bytes() {
        if ch == b'=' {
            continue;
        }
        let val = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        } as u32;
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

fn b64url_encode(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(ALPHABET[((n >> 18) & 63) as usize] as char);
        out.push(ALPHABET[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(n & 63) as usize] as char);
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct JwtInfo {
    pub header: serde_json::Value,
    pub payload: serde_json::Value,
    pub alg: String,
    pub signature: String,
    pub has_signature: bool,
    pub expired: bool,
    pub warnings: Vec<String>,
}

impl JwtInfo {
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "JWT — alg {}\n",
            if self.alg.is_empty() {
                "(none)"
            } else {
                &self.alg
            }
        );
        if self.expired {
            out.push_str("WARNING: token is expired\n");
        }
        for w in &self.warnings {
            out.push_str(&format!("WARNING: {w}\n"));
        }
        out.push_str(&format!(
            "signature: {}\n\nHEADER\n{}\n\nPAYLOAD\n{}\n",
            if self.has_signature {
                "present"
            } else {
                "MISSING"
            },
            serde_json::to_string_pretty(&self.header).unwrap_or_default(),
            serde_json::to_string_pretty(&self.payload).unwrap_or_default()
        ));
        out
    }
}

/// Decode a JWT and flag common issues (alg=none, missing signature, expiry).
pub fn inspect_jwt(token: &str, now_secs: u64) -> Result<JwtInfo, String> {
    let t = token.trim().trim_start_matches("Bearer ").trim();
    let parts: Vec<&str> = t.split('.').collect();
    if parts.len() != 3 {
        return Err("JWT must have three dot-separated parts (header.payload.signature)".into());
    }
    let header_bytes = b64url_decode(parts[0]).ok_or("JWT header is not valid base64url")?;
    let payload_bytes = b64url_decode(parts[1]).ok_or("JWT payload is not valid base64url")?;
    let header: serde_json::Value = serde_json::from_slice(&header_bytes)
        .map_err(|e| format!("JWT header is not JSON: {e}"))?;
    let payload: serde_json::Value = serde_json::from_slice(&payload_bytes)
        .map_err(|e| format!("JWT payload is not JSON: {e}"))?;
    let alg = header
        .get("alg")
        .and_then(|a| a.as_str())
        .unwrap_or("")
        .to_string();
    let signature = parts[2].to_string();
    let has_signature = !signature.is_empty();
    let mut warnings = Vec::new();
    if alg.is_empty() {
        warnings.push("header has no alg field".into());
    }
    if alg.eq_ignore_ascii_case("none") {
        warnings.push("alg=none (unsigned) — servers accepting this are vulnerable".into());
    }
    if !has_signature {
        warnings.push("empty signature segment".into());
    }
    let exp = payload.get("exp").and_then(|e| e.as_u64());
    let expired = matches!(exp, Some(e) if e <= now_secs);
    if exp.is_none() {
        warnings.push("no exp claim — token never expires".into());
    }
    if let Some(nbf) = payload.get("nbf").and_then(|e| e.as_u64()) {
        if nbf > now_secs {
            warnings.push("nbf is in the future — token not valid yet".into());
        }
    }
    Ok(JwtInfo {
        header,
        payload,
        alg,
        signature,
        has_signature,
        expired,
        warnings,
    })
}

/// Sign a JWT with HS256 (HMAC-SHA256) using `secret`; payload JSON is preserved as-is.
pub fn forge_jwt_hs256(
    payload_json: &str,
    secret: &str,
    header: Option<&str>,
) -> Result<String, String> {
    let payload: serde_json::Value = serde_json::from_str(payload_json)
        .map_err(|e| format!("payload is not valid JSON: {e}"))?;
    let header_val: serde_json::Value = match header {
        Some(h) if !h.trim().is_empty() => {
            serde_json::from_str(h).map_err(|e| format!("header is not valid JSON: {e}"))?
        }
        _ => serde_json::json!({"alg": "HS256", "typ": "JWT"}),
    };
    let signing_input = format!(
        "{}.{}",
        b64url_encode(
            serde_json::to_string(&header_val)
                .unwrap_or_default()
                .as_bytes()
        ),
        b64url_encode(
            serde_json::to_string(&payload)
                .unwrap_or_default()
                .as_bytes()
        )
    );
    let mac = crate::auth::hmac_sha256(secret.as_bytes(), signing_input.as_bytes());
    Ok(format!("{signing_input}.{}", b64url_encode(&mac)))
}

/// Forge an unsigned `alg=none` token (for testing server validation).
pub fn forge_jwt_none(payload_json: &str) -> Result<String, String> {
    let payload: serde_json::Value = serde_json::from_str(payload_json)
        .map_err(|e| format!("payload is not valid JSON: {e}"))?;
    let header = serde_json::json!({"alg": "none", "typ": "JWT"});
    Ok(format!(
        "{}.{}.",
        b64url_encode(serde_json::to_string(&header).unwrap().as_bytes()),
        b64url_encode(serde_json::to_string(&payload).unwrap().as_bytes())
    ))
}

/// Verify an HS256 JWT signature with `secret`.
pub fn verify_jwt_hs256(token: &str, secret: &str) -> bool {
    let t = token.trim().trim_start_matches("Bearer ").trim();
    let parts: Vec<&str> = t.split('.').collect();
    if parts.len() != 3 || parts[2].is_empty() {
        return false;
    }
    let signing_input = format!("{}.{}", parts[0], parts[1]);
    let expected = crate::auth::hmac_sha256(secret.as_bytes(), signing_input.as_bytes());
    let got = match b64url_decode(parts[2]) {
        Some(g) => g,
        None => return false,
    };
    if got.len() != expected.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in got.iter().zip(expected.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

// ---------------------------------------------------------------------------
// Header audit
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub severity: &'static str,
    pub check: &'static str,
    pub message: String,
}

pub fn audit_headers(headers: &[(String, String)]) -> Vec<Finding> {
    let mut out = Vec::new();
    let get = |name: &str| -> Option<&str> {
        headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    };
    let has_csp = get("content-security-policy")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);
    for (name, msg) in SECURITY_HEADERS {
        if name == "x-frame-options" && has_csp {
            let csp = get("content-security-policy")
                .unwrap_or("")
                .to_ascii_lowercase();
            if csp.contains("frame-ancestors") {
                continue;
            }
        }
        if name == "content-security-policy" && has_csp {
            continue;
        }
        let present = match name {
            "x-content-type-options" => get(name)
                .map(|v| v.eq_ignore_ascii_case("nosniff"))
                .unwrap_or(false),
            _ => get(name).map(|v| !v.trim().is_empty()).unwrap_or(false),
        };
        if !present {
            out.push(Finding {
                severity: if name == "strict-transport-security" {
                    "medium"
                } else {
                    "low"
                },
                check: name,
                message: msg.to_string(),
            });
        }
    }
    if let Some(v) = get("server") {
        out.push(Finding {
            severity: "info",
            check: "server",
            message: format!("Server header discloses software/version: {v}"),
        });
    }
    if let Some(v) = get("x-powered-by") {
        out.push(Finding {
            severity: "info",
            check: "x-powered-by",
            message: format!("X-Powered-By discloses stack: {v}"),
        });
    }
    if let Some(v) = get("access-control-allow-origin") {
        if v.trim() == "*" {
            out.push(Finding {
                severity: "medium",
                check: "access-control-allow-origin",
                message: "CORS allows any origin (*) — check whether credentials are exposed"
                    .into(),
            });
        }
    }
    if let Some(v) = get("set-cookie") {
        let lower = v.to_ascii_lowercase();
        if !lower.contains("httponly") || !lower.contains("secure") {
            out.push(Finding {
                severity: "medium",
                check: "set-cookie",
                message: "Set-Cookie without Secure and/or HttpOnly".into(),
            });
        }
    }
    out
}

pub fn audit_headers_text(headers: &[(String, String)]) -> String {
    let findings = audit_headers(headers);
    if findings.is_empty() {
        return "HEADER AUDIT — PASS (no findings)\n".into();
    }
    let mut out = format!("HEADER AUDIT — {} finding(s)\n", findings.len());
    for f in findings {
        out.push_str(&format!("[{}] {}: {}\n", f.severity, f.check, f.message));
    }
    out
}

// ---------------------------------------------------------------------------
// Secret leak scanner + redaction
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretFinding {
    pub kind: &'static str,
    pub start: usize,
    pub end: usize,
    pub preview: String,
}

fn mask(s: &str) -> String {
    if s.len() <= 10 {
        return "*".repeat(s.len());
    }
    format!("{}…{}", &s[..4], &s[s.len() - 3..])
}

fn token_extent(bytes: &[u8], start: usize, allowed: impl Fn(u8) -> bool) -> usize {
    let mut i = start;
    while i < bytes.len() && allowed(bytes[i]) {
        i += 1;
    }
    i
}

/// Find likely secrets in text. Returns non-overlapping findings sorted by offset.
pub fn scan_secrets(text: &str) -> Vec<SecretFinding> {
    let b = text.as_bytes();
    let mut findings: Vec<SecretFinding> = Vec::new();
    let is_tok = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.');
    let is_alnum = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_');
    let mut push = |kind: &'static str, start: usize, end: usize| {
        if end <= start || end > b.len() {
            return;
        }
        if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            return;
        }
        if findings.iter().any(|f| start < f.end && end > f.start) {
            return;
        }
        findings.push(SecretFinding {
            kind,
            start,
            end,
            preview: mask(&text[start..end]),
        });
    };
    // Private key blocks
    let mut search = 0usize;
    while let Some(rel) = text[search..].find("-----BEGIN ") {
        let start = search + rel;
        let head_end = (start + 80).min(b.len());
        let head = &text[start..head_end];
        if head.contains("PRIVATE KEY-----") {
            if let Some(end_rel) = text[start..].find("-----END ") {
                let end_block = start + end_rel;
                if let Some(line_end) = text[end_block..].find("-----").and_then(|i| {
                    text[end_block + i + 5..]
                        .find("-----")
                        .map(|j| end_block + i + 5 + j + 5)
                }) {
                    push("private_key", start, line_end);
                    search = line_end;
                    continue;
                }
            }
        }
        search = start + 11;
    }
    // JWTs
    let mut i = 0usize;
    while i + 3 < b.len() {
        if &b[i..i + 3] == b"eyJ" {
            let end = token_extent(b, i, is_tok);
            let cand = &text[i..end];
            if end > i + 24 && cand.matches('.').count() == 2 && !cand.ends_with('.') {
                push("jwt", i, end);
                i = end;
                continue;
            }
        }
        i += 1;
    }
    // Bearer tokens
    let lower = text.to_ascii_lowercase();
    let mut search = 0usize;
    while let Some(rel) = lower[search..].find("bearer ") {
        let start = search + rel + 7;
        let end = token_extent(b, start, is_tok);
        if end.saturating_sub(start) >= 12 {
            push("bearer_token", start, end);
            search = end;
        } else {
            search = start;
        }
    }
    // Prefixed provider tokens
    let prefixes: [(&str, &'static str, usize); 8] = [
        ("sk_live_", "stripe_key", 10),
        ("sk_test_", "stripe_key", 10),
        ("rk_live_", "stripe_key", 10),
        ("AKIA", "aws_access_key", 16),
        ("ghp_", "github_token", 20),
        ("gho_", "github_token", 20),
        ("xoxb-", "slack_token", 10),
        ("xoxp-", "slack_token", 10),
    ];
    for (prefix, kind, min_rest) in prefixes {
        let mut search = 0usize;
        while let Some(rel) = text[search..].find(prefix) {
            let start = search + rel;
            let end = token_extent(b, start, is_alnum);
            if end.saturating_sub(start) >= prefix.len() + min_rest {
                push(kind, start, end);
                search = end;
            } else {
                search = start + prefix.len();
            }
        }
    }
    // URL credentials: scheme://user:pass@host
    for scheme in [
        "http://",
        "https://",
        "postgres://",
        "postgresql://",
        "mysql://",
        "redis://",
        "mongodb://",
    ] {
        let mut search = 0usize;
        while let Some(rel) = text[search..].find(scheme) {
            let start = search + rel + scheme.len();
            let rest = &text[start..];
            let host_end = rest.find(|c: char| {
                c == '/' || c == '?' || c == ' ' || c == '\n' || c == '"' || c == '\''
            });
            let auth_part = &rest[..host_end.unwrap_or(rest.len())];
            if let Some(at) = auth_part.find('@') {
                let creds = &auth_part[..at];
                if creds.contains(':') && !creds.starts_with('{') {
                    push("url_credentials", start, start + at);
                }
            }
            search = start;
        }
    }
    findings.sort_by_key(|f| f.start);
    findings
}

/// Replace detected secrets with `[REDACTED:KIND]`; returns `(text, count)`.
pub fn redact_secrets(text: &str) -> (String, usize) {
    let findings = scan_secrets(text);
    if findings.is_empty() {
        return (text.to_string(), 0);
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    for f in &findings {
        out.push_str(&text[last..f.start]);
        out.push_str(&format!("[REDACTED:{}]", f.kind));
        last = f.end;
    }
    out.push_str(&text[last..]);
    (out, findings.len())
}

// ---------------------------------------------------------------------------
// X.509 certificate inspection + TLS probe
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertInfo {
    pub subject_cn: String,
    pub issuer_cn: String,
    pub not_before: i64,
    pub not_after: i64,
    pub days_left: i64,
    pub san: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TlsReport {
    pub host: String,
    pub port: u16,
    pub protocol: String,
    pub cert: CertInfo,
    pub warnings: Vec<String>,
}

impl TlsReport {
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "TLS {}:{} — {}\nsubject CN: {}\nissuer CN: {}\nvalid until: {} ({} days left)\nSAN: {}\n",
            self.host,
            self.port,
            if self.protocol.is_empty() { "unknown" } else { &self.protocol },
            if self.cert.subject_cn.is_empty() { "(none)" } else { &self.cert.subject_cn },
            if self.cert.issuer_cn.is_empty() { "(none)" } else { &self.cert.issuer_cn },
            format_utc(self.cert.not_after),
            self.cert.days_left,
            if self.cert.san.is_empty() { "(none)".to_string() } else { self.cert.san.join(", ") }
        );
        for w in &self.warnings {
            out.push_str(&format!("WARNING: {w}\n"));
        }
        out
    }
}

/// Format unix seconds as `YYYY-MM-DD HH:MM:SS UTC` (civil calendar algorithm).
pub fn format_utc(unix: i64) -> String {
    let days = unix.div_euclid(86400);
    let secs = unix.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        y,
        m,
        d,
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m as i64 - 3 } else { m as i64 + 9 };
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn parse_asn1_time(tag: u8, bytes: &[u8]) -> Option<i64> {
    let s = std::str::from_utf8(bytes).ok()?;
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 12 {
        return None;
    }
    let p = |a: usize, b: usize| -> Option<i64> { digits.get(a..b)?.parse::<i64>().ok() };
    let (y, mo, d, h, mi, se): (i64, i64, i64, i64, i64, i64) = if tag == 0x17 {
        let yy = p(0, 2)?;
        let year = if yy >= 50 { 1900 + yy } else { 2000 + yy };
        (year, p(2, 4)?, p(4, 6)?, p(6, 8)?, p(8, 10)?, p(10, 12)?)
    } else {
        (
            p(0, 4)?,
            p(4, 6)?,
            p(6, 8)?,
            p(8, 10)?,
            p(10, 12)?,
            p(12, 14)?,
        )
    };
    let days = days_from_civil(y, mo as u32, d as u32);
    Some(days * 86400 + h * 3600 + mi * 60 + se)
}

struct Der<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Der<'a> {
    fn new(b: &'a [u8]) -> Self {
        Der { b, pos: 0 }
    }
    fn tlv(&mut self) -> Option<(u8, &'a [u8])> {
        if self.pos + 2 > self.b.len() {
            return None;
        }
        let tag = self.b[self.pos];
        self.pos += 1;
        let first = self.b[self.pos];
        self.pos += 1;
        let len = if first & 0x80 != 0 {
            let n = (first & 0x7f) as usize;
            if n == 0 || n > 4 || self.pos + n > self.b.len() {
                return None;
            }
            let mut l = 0usize;
            for _ in 0..n {
                l = (l << 8) | self.b[self.pos] as usize;
                self.pos += 1;
            }
            l
        } else {
            first as usize
        };
        if self.pos + len > self.b.len() {
            return None;
        }
        let v = &self.b[self.pos..self.pos + len];
        self.pos += len;
        Some((tag, v))
    }
    fn done(&self) -> bool {
        self.pos >= self.b.len()
    }
}

fn name_cn(name_der: &[u8]) -> String {
    // Walk all nested TLVs looking for OID 2.5.4.3 (commonName) followed by string.
    fn walk(b: &[u8], found: &mut Option<String>) {
        let mut d = Der::new(b);
        while !d.done() {
            let Some((tag, val)) = d.tlv() else { break };
            if matches!(tag, 0x30 | 0x31 | 0x13 | 0x0C | 0x16 | 0xA0 | 0xA3) {
                walk(val, found);
            } else if tag == 0x06 && val == [0x55, 0x04, 0x03] {
                // Next TLV is the value.
                if let Some((_t, v)) = d.tlv() {
                    if found.is_none() {
                        *found = Some(String::from_utf8_lossy(v).into_owned());
                    }
                }
            }
        }
    }
    let mut found = None;
    walk(name_der, &mut found);
    found.unwrap_or_default()
}

fn cert_san(cert_der: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut d = Der::new(cert_der);
    let Some((_, outer)) = d.tlv() else {
        return out;
    };
    let mut od = Der::new(outer);
    let Some((_, tbs)) = od.tlv() else { return out };
    let mut td = Der::new(tbs);
    while !td.done() {
        let Some((tag, val)) = td.tlv() else { break };
        if tag == 0xA3 {
            let mut ed = Der::new(val);
            if let Some((_, exts)) = ed.tlv() {
                let mut sd = Der::new(exts);
                while !sd.done() {
                    let Some((etag, ext)) = sd.tlv() else { break };
                    if etag != 0x30 {
                        continue;
                    }
                    let mut xd = Der::new(ext);
                    let Some((_, oid)) = xd.tlv() else { continue };
                    if oid != [0x55, 0x1D, 0x11] {
                        continue;
                    }
                    // optional BOOLEAN critical, then OCTET STRING
                    let mut value: Option<&[u8]> = None;
                    while !xd.done() {
                        let Some((xt, xv)) = xd.tlv() else { break };
                        if xt == 0x04 {
                            value = Some(xv);
                            break;
                        }
                    }
                    let Some(value) = value else { continue };
                    let mut gd = Der::new(value);
                    if let Some((_, names)) = gd.tlv() {
                        let mut nd = Der::new(names);
                        while !nd.done() {
                            let Some((nt, nv)) = nd.tlv() else { break };
                            if nt == 0x82 {
                                out.push(String::from_utf8_lossy(nv).into_owned());
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// Parse the validity dates, CNs and SAN DNS names out of an X.509 DER certificate.
pub fn parse_cert_der(der: &[u8]) -> Result<(String, String, i64, i64, Vec<String>), String> {
    let mut d = Der::new(der);
    let (tag, outer) = d.tlv().ok_or("certificate is not valid DER")?;
    if tag != 0x30 {
        return Err("certificate is not a SEQUENCE".into());
    }
    let mut od = Der::new(outer);
    let (tbs_tag, tbs) = od.tlv().ok_or("certificate has no tbsCertificate")?;
    if tbs_tag != 0x30 {
        return Err("tbsCertificate is not a SEQUENCE".into());
    }
    let mut td = Der::new(tbs);
    let mut issuer_cn = String::new();
    let mut subject_cn = String::new();
    let mut validity: Option<(i64, i64)> = None;
    let mut seq_idx = 0usize;
    while !td.done() {
        let Some((tag, val)) = td.tlv() else { break };
        if tag == 0x30 {
            seq_idx += 1;
            match seq_idx {
                2 => issuer_cn = name_cn(val),
                3 => {
                    let mut vd = Der::new(val);
                    if let (Some((t1, v1)), Some((t2, v2))) = (vd.tlv(), vd.tlv()) {
                        if let (Some(a), Some(b)) =
                            (parse_asn1_time(t1, v1), parse_asn1_time(t2, v2))
                        {
                            validity = Some((a, b));
                        }
                    }
                }
                4 => subject_cn = name_cn(val),
                _ => {}
            }
        }
    }
    let (nb, na) = validity.ok_or("certificate validity not found")?;
    let san = cert_san(der);
    Ok((issuer_cn, subject_cn, nb, na, san))
}

#[derive(Debug)]
struct AnyCertVerifier;

impl rustls::client::danger::ServerCertVerifier for AnyCertVerifier {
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
    #[allow(deprecated)]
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
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }
    #[allow(deprecated)]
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
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        #[allow(deprecated)]
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Connect to `host:port` over TLS and report the peer certificate details
/// (expiry, CN, SAN, negotiated protocol). Verification is skipped so expired
/// or self-signed certificates can still be inspected.
pub fn inspect_tls(
    host: &str,
    port: u16,
    timeout_secs: u64,
    now_secs: i64,
) -> Result<TlsReport, String> {
    use std::net::ToSocketAddrs;
    let target = format!("{host}:{port}");
    let addrs: Vec<std::net::SocketAddr> = target
        .to_socket_addrs()
        .map_err(|e| format!("Could not resolve {target}: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err("No addresses resolved".into());
    }
    let mut last_err = String::new();
    let mut connected = None;
    for addr in &addrs {
        match std::net::TcpStream::connect_timeout(
            addr,
            Duration::from_secs(timeout_secs.clamp(1, 30)),
        ) {
            Ok(s) => {
                connected = Some(s);
                break;
            }
            Err(e) => last_err = format!("TCP connect failed: {e}"),
        }
    }
    let mut tcp = connected.ok_or(last_err)?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(timeout_secs.clamp(1, 30))));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(timeout_secs.clamp(1, 30))));
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS provider error: {e}"))?
        .with_root_certificates(rustls::RootCertStore::empty())
        .with_no_client_auth();
    cfg.dangerous()
        .set_certificate_verifier(Arc::new(AnyCertVerifier));
    let server_name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|e| format!("Invalid server name {host}: {e}"))?;
    let mut conn = rustls::ClientConnection::new(Arc::new(cfg), server_name)
        .map_err(|e| format!("TLS client init failed: {e}"))?;
    for _ in 0..6 {
        if !conn.is_handshaking() {
            break;
        }
        if let Err(e) = conn.complete_io(&mut tcp) {
            return Err(format!("TLS handshake failed: {e}"));
        }
    }
    if conn.is_handshaking() {
        return Err("TLS handshake did not complete".into());
    }
    let protocol = conn
        .protocol_version()
        .map(|v| format!("{v:?}"))
        .unwrap_or_default();
    let Some(certs) = conn.peer_certificates() else {
        return Err("Server presented no certificate".into());
    };
    let Some(leaf) = certs.first() else {
        return Err("Server presented no certificate".into());
    };
    let (issuer_cn, subject_cn, nb, na, san) = parse_cert_der(leaf)?;
    let days_left = (na - now_secs) / 86400;
    let mut warnings = Vec::new();
    if days_left < 0 {
        warnings.push(format!("certificate EXPIRED {} day(s) ago", -days_left));
    } else if days_left < 14 {
        warnings.push(format!("certificate expires in {days_left} day(s)"));
    }
    if nb > now_secs {
        warnings.push("certificate is not valid yet".into());
    }
    if protocol.contains("SSLv") || protocol.contains("TLSv1_0") || protocol.contains("TLSv1_1") {
        warnings.push(format!("obsolete protocol negotiated: {protocol}"));
    }
    Ok(TlsReport {
        host: host.to_string(),
        port,
        protocol,
        cert: CertInfo {
            subject_cn,
            issuer_cn,
            not_before: nb,
            not_after: na,
            days_left,
            san,
        },
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> u64 {
        1_700_000_000
    }

    #[test]
    fn jwt_inspect_forge_verify_and_alg_none() {
        let payload = r#"{"sub":"alice","exp":1800000000}"#;
        let token = forge_jwt_hs256(payload, "topsecret", None).unwrap();
        assert_eq!(token.split('.').count(), 3);
        assert!(verify_jwt_hs256(&token, "topsecret"));
        assert!(!verify_jwt_hs256(&token, "wrong"));
        let info = inspect_jwt(&token, now()).unwrap();
        assert_eq!(info.alg, "HS256");
        assert_eq!(info.payload["sub"], "alice");
        assert!(info.has_signature);
        assert!(!info.expired);
        assert!(info.warnings.is_empty(), "{:?}", info.warnings);
        assert!(info.to_text().contains("alice"));

        let expired = forge_jwt_hs256(r#"{"exp":1600000000}"#, "k", None).unwrap();
        let info = inspect_jwt(&expired, now()).unwrap();
        assert!(info.expired);
        assert!(info.to_text().contains("expired"));

        let none_tok = forge_jwt_none(r#"{"a":1}"#).unwrap();
        let info = inspect_jwt(&none_tok, now()).unwrap();
        assert_eq!(info.alg, "none");
        assert!(!info.has_signature);
        assert!(info.warnings.iter().any(|w| w.contains("alg=none")));
        assert!(info.warnings.iter().any(|w| w.contains("no exp")));
        assert!(!verify_jwt_hs256(&none_tok, "k"));
        assert!(inspect_jwt("not-a-jwt", now()).is_err());
        assert!(forge_jwt_hs256("{bad json", "k", None).is_err());
        // Bearer prefix is tolerated.
        let info = inspect_jwt(&format!("Bearer {token}"), now()).unwrap();
        assert_eq!(info.alg, "HS256");
        // Custom header is preserved.
        let custom = forge_jwt_hs256(payload, "k", Some(r#"{"alg":"HS256","kid":"k1"}"#)).unwrap();
        assert!(inspect_jwt(&custom, now()).unwrap().header["kid"] == "k1");
    }

    #[test]
    fn header_audit_reports_missing_and_disclosure_headers() {
        let headers = vec![
            ("Server".to_string(), "nginx/1.24.0".to_string()),
            ("X-Powered-By".to_string(), "Express".to_string()),
            ("X-Content-Type-Options".to_string(), "nosniff".to_string()),
            ("Access-Control-Allow-Origin".to_string(), "*".to_string()),
            ("Set-Cookie".to_string(), "sid=abc; Path=/".to_string()),
            (
                "Content-Security-Policy".to_string(),
                "default-src 'self'; frame-ancestors 'none'".to_string(),
            ),
        ];
        let findings = audit_headers(&headers);
        let checks: Vec<&str> = findings.iter().map(|f| f.check).collect();
        assert!(!checks.contains(&"x-content-type-options"));
        assert!(!checks.contains(&"content-security-policy"));
        assert!(
            !checks.contains(&"x-frame-options"),
            "CSP frame-ancestors covers it"
        );
        assert!(checks.contains(&"strict-transport-security"));
        assert!(checks.contains(&"referrer-policy"));
        assert!(checks.contains(&"server"));
        assert!(checks.contains(&"x-powered-by"));
        assert!(checks.contains(&"access-control-allow-origin"));
        assert!(checks.contains(&"set-cookie"));
        assert!(audit_headers_text(&headers).contains("nginx/1.24.0"));

        let good = vec![
            (
                "Strict-Transport-Security".into(),
                "max-age=31536000".into(),
            ),
            (
                "Content-Security-Policy".into(),
                "default-src 'self'".into(),
            ),
            ("X-Content-Type-Options".into(), "nosniff".into()),
            ("X-Frame-Options".into(), "DENY".into()),
            ("Referrer-Policy".into(), "no-referrer".into()),
            ("Permissions-Policy".into(), "geolocation=()".into()),
        ];
        assert!(
            audit_headers(&good).is_empty(),
            "{:?}",
            audit_headers(&good)
        );
        assert!(audit_headers_text(&good).contains("PASS"));
    }

    #[test]
    fn secret_scanner_finds_redacts_and_previews() {
        let text = concat!(
            "Authorization: Bearer abcdef1234567890XYZ\n",
            "stripe=sk_live_51Hsecretkeyvalue999\n",
            "aws AKIAIOSFODNN7EXAMPLE\n",
            "gh ghp_1234567890abcdefghijklmnopqrstuvwx\n",
            "slack xoxb-1234567890-abcdefghijk\n",
            "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig_here_1234567890\n",
            "db postgres://admin:supersecret@db.example.com:5432/app\n",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----\n"
        );
        let findings = scan_secrets(text);
        let kinds: Vec<&str> = findings.iter().map(|f| f.kind).collect();
        for expected in [
            "bearer_token",
            "stripe_key",
            "aws_access_key",
            "github_token",
            "slack_token",
            "jwt",
            "url_credentials",
            "private_key",
        ] {
            assert!(kinds.contains(&expected), "missing {expected}: {kinds:?}");
        }
        for f in &findings {
            assert!(f.preview.contains('…') || f.preview.chars().all(|c| c == '*'));
            assert!(!f.preview.contains("supersecret"));
        }
        let (redacted, count) = redact_secrets(text);
        assert_eq!(count, findings.len());
        assert!(
            !redacted.contains("sk_live_51Hsecretkeyvalue999"),
            "{redacted}"
        );
        assert!(!redacted.contains("supersecret"), "{redacted}");
        assert!(!redacted.contains("AKIAIOSFODNN7EXAMPLE"), "{redacted}");
        assert!(redacted.contains("[REDACTED:stripe_key]"), "{redacted}");
        assert!(
            redacted.contains("[REDACTED:url_credentials]"),
            "{redacted}"
        );
        assert!(redacted.contains("[REDACTED:private_key]"), "{redacted}");
        assert!(
            redacted.contains("db.example.com"),
            "host stays readable: {redacted}"
        );

        let clean = "nothing secret here, just https://example.com/docs and Bearer";
        assert!(scan_secrets(clean).is_empty());
        assert_eq!(redact_secrets(clean), (clean.to_string(), 0));
    }

    #[test]
    fn cert_parsing_and_time_helpers() {
        let pem = std::fs::read(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/mtls/server.crt"),
        )
        .unwrap();
        let text = String::from_utf8_lossy(&pem);
        let body: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("-----"))
            .flat_map(|l| l.chars())
            .filter(|c| !c.is_whitespace())
            .collect();
        let der = crate::auth::base64_decode(&body).unwrap();
        let (issuer_cn, subject_cn, nb, na, san) = parse_cert_der(&der).unwrap();
        assert_eq!(subject_cn, "localhost");
        assert_eq!(issuer_cn, "ApiForge Test CA");
        assert!(na > nb);
        assert!(san.iter().any(|s| s == "localhost"), "{san:?}");

        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(format_utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(parse_asn1_time(0x17, b"200101000000Z"), Some(1577836800));
        assert_eq!(parse_asn1_time(0x17, b"500101000000Z"), Some(-631152000));
        assert_eq!(parse_asn1_time(0x18, b"20260102030405Z"), Some(1767323045));
        // Bad DER is rejected cleanly.
        assert!(parse_cert_der(&[0x30, 0x05, 0x00]).is_err());
    }

    #[test]
    fn live_tls_probe_against_local_rustls_server() {
        use std::io::Read;
        use std::net::TcpListener;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mtls");
        let cert_pem = std::fs::read(dir.join("server.crt")).unwrap();
        let key_pem = std::fs::read(dir.join("server.key")).unwrap();
        let pem_der = |bytes: &[u8], label: &str| -> Vec<Vec<u8>> {
            let t = String::from_utf8_lossy(bytes);
            let begin = format!("-----BEGIN {label}-----");
            let end = format!("-----END {label}-----");
            let mut out = Vec::new();
            let mut rest = t.as_ref();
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
        };
        #[allow(deprecated)]
        let mut tls = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                pem_der(&cert_pem, "CERTIFICATE")
                    .into_iter()
                    .map(rustls::pki_types::CertificateDer::from)
                    .collect(),
                rustls::pki_types::PrivateKeyDer::try_from(
                    pem_der(&key_pem, "PRIVATE KEY").into_iter().next().unwrap(),
                )
                .unwrap(),
            )
            .unwrap();
        tls.alpn_protocols = vec![b"http/1.1".to_vec()];
        let tls = Arc::new(tls);
        let srv = std::thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            let _ = sock.set_read_timeout(Some(Duration::from_secs(3)));
            #[allow(deprecated)]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let cfg = rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    pem_der(&cert_pem, "CERTIFICATE")
                        .into_iter()
                        .map(rustls::pki_types::CertificateDer::from)
                        .collect(),
                    rustls::pki_types::PrivateKeyDer::try_from(
                        pem_der(&key_pem, "PRIVATE KEY").into_iter().next().unwrap(),
                    )
                    .unwrap(),
                )
                .unwrap();
            let mut conn = rustls::ServerConnection::new(Arc::new(cfg)).unwrap();
            let mut sock2 = sock.try_clone().unwrap();
            let mut stream = rustls::Stream::new(&mut conn, &mut sock2);
            let mut buf = [0u8; 16];
            let _ = stream.read(&mut buf);
        });
        let _ = tls;
        let report = inspect_tls("localhost", port, 5, 1_700_000_000).expect("TLS probe");
        assert_eq!(report.cert.subject_cn, "localhost");
        assert_eq!(report.cert.issuer_cn, "ApiForge Test CA");
        assert!(
            report.cert.days_left > 0,
            "fixture valid: {}",
            report.to_text()
        );
        assert!(report.cert.san.iter().any(|s| s == "localhost"));
        assert!(report.protocol.contains("TLSv1_"), "{}", report.protocol);
        assert!(report.to_text().contains("subject CN: localhost"));
        let _ = srv.join();

        // An expired timestamp shows the warning path.
        let expired = inspect_tls("localhost", port, 1, 4_000_000_000);
        // Listener is gone now: either connection error or expired warning is acceptable.
        if let Ok(r) = expired {
            assert!(r.cert.days_left < 0);
            assert!(r.to_text().contains("EXPIRED"));
        }
    }
}
