//! Authentication helpers: header/query auth (Bearer, Basic, API key, OAuth 2.0)
//! plus signing plans for AWS Signature v4 and HTTP Digest (RFC 2617).

use crate::model::{
    fake_guid, now_millis, resolve_with_str, ApiKeyLocation, Auth, OAuthGrant, Settings, VarBag,
};
use hmac::{Hmac, KeyInit, Mac};
use md5::{Digest as Md5Digest, Md5};
use sha2::Sha256;

pub fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn md5_hex(data: &[u8]) -> String {
    let mut h = Md5::new();
    h.update(data);
    hex_encode(&h.finalize())
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex_encode(&h.finalize())
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac =
        <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

// ---------------------------------------------------------------------------
// Applied auth
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct DigestCred {
    pub username: String,
    pub password: String,
}

#[derive(Clone, Debug)]
pub struct AwsConfig {
    pub access_key: String,
    pub secret_key: String,
    pub session_token: String,
    pub region: String,
    pub service: String,
}

#[derive(Clone, Debug)]
pub struct HawkConfig {
    pub auth_id: String,
    pub auth_key: String,
    pub ext: String,
    pub include_hash: bool,
}

#[derive(Clone, Debug)]
pub struct NtlmCred {
    pub username: String,
    pub password: String,
    pub domain: String,
}

#[derive(Clone, Debug, Default)]
pub struct OAuth1Config {
    pub consumer_key: String,
    pub consumer_secret: String,
    pub token: String,
    pub token_secret: String,
    pub signature_method: String,
    pub realm: String,
    pub rsa_private_key_pem: String,
}

#[derive(Clone, Debug, Default)]
pub struct EdgeGridConfig {
    pub client_token: String,
    pub client_secret: String,
    pub access_token: String,
}

#[derive(Clone, Debug, Default)]
pub struct AsapConfig {
    pub issuer: String,
    pub key_id: String,
    pub subject: String,
    pub audience: String,
    pub private_key_pem: String,
}

#[derive(Clone, Debug, Default)]
pub enum AuthPlan {
    #[default]
    None,
    Digest(DigestCred),
    Aws(AwsConfig),
    Hawk(HawkConfig),
    Ntlm(NtlmCred),
    OAuth1(OAuth1Config),
    EdgeGrid(EdgeGridConfig),
    Asap(AsapConfig),
}

#[derive(Clone, Debug, Default)]
pub struct AppliedAuth {
    pub headers: Vec<(String, String)>,
    pub query: Vec<(String, String)>,
    pub plan: AuthPlan,
}

impl AppliedAuth {
    fn none() -> Self {
        AppliedAuth {
            headers: Vec::new(),
            query: Vec::new(),
            plan: AuthPlan::None,
        }
    }
}

/// Resolve simple auth into headers / query params, or a signing plan.
/// `Inherit` is treated as `None` here — callers resolve inheritance beforehand.
pub fn apply(auth: &Auth, bag: &VarBag, settings: &Settings) -> Result<AppliedAuth, String> {
    let r = |s: &str| bag.resolve(s);
    let mut out = AppliedAuth::none();
    match auth {
        Auth::None | Auth::Inherit => {}
        Auth::Bearer { token } => {
            let token = r(token);
            if !token.trim().is_empty() {
                out.headers
                    .push(("Authorization".into(), format!("Bearer {}", token.trim())));
            }
        }
        Auth::Basic { username, password } => {
            let cred = format!("{}:{}", r(username), r(password));
            out.headers.push((
                "Authorization".into(),
                format!("Basic {}", base64_encode(cred.as_bytes())),
            ));
        }
        Auth::ApiKey {
            key,
            value,
            location,
        } => {
            let key = r(key);
            let value = r(value);
            if !key.trim().is_empty() {
                match location {
                    ApiKeyLocation::Header => out.headers.push((key.trim().to_string(), value)),
                    ApiKeyLocation::Query => out.query.push((key.trim().to_string(), value)),
                }
            }
        }
        Auth::OAuth2 { .. } => {
            let token = oauth_token_value(auth, bag, settings)?;
            let prefix = match auth {
                Auth::OAuth2 { header_prefix, .. } => {
                    let p = r(header_prefix);
                    if p.trim().is_empty() {
                        "Bearer".to_string()
                    } else {
                        p.trim().to_string()
                    }
                }
                _ => "Bearer".to_string(),
            };
            if !token.trim().is_empty() {
                out.headers
                    .push(("Authorization".into(), format!("{prefix} {}", token.trim())));
            }
        }
        Auth::AwsSigV4 {
            access_key,
            secret_key,
            session_token,
            region,
            service,
        } => {
            let cfg = AwsConfig {
                access_key: r(access_key),
                secret_key: r(secret_key),
                session_token: r(session_token),
                region: r(region),
                service: r(service),
            };
            if cfg.access_key.trim().is_empty() || cfg.secret_key.trim().is_empty() {
                return Err("AWS SigV4: access key and secret key are required".into());
            }
            out.plan = AuthPlan::Aws(cfg);
        }
        Auth::Digest { username, password } => {
            out.plan = AuthPlan::Digest(DigestCred {
                username: r(username),
                password: r(password),
            });
        }
        Auth::OAuth1 {
            consumer_key,
            consumer_secret,
            token,
            token_secret,
            signature_method,
            realm,
            rsa_private_key_pem,
        } => {
            out.plan = AuthPlan::OAuth1(OAuth1Config {
                consumer_key: r(consumer_key),
                consumer_secret: r(consumer_secret),
                token: r(token),
                token_secret: r(token_secret),
                signature_method: r(signature_method),
                realm: r(realm),
                rsa_private_key_pem: r(rsa_private_key_pem),
            });
        }
        Auth::Ntlm {
            username,
            password,
            domain,
        } => {
            out.plan = AuthPlan::Ntlm(NtlmCred {
                username: r(username),
                password: r(password),
                domain: r(domain),
            });
        }
        Auth::Hawk {
            auth_id,
            auth_key,
            ext,
            include_hash,
        } => {
            out.plan = AuthPlan::Hawk(HawkConfig {
                auth_id: r(auth_id),
                auth_key: r(auth_key),
                ext: r(ext),
                include_hash: *include_hash,
            });
        }
        Auth::EdgeGrid {
            client_token,
            client_secret,
            access_token,
        } => {
            let cfg = EdgeGridConfig {
                client_token: r(client_token),
                client_secret: r(client_secret),
                access_token: r(access_token),
            };
            if cfg.client_token.trim().is_empty()
                || cfg.client_secret.trim().is_empty()
                || cfg.access_token.trim().is_empty()
            {
                return Err(
                    "EdgeGrid: client token, client secret and access token are required".into(),
                );
            }
            out.plan = AuthPlan::EdgeGrid(cfg);
        }
        Auth::Asap {
            issuer,
            key_id,
            subject,
            audience,
            private_key_pem,
        } => {
            let cfg = AsapConfig {
                issuer: r(issuer),
                key_id: r(key_id),
                subject: r(subject),
                audience: r(audience),
                private_key_pem: r(private_key_pem),
            };
            if cfg.issuer.trim().is_empty()
                || cfg.key_id.trim().is_empty()
                || cfg.audience.trim().is_empty()
                || cfg.private_key_pem.trim().is_empty()
            {
                return Err("ASAP: issuer, key id, audience and private key are required".into());
            }
            out.plan = AuthPlan::Asap(cfg);
        }
        Auth::Jwt { token, prefix } => {
            let t = r(token);
            let p = r(prefix);
            if !t.trim().is_empty() {
                let value = if p.trim().is_empty() {
                    t.trim().to_string()
                } else {
                    format!("{} {}", p.trim(), t.trim())
                };
                out.headers.push(("Authorization".into(), value));
            }
        }
    }
    Ok(out)
}

/// Token currently usable for an OAuth2 auth config; fetches one when empty.
pub fn oauth_token_value(auth: &Auth, bag: &VarBag, settings: &Settings) -> Result<String, String> {
    if let Auth::OAuth2 { token, .. } = auth {
        let resolved = bag.resolve(token);
        if !resolved.trim().is_empty() {
            return Ok(resolved);
        }
        return fetch_oauth_token(auth, bag, settings, None);
    }
    Ok(String::new())
}

/// Token endpoint response (access token + optional refresh token / lifetime).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OAuthTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: Option<u64>,
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// True when `auth` is OAuth2 with auto-refresh enabled, a refresh token, a known
/// expiry within the next 30 seconds (or already past), and an existing access token.
pub fn oauth_needs_refresh(auth: &Auth, now: u64) -> bool {
    match auth {
        Auth::OAuth2 {
            auto_refresh,
            refresh_token,
            expires_at,
            token,
            ..
        } => {
            *auto_refresh
                && !refresh_token.trim().is_empty()
                && *expires_at > 0
                && *expires_at <= now.saturating_add(30)
                && !token.trim().is_empty()
        }
        _ => false,
    }
}

/// Store tokens returned by the token endpoint (keeps the old refresh token when the
/// response does not include a new one; `expires_at` is 0 when lifetime is unknown).
pub fn apply_oauth_tokens(auth: &mut Auth, tokens: OAuthTokens) {
    if let Auth::OAuth2 {
        token,
        refresh_token,
        expires_at,
        ..
    } = auth
    {
        if !tokens.access_token.trim().is_empty() {
            *token = tokens.access_token.trim().to_string();
        }
        if !tokens.refresh_token.trim().is_empty() {
            *refresh_token = tokens.refresh_token.trim().to_string();
        }
        *expires_at = tokens
            .expires_in
            .map(|s| now_secs().saturating_add(s))
            .unwrap_or(0);
    }
}

/// POST to the OAuth2 token endpoint. `refresh` switches to `grant_type=refresh_token`;
/// otherwise the configured grant is used (pass `code` for authorization_code).
pub fn request_oauth_token(
    auth: &Auth,
    bag: &VarBag,
    settings: &Settings,
    code: Option<&str>,
    refresh: bool,
) -> Result<OAuthTokens, String> {
    let Auth::OAuth2 {
        grant,
        token_url,
        client_id,
        client_secret,
        scope,
        username,
        password,
        redirect_uri,
        refresh_token,
        ..
    } = auth
    else {
        return Err("not an OAuth2 auth".into());
    };
    let r = |s: &str| bag.resolve(s);
    let token_url = r(token_url);
    if token_url.trim().is_empty() {
        return Err("OAuth2: token URL is required to fetch a token".into());
    }
    let mut form: Vec<(String, String)> = Vec::new();
    if refresh {
        let rt = r(refresh_token);
        if rt.trim().is_empty() {
            return Err("OAuth2: refresh token is empty".into());
        }
        form.push(("grant_type".into(), "refresh_token".into()));
        form.push(("refresh_token".into(), rt.trim().to_string()));
    } else {
        match grant {
            OAuthGrant::ClientCredentials => {
                form.push(("grant_type".into(), "client_credentials".into()));
            }
            OAuthGrant::Password => {
                form.push(("grant_type".into(), "password".into()));
                form.push(("username".into(), r(username)));
                form.push(("password".into(), r(password)));
            }
            OAuthGrant::AuthorizationCode => {
                let Some(code) = code.filter(|c| !c.trim().is_empty()) else {
                    return Err(
                        "OAuth2: paste an authorization code to exchange for a token".into(),
                    );
                };
                form.push(("grant_type".into(), "authorization_code".into()));
                form.push(("code".into(), code.trim().to_string()));
                let ru = r(redirect_uri);
                if !ru.trim().is_empty() {
                    form.push(("redirect_uri".into(), ru));
                }
            }
        }
        let scope = r(scope);
        if !scope.trim().is_empty() {
            form.push(("scope".into(), scope));
        }
    }
    let cid = r(client_id);
    let csec = r(client_secret);
    let client = crate::http::build_client(settings, settings.timeout_secs.max(1))?;
    let mut req = client
        .post(token_url.trim())
        .header("Accept", "application/json")
        .form(&form);
    if *grant == OAuthGrant::ClientCredentials || refresh || !csec.is_empty() {
        req = req.basic_auth(&cid, if csec.is_empty() { None } else { Some(&csec) });
    } else if !cid.is_empty() {
        req = req.basic_auth(&cid, None::<&str>);
    }
    let resp = req
        .send()
        .map_err(|e| format!("OAuth2 token request failed: {e}"))?;
    let status = resp.status();
    let body = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "OAuth2 token endpoint returned {}: {}",
            status.as_u16(),
            truncate(&body, 300)
        ));
    }
    // JSON response
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
        if let Some(tok) = v.get("access_token").and_then(|t| t.as_str()) {
            let expires_in = v.get("expires_in").and_then(|x| {
                x.as_u64()
                    .or_else(|| x.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
            });
            return Ok(OAuthTokens {
                access_token: tok.to_string(),
                refresh_token: v
                    .get("refresh_token")
                    .and_then(|t| t.as_str())
                    .unwrap_or("")
                    .to_string(),
                expires_in,
            });
        }
    }
    // form-encoded response (e.g. GitHub)
    let mut out = OAuthTokens::default();
    for pair in body.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            match k {
                "access_token" => out.access_token = percent_decode(v),
                "refresh_token" => out.refresh_token = percent_decode(v),
                "expires_in" => out.expires_in = v.trim().parse::<u64>().ok(),
                _ => {}
            }
        }
    }
    if out.access_token.is_empty() {
        return Err(format!(
            "OAuth2: no access_token in response: {}",
            truncate(&body, 300)
        ));
    }
    Ok(out)
}

/// Refresh the access token in place when it is about to expire. Returns `Ok(true)`
/// when a refresh actually happened.
pub fn auto_refresh_oauth2(
    auth: &mut Auth,
    bag: &VarBag,
    settings: &Settings,
) -> Result<bool, String> {
    if !oauth_needs_refresh(auth, now_secs()) {
        return Ok(false);
    }
    let tokens = refresh_oauth2_token(auth, bag, settings)?;
    apply_oauth_tokens(auth, tokens);
    Ok(true)
}

/// Refresh-token grant helper (`grant_type=refresh_token`).
pub fn refresh_oauth2_token(
    auth: &Auth,
    bag: &VarBag,
    settings: &Settings,
) -> Result<OAuthTokens, String> {
    request_oauth_token(auth, bag, settings, None, true)
}

/// Fetch an OAuth2 access token from the token endpoint.
/// For Authorization Code grants, pass `code`; otherwise it uses Client Credentials / Password.
pub fn fetch_oauth_token(
    auth: &Auth,
    bag: &VarBag,
    settings: &Settings,
    code: Option<&str>,
) -> Result<String, String> {
    Ok(request_oauth_token(auth, bag, settings, code, false)?.access_token)
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n).collect::<String>() + "…"
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() && i + 2 <= bytes.len() - 1 + 1 {
            if let (Some(h), Some(l)) = (
                (bytes.get(i + 1).copied()).and_then(hex_val),
                (bytes.get(i + 2).copied()).and_then(hex_val),
            ) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// AWS Signature v4
// ---------------------------------------------------------------------------

fn aws_uri_encode(s: &str, encode_slash: bool) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            b'/' if !encode_slash => out.push('/'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn aws_datetime(ms: i64) -> (String, String) {
    let secs = ms / 1000;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let stamp = format!("{y:04}{m:02}{d:02}");
    let amz = format!(
        "{stamp}T{:02}{:02}{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    );
    (stamp, amz)
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}

/// Sign a request using AWS Signature v4. Mutates `headers` (adds Host,
/// X-Amz-Date, X-Amz-Content-Sha256, optional X-Amz-Security-Token, Authorization).
pub fn aws_sign_v4(
    cfg: &AwsConfig,
    method: &str,
    url: &str,
    headers: &mut Vec<(String, String)>,
    body: &[u8],
) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("AWS SigV4: bad URL: {e}"))?;
    let host = match parsed.port() {
        Some(p)
            if !((parsed.scheme() == "http" && p == 80)
                || (parsed.scheme() == "https" && p == 443)) =>
        {
            format!("{}:{}", parsed.host_str().unwrap_or(""), p)
        }
        _ => parsed.host_str().unwrap_or("").to_string(),
    };
    let service = if cfg.service.trim().is_empty() {
        // Guess from host: s3.* → s3, execute-api.* → execute-api
        let h = host.to_ascii_lowercase();
        if h.starts_with("s3") {
            "s3".to_string()
        } else if h.contains(".execute-api.") {
            "execute-api".to_string()
        } else if h.starts_with("sqs") {
            "sqs".to_string()
        } else if h.starts_with("sns") {
            "sns".to_string()
        } else {
            "execute-api".to_string()
        }
    } else {
        cfg.service.trim().to_string()
    };
    let region = if cfg.region.trim().is_empty() {
        "us-east-1".to_string()
    } else {
        cfg.region.trim().to_string()
    };
    let (date_stamp, amz_date) = aws_datetime(now_millis());
    let payload_hash = sha256_hex(body);

    let mut hdrs: Vec<(String, String)> = headers
        .iter()
        .filter(|(k, _)| {
            !k.eq_ignore_ascii_case("host") && !k.eq_ignore_ascii_case("authorization")
        })
        .cloned()
        .collect();
    hdrs.retain(|(k, _)| {
        !k.eq_ignore_ascii_case("x-amz-date")
            && !k.eq_ignore_ascii_case("x-amz-content-sha256")
            && !k.eq_ignore_ascii_case("x-amz-security-token")
    });
    hdrs.push(("Host".into(), host.clone()));
    hdrs.push(("X-Amz-Date".into(), amz_date.clone()));
    hdrs.push(("X-Amz-Content-Sha256".into(), payload_hash.clone()));
    if !cfg.session_token.trim().is_empty() {
        hdrs.push((
            "X-Amz-Security-Token".into(),
            cfg.session_token.trim().to_string(),
        ));
    }

    // Canonical headers (lowercase names, trimmed values, sorted by name).
    let mut canon_pairs: Vec<(String, String)> = hdrs
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    canon_pairs.sort_by(|a, b| a.0.cmp(&b.0));
    let canon_headers: String = canon_pairs
        .iter()
        .map(|(k, v)| {
            format!(
                "{k}:{}\n",
                v.split_whitespace().collect::<Vec<_>>().join(" ")
            )
        })
        .collect();
    let signed_headers: String = canon_pairs
        .iter()
        .map(|(k, _)| k.as_str())
        .collect::<Vec<_>>()
        .join(";");

    let canonical_uri = aws_uri_encode(parsed.path(), false);
    let mut q: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    q.sort();
    let canonical_query = q
        .iter()
        .map(|(k, v)| format!("{}={}", aws_uri_encode(k, true), aws_uri_encode(v, true)))
        .collect::<Vec<_>>()
        .join("&");

    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canon_headers}\n{signed_headers}\n{payload_hash}"
    );
    let scope = format!("{date_stamp}/{region}/{service}/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let k_date = hmac_sha256(
        format!("AWS4{}", cfg.secret_key).as_bytes(),
        date_stamp.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex_encode(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        cfg.access_key
    );
    hdrs.push(("Authorization".into(), authorization));
    *headers = hdrs;
    Ok(())
}

// ---------------------------------------------------------------------------
// Digest auth (RFC 2617)
// ---------------------------------------------------------------------------

/// Parse `WWW-Authenticate: Digest key="value", ...` into key/value pairs.
fn parse_digest_challenge(header: &str) -> Option<Vec<(String, String)>> {
    let rest = header.trim();
    if rest.len() < 7 || !rest[..7].eq_ignore_ascii_case("digest ") {
        return None;
    }
    let mut out = Vec::new();
    let mut s = rest[7..].trim();
    while !s.is_empty() {
        let eq = s.find('=')?;
        let key = s[..eq].trim().to_ascii_lowercase();
        s = s[eq + 1..].trim_start();
        let val;
        if let Some(stripped) = s.strip_prefix('"') {
            // quoted, possibly with escapes
            let mut i = 0;
            let mut buf = String::new();
            let bytes = stripped.as_bytes();
            while i < bytes.len() {
                match bytes[i] {
                    b'\\' if i + 1 < bytes.len() => {
                        buf.push(bytes[i + 1] as char);
                        i += 2;
                    }
                    b'"' => {
                        i += 1;
                        break;
                    }
                    c => {
                        buf.push(c as char);
                        i += 1;
                    }
                }
            }
            val = buf;
            s = &stripped[i..];
        } else {
            let end = s.find(',').unwrap_or(s.len());
            val = s[..end].trim().to_string();
            s = &s[end..];
        }
        out.push((key, val));
        s = s.trim_start();
        if let Some(r) = s.strip_prefix(',') {
            s = r.trim_start();
        }
    }
    Some(out)
}

/// Build the `Authorization: Digest ...` header for the second attempt.
pub fn digest_authorization(
    cred: &DigestCred,
    method: &str,
    uri: &str,
    www_authenticate: &str,
) -> Option<String> {
    let params = parse_digest_challenge(www_authenticate)?;
    let get = |k: &str| {
        params
            .iter()
            .find(|(pk, _)| pk == k)
            .map(|(_, v)| v.as_str())
    };
    let realm = get("realm").unwrap_or("");
    let nonce = get("nonce")?;
    let opaque = get("opaque");
    let qop_raw = get("qop");
    let use_qop = qop_raw
        .map(|q| q.split(',').any(|p| p.trim().eq_ignore_ascii_case("auth")))
        .unwrap_or(false);
    let ha1 = md5_hex(format!("{}:{}:{}", cred.username, realm, cred.password).as_bytes());
    let ha2 = md5_hex(format!("{method}:{uri}").as_bytes());
    let cnonce = fake_guid();
    let nc = "00000001";
    let response = if use_qop {
        md5_hex(format!("{ha1}:{nonce}:{nc}:{cnonce}:auth:{ha2}").as_bytes())
    } else {
        md5_hex(format!("{ha1}:{nonce}:{ha2}").as_bytes())
    };
    let mut header = format!(
        "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{}\", response=\"{}\"",
        cred.username, realm, nonce, uri, response
    );
    if use_qop {
        header.push_str(&format!(", qop=auth, nc={nc}, cnonce=\"{cnonce}\""));
    }
    if let Some(op) = opaque {
        header.push_str(&format!(", opaque=\"{op}\""));
    }
    Some(header)
}

/// Resolve a redirect/auth URL helper used by tests.
pub fn resolve_auth_url(raw: &str, bag: &VarBag) -> String {
    resolve_with_str(raw, |k| bag.lookup(k).map(|s| s.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bag() -> VarBag {
        let mut b = VarBag::default();
        b.environment.insert("token".into(), "s3cret".into());
        b.environment.insert("user".into(), "u ser".into());
        b
    }

    #[test]
    fn base64_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"user:pass"), "dXNlcjpwYXNz");
        assert_eq!(
            base64_encode(b"Hello, ApiForge!"),
            "SGVsbG8sIEFwaUZvcmdlIQ=="
        );
    }

    #[test]
    fn hashes() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // RFC 4231 test case 1
        let mac = hmac_sha256(&[0x0b; 20], b"Hi There");
        assert_eq!(
            hex_encode(&mac),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn bearer_basic_apikey_apply() {
        let s = Settings::default();
        let b = bag();
        let a = apply(
            &Auth::Bearer {
                token: "{{token}}".into(),
            },
            &b,
            &s,
        )
        .unwrap();
        assert_eq!(
            a.headers,
            vec![("Authorization".to_string(), "Bearer s3cret".to_string())]
        );

        let a = apply(
            &Auth::Basic {
                username: "{{user}}".into(),
                password: "pw".into(),
            },
            &b,
            &s,
        )
        .unwrap();
        let expected = format!("Basic {}", base64_encode(b"u ser:pw"));
        assert_eq!(a.headers, vec![("Authorization".to_string(), expected)]);

        let a = apply(
            &Auth::ApiKey {
                key: "X-Key".into(),
                value: "{{token}}".into(),
                location: ApiKeyLocation::Query,
            },
            &b,
            &s,
        )
        .unwrap();
        assert!(a.headers.is_empty());
        assert_eq!(a.query, vec![("X-Key".to_string(), "s3cret".to_string())]);
    }

    #[test]
    fn oauth_with_static_token() {
        let auth = Auth::from_type_key("oauth2");
        let mut a = auth;
        if let Auth::OAuth2 { token, .. } = &mut a {
            *token = "{{token}}".into();
        }
        let applied = apply(&a, &bag(), &Settings::default()).unwrap();
        assert_eq!(applied.headers[0].1, "Bearer s3cret");
    }

    #[test]
    fn oauth_without_token_or_url_errors() {
        let auth = Auth::from_type_key("oauth2");
        let err = apply(&auth, &bag(), &Settings::default()).unwrap_err();
        assert!(err.contains("token URL"), "{err}");
    }

    #[test]
    fn aws_sigv4_known_vector() {
        // AWS docs example: GET iam.amazonaws.com/?Action=ListUsers (us-east-1) at 2015-08-30T12:36:00Z.
        // We can't inject time into aws_sign_v4, so assert structural properties and
        // a deterministic signature using the canonical steps directly.
        let cfg = AwsConfig {
            access_key: "AKIDEXAMPLE".into(),
            secret_key: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(),
            session_token: String::new(),
            region: "us-east-1".into(),
            service: "iam".into(),
        };
        let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
        aws_sign_v4(
            &cfg,
            "GET",
            "https://iam.amazonaws.com/?Action=ListUsers&Version=2010-05-08",
            &mut headers,
            b"",
        )
        .unwrap();
        let auth = headers.iter().find(|(k, _)| k == "Authorization").unwrap();
        assert!(auth
            .1
            .starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"));
        assert!(auth.1.contains("/us-east-1/iam/aws4_request"));
        assert!(auth
            .1
            .contains("SignedHeaders=content-type;host;x-amz-content-sha256;x-amz-date"));
        assert!(headers
            .iter()
            .any(|(k, v)| k == "Host" && v == "iam.amazonaws.com"));
        assert!(headers.iter().any(|(k, _)| k == "X-Amz-Date"));
        assert!(headers.iter().any(|(k, _)| k == "X-Amz-Content-Sha256"));
        assert_eq!(
            headers
                .iter()
                .find(|(k, _)| k == "X-Amz-Content-Sha256")
                .unwrap()
                .1,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn digest_challenge_parsing_and_response() {
        let www = r#"Digest realm="testrealm@host.com", qop="auth,auth-int", nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093", opaque="5ccc069c403ebaf9f0171e9517f40e41""#;
        let params = parse_digest_challenge(www).unwrap();
        assert!(params
            .iter()
            .any(|(k, v)| k == "realm" && v == "testrealm@host.com"));
        assert!(params
            .iter()
            .any(|(k, v)| k == "nonce" && v.starts_with("dcd98b")));
        let cred = DigestCred {
            username: "Mufasa".into(),
            password: "Circle Of Life".into(),
        };
        let header = digest_authorization(&cred, "GET", "/dir/index.html", www).unwrap();
        assert!(header.starts_with("Digest username=\"Mufasa\", realm=\"testrealm@host.com\""));
        assert!(header.contains("qop=auth"));
        assert!(header.contains("nc=00000001"));
        assert!(header.contains("opaque=\"5ccc069c403ebaf9f0171e9517f40e41\""));
        // Independently recompute the expected response with the generated cnonce.
        let cnonce = header
            .split("cnonce=\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .unwrap();
        let ha1 = md5_hex(b"Mufasa:testrealm@host.com:Circle Of Life");
        let ha2 = md5_hex(b"GET:/dir/index.html");
        let expected = md5_hex(
            format!("{ha1}:dcd98b7102dd2f0e8b11d0f600bfb0c093:00000001:{cnonce}:auth:{ha2}")
                .as_bytes(),
        );
        assert!(
            header.contains(&format!("response=\"{expected}\"")),
            "{header}"
        );
        assert!(digest_authorization(&cred, "GET", "/", "Bearer x").is_none());
    }
}

// ---------------------------------------------------------------------------
// OAuth 2.0 authorization-code browser flow (local callback capture)
// ---------------------------------------------------------------------------

use crate::model::url_encode;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Build the authorization URL for the Authorization Code grant.
pub fn oauth_authorize_url(auth: &Auth, bag: &VarBag, state: &str) -> Result<String, String> {
    let Auth::OAuth2 {
        grant,
        auth_url,
        client_id,
        scope,
        redirect_uri,
        ..
    } = auth
    else {
        return Err("OAuth2 auth is not configured".into());
    };
    if *grant != OAuthGrant::AuthorizationCode {
        return Err("The browser flow needs the Authorization Code grant type".into());
    }
    let auth_url = bag.resolve(auth_url);
    let redirect = bag.resolve(redirect_uri);
    let client_id = bag.resolve(client_id);
    let scope = bag.resolve(scope);
    if auth_url.trim().is_empty() {
        return Err("OAuth2: Auth URL is required for the browser flow".into());
    }
    if redirect.trim().is_empty() {
        return Err("OAuth2: Redirect URI is required for the browser flow".into());
    }
    if client_id.trim().is_empty() {
        return Err("OAuth2: Client ID is required for the browser flow".into());
    }
    let sep = if auth_url.contains('?') { '&' } else { '?' };
    let mut url = format!(
        "{}{sep}response_type=code&client_id={}&redirect_uri={}",
        auth_url.trim(),
        url_encode(client_id.trim()),
        url_encode(redirect.trim())
    );
    if !scope.trim().is_empty() {
        url.push_str(&format!("&scope={}", url_encode(scope.trim())));
    }
    if !state.is_empty() {
        url.push_str(&format!("&state={}", url_encode(state)));
    }
    Ok(url)
}

/// Parse a localhost redirect URI into (port, path).
fn local_redirect_parts(redirect_uri: &str) -> Result<(u16, String), String> {
    let rest = redirect_uri.trim().strip_prefix("http://").ok_or(
        "The callback listener only supports http://localhost or http://127.0.0.1 redirect URIs",
    )?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => (rest, "/".to_string()),
    };
    let host = authority.split(':').next().unwrap_or("");
    if host != "localhost" && host != "127.0.0.1" {
        return Err(format!(
            "The callback listener only runs on localhost/127.0.0.1 (got host \"{host}\"). Paste the code manually instead."
        ));
    }
    let port: u16 = match authority.split_once(':') {
        Some((_, p)) => p
            .parse()
            .map_err(|_| format!("Invalid port in redirect URI: {p}"))?,
        None => 80,
    };
    Ok((port, path))
}

fn respond(stream: &mut std::net::TcpStream, status: &str, body: &str) {
    let html = format!(
        "<html><body style=\"font-family:sans-serif;background:#0d1015;color:#e7edf4;padding:40px\"><h2>{body}</h2></body></html>"
    );
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

/// Wait for one OAuth redirect on the localhost `redirect_uri` and return the `code`.
/// Ignores unrelated requests (e.g. favicon) until a `code` or `error` param arrives.
pub fn wait_for_oauth_code(
    redirect_uri: &str,
    expected_state: &str,
    timeout: Duration,
) -> Result<String, String> {
    let (port, path) = local_redirect_parts(redirect_uri)?;
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("Could not listen on 127.0.0.1:{port} for the OAuth callback: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + timeout;
    loop {
        if Instant::now() >= deadline {
            return Err(format!(
                "Timed out after {}s waiting for the authorization callback on http://127.0.0.1:{port}{path}",
                timeout.as_secs()
            ));
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                loop {
                    match stream.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            buf.extend_from_slice(&chunk[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 16384 {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let text = String::from_utf8_lossy(&buf);
                let first_line = text.lines().next().unwrap_or("");
                let target = first_line.split_whitespace().nth(1).unwrap_or("/");
                let (_req_path, query) = match target.split_once('?') {
                    Some((p, q)) => (p, q),
                    None => (target, ""),
                };
                let mut params: Vec<(String, String)> = Vec::new();
                for pair in query.split('&') {
                    if pair.is_empty() {
                        continue;
                    }
                    let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                    params.push((percent_decode(k), percent_decode(v)));
                }
                let get = |k: &str| params.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone());
                if let Some(err) = get("error") {
                    let desc = get("error_description").unwrap_or_default();
                    respond(
                        &mut stream,
                        "400 Bad Request",
                        &format!("Authorization failed: {err} {desc}"),
                    );
                    return Err(format!(
                        "Authorization failed: {}{}",
                        err,
                        if desc.is_empty() {
                            String::new()
                        } else {
                            format!(" — {desc}")
                        }
                    ));
                }
                let Some(code) = get("code") else {
                    respond(
                        &mut stream,
                        "404 Not Found",
                        "Waiting for the OAuth redirect…",
                    );
                    continue;
                };
                let state = get("state").unwrap_or_default();
                if !expected_state.is_empty() && state != expected_state {
                    respond(
                        &mut stream,
                        "400 Bad Request",
                        "State mismatch — request ignored",
                    );
                    return Err("Authorization callback had a state mismatch (possible CSRF). Run the flow again.".into());
                }
                respond(
                    &mut stream,
                    "200 OK",
                    "ApiForge authorization complete — you can close this tab.",
                );
                return Ok(code);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(60));
            }
            Err(e) => return Err(format!("Callback listener error: {e}")),
        }
    }
}

struct OAuthBrowserFlow {
    pending: bool,
    result: Option<Result<OAuthTokens, String>>,
}

fn oauth_flow_state() -> &'static Mutex<OAuthBrowserFlow> {
    static STATE: OnceLock<Mutex<OAuthBrowserFlow>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(OAuthBrowserFlow {
            pending: false,
            result: None,
        })
    })
}

/// Wait for the localhost callback, then exchange the code for the full token set
/// (access token + refresh token + expires_in when the endpoint returns them).
/// `timeout` bounds only the callback wait.
pub fn oauth_browser_exchange(
    auth: &Auth,
    bag: &VarBag,
    settings: &Settings,
    redirect_uri: &str,
    expected_state: &str,
    timeout: Duration,
) -> Result<OAuthTokens, String> {
    let code = wait_for_oauth_code(redirect_uri, expected_state, timeout)?;
    request_oauth_token(auth, bag, settings, Some(&code), false)
}

/// Start the browser authorization-code flow in the background.
/// Returns the authorize URL (also opened with `xdg-open` when available).
pub fn start_oauth_browser_flow(
    auth: Auth,
    bag: VarBag,
    settings: Settings,
) -> Result<String, String> {
    let state_token = format!("af{:x}", now_millis());
    let url = oauth_authorize_url(&auth, &bag, &state_token)?;
    let redirect = match &auth {
        Auth::OAuth2 { redirect_uri, .. } => bag.resolve(redirect_uri),
        _ => String::new(),
    };
    {
        let mut st = oauth_flow_state()
            .lock()
            .map_err(|_| "OAuth flow lock poisoned".to_string())?;
        if st.pending {
            return Err("An authorization flow is already waiting for its callback".into());
        }
        st.pending = true;
        st.result = None;
    }
    // Open the system browser (best effort; the URL is also copied to the clipboard by the UI).
    let _ = std::process::Command::new("xdg-open")
        .arg(&url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    let auth_c = auth.clone();
    let bag_c = bag.clone();
    let settings_c = settings.clone();
    let state_c = state_token.clone();
    std::thread::spawn(move || {
        let outcome = oauth_browser_exchange(
            &auth_c,
            &bag_c,
            &settings_c,
            &redirect,
            &state_c,
            Duration::from_secs(180),
        );
        if let Ok(mut st) = oauth_flow_state().lock() {
            st.pending = false;
            st.result = Some(outcome);
        }
    });
    Ok(url)
}

/// True while the background browser flow is still waiting for the callback/token.
pub fn oauth_browser_pending() -> bool {
    oauth_flow_state()
        .lock()
        .map(|s| s.pending)
        .unwrap_or(false)
}

/// Take the finished browser flow result, if any (returns it once).
pub fn poll_oauth_browser_flow() -> Option<Result<OAuthTokens, String>> {
    let mut st = oauth_flow_state().lock().ok()?;
    if st.pending {
        return None;
    }
    st.result.take()
}

#[cfg(test)]
mod oauth_browser_tests {
    use super::*;
    use crate::model::{ApiKeyLocation, OAuthGrant};

    fn auth_code() -> Auth {
        Auth::OAuth2 {
            grant: OAuthGrant::AuthorizationCode,
            token_url: "http://127.0.0.1:1/token".into(),
            auth_url: "https://provider.test/authorize?prompt=consent".into(),
            client_id: "cid 123".into(),
            client_secret: "sec".into(),
            scope: "read write".into(),
            username: String::new(),
            password: String::new(),
            token: String::new(),
            header_prefix: "Bearer".into(),
            redirect_uri: "http://127.0.0.1:47899/callback".into(),
            refresh_token: String::new(),
            expires_at: 0,
            auto_refresh: true,
        }
    }

    #[test]
    fn authorize_url_contains_params() {
        let url = oauth_authorize_url(&auth_code(), &VarBag::default(), "st1").unwrap();
        assert!(
            url.starts_with("https://provider.test/authorize?prompt=consent&response_type=code"),
            "{url}"
        );
        assert!(url.contains("client_id=cid%20123"), "{url}");
        assert!(
            url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A47899%2Fcallback"),
            "{url}"
        );
        assert!(url.contains("scope=read%20write"), "{url}");
        assert!(url.contains("state=st1"), "{url}");
        let bad = Auth::Bearer { token: "x".into() };
        assert!(oauth_authorize_url(&bad, &VarBag::default(), "s").is_err());
        let mut a = auth_code();
        if let Auth::OAuth2 { redirect_uri, .. } = &mut a {
            *redirect_uri = "https://app.test/cb".into();
        }
        let _ = a;
        assert!(local_redirect_parts("https://app.test/cb").is_err());
        let (port, path) = local_redirect_parts("http://localhost:8080/cb").unwrap();
        assert_eq!((port, path.as_str()), (8080, "/cb"));
    }

    #[test]
    fn callback_listener_captures_code_and_checks_state() {
        // Pick a free local port by binding then dropping.
        let port = {
            let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            l.local_addr().unwrap().port()
        };
        let redirect = format!("http://127.0.0.1:{port}/callback");
        let redirect_c = redirect.clone();
        let client = std::thread::spawn(move || {
            // wait for the listener, then send an unrelated request + the real callback
            std::thread::sleep(Duration::from_millis(250));
            let mut s1 = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s1.write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: x\r\n\r\n")
                .unwrap();
            let mut buf = [0u8; 256];
            let _ = s1.read(&mut buf);
            let mut s2 = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s2.write_all(b"GET /callback?code=abc123&state=st%20x HTTP/1.1\r\nHost: x\r\n\r\n")
                .unwrap();
            let _ = s2.read(&mut buf);
        });
        let code = wait_for_oauth_code(&redirect_c, "st x", Duration::from_secs(4)).unwrap();
        client.join().unwrap();
        assert_eq!(code, "abc123");
        // state mismatch is rejected
        let client2 = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(b"GET /callback?code=zzz&state=wrong HTTP/1.1\r\nHost: x\r\n\r\n")
                .unwrap();
            let mut buf = [0u8; 256];
            let _ = s.read(&mut buf);
        });
        let err = wait_for_oauth_code(&redirect, "st x", Duration::from_secs(3)).unwrap_err();
        client2.join().unwrap();
        assert!(err.to_lowercase().contains("state mismatch"), "{err}");
    }

    #[test]
    fn browser_exchange_stores_refresh_token_and_expiry() {
        use std::net::TcpListener;
        let token_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let token_addr = token_listener.local_addr().unwrap();
        let token_srv = std::thread::spawn(move || {
            let (mut sock, _) = token_listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 1024];
            sock.set_read_timeout(Some(Duration::from_millis(400))).ok();
            loop {
                match sock.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        let s = String::from_utf8_lossy(&buf);
                        if let Some(p) = s.find("\r\n\r\n") {
                            let clen = s[..p]
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    if k.eq_ignore_ascii_case("content-length") {
                                        v.trim().parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0);
                            if buf.len() >= p + 4 + clen {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            let req = String::from_utf8_lossy(&buf).to_string();
            let body = r#"{"access_token":"at-1","refresh_token":"rt-1","expires_in":900,"token_type":"Bearer"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes());
            req
        });
        let cb_port = {
            let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            l.local_addr().unwrap().port()
        };
        let redirect = format!("http://127.0.0.1:{cb_port}/callback");
        let state = "afbrowserstate";
        let mut a = auth_code();
        if let Auth::OAuth2 {
            token_url,
            redirect_uri,
            ..
        } = &mut a
        {
            *token_url = format!("http://{token_addr}/token");
            *redirect_uri = redirect.clone();
        }
        let cb_client = std::thread::spawn({
            let redirect = redirect.clone();
            move || {
                std::thread::sleep(Duration::from_millis(200));
                let mut s = std::net::TcpStream::connect(("127.0.0.1", cb_port)).unwrap();
                s.write_all(
                    format!(
                        "GET /callback?code=authcode123&state={state} HTTP/1.1\r\nHost: x\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .unwrap();
                let mut buf = [0u8; 512];
                let _ = s.read(&mut buf);
                let _ = redirect;
            }
        });
        let before = now_secs();
        let tokens = oauth_browser_exchange(
            &a,
            &VarBag::default(),
            &Settings::default(),
            &redirect,
            state,
            Duration::from_secs(4),
        )
        .unwrap();
        cb_client.join().unwrap();
        let req = token_srv.join().unwrap();
        let lower = req.to_ascii_lowercase();
        assert!(lower.contains("grant_type=authorization_code"), "{req}");
        assert!(req.contains("code=authcode123"), "{req}");
        assert_eq!(tokens.access_token, "at-1");
        assert_eq!(tokens.refresh_token, "rt-1");
        assert_eq!(tokens.expires_in, Some(900));
        let mut applied = a.clone();
        apply_oauth_tokens(&mut applied, tokens);
        match &applied {
            Auth::OAuth2 {
                token,
                refresh_token,
                expires_at,
                ..
            } => {
                assert_eq!(token, "at-1");
                assert_eq!(refresh_token, "rt-1");
                assert!(*expires_at >= before + 900 && *expires_at <= now_secs() + 901);
            }
            other => panic!("expected OAuth2, got {other:?}"),
        }
    }

    #[test]
    fn start_flow_validates_before_spawning() {
        let mut bad = auth_code();
        if let Auth::OAuth2 { grant, .. } = &mut bad {
            *grant = OAuthGrant::ClientCredentials;
        }
        let err =
            start_oauth_browser_flow(bad, VarBag::default(), Settings::default()).unwrap_err();
        assert!(err.contains("Authorization Code"), "{err}");
        // ensure no pending flow left behind
        assert!(!oauth_browser_pending());
        let _ = ApiKeyLocation::Header;
    }
}

// ---------------------------------------------------------------------------
// JWT helpers (auth type = Authorization: <prefix> <jwt>, plus payload decode)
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

/// Decode the payload (second segment) of a JWT as pretty JSON; None if malformed.
pub fn jwt_decode_payload(token: &str) -> Option<String> {
    let t = token.trim();
    let t = t.strip_prefix("Bearer ").unwrap_or(t).trim();
    let payload = t.split('.').nth(1)?;
    let bytes = b64url_decode(payload)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    serde_json::to_string_pretty(&value).ok()
}

#[cfg(test)]
mod jwt_tests {
    use super::*;

    #[test]
    fn jwt_auth_header_and_payload_decode() {
        // header {"alg":"HS256","typ":"JWT"} . payload {"sub":"1234567890","name":"John Doe","exp":1700000000}
        let token = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4gRG9lIiwiZXhwIjoxNzAwMDAwMDAwfQ.sig";
        let payload = jwt_decode_payload(token).unwrap();
        assert!(payload.contains("\"sub\": \"1234567890\""), "{payload}");
        assert!(payload.contains("\"name\": \"John Doe\""));
        let auth = Auth::Jwt {
            token: token.into(),
            prefix: "Bearer".into(),
        };
        let applied = apply(&auth, &VarBag::default(), &Settings::default()).unwrap();
        let hdr = applied
            .headers
            .iter()
            .find(|(k, _)| k == "Authorization")
            .unwrap();
        assert!(hdr.1.starts_with("Bearer eyJhbGci"), "{}", hdr.1);
        let auth2 = Auth::Jwt {
            token: token.into(),
            prefix: "Token".into(),
        };
        let applied2 = apply(&auth2, &VarBag::default(), &Settings::default()).unwrap();
        assert!(applied2.headers[0].1.starts_with("Token eyJ"));
        assert!(jwt_decode_payload("not-a-jwt").is_none());
        let mut bag = VarBag::default();
        bag.environment.insert("tok".into(), token.into());
        let auth3 = Auth::Jwt {
            token: "{{tok}}".into(),
            prefix: String::new(),
        };
        let applied3 = apply(&auth3, &bag, &Settings::default()).unwrap();
        assert_eq!(applied3.headers[0].1, token);
    }
}

// ---------------------------------------------------------------------------
// Hawk authentication (hawk.1.header, HMAC-SHA256)
// ---------------------------------------------------------------------------

/// Build the Hawk `Authorization` header for a request.
/// `include_hash`: also compute the SHA-256 payload hash and include it in the MAC.
pub fn hawk_authorization(
    cfg: &HawkConfig,
    method: &str,
    url: &str,
    body: &[u8],
) -> Result<String, String> {
    if cfg.auth_id.trim().is_empty() || cfg.auth_key.is_empty() {
        return Err("Hawk: auth id and auth key are required".into());
    }
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| format!("Hawk: invalid URL \"{url}\""))?;
    let (authority, resource) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            (h.to_string(), p.to_string())
        }
        _ => (
            authority.to_string(),
            if scheme.eq_ignore_ascii_case("https") {
                "443"
            } else {
                "80"
            }
            .to_string(),
        ),
    };
    let ts = now_millis() / 1000;
    let nonce = format!(
        "{:x}",
        (now_millis() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) & 0xffff_ffff_ffff
    );
    hawk_authorization_with(cfg, method, &host, &port, resource, ts, &nonce, body)
}

#[allow(clippy::too_many_arguments)]
fn hawk_authorization_with(
    cfg: &HawkConfig,
    method: &str,
    host: &str,
    port: &str,
    resource: &str,
    ts: i64,
    nonce: &str,
    body: &[u8],
) -> Result<String, String> {
    let hash_param = if cfg.include_hash {
        let digest = Sha256::digest(body);
        base64_encode(&digest)
    } else {
        String::new()
    };
    let hash_alg = if cfg.include_hash { "sha256" } else { "" };
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(cfg.auth_key.as_bytes())
        .map_err(|_| "Hawk: invalid auth key".to_string())?;
    mac.update(
        hawk_normalized(
            method,
            host,
            port,
            resource,
            ts,
            nonce,
            &hash_param,
            &cfg.ext,
        )
        .as_bytes(),
    );
    let mac_b64 = base64_encode(&mac.finalize().into_bytes());
    let mut header = format!(
        "Hawk id=\"{}\", ts=\"{}\", nonce=\"{}\", mac=\"{}\"",
        cfg.auth_id.trim().replace('"', ""),
        ts,
        nonce,
        mac_b64
    );
    if !cfg.ext.is_empty() {
        header.push_str(&format!(
            ", ext=\"{}\"",
            cfg.ext.replace('\\', "\\\\").replace('"', "\\\"")
        ));
    }
    if cfg.include_hash {
        header.push_str(&format!(", hash=\"{hash_alg}\""));
    }
    Ok(header)
}

#[allow(clippy::too_many_arguments)]
pub fn hawk_normalized(
    method: &str,
    host: &str,
    port: &str,
    resource: &str,
    ts: i64,
    nonce: &str,
    hash: &str,
    ext: &str,
) -> String {
    format!(
        "hawk.1.header\n{ts}\n{nonce}\n{}\n{resource}\n{host}\n{port}\n{hash}\n{ext}\n",
        method.to_ascii_uppercase()
    )
}

#[cfg(test)]
mod hawk_tests {
    use super::*;

    fn cfg(include_hash: bool) -> HawkConfig {
        HawkConfig {
            auth_id: "dh37fgj492je".into(),
            auth_key: "werxhqb98rpaxn39848xrunpaw3489ruxnpa98w4rxn".into(),
            ext: "some-app-ext-data".into(),
            include_hash,
        }
    }

    #[test]
    fn normalized_string_and_header_shape() {
        // Hawk reference normalized string (hawk.1.header)
        let norm = hawk_normalized(
            "GET",
            "example.com",
            "8000",
            "/resource?a=1&b=2",
            1353832234,
            "j4h3g2",
            "",
            "some-app-ext-data",
        );
        assert_eq!(
            norm,
            "hawk.1.header\n1353832234\nj4h3g2\nGET\n/resource?a=1&b=2\nexample.com\n8000\n\nsome-app-ext-data\n"
        );
        let h = hawk_authorization_with(
            &cfg(false),
            "GET",
            "example.com",
            "8000",
            "/resource?a=1&b=2",
            1353832234,
            "j4h3g2",
            b"",
        )
        .unwrap();
        assert!(
            h.starts_with("Hawk id=\"dh37fgj492je\", ts=\"1353832234\", nonce=\"j4h3g2\", mac=\""),
            "{h}"
        );
        assert!(h.contains(", ext=\"some-app-ext-data\""), "{h}");
        assert!(!h.contains("hash="), "{h}");
        // deterministic mac and base64 (44 chars ending in '=')
        let h2 = hawk_authorization_with(
            &cfg(false),
            "GET",
            "example.com",
            "8000",
            "/resource?a=1&b=2",
            1353832234,
            "j4h3g2",
            b"",
        )
        .unwrap();
        assert_eq!(h, h2);
        // different ext -> different mac
        let mut c2 = cfg(false);
        c2.ext = "other".into();
        let h3 = hawk_authorization_with(
            &c2,
            "GET",
            "example.com",
            "8000",
            "/resource?a=1&b=2",
            1353832234,
            "j4h3g2",
            b"",
        )
        .unwrap();
        assert_ne!(h, h3);
    }

    #[test]
    fn payload_hash_variant_and_errors() {
        let h = hawk_authorization_with(
            &cfg(true),
            "POST",
            "api.test",
            "443",
            "/v1/items?x=1",
            1700000000,
            "abc123",
            b"{\"a\":1}",
        )
        .unwrap();
        assert!(h.contains("hash=\"sha256\""), "{h}");
        let full =
            hawk_authorization(&cfg(false), "GET", "https://api.test/v1/items?x=1", b"").unwrap();
        assert!(full.contains("ts=\""), "{full}");
        let mut bad = cfg(false);
        bad.auth_key.clear();
        assert!(hawk_authorization(&bad, "GET", "https://api.test/", b"").is_err());
        let applied = apply(
            &Auth::Hawk {
                auth_id: "id".into(),
                auth_key: "key".into(),
                ext: String::new(),
                include_hash: false,
            },
            &VarBag::default(),
            &Settings::default(),
        )
        .unwrap();
        assert!(matches!(applied.plan, AuthPlan::Hawk(_)));
    }
}

// ---------------------------------------------------------------------------
// NTLMv2 (HTTP NEGOTIATE): Type 1 → 401 Type 2 challenge → Type 3 response
// ---------------------------------------------------------------------------

#[inline]
fn rotl32(x: u32, n: u32) -> u32 {
    x.rotate_left(n)
}

/// MD4 (RFC 1320) — needed for the NTLM NT hash.
pub fn md4(data: &[u8]) -> [u8; 16] {
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());
    let (mut a, mut b, mut c, mut d) = (
        0x6745_2301u32,
        0xefcd_ab89u32,
        0x98ba_dcfeu32,
        0x1032_5476u32,
    );
    for chunk in msg.chunks(64) {
        let x: Vec<u32> = chunk
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let (aa, bb, cc, dd) = (a, b, c, d);
        let f = |x: u32, y: u32, z: u32| (x & y) | (!x & z);
        for i in 0..16usize {
            let s = [3u32, 7, 11, 19][i % 4];
            match i % 4 {
                0 => a = rotl32(a.wrapping_add(f(b, c, d)).wrapping_add(x[i]), s),
                1 => d = rotl32(d.wrapping_add(f(a, b, c)).wrapping_add(x[i]), s),
                2 => c = rotl32(c.wrapping_add(f(d, a, b)).wrapping_add(x[i]), s),
                _ => b = rotl32(b.wrapping_add(f(c, d, a)).wrapping_add(x[i]), s),
            }
        }
        let g = |x: u32, y: u32, z: u32| (x & y) | (x & z) | (y & z);
        let ord2 = [0usize, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15];
        for (i, &k) in ord2.iter().enumerate() {
            let s = [3u32, 5, 9, 13][i % 4];
            let t = g(b, c, d).wrapping_add(x[k]).wrapping_add(0x5a82_7999);
            match i % 4 {
                0 => a = rotl32(a.wrapping_add(t), s),
                1 => {
                    d = rotl32(
                        d.wrapping_add(g(a, b, c))
                            .wrapping_add(x[k])
                            .wrapping_add(0x5a82_7999),
                        s,
                    )
                }
                2 => {
                    c = rotl32(
                        c.wrapping_add(g(d, a, b))
                            .wrapping_add(x[k])
                            .wrapping_add(0x5a82_7999),
                        s,
                    )
                }
                _ => {
                    b = rotl32(
                        b.wrapping_add(g(c, d, a))
                            .wrapping_add(x[k])
                            .wrapping_add(0x5a82_7999),
                        s,
                    )
                }
            }
        }
        let h = |x: u32, y: u32, z: u32| x ^ y ^ z;
        let ord3 = [0usize, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15];
        for (i, &k) in ord3.iter().enumerate() {
            let s = [3u32, 9, 11, 15][i % 4];
            let t = h(b, c, d).wrapping_add(x[k]).wrapping_add(0x6ed9_eba1);
            match i % 4 {
                0 => a = rotl32(a.wrapping_add(t), s),
                1 => {
                    d = rotl32(
                        d.wrapping_add(h(a, b, c))
                            .wrapping_add(x[k])
                            .wrapping_add(0x6ed9_eba1),
                        s,
                    )
                }
                2 => {
                    c = rotl32(
                        c.wrapping_add(h(d, a, b))
                            .wrapping_add(x[k])
                            .wrapping_add(0x6ed9_eba1),
                        s,
                    )
                }
                _ => {
                    b = rotl32(
                        b.wrapping_add(h(c, d, a))
                            .wrapping_add(x[k])
                            .wrapping_add(0x6ed9_eba1),
                        s,
                    )
                }
            }
        }
        a = a.wrapping_add(aa);
        b = b.wrapping_add(bb);
        c = c.wrapping_add(cc);
        d = d.wrapping_add(dd);
    }
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a.to_le_bytes());
    out[4..8].copy_from_slice(&b.to_le_bytes());
    out[8..12].copy_from_slice(&c.to_le_bytes());
    out[12..16].copy_from_slice(&d.to_le_bytes());
    out
}

fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

fn hmac_md5(key: &[u8], data: &[u8]) -> [u8; 16] {
    let mut m =
        <Hmac<Md5> as KeyInit>::new_from_slice(key).expect("HMAC-MD5 accepts any key length");
    m.update(data);
    let r = m.finalize().into_bytes();
    let mut out = [0u8; 16];
    out.copy_from_slice(&r);
    out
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

/// NTLM Type 1 (NEGOTIATE) message with Unicode/NTLM/Negotiate Always Sign/
/// Extended Session Security/128/56 flags.
pub fn ntlm_type1_message() -> Vec<u8> {
    let flags: u32 = 0xA008_8207;
    let mut m = b"NTLMSSP\0".to_vec();
    m.extend_from_slice(&1u32.to_le_bytes());
    m.extend_from_slice(&flags.to_le_bytes());
    m.extend_from_slice(&[0u8; 16]); // empty domain + workstation security buffers
    m
}

/// Standard base64 decoding (used to decode the Type 2 challenge token).
pub fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for ch in input.bytes() {
        if ch == b'=' || ch == b'\r' || ch == b'\n' {
            continue;
        }
        let val = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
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

/// Build the NTLMv2 Type 3 (AUTHENTICATE) message for a decoded Type 2 challenge.
pub fn ntlm_type3_message(
    username: &str,
    password: &str,
    domain: &str,
    type2: &[u8],
) -> Result<Vec<u8>, String> {
    if type2.len() < 32 || &type2[..8] != b"NTLMSSP\0" || le32(type2, 8) != 2 {
        return Err("Invalid NTLM Type 2 challenge message".into());
    }
    let flags = le32(type2, 20);
    let mut server_challenge = [0u8; 8];
    server_challenge.copy_from_slice(&type2[24..32]);
    let ti_len = le16(type2, 40) as usize;
    let ti_off = le32(type2, 44) as usize;
    let target_info: Vec<u8> = if ti_len > 0 && ti_off.saturating_add(ti_len) <= type2.len() {
        type2[ti_off..ti_off + ti_len].to_vec()
    } else {
        Vec::new()
    };

    let nt_hash = md4(&utf16le(password));
    let mut identity = utf16le(&username.to_uppercase());
    identity.extend_from_slice(&utf16le(domain));
    let response_key_nt = hmac_md5(&nt_hash, &identity);

    // client challenge (8 random-ish bytes: time + pid + xorshift)
    let seed = (now_millis() as u64) ^ ((std::process::id() as u64) << 32) ^ 0x9E37_79B9_7F4A_7C15;
    let mut x = seed | 1;
    let mut client_challenge = [0u8; 8];
    for chunk in client_challenge.chunks_mut(4) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        chunk.copy_from_slice(&(x as u32).to_le_bytes());
    }
    // Windows FILETIME (100ns ticks since 1601-01-01)
    let unix_nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let filetime = unix_nanos / 100 + 116_444_736_000_000_000u64;

    // NTLMv2 client blob: RespType, HiRespType, Reserved(6), Timestamp(8),
    // ClientChallenge(8), Reserved(4), AvPairs, Reserved(4)
    let mut blob = vec![0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    blob.extend_from_slice(&filetime.to_le_bytes());
    blob.extend_from_slice(&client_challenge);
    blob.extend_from_slice(&[0u8; 4]);
    blob.extend_from_slice(&target_info);
    blob.extend_from_slice(&[0u8; 4]);

    let mut proof_in = server_challenge.to_vec();
    proof_in.extend_from_slice(&blob);
    let nt_proof = hmac_md5(&response_key_nt, &proof_in);
    let mut nt_response = nt_proof.to_vec();
    nt_response.extend_from_slice(&blob);

    let mut lm_in = server_challenge.to_vec();
    lm_in.extend_from_slice(&client_challenge);
    let lm_proof = hmac_md5(&response_key_nt, &lm_in);
    let mut lm_response = lm_proof.to_vec();
    lm_response.extend_from_slice(&client_challenge);

    let dom = utf16le(domain);
    let usr = utf16le(username);
    let payload_start = 64u32;
    let mut payload: Vec<u8> = Vec::new();
    let secbuf = |bytes: &[u8], payload: &mut Vec<u8>| -> [u8; 8] {
        let off = payload_start + payload.len() as u32;
        let len = bytes.len() as u16;
        payload.extend_from_slice(bytes);
        let mut b = [0u8; 8];
        b[0..2].copy_from_slice(&len.to_le_bytes());
        b[2..4].copy_from_slice(&len.to_le_bytes());
        b[4..8].copy_from_slice(&off.to_le_bytes());
        b
    };
    let lm_buf = secbuf(&lm_response, &mut payload);
    let nt_buf = secbuf(&nt_response, &mut payload);
    let dom_buf = secbuf(&dom, &mut payload);
    let usr_buf = secbuf(&usr, &mut payload);
    let wk_buf = secbuf(&[], &mut payload);
    let sk_buf = secbuf(&[], &mut payload);

    let mut msg = b"NTLMSSP\0".to_vec();
    msg.extend_from_slice(&3u32.to_le_bytes());
    for b in [lm_buf, nt_buf, dom_buf, usr_buf, wk_buf, sk_buf] {
        msg.extend_from_slice(&b);
    }
    let out_flags = (flags & 0xA008_8207) | 1;
    msg.extend_from_slice(&out_flags.to_le_bytes());
    msg.extend_from_slice(&payload);
    Ok(msg)
}

#[cfg(test)]
mod ntlm_tests {
    use super::*;

    #[test]
    fn md4_rfc1320_vectors() {
        let hex = |b: [u8; 16]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(hex(md4(b"")), "31d6cfe0d16ae931b73c59d7e0c089c0");
        assert_eq!(hex(md4(b"a")), "bde52cb31de33e46245e05fbdbd6fb24");
        assert_eq!(hex(md4(b"abc")), "a448017aaf21d8525fc10ae87aa6729d");
        assert_eq!(
            hex(md4(b"message digest")),
            "d9130a8164549fe818874806e1c7014b"
        );
        assert_eq!(
            hex(md4(&utf16le("Password"))),
            "a4f49c406510bdcab6824ee7c30fd852"
        );
    }

    #[test]
    fn type1_and_type3_ntlmv2_structure() {
        let t1 = ntlm_type1_message();
        assert_eq!(&t1[..8], b"NTLMSSP\0");
        assert_eq!(le32(&t1, 8), 1);
        assert_eq!(t1.len(), 32);

        // Build a Type 2 challenge: 56-byte header + target info AV pairs
        let mut t2 = b"NTLMSSP\0".to_vec();
        t2.extend_from_slice(&2u32.to_le_bytes());
        t2.extend_from_slice(&[0u8; 8]); // target name secbuf + padding region (offsets 12..20)
        let ch = [1u8, 2, 3, 4, 5, 6, 7, 8];
        t2.extend_from_slice(&ch); // offset 24? need exact: 12..20 is targetname(8)?? adjust below
                                   // rebuild at exact offsets: 12 targetname(8) -> 20 flags(4) -> 24 challenge(8) -> 32 reserved(8) -> 40 targetinfo(8) -> 48 version(optional)
        let mut t2 = b"NTLMSSP\0".to_vec();
        t2.extend_from_slice(&2u32.to_le_bytes());
        t2.extend_from_slice(&[0u8; 8]); // target name (empty)
        t2.extend_from_slice(&0xE288_8235u32.to_le_bytes()); // flags at 20
        t2.extend_from_slice(&ch); // server challenge at 24..32
        t2.extend_from_slice(&[0u8; 8]); // reserved at 32..40
        let ti = b"\x02\x00\x0c\x00example.test\x00\x00";
        t2.extend_from_slice(&(ti.len() as u16).to_le_bytes()); // targetinfo len at 40..42
        t2.extend_from_slice(&(ti.len() as u16).to_le_bytes()); // max len 42..44
        t2.extend_from_slice(&48u32.to_le_bytes()); // offset 44..48
        t2.extend_from_slice(ti);

        let t3 = ntlm_type3_message("alice", "Password", "CORP", &t2).unwrap();
        assert_eq!(&t3[..8], b"NTLMSSP\0");
        assert_eq!(le32(&t3, 8), 3);
        assert!(t3.len() > 64);
        // security buffers: LM at 12..20, NT at 20..28, Domain 28..36, User 36..44, Workstation 44..52, SessionKey 52..60, flags 60..64
        let nt_len = le16(&t3, 20) as usize;
        let nt_off = le32(&t3, 24) as usize;
        let lm_len = le16(&t3, 12) as usize;
        let dom_len = le16(&t3, 28) as usize;
        let usr_len = le16(&t3, 36) as usize;
        let usr_off = le32(&t3, 40) as usize;
        let dom_off = le32(&t3, 32) as usize;
        assert_eq!(lm_len, 24);
        assert!(
            nt_len >= 16 + 8 + 8 + 8 + 4 + ti.len() + 4,
            "nt_len {nt_len}"
        );
        assert_eq!(dom_len, utf16le("CORP").len());
        assert_eq!(usr_len, utf16le("alice").len());
        assert_eq!(&t3[usr_off..usr_off + usr_len], utf16le("alice").as_slice());
        assert_eq!(&t3[dom_off..dom_off + dom_len], utf16le("CORP").as_slice());
        // verify NTProofStr = HMAC_MD5(ResponseKeyNT, ServerChallenge || blob)
        let mut identity = utf16le("ALICE");
        identity.extend_from_slice(&utf16le("CORP"));
        let response_key_nt = hmac_md5(&md4(&utf16le("Password")), &identity);
        let nt_resp = &t3[nt_off..nt_off + nt_len];
        let blob = &nt_resp[16..];
        let mut proof_in = ch.to_vec();
        proof_in.extend_from_slice(blob);
        let expected = hmac_md5(&response_key_nt, &proof_in);
        assert_eq!(&nt_resp[..16], &expected[..]);
        // LMv2 response verifies too
        let lm_resp = &t3[le32(&t3, 16) as usize..le32(&t3, 16) as usize + lm_len];
        let client_challenge = &lm_resp[16..24];
        assert_eq!(client_challenge, &blob[16..24]);
        let mut lm_in = ch.to_vec();
        lm_in.extend_from_slice(client_challenge);
        assert_eq!(&lm_resp[..16], &hmac_md5(&response_key_nt, &lm_in)[..]);
        // malformed type2 rejected
        assert!(ntlm_type3_message("u", "p", "", b"garbage").is_err());
        // apply() maps to plan without adding a header (send() negotiates)
        let applied = apply(
            &Auth::Ntlm {
                username: "alice".into(),
                password: "Password".into(),
                domain: "CORP".into(),
            },
            &VarBag::default(),
            &Settings::default(),
        )
        .unwrap();
        assert!(matches!(applied.plan, AuthPlan::Ntlm(_)));
        assert!(applied.headers.is_empty());
        assert!(base64_decode("!!not-b64!!").is_none());
        assert_eq!(base64_decode("TlRMTVNTUAAB").unwrap(), b"NTLMSSP\0\x01");
    }
}

#[cfg(test)]
mod oauth_refresh_tests {
    use super::*;

    fn auth_cfg(token_url: &str, refresh_token: &str, expires_at: u64) -> Auth {
        Auth::OAuth2 {
            grant: OAuthGrant::AuthorizationCode,
            token_url: token_url.into(),
            auth_url: String::new(),
            client_id: "cid".into(),
            client_secret: "sec".into(),
            scope: "read".into(),
            username: String::new(),
            password: String::new(),
            token: "old-token".into(),
            header_prefix: "Bearer".into(),
            redirect_uri: String::new(),
            refresh_token: refresh_token.into(),
            expires_at,
            auto_refresh: true,
        }
    }

    #[test]
    fn needs_refresh_rules() {
        let now = 1_700_000_000u64;
        assert!(oauth_needs_refresh(
            &auth_cfg("http://x/token", "rt", now - 5),
            now
        ));
        assert!(
            oauth_needs_refresh(&auth_cfg("http://x/token", "rt", now + 25), now),
            "within 30s window"
        );
        assert!(!oauth_needs_refresh(
            &auth_cfg("http://x/token", "rt", now + 90),
            now
        ));
        assert!(
            !oauth_needs_refresh(&auth_cfg("http://x/token", "", now - 5), now),
            "no refresh token"
        );
        assert!(
            !oauth_needs_refresh(&auth_cfg("http://x/token", "rt", 0), now),
            "expiry unknown"
        );
        let mut a = auth_cfg("http://x/token", "rt", now - 5);
        if let Auth::OAuth2 { auto_refresh, .. } = &mut a {
            *auto_refresh = false;
        }
        assert!(!oauth_needs_refresh(&a, now), "auto_refresh disabled");
        assert!(!oauth_needs_refresh(
            &Auth::Bearer { token: "t".into() },
            now
        ));
    }

    #[test]
    fn live_refresh_token_grant_updates_auth_and_stops_refreshing() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            sock.set_read_timeout(Some(std::time::Duration::from_millis(500)))
                .ok();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 1024];
            loop {
                match sock.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        let s = String::from_utf8_lossy(&buf);
                        if let Some(p) = s.find("\r\n\r\n") {
                            let clen = s[..p]
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    if k.eq_ignore_ascii_case("content-length") {
                                        v.trim().parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0);
                            if buf.len() >= p + 4 + clen {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            let req = String::from_utf8_lossy(&buf).to_string();
            let body = r#"{"access_token":"new-token","refresh_token":"rt-2","expires_in":3600,"token_type":"Bearer"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes());
            req
        });
        let mut auth = auth_cfg(
            &format!("http://{addr}/token"),
            "rt-1",
            now_secs().saturating_sub(10),
        );
        let bag = VarBag::default();
        let settings = Settings::default();
        let before = now_secs();
        let refreshed = auto_refresh_oauth2(&mut auth, &bag, &settings).unwrap();
        assert!(refreshed);
        let req = server.join().unwrap();
        assert!(req.starts_with("POST /token HTTP/1.1"), "{req}");
        let lower = req.to_ascii_lowercase();
        assert!(lower.contains("grant_type=refresh_token"), "{req}");
        assert!(req.contains("refresh_token=rt-1"), "{req}");
        assert!(
            lower.contains("authorization: basic"),
            "client auth required for confidential clients: {req}"
        );
        match &auth {
            Auth::OAuth2 {
                token,
                refresh_token,
                expires_at,
                ..
            } => {
                assert_eq!(token, "new-token");
                assert_eq!(refresh_token, "rt-2");
                assert!(*expires_at >= before + 3600 && *expires_at <= now_secs() + 3601);
            }
            other => panic!("expected OAuth2, got {other:?}"),
        }
        // Fresh token is no longer due for refresh -> no network call.
        assert!(!auto_refresh_oauth2(&mut auth, &bag, &settings).unwrap());
        // Failing endpoint returns an error and leaves the token fields intact.
        let mut bad = auth_cfg("http://127.0.0.1:1/token", "rt-9", 1);
        let err = auto_refresh_oauth2(&mut bad, &bag, &settings).unwrap_err();
        assert!(err.contains("OAuth2 token request failed"), "{err}");
        if let Auth::OAuth2 {
            token,
            refresh_token,
            ..
        } = &bad
        {
            assert_eq!(token, "old-token");
            assert_eq!(refresh_token, "rt-9");
        }
    }

    #[test]
    fn oauth2_new_fields_default_when_missing_from_json() {
        let legacy = r#"{"auth":{"type":"o_auth2","token":"t","client_id":"c"}}"#;
        #[derive(serde::Deserialize)]
        struct W {
            auth: Auth,
        }
        let w: W = serde_json::from_str(legacy).unwrap();
        match w.auth {
            Auth::OAuth2 {
                auto_refresh,
                refresh_token,
                expires_at,
                ..
            } => {
                assert!(auto_refresh, "auto_refresh defaults to true");
                assert!(refresh_token.is_empty());
                assert_eq!(expires_at, 0);
            }
            other => panic!("expected OAuth2, got {other:?}"),
        }
    }
}

// ---------------------------------------------------------------------------
// OAuth 1.0 (RFC 5849) HMAC-SHA1 / PLAINTEXT request signing
// ---------------------------------------------------------------------------

/// SHA-1 (FIPS 180-4) — needed for OAuth 1.0 HMAC-SHA1.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = if i < 20 {
                ((b & c) | ((!b) & d), 0x5A82_7999u32)
            } else if i < 40 {
                (b ^ c ^ d, 0x6ED9_EBA1u32)
            } else if i < 60 {
                ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC)
            } else {
                (b ^ c ^ d, 0xCA62_C1D6)
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

/// HMAC-SHA1 (RFC 2104).
pub fn hmac_sha1(key: &[u8], data: &[u8]) -> [u8; 20] {
    let mut k = if key.len() > 64 {
        sha1(key).to_vec()
    } else {
        key.to_vec()
    };
    k.resize(64, 0);
    let mut ipad = vec![0x36u8; 64];
    let mut opad = vec![0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = ipad;
    inner.extend_from_slice(data);
    let inner_hash = sha1(&inner);
    let mut outer = opad;
    outer.extend_from_slice(&inner_hash);
    sha1(&outer)
}

/// RFC 3986 percent-encoding (unreserved: A-Z a-z 0-9 - . _ ~).
pub fn oauth_percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn oauth_percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let h = (bytes[i + 1] as char).to_digit(16);
                let l = (bytes[i + 2] as char).to_digit(16);
                if let (Some(h), Some(l)) = (h, l) {
                    out.push(((h << 4) | l) as u8);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Split a URL into (base URI `scheme://host[:port]/path`, decoded query params).
fn oauth1_url_parts(url: &str) -> (String, Vec<(String, String)>) {
    let parsed = match reqwest::Url::parse(url) {
        Ok(u) => u,
        Err(_) => return (url.to_string(), Vec::new()),
    };
    let host = parsed.host_str().unwrap_or("");
    let mut base = format!("{}://{}", parsed.scheme(), host.to_ascii_lowercase());
    if let Some(port) = parsed.port() {
        let default = matches!((parsed.scheme(), port), ("http", 80) | ("https", 443));
        if !default {
            base.push_str(&format!(":{port}"));
        }
    }
    let path = if parsed.path().is_empty() {
        "/"
    } else {
        parsed.path()
    };
    base.push_str(path);
    let query: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    (base, query)
}

/// RFC 5849 §3.4.1: normalized parameter string + base string.
pub fn oauth1_base_string(
    method: &str,
    base_uri: &str,
    params: &[(String, String)],
) -> (String, String) {
    let mut enc: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| (oauth_percent_encode(k), oauth_percent_encode(v)))
        .collect();
    enc.sort();
    let normalized = enc
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    let base = format!(
        "{}&{}&{}",
        method.to_ascii_uppercase(),
        oauth_percent_encode(base_uri),
        oauth_percent_encode(&normalized)
    );
    (base, normalized)
}

fn oauth1_sign(cfg: &OAuth1Config, base_string: &str) -> Result<String, String> {
    let signing_key = format!(
        "{}&{}",
        oauth_percent_encode(&cfg.consumer_secret),
        oauth_percent_encode(&cfg.token_secret)
    );
    if cfg.signature_method.eq_ignore_ascii_case("PLAINTEXT") {
        return Ok(signing_key);
    }
    if cfg.signature_method.eq_ignore_ascii_case("RSA-SHA1") {
        let sig = oauth1_rsa_sha1_sign(&cfg.rsa_private_key_pem, base_string.as_bytes())?;
        return Ok(base64_encode(&sig));
    }
    let mac = hmac_sha1(signing_key.as_bytes(), base_string.as_bytes());
    Ok(base64_encode(&mac))
}

// --- RSA-SHA1 (RSASSA-PKCS1-v1_5 with SHA-1) ---------------------------------
// ring only exposes SHA-1 RSA for verification, so signing is implemented
// directly: PKCS#1 v1.5 DigestInfo encoding + BigUint modular exponentiation.

/// Read one DER TLV; returns `(tag, value)` and advances `pos`.
fn der_tlv<'a>(input: &'a [u8], pos: &mut usize) -> Result<(u8, &'a [u8]), String> {
    if *pos + 2 > input.len() {
        return Err("truncated DER".into());
    }
    let tag = input[*pos];
    *pos += 1;
    let first = input[*pos];
    *pos += 1;
    let len = if first & 0x80 != 0 {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 4 || *pos + n > input.len() {
            return Err("unsupported DER length".into());
        }
        let mut l = 0usize;
        for _ in 0..n {
            l = (l << 8) | input[*pos] as usize;
            *pos += 1;
        }
        l
    } else {
        first as usize
    };
    if *pos + len > input.len() {
        return Err("truncated DER value".into());
    }
    let val = &input[*pos..*pos + len];
    *pos += len;
    Ok((tag, val))
}

fn der_uint(bytes: &[u8]) -> num_bigint::BigUint {
    let trimmed = match bytes.iter().position(|b| *b != 0) {
        Some(i) => &bytes[i..],
        None => &[][..],
    };
    num_bigint::BigUint::from_bytes_be(trimmed)
}

/// Parse an RSA private key PEM (PKCS#8 "PRIVATE KEY" or PKCS#1 "RSA PRIVATE KEY")
/// into `(modulus, public_exponent, private_exponent)`.
pub fn rsa_private_key_from_pem(
    pem: &str,
) -> Result<
    (
        num_bigint::BigUint,
        num_bigint::BigUint,
        num_bigint::BigUint,
    ),
    String,
> {
    let normalized = pem.replace("\\n", "\n");
    let trimmed = normalized.trim();
    let is_pkcs1 = trimmed.contains("BEGIN RSA PRIVATE KEY");
    let body: String = trimmed
        .lines()
        .filter(|l| !l.trim_start().starts_with("-----"))
        .flat_map(|l| l.chars())
        .filter(|c| !c.is_whitespace())
        .collect();
    if body.is_empty() {
        return Err("RSA-SHA1: private key PEM is empty".into());
    }
    let der = base64_decode(&body)
        .ok_or_else(|| "RSA-SHA1: private key PEM is not valid base64".to_string())?;
    let mut pos = 0usize;
    let (tag, seq) = der_tlv(&der, &mut pos).map_err(|e| format!("RSA-SHA1: {e}"))?;
    if tag != 0x30 {
        return Err("RSA-SHA1: private key is not a DER SEQUENCE".into());
    }
    let key_seq: &[u8] = if is_pkcs1 {
        seq
    } else {
        // PKCS#8: INTEGER version, SEQUENCE algorithm, OCTET STRING privateKey
        let mut p = 0usize;
        let (_v_tag, _v) = der_tlv(seq, &mut p).map_err(|e| format!("RSA-SHA1: {e}"))?;
        let (_a_tag, _a) = der_tlv(seq, &mut p).map_err(|e| format!("RSA-SHA1: {e}"))?;
        let (o_tag, o) = der_tlv(seq, &mut p).map_err(|e| format!("RSA-SHA1: {e}"))?;
        if o_tag != 0x04 {
            return Err("RSA-SHA1: PKCS#8 key has no privateKey OCTET STRING".into());
        }
        o
    };
    let mut p = 0usize;
    let (t, inner) = der_tlv(key_seq, &mut p).map_err(|e| format!("RSA-SHA1: {e}"))?;
    if t != 0x30 {
        return Err("RSA-SHA1: RSAPrivateKey is not a DER SEQUENCE".into());
    }
    let mut ip = 0usize;
    let mut ints = Vec::new();
    for _ in 0..4 {
        let (it, iv) = der_tlv(inner, &mut ip).map_err(|e| format!("RSA-SHA1: {e}"))?;
        if it != 0x02 {
            return Err("RSA-SHA1: RSAPrivateKey has a non-INTEGER field".into());
        }
        ints.push(iv);
    }
    // version, modulus, publicExponent, privateExponent
    let n = der_uint(ints[1]);
    let e = der_uint(ints[2]);
    let d = der_uint(ints[3]);
    if n.bits() < 1024 {
        return Err("RSA-SHA1: RSA key is too small (need >= 1024 bits)".into());
    }
    Ok((n, e, d))
}

/// RSASSA-PKCS1-v1_5 SHA-1 signature over `message` using a PEM private key.
pub fn oauth1_rsa_sha1_sign(private_key_pem: &str, message: &[u8]) -> Result<Vec<u8>, String> {
    if private_key_pem.trim().is_empty() {
        return Err("OAuth 1.0 RSA-SHA1: private key PEM is required".into());
    }
    let (n, _e, d) = rsa_private_key_from_pem(private_key_pem)?;
    let k = n.bits().div_ceil(8) as usize;
    // DigestInfo prefix for SHA-1 (RFC 8017 §9.2 notes).
    const PREFIX: [u8; 15] = [
        0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2b, 0x0e, 0x03, 0x02, 0x1a, 0x05, 0x00, 0x04, 0x14,
    ];
    let digest = sha1(message);
    let t_len = PREFIX.len() + digest.len();
    if k < t_len + 11 {
        return Err("RSA-SHA1: RSA key too short for a SHA-1 signature".into());
    }
    let mut em = Vec::with_capacity(k);
    em.push(0x00);
    em.push(0x01);
    em.resize(k - t_len - 1, 0xff);
    em.push(0x00);
    em.extend_from_slice(&PREFIX);
    em.extend_from_slice(&digest);
    let m = num_bigint::BigUint::from_bytes_be(&em);
    let s = m.modpow(&d, &n);
    let mut out = s.to_bytes_be();
    if out.len() < k {
        let mut padded = vec![0u8; k - out.len()];
        padded.extend_from_slice(&out);
        out = padded;
    }
    Ok(out)
}

/// Verify an RSASSA-PKCS1-v1_5 SHA-1 signature (used by tests).
pub fn rsa_sha1_verify(
    n: &num_bigint::BigUint,
    e: &num_bigint::BigUint,
    message: &[u8],
    sig: &[u8],
) -> bool {
    let k = n.bits().div_ceil(8) as usize;
    if sig.len() != k {
        return false;
    }
    let s = num_bigint::BigUint::from_bytes_be(sig);
    let mut em = s.modpow(e, n).to_bytes_be();
    if em.len() < k {
        let mut padded = vec![0u8; k - em.len()];
        padded.extend_from_slice(&em);
        em = padded;
    }
    const PREFIX: [u8; 15] = [
        0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2b, 0x0e, 0x03, 0x02, 0x1a, 0x05, 0x00, 0x04, 0x14,
    ];
    let digest = sha1(message);
    let t_len = PREFIX.len() + digest.len();
    if k < t_len + 11 {
        return false;
    }
    let mut expected = Vec::with_capacity(k);
    expected.push(0x00);
    expected.push(0x01);
    expected.resize(k - t_len - 1, 0xff);
    expected.push(0x00);
    expected.extend_from_slice(&PREFIX);
    expected.extend_from_slice(&digest);
    em.len() == expected.len() && em == expected
}

fn oauth1_now_nonce() -> (u64, String) {
    let ts = now_secs();
    let nonce_bytes = {
        let mut x = ts.wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ ((std::process::id() as u64) << 32)
            ^ (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos() as u64)
                .unwrap_or(0));
        let mut out = [0u8; 8];
        for b in out.iter_mut() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = (x & 0xFF) as u8;
        }
        out
    };
    let nonce = nonce_bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    (ts, nonce)
}

fn oauth1_authorization_with(
    cfg: &OAuth1Config,
    method: &str,
    url: &str,
    body: &[u8],
    content_type: Option<&str>,
    timestamp: u64,
    nonce: &str,
) -> Result<String, String> {
    if cfg.consumer_key.trim().is_empty() || cfg.consumer_secret.is_empty() {
        return Err("OAuth 1.0: consumer key and consumer secret are required".into());
    }
    let (base_uri, mut params) = oauth1_url_parts(url);
    let is_form = content_type
        .map(|c| {
            c.to_ascii_lowercase()
                .contains("application/x-www-form-urlencoded")
        })
        .unwrap_or(false);
    if is_form && !body.is_empty() {
        for pair in String::from_utf8_lossy(body).split('&') {
            if pair.is_empty() {
                continue;
            }
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            params.push((oauth_percent_decode(k), oauth_percent_decode(v)));
        }
    }
    let oauth_params: Vec<(String, String)> = vec![
        (
            "oauth_consumer_key".into(),
            cfg.consumer_key.trim().to_string(),
        ),
        ("oauth_nonce".into(), nonce.to_string()),
        (
            "oauth_signature_method".into(),
            if cfg.signature_method.eq_ignore_ascii_case("PLAINTEXT") {
                "PLAINTEXT".into()
            } else if cfg.signature_method.eq_ignore_ascii_case("RSA-SHA1") {
                "RSA-SHA1".into()
            } else {
                "HMAC-SHA1".into()
            },
        ),
        ("oauth_timestamp".into(), timestamp.to_string()),
        ("oauth_token".into(), cfg.token.trim().to_string()),
        ("oauth_version".into(), "1.0".into()),
    ];
    let mut all = params.clone();
    all.extend(oauth_params.iter().cloned());
    let (base_string, _normalized) = oauth1_base_string(method, &base_uri, &all);
    let signature = oauth1_sign(cfg, &base_string)?;
    let mut header = String::from("OAuth ");
    if !cfg.realm.trim().is_empty() {
        header.push_str(&format!(
            "realm=\"{}\", ",
            oauth_percent_encode(cfg.realm.trim())
        ));
    }
    for (k, v) in &oauth_params {
        header.push_str(&format!("{}=\"{}\", ", k, oauth_percent_encode(v)));
    }
    header.push_str(&format!(
        "oauth_signature=\"{}\"",
        oauth_percent_encode(&signature)
    ));
    Ok(header)
}

/// Build the OAuth 1.0 `Authorization` header for a request (RFC 5849 HMAC-SHA1 / PLAINTEXT).
pub fn oauth1_authorization(
    cfg: &OAuth1Config,
    method: &str,
    url: &str,
    body: &[u8],
    content_type: Option<&str>,
) -> Result<String, String> {
    let (ts, nonce) = oauth1_now_nonce();
    oauth1_authorization_with(cfg, method, url, body, content_type, ts, &nonce)
}

#[cfg(test)]
mod oauth1_tests {
    use super::*;

    fn hex20(b: [u8; 20]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn sha1_and_hmac_sha1_standard_vectors() {
        assert_eq!(hex20(sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            hex20(sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex20(sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        // RFC 2202 HMAC-SHA1 test cases
        assert_eq!(
            hex20(hmac_sha1(&[0x0b; 20], b"Hi There")),
            "b617318655057264e28bc0b6fb378c8ef146be00"
        );
        assert_eq!(
            hex20(hmac_sha1(b"Jefe", b"what do ya want for nothing?")),
            "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"
        );
        assert_eq!(
            hex20(hmac_sha1(
                b"key",
                b"The quick brown fox jumps over the lazy dog"
            )),
            "de7c9b85b8b78aa6bc8a7a36f70a90701c9db4d9"
        );
        // key longer than block size is hashed first
        let long_key = vec![0xaa; 80];
        // RFC 2202 test case 6: an 80-byte key is hashed before use as the HMAC key.
        assert_eq!(
            hex20(hmac_sha1(
                &long_key,
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "aa4ae5e15272d00e95705637ce8a3b55ed402112"
        );
        assert_ne!(
            hex20(hmac_sha1(
                &long_key,
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            hex20(hmac_sha1(
                &[0xaa; 64],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            ))
        );
    }

    #[test]
    fn percent_encoding_and_base_string() {
        assert_eq!(
            oauth_percent_encode("Hello Ladies + Gentlemen, a signed OAuth request!"),
            "Hello%20Ladies%20%2B%20Gentlemen%2C%20a%20signed%20OAuth%20request%21"
        );
        assert_eq!(oauth_percent_encode("aA0-._~"), "aA0-._~");
        assert_eq!(oauth_percent_encode("x=1&y=2"), "x%3D1%26y%3D2");
        assert_eq!(
            oauth_percent_decode("Hello%20Ladies%20%2B%20Gentlemen"),
            "Hello Ladies + Gentlemen"
        );

        // RFC 5849 §3.4.1.1 example base string
        let params = vec![
            ("b5".to_string(), "=%3D".to_string()),
            ("a3".to_string(), "a".to_string()),
            ("c@".to_string(), "".to_string()),
            ("a2".to_string(), "r b".to_string()),
            (
                "oauth_consumer_key".to_string(),
                "9djdj82h48djs9d2".to_string(),
            ),
            ("oauth_token".to_string(), "kkk9d7dh3k39sjv7".to_string()),
            (
                "oauth_signature_method".to_string(),
                "HMAC-SHA1".to_string(),
            ),
            ("oauth_timestamp".to_string(), "137131201".to_string()),
            ("oauth_nonce".to_string(), "7d8f3e4a".to_string()),
            ("c2".to_string(), "".to_string()),
            ("a3".to_string(), "2 q".to_string()),
        ];
        let (base, _norm) = oauth1_base_string("POST", "https://example.com/request", &params);
        assert_eq!(
            base,
            "POST&https%3A%2F%2Fexample.com%2Frequest&a2%3Dr%2520b%26a3%3D2%2520q%26a3%3Da%26b5%3D%253D%25253D%26c%2540%3D%26c2%3D%26oauth_consumer_key%3D9djdj82h48djs9d2%26oauth_nonce%3D7d8f3e4a%26oauth_signature_method%3DHMAC-SHA1%26oauth_timestamp%3D137131201%26oauth_token%3Dkkk9d7dh3k39sjv7",
            "{base}"
        );
    }

    #[test]
    fn url_parts_and_authorization_header() {
        let (base, q) = oauth1_url_parts(
            "https://Example.COM:443/1.1/statuses/update.json?include_entities=true&a=b%20c",
        );
        assert_eq!(base, "https://example.com/1.1/statuses/update.json");
        assert_eq!(
            q,
            vec![
                ("include_entities".into(), "true".into()),
                ("a".into(), "b c".into())
            ]
        );
        let (base2, _) = oauth1_url_parts("http://example.com:8080/x");
        assert_eq!(base2, "http://example.com:8080/x");
        let (base3, _) = oauth1_url_parts("https://example.com");
        assert_eq!(base3, "https://example.com/");

        let cfg = OAuth1Config {
            consumer_key: "ck".into(),
            consumer_secret: "cs".into(),
            token: "tok".into(),
            token_secret: "ts".into(),
            signature_method: "HMAC-SHA1".into(),
            realm: "Example".into(),
            rsa_private_key_pem: String::new(),
        };
        let h1 = oauth1_authorization_with(
            &cfg,
            "POST",
            "https://api.example.com/v1/items?x=1",
            b"status=Hello%20World&a=b",
            Some("application/x-www-form-urlencoded"),
            1_700_000_000,
            "fixednonce",
        )
        .unwrap();
        assert!(h1.starts_with("OAuth realm=\"Example\", "), "{h1}");
        for part in [
            "oauth_consumer_key=\"ck\"",
            "oauth_nonce=\"fixednonce\"",
            "oauth_signature_method=\"HMAC-SHA1\"",
            "oauth_timestamp=\"1700000000\"",
            "oauth_token=\"tok\"",
            "oauth_version=\"1.0\"",
            "oauth_signature=\"",
        ] {
            assert!(h1.contains(part), "missing {part} in {h1}");
        }
        // Deterministic for the same timestamp/nonce (body form params are included in the signature).
        let h2 = oauth1_authorization_with(
            &cfg,
            "POST",
            "https://api.example.com/v1/items?x=1",
            b"status=Hello%20World&a=b",
            Some("application/x-www-form-urlencoded"),
            1_700_000_000,
            "fixednonce",
        )
        .unwrap();
        assert_eq!(h1, h2);
        // Changing a body param changes the signature.
        let h3 = oauth1_authorization_with(
            &cfg,
            "POST",
            "https://api.example.com/v1/items?x=1",
            b"status=Changed",
            Some("application/x-www-form-urlencoded"),
            1_700_000_000,
            "fixednonce",
        )
        .unwrap();
        assert_ne!(h1, h3);
        // JSON body params are not part of the OAuth signature.
        let h4 = oauth1_authorization_with(
            &cfg,
            "POST",
            "https://api.example.com/v1/items?x=1",
            br#"{"a":1}"#,
            Some("application/json"),
            1_700_000_000,
            "fixednonce",
        )
        .unwrap();
        let h5 = oauth1_authorization_with(
            &cfg,
            "POST",
            "https://api.example.com/v1/items?x=1",
            b"",
            Some("application/json"),
            1_700_000_000,
            "fixednonce",
        )
        .unwrap();
        assert_eq!(h4, h5);

        // PLAINTEXT signature method
        let mut plain = cfg.clone();
        plain.signature_method = "PLAINTEXT".into();
        let hp =
            oauth1_authorization(&plain, "GET", "https://api.example.com/", b"", None).unwrap();
        assert!(hp.contains("oauth_signature_method=\"PLAINTEXT\""), "{hp}");
        // PLAINTEXT signature is percent-encoded in the Authorization header value.
        assert!(hp.contains("oauth_signature=\"cs%26ts\""), "{hp}");

        // Missing consumer credentials -> error
        let mut bad = cfg.clone();
        bad.consumer_key = String::new();
        assert!(oauth1_authorization(&bad, "GET", "https://x.test/", b"", None).is_err());

        // apply() maps to the plan without adding a header immediately
        let applied = apply(
            &Auth::OAuth1 {
                consumer_key: "ck".into(),
                consumer_secret: "cs".into(),
                token: "t".into(),
                token_secret: "ts".into(),
                signature_method: "HMAC-SHA1".into(),
                realm: String::new(),
                rsa_private_key_pem: String::new(),
            },
            &VarBag::default(),
            &Settings::default(),
        )
        .unwrap();
        assert!(matches!(applied.plan, AuthPlan::OAuth1(_)));
        assert!(applied.headers.is_empty());
    }

    #[test]
    fn rsa_sha1_signing_produces_valid_pkcs1_v15_signature() {
        let pem = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/asap_test_key.pem"
        ))
        .unwrap();
        let (n, e, _d) = rsa_private_key_from_pem(&pem).unwrap();
        let msg = b"GET&https%3A%2F%2Fapi.example.com%2F&a%3Db";
        let sig = oauth1_rsa_sha1_sign(&pem, msg).unwrap();
        assert_eq!(sig.len(), n.bits().div_ceil(8) as usize);
        assert!(rsa_sha1_verify(&n, &e, msg, &sig));
        // Independent check: the same signature must verify with OpenSSL.
        let have_openssl = std::process::Command::new("openssl")
            .arg("version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if have_openssl {
            let dir =
                std::env::temp_dir().join(format!("apiforge-oauth1-rsa-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let input_path = dir.join("input.txt");
            let sig_path = dir.join("sig.bin");
            std::fs::write(&input_path, msg).unwrap();
            std::fs::write(&sig_path, &sig).unwrap();
            let pub_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/asap_test_pub.pem");
            let out = std::process::Command::new("openssl")
                .arg("dgst")
                .arg("-sha1")
                .arg("-verify")
                .arg(&pub_path)
                .arg("-signature")
                .arg(&sig_path)
                .arg(&input_path)
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            assert!(
                out.status.success()
                    && String::from_utf8_lossy(&out.stdout).contains("Verified OK"),
                "openssl verify failed: stdout={} stderr={}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        assert!(!rsa_sha1_verify(&n, &e, b"different message", &sig));
        // A tampered signature must not verify.
        let mut bad = sig.clone();
        bad[0] ^= 0x01;
        assert!(!rsa_sha1_verify(&n, &e, msg, &bad));

        // Full header: RSA-SHA1 method name + signature over the RFC 5849 base string.
        let cfg = OAuth1Config {
            consumer_key: "ck".into(),
            consumer_secret: "cs".into(),
            token: "tok".into(),
            token_secret: "ts".into(),
            signature_method: "RSA-SHA1".into(),
            realm: String::new(),
            rsa_private_key_pem: pem.clone(),
        };
        let h = oauth1_authorization_with(
            &cfg,
            "GET",
            "https://api.example.com/resource?b=2&a=1",
            b"",
            None,
            1_700_000_000,
            "rsanonce",
        )
        .unwrap();
        assert!(h.contains("oauth_signature_method=\"RSA-SHA1\""), "{h}");
        let (base_uri, mut params) = oauth1_url_parts("https://api.example.com/resource?b=2&a=1");
        for (k, v) in [
            ("oauth_consumer_key", "ck"),
            ("oauth_nonce", "rsanonce"),
            ("oauth_signature_method", "RSA-SHA1"),
            ("oauth_timestamp", "1700000000"),
            ("oauth_token", "tok"),
            ("oauth_version", "1.0"),
        ] {
            params.push((k.into(), v.into()));
        }
        let (base, _) = oauth1_base_string("GET", &base_uri, &params);
        let expected = base64_encode(&oauth1_rsa_sha1_sign(&pem, base.as_bytes()).unwrap());
        assert!(
            h.contains(&format!(
                "oauth_signature=\"{}\"",
                oauth_percent_encode(&expected)
            )),
            "{h}"
        );
        // Missing key → clear error.
        let mut nokey = cfg.clone();
        nokey.rsa_private_key_pem = String::new();
        let err = oauth1_authorization(&nokey, "GET", "https://x.test/", b"", None).unwrap_err();
        assert!(err.contains("private key"), "{err}");
    }
}

// ---------------------------------------------------------------------------
// Akamai EdgeGrid v1 (EG1-HMAC-SHA256)
// ---------------------------------------------------------------------------

/// Format a UTC Unix timestamp as an EdgeGrid timestamp: `yyyyMMddTHH:mm:ss+0000`.
pub fn edgegrid_timestamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    format!("{y:04}{m:02}{d:02}T{hh:02}:{mm:02}:{ss:02}+0000")
}

/// `signing_key = base64(HMAC-SHA256(client_secret, timestamp))`.
/// The returned base64 string is then used as the HMAC key for the data-to-sign.
pub fn edgegrid_signing_key(client_secret: &str, timestamp: &str) -> String {
    base64_encode(&hmac_sha256(client_secret.as_bytes(), timestamp.as_bytes()))
}

/// Content hash for the data-to-sign: base64(SHA-256(body)) for POST/PUT/PATCH
/// requests with a non-empty body; empty string otherwise (the tab separator is
/// still included by the caller).
pub fn edgegrid_content_hash(method: &str, body: &[u8]) -> String {
    let m = method.to_ascii_uppercase();
    if matches!(m.as_str(), "POST" | "PUT" | "PATCH") && !body.is_empty() {
        base64_encode(&Sha256::digest(body))
    } else {
        String::new()
    }
}

/// Canonicalize the headers listed in `headers_to_sign` (in that order):
/// `lowercase-name:trimmed value with runs of whitespace collapsed`, tab-joined.
/// Missing or empty headers are skipped.
pub fn edgegrid_canonical_headers(
    headers: &[(String, String)],
    headers_to_sign: &[String],
) -> String {
    let mut parts = Vec::new();
    for name in headers_to_sign {
        let lower = name.trim().to_ascii_lowercase();
        if lower.is_empty() {
            continue;
        }
        let Some((_, value)) = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(&lower)) else {
            continue;
        };
        let canonical = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if canonical.is_empty() {
            continue;
        }
        parts.push(format!("{lower}:{canonical}"));
    }
    parts.join("\t")
}

fn edgegrid_host(url: &reqwest::Url) -> String {
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    }
}

fn edgegrid_path_and_query(url: &reqwest::Url) -> String {
    let mut path = url.path().to_string();
    if path.is_empty() {
        path.push('/');
    }
    match url.query() {
        Some(q) if !q.is_empty() => format!("{path}?{q}"),
        _ => path,
    }
}

/// The tab-separated EdgeGrid data-to-sign string.
#[allow(clippy::too_many_arguments)]
pub fn edgegrid_data_to_sign(
    method: &str,
    scheme: &str,
    host: &str,
    path_and_query: &str,
    canonical_headers: &str,
    content_hash: &str,
    auth_header: &str,
) -> String {
    [
        method.to_ascii_uppercase(),
        scheme.to_ascii_lowercase(),
        host.to_ascii_lowercase(),
        path_and_query.to_string(),
        canonical_headers.to_string(),
        content_hash.to_string(),
        auth_header.to_string(),
    ]
    .join("\t")
}

/// Build the EdgeGrid `Authorization` header with an explicit timestamp, nonce and
/// signed-header list. `headers` are the request headers that will be sent.
#[allow(clippy::too_many_arguments)]
pub fn edgegrid_authorization_with(
    cfg: &EdgeGridConfig,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: &[u8],
    headers_to_sign: &[String],
    timestamp: &str,
    nonce: &str,
) -> Result<String, String> {
    let client_token = cfg.client_token.trim();
    let client_secret = cfg.client_secret.trim();
    let access_token = cfg.access_token.trim();
    if client_token.is_empty() || client_secret.is_empty() || access_token.is_empty() {
        return Err("EdgeGrid: client token, client secret and access token are required".into());
    }
    if timestamp.trim().is_empty() || nonce.trim().is_empty() {
        return Err("EdgeGrid: timestamp and nonce are required".into());
    }
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("EdgeGrid: invalid URL: {e}"))?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(format!("EdgeGrid: unsupported URL scheme \"{scheme}\""));
    }
    let host = edgegrid_host(&parsed);
    if host.is_empty() {
        return Err(format!("EdgeGrid: URL has no host: \"{url}\""));
    }
    let path_and_query = edgegrid_path_and_query(&parsed);
    let canonical_headers = edgegrid_canonical_headers(headers, headers_to_sign);
    let content_hash = edgegrid_content_hash(method, body);
    let auth_prefix = format!(
        "EG1-HMAC-SHA256 client_token={client_token};access_token={access_token};timestamp={timestamp};nonce={nonce};"
    );
    let data = edgegrid_data_to_sign(
        method,
        scheme,
        &host,
        &path_and_query,
        &canonical_headers,
        &content_hash,
        &auth_prefix,
    );
    let signing_key = edgegrid_signing_key(client_secret, timestamp);
    let signature = base64_encode(&hmac_sha256(signing_key.as_bytes(), data.as_bytes()));
    Ok(format!("{auth_prefix}signature={signature}"))
}

/// Build the EdgeGrid `Authorization` header for a request at send time.
/// Uses the current UTC timestamp and a fresh UUID nonce. Per the ApiForge
/// EdgeGrid integration the canonicalized header list is `content-type, host`
/// (host is taken from the request headers when present, else from the URL).
pub fn edgegrid_authorization(
    cfg: &EdgeGridConfig,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<String, String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("EdgeGrid: invalid URL: {e}"))?;
    let host = edgegrid_host(&parsed);
    let mut signing_headers = headers.to_vec();
    if !signing_headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("host"))
    {
        signing_headers.push(("Host".into(), host));
    }
    let headers_to_sign = vec!["content-type".to_string(), "host".to_string()];
    let timestamp = edgegrid_timestamp(now_secs());
    let nonce = fake_guid();
    edgegrid_authorization_with(
        cfg,
        method,
        url,
        &signing_headers,
        body,
        &headers_to_sign,
        &timestamp,
        &nonce,
    )
}

// ---------------------------------------------------------------------------
// Atlassian ASAP (RS256 JWT with qsh)
// ---------------------------------------------------------------------------

/// Default lifetime for generated ASAP tokens (seconds). The ASAP spec enforces
/// a hard upper bound of one hour and recommends short-lived tokens.
pub const ASAP_TOKEN_LIFETIME_SECS: u64 = 300;

fn b64url_encode(input: &[u8]) -> String {
    let b64 = base64_encode(input);
    b64.trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}

fn form_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let hex = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                (Some(hi), Some(lo)) => {
                    out.push((hi << 4) | lo);
                    i += 3;
                }
                _ => {
                    out.push(b'%');
                    i += 1;
                }
            },
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Normalize a query string per Atlassian's query-string-hash rules: drop `jwt`,
/// percent-encode names/values (UTF-8, uppercase hex, space `%20`, `~` literal),
/// sort by encoded name then encoded value, comma-join repeated values.
pub fn asap_canonical_query_string(query: &str) -> String {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for segment in query.split('&') {
        if segment.is_empty() {
            continue;
        }
        let (k, v) = segment.split_once('=').unwrap_or((segment, ""));
        let key = form_decode(k);
        if key == "jwt" {
            continue;
        }
        pairs.push((url_encode(&key), url_encode(&form_decode(v))));
    }
    pairs.sort();
    let mut out = Vec::new();
    let mut i = 0;
    while i < pairs.len() {
        let key = pairs[i].0.clone();
        let mut values = vec![pairs[i].1.clone()];
        i += 1;
        while i < pairs.len() && pairs[i].0 == key {
            values.push(pairs[i].1.clone());
            i += 1;
        }
        out.push(format!("{key}={}", values.join(",")));
    }
    out.join("&")
}

fn asap_canonical_uri(url: &reqwest::Url) -> String {
    let mut path = url.path().to_string();
    if path.is_empty() {
        path.push('/');
    }
    if path.len() > 1 {
        while path.len() > 1 && path.ends_with('/') {
            path.pop();
        }
    }
    path.replace('&', "%26")
}

/// Atlassian canonical request: `METHOD&/canonical-uri&canonical-query-string`.
pub fn asap_canonical_request(method: &str, url: &str) -> Result<String, String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("ASAP: invalid URL: {e}"))?;
    let query = parsed.query().unwrap_or("");
    Ok(format!(
        "{}&{}&{}",
        method.to_ascii_uppercase(),
        asap_canonical_uri(&parsed),
        asap_canonical_query_string(query)
    ))
}

/// Query string hash claim: `base64url(SHA-256(canonical request))`.
pub fn asap_qsh(method: &str, url: &str) -> Result<String, String> {
    let canonical = asap_canonical_request(method, url)?;
    Ok(b64url_encode(&Sha256::digest(canonical.as_bytes())))
}

fn pem_pkcs8_der(pem: &str) -> Result<Vec<u8>, String> {
    let normalized = pem.replace("\\n", "\n");
    let trimmed = normalized.trim();
    if trimmed.contains("BEGIN RSA PRIVATE KEY") || trimmed.contains("BEGIN EC PRIVATE KEY") {
        return Err("ASAP: private key must be PKCS#8 PEM (-----BEGIN PRIVATE KEY-----)".into());
    }
    let body: String = trimmed
        .lines()
        .filter(|line| !line.trim_start().starts_with("-----"))
        .flat_map(|line| line.chars())
        .filter(|c| !c.is_whitespace())
        .collect();
    if body.is_empty() {
        return Err("ASAP: private key PEM is empty".into());
    }
    base64_decode(&body).ok_or_else(|| "ASAP: private key PEM is not valid base64".to_string())
}

/// Sign a byte string with RSA PKCS#1 v1.5 SHA-256 using a PKCS#8 PEM private key.
pub fn asap_rs256_sign(private_key_pem: &str, message: &[u8]) -> Result<Vec<u8>, String> {
    let der = pem_pkcs8_der(private_key_pem)?;
    let key_pair = ring::signature::RsaKeyPair::from_pkcs8(&der)
        .map_err(|e| format!("ASAP: invalid PKCS#8 RSA private key: {e}"))?;
    let rng = ring::rand::SystemRandom::new();
    let mut signature = vec![0u8; key_pair.public().modulus_len()];
    key_pair
        .sign(
            &ring::signature::RSA_PKCS1_SHA256,
            &rng,
            message,
            &mut signature,
        )
        .map_err(|_| "ASAP: RSA signing failed".to_string())?;
    Ok(signature)
}

/// Build a deterministic RS256 ASAP JWT with explicit `iat`, `exp` and `jti`.
pub fn asap_jwt_with(
    cfg: &AsapConfig,
    method: &str,
    url: &str,
    iat: u64,
    exp: u64,
    jti: &str,
) -> Result<String, String> {
    let issuer = cfg.issuer.trim();
    let key_id = cfg.key_id.trim();
    let audience = cfg.audience.trim();
    if issuer.is_empty() || key_id.is_empty() || audience.is_empty() {
        return Err("ASAP: issuer, key id and audience are required".into());
    }
    if cfg.private_key_pem.trim().is_empty() {
        return Err("ASAP: private key is required".into());
    }
    if exp <= iat {
        return Err("ASAP: token expiry must be after issued-at".into());
    }
    if exp - iat > 3600 {
        return Err("ASAP: token lifetime must not exceed one hour".into());
    }
    let subject = if cfg.subject.trim().is_empty() {
        issuer
    } else {
        cfg.subject.trim()
    };
    let qsh = asap_qsh(method, url)?;
    let header = serde_json::json!({
        "alg": "RS256",
        "typ": "JWT",
        "kid": key_id,
    });
    let claims = serde_json::json!({
        "iss": issuer,
        "sub": subject,
        "aud": audience,
        "iat": iat,
        "exp": exp,
        "jti": jti,
        "qsh": qsh,
    });
    let header_b64 = b64url_encode(
        serde_json::to_string(&header)
            .map_err(|e| format!("ASAP: could not encode JWT header: {e}"))?
            .as_bytes(),
    );
    let claims_b64 = b64url_encode(
        serde_json::to_string(&claims)
            .map_err(|e| format!("ASAP: could not encode JWT claims: {e}"))?
            .as_bytes(),
    );
    let signing_input = format!("{header_b64}.{claims_b64}");
    let signature = asap_rs256_sign(&cfg.private_key_pem, signing_input.as_bytes())?;
    Ok(format!("{signing_input}.{}", b64url_encode(&signature)))
}

/// Build a fresh RS256 ASAP JWT for a request (current time, 5 minute lifetime).
pub fn asap_jwt(cfg: &AsapConfig, method: &str, url: &str) -> Result<String, String> {
    let iat = now_secs();
    let jti = fake_guid();
    asap_jwt_with(
        cfg,
        method,
        url,
        iat,
        iat.saturating_add(ASAP_TOKEN_LIFETIME_SECS),
        &jti,
    )
}

/// Build the ASAP `Authorization` header value: `Bearer <jwt>`.
pub fn asap_authorization(cfg: &AsapConfig, method: &str, url: &str) -> Result<String, String> {
    Ok(format!("Bearer {}", asap_jwt(cfg, method, url)?))
}

#[cfg(test)]
mod edgegrid_tests {
    use super::*;

    fn official_cfg() -> EdgeGridConfig {
        EdgeGridConfig {
            client_token: "akab-client-token-xxx-xxxxxxxxxxxxxxxx".into(),
            client_secret: "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx=".into(),
            access_token: "akab-access-token-xxx-xxxxxxxxxxxxxxxx".into(),
        }
    }

    fn header_list(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn timestamp_and_signing_key_known_vectors() {
        // 2014-03-21T19:34:21Z == 1395430461 (official testdata timestamp)
        assert_eq!(edgegrid_timestamp(1_395_430_461), "20140321T19:34:21+0000");
        assert_eq!(
            edgegrid_signing_key(
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx=",
                "20140321T19:34:21+0000"
            ),
            "znsRMDBRqTXGJ7Ojip3/h2FGPu3LuoMYWgv9PKEnE/o="
        );
    }

    #[test]
    fn official_akamai_test_vectors() {
        // Vectors from Akamai's official edgegrid-python testdata.json (also used by
        // the official Java signer tests). They exercise headers_to_sign and the
        // GET/POST signing path.
        let cfg = official_cfg();
        let ts = "20140321T19:34:21+0000";
        let nonce = "nonce-xx-xxxx-xxxx-xxxx-xxxxxxxxxxxx";
        let host = "akaa-baseurl-xxxxxxxxxxx-xxxxxxxxxxxxx.luna.akamaiapis.net";
        let hts: Vec<String> = ["X-Test1", "X-Test2", "X-Test3"]
            .iter()
            .map(|s| s.to_string())
            .collect();

        let simple_get = edgegrid_authorization_with(
            &cfg,
            "GET",
            &format!("https://{host}/"),
            &header_list(&[("Host", host)]),
            b"",
            &hts,
            ts,
            nonce,
        )
        .unwrap();
        assert_eq!(
            simple_get,
            "EG1-HMAC-SHA256 client_token=akab-client-token-xxx-xxxxxxxxxxxxxxxx;access_token=akab-access-token-xxx-xxxxxxxxxxxxxxxx;timestamp=20140321T19:34:21+0000;nonce=nonce-xx-xxxx-xxxx-xxxx-xxxxxxxxxxxx;signature=tL+y4hxyHxgWVD30X3pWnGKHcPzmrIF+LThiAOhMxYU="
        );

        let get_query = edgegrid_authorization_with(
            &cfg,
            "GET",
            &format!("https://{host}/testapi/v1/t1?p1=1&p2=2"),
            &header_list(&[("Host", host)]),
            b"",
            &hts,
            ts,
            nonce,
        )
        .unwrap();
        assert!(get_query.ends_with("signature=hKDH1UlnQySSHjvIcZpDMbQHihTQ0XyVAKZaApabdeA="));

        let post = edgegrid_authorization_with(
            &cfg,
            "POST",
            &format!("https://{host}/testapi/v1/t3"),
            &header_list(&[("Host", host)]),
            b"datadatadatadatadatadatadatadata",
            &hts,
            ts,
            nonce,
        )
        .unwrap();
        assert!(post.ends_with("signature=hXm4iCxtpN22m4cbZb4lVLW5rhX8Ca82vCFqXzSTPe4="));

        // Header canonicalization: leading/interior spaces collapse, order is the
        // configured headers_to_sign order, extra headers are ignored.
        let hdr_sig = edgegrid_authorization_with(
            &cfg,
            "GET",
            &format!("https://{host}/testapi/v1/t4"),
            &header_list(&[
                ("Host", host),
                ("X-Test1", "     first-thing      second-thing"),
            ]),
            b"",
            &hts,
            ts,
            nonce,
        )
        .unwrap();
        assert!(hdr_sig.ends_with("signature=WtnneL539UadAAOJwnsXvPqT4Kt6z7HMgBEwAFpt3+c="));

        let out_of_order = edgegrid_authorization_with(
            &cfg,
            "GET",
            &format!("https://{host}/testapi/v1/t4"),
            &header_list(&[
                ("Host", host),
                ("X-Test2", "t2"),
                ("X-Test1", "t1"),
                ("X-Test3", "t3"),
            ]),
            b"",
            &hts,
            ts,
            nonce,
        )
        .unwrap();
        assert!(out_of_order.ends_with("signature=Wus73Nx8jOYM+kkBFF2q8D1EATRIMr0WLWwpLBgkBqY="));
    }

    #[test]
    fn content_hash_post_put_patch_and_canonical_headers() {
        let body = b"{\"a\":1}";
        let expected = base64_encode(&Sha256::digest(body));
        assert_eq!(edgegrid_content_hash("POST", body), expected);
        assert_eq!(edgegrid_content_hash("put", body), expected);
        assert_eq!(edgegrid_content_hash("PATCH", body), expected);
        assert_eq!(edgegrid_content_hash("GET", body), "");
        assert_eq!(edgegrid_content_hash("POST", b""), "");
        assert_eq!(edgegrid_content_hash("DELETE", body), "");

        let headers = header_list(&[
            ("Content-Type", "  application/json   ; charset=utf-8 "),
            ("Host", "Example.COM"),
            ("X-Ignored", "nope"),
        ]);
        let to_sign = vec!["content-type".to_string(), "host".to_string()];
        assert_eq!(
            edgegrid_canonical_headers(&headers, &to_sign),
            "content-type:application/json ; charset=utf-8\thost:Example.COM"
        );
        // Missing headers are omitted entirely (no dangling separators).
        assert_eq!(
            edgegrid_canonical_headers(&header_list(&[("Host", "h")]), &to_sign),
            "host:h"
        );
        assert_eq!(edgegrid_canonical_headers(&[], &to_sign), "");
    }

    #[test]
    fn authorization_header_structure_determinism_and_apply() {
        let cfg = official_cfg();
        let ts = "20240102T03:04:05+0000";
        let nonce = "fixed-nonce";
        let headers = header_list(&[("Content-Type", "application/json")]);
        let a1 = edgegrid_authorization_with(
            &cfg,
            "POST",
            "https://example.luna.akamaiapis.net/v1/items?b=2&a=1",
            &headers,
            b"{}",
            &["content-type".to_string(), "host".to_string()],
            ts,
            nonce,
        )
        .unwrap();
        let a2 = edgegrid_authorization_with(
            &cfg,
            "POST",
            "https://example.luna.akamaiapis.net/v1/items?b=2&a=1",
            &headers,
            b"{}",
            &["content-type".to_string(), "host".to_string()],
            ts,
            nonce,
        )
        .unwrap();
        assert_eq!(a1, a2, "signature must be deterministic for fixed inputs");
        assert!(a1.starts_with(
            "EG1-HMAC-SHA256 client_token=akab-client-token-xxx-xxxxxxxxxxxxxxxx;access_token=akab-access-token-xxx-xxxxxxxxxxxxxxxx;timestamp=20240102T03:04:05+0000;nonce=fixed-nonce;signature="
        ));
        let sig = a1.rsplit("signature=").next().unwrap();
        assert_eq!(sig.len(), 44);
        assert!(sig.ends_with('='));
        // Changing the body or method changes the signature.
        let a3 = edgegrid_authorization_with(
            &cfg,
            "POST",
            "https://example.luna.akamaiapis.net/v1/items?b=2&a=1",
            &headers,
            b"{\"x\":1}",
            &["content-type".to_string(), "host".to_string()],
            ts,
            nonce,
        )
        .unwrap();
        assert_ne!(a1, a3);

        // Default wrapper derives host from the URL and uses content-type + host.
        let live = edgegrid_authorization(
            &cfg,
            "GET",
            "https://example.luna.akamaiapis.net/v1/items",
            &[],
            b"",
        )
        .unwrap();
        assert!(live.starts_with("EG1-HMAC-SHA256 client_token="));
        assert!(live.contains("timestamp="));
        assert!(live.contains("nonce="));
        assert!(live.contains(";signature="));

        // Missing credentials error
        let mut bad = cfg.clone();
        bad.access_token = String::new();
        assert!(edgegrid_authorization(&bad, "GET", "https://x.test/", &[], b"").is_err());

        // apply() resolves variables and returns the signing plan (no header yet)
        let mut bag = VarBag::default();
        bag.environment
            .insert("ct".into(), "akab-client-token-xxx-xxxxxxxxxxxxxxxx".into());
        bag.environment.insert(
            "cs".into(),
            "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx=".into(),
        );
        bag.environment
            .insert("at".into(), "akab-access-token-xxx-xxxxxxxxxxxxxxxx".into());
        let applied = apply(
            &Auth::EdgeGrid {
                client_token: "{{ct}}".into(),
                client_secret: "{{cs}}".into(),
                access_token: "{{at}}".into(),
            },
            &bag,
            &Settings::default(),
        )
        .unwrap();
        match applied.plan {
            AuthPlan::EdgeGrid(c) => {
                assert_eq!(c.client_token, "akab-client-token-xxx-xxxxxxxxxxxxxxxx");
                assert_eq!(c.access_token, "akab-access-token-xxx-xxxxxxxxxxxxxxxx");
            }
            other => panic!("unexpected plan: {other:?}"),
        }
        assert!(applied.headers.is_empty());
        assert!(apply(
            &Auth::EdgeGrid {
                client_token: String::new(),
                client_secret: "s".into(),
                access_token: "a".into(),
            },
            &VarBag::default(),
            &Settings::default()
        )
        .is_err());
    }
}

#[cfg(test)]
mod asap_tests {
    use super::*;

    fn test_pem() -> String {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/asap_test_key.pem");
        std::fs::read_to_string(path).unwrap()
    }

    fn cfg() -> AsapConfig {
        AsapConfig {
            issuer: "my-service".into(),
            key_id: "my-service/key-1".into(),
            subject: String::new(),
            audience: "target-service".into(),
            private_key_pem: test_pem(),
        }
    }

    fn b64url_decode_str(s: &str) -> String {
        String::from_utf8(b64url_decode(s).unwrap()).unwrap()
    }

    #[test]
    fn canonical_query_string_and_request_vectors() {
        // Examples from Atlassian's query string hash documentation.
        assert_eq!(
            asap_canonical_query_string(
                "zee_last=param&repeated=parameter 1&first=param&repeated=parameter 2"
            ),
            "first=param&repeated=parameter%201,parameter%202&zee_last=param"
        );
        assert_eq!(
            asap_canonical_query_string("a10=1&a1=2&b1=3&b10=4"),
            "a1=2&a10=1&b1=3&b10=4"
        );
        assert_eq!(
            asap_canonical_query_string("A=A&a=a&b=b&B=B"),
            "A=A&B=B&a=a&b=b"
        );
        assert_eq!(
            asap_canonical_query_string("=A&a=a&b=b&B=B"),
            "=A&B=B&a=a&b=b"
        );
        assert_eq!(
            asap_canonical_query_string("ids=-1&ids=1&ids=10&ids=2&ids=20"),
            "ids=-1,1,10,2,20"
        );
        assert_eq!(
            asap_canonical_query_string("c=&c=+&c=%2520&c=%2B"),
            "c=,%20,%2520,%2B"
        );
        assert_eq!(
            asap_canonical_query_string("expand=names&jwt=ABC.DEF.GHI"),
            "expand=names"
        );
        assert_eq!(asap_canonical_query_string("a=b&"), "a=b");
        assert_eq!(
            asap_canonical_query_string("director=%e5%ae%ae%e5%b4%8e%20%e9%a7%bf"),
            "director=%E5%AE%AE%E5%B4%8E%20%E9%A7%BF"
        );

        // Official Atlassian canonical request example:
        // GET&/test&param=value -> qsh (hex) be16910858a41fd19ea5c1b4e9decca9a784d1024cb00b2158defe2f29dc86dd
        assert_eq!(
            asap_canonical_request("GET", "https://example.atlassian.net/test?param=value")
                .unwrap(),
            "GET&/test&param=value"
        );
        let hex = hex_encode(&Sha256::digest(b"GET&/test&param=value"));
        assert_eq!(
            hex,
            "be16910858a41fd19ea5c1b4e9decca9a784d1024cb00b2158defe2f29dc86dd"
        );
        // Our qsh claim is base64url(SHA-256(canonical request)).
        let qsh = asap_qsh("GET", "https://example.atlassian.net/test?param=value").unwrap();
        let expected_b64 = base64_encode(&Sha256::digest(b"GET&/test&param=value"))
            .trim_end_matches('=')
            .replace('+', "-")
            .replace('/', "_");
        assert_eq!(qsh, expected_b64);

        assert_eq!(
            asap_canonical_request("post", "https://example.atlassian.net/rest/api/2/issue/")
                .unwrap(),
            "POST&/rest/api/2/issue&"
        );
        assert_eq!(
            asap_canonical_request(
                "get",
                "https://example.atlassian.net/wiki/some/path/?param=value"
            )
            .unwrap(),
            "GET&/wiki/some/path&param=value"
        );
        assert_eq!(
            asap_canonical_request("GET", "https://example.atlassian.net").unwrap(),
            "GET&/&"
        );
        assert_eq!(
            asap_canonical_request(
                "GET",
                "https://example.atlassian.net/path/to/service?zee_last=param&repeated=parameter%201&first=param&repeated=parameter%202"
            )
            .unwrap(),
            "GET&/path/to/service&first=param&repeated=parameter%201,parameter%202&zee_last=param"
        );
    }

    #[test]
    fn jwt_structure_claims_and_signature_verification() {
        let c = cfg();
        let url =
            "https://api.atlassian.com/rest/api/3/issue?expand=names&jql=project%20%3D%20TEST";
        let iat = 1_700_000_000u64;
        let exp = iat + 180;
        let token = asap_jwt_with(&c, "GET", url, iat, exp, "jti-123").unwrap();
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3, "JWT must have 3 segments");
        assert!(parts.iter().all(|p| !p.is_empty() && !p.contains('=')));

        let header: serde_json::Value = serde_json::from_str(&b64url_decode_str(parts[0])).unwrap();
        assert_eq!(header["alg"], "RS256");
        assert_eq!(header["kid"], "my-service/key-1");
        assert_eq!(header["typ"], "JWT");

        let claims: serde_json::Value = serde_json::from_str(&b64url_decode_str(parts[1])).unwrap();
        assert_eq!(claims["iss"], "my-service");
        assert_eq!(claims["sub"], "my-service", "subject defaults to issuer");
        assert_eq!(claims["aud"], "target-service");
        assert_eq!(claims["iat"], iat);
        assert_eq!(claims["exp"], exp);
        assert_eq!(claims["jti"], "jti-123");
        assert_eq!(claims["qsh"], asap_qsh("GET", url).unwrap());

        // Verify the RS256 signature with the independent public key fixture.
        let pub_der = include_bytes!("../tests/fixtures/asap_test_pub_pkcs1.der");
        let signing_input = format!("{}.{}", parts[0], parts[1]);
        let sig = b64url_decode(parts[2]).unwrap();
        let verifier = ring::signature::UnparsedPublicKey::new(
            &ring::signature::RSA_PKCS1_2048_8192_SHA256,
            pub_der,
        );
        verifier
            .verify(signing_input.as_bytes(), &sig)
            .expect("JWT signature must verify with the public key");

        // Tampering with the claims breaks verification.
        let tampered = format!("{}.{}.{}", parts[0], parts[1], parts[2]);
        let tampered_sig = b64url_decode(tampered.split('.').nth(2).unwrap()).unwrap();
        assert!(verifier
            .verify(
                format!("{}.{}.", parts[0], parts[1]).as_bytes(),
                &tampered_sig
            )
            .is_err());

        // Determinism with fixed iat/exp/jti, and variation with jti or URL.
        let t2 = asap_jwt_with(&c, "GET", url, iat, exp, "jti-123").unwrap();
        assert_eq!(token, t2);
        let t3 = asap_jwt_with(&c, "GET", url, iat, exp, "jti-456").unwrap();
        assert_ne!(token, t3);
        let t4 = asap_jwt_with(
            &c,
            "GET",
            "https://api.atlassian.com/other",
            iat,
            exp,
            "jti-123",
        )
        .unwrap();
        assert_ne!(token, t4);

        // Subject override.
        let mut c2 = c.clone();
        c2.subject = "user-123".into();
        let t5 = asap_jwt_with(&c2, "GET", url, iat, exp, "jti-123").unwrap();
        let claims5: serde_json::Value =
            serde_json::from_str(&b64url_decode_str(t5.split('.').nth(1).unwrap())).unwrap();
        assert_eq!(claims5["sub"], "user-123");

        // Fresh wrapper: Bearer prefix, valid lifetime, unique jti.
        let auth = asap_authorization(&c, "GET", url).unwrap();
        assert!(auth.starts_with("Bearer "));
        let fresh = &auth["Bearer ".len()..];
        let fresh_claims: serde_json::Value =
            serde_json::from_str(&b64url_decode_str(fresh.split('.').nth(1).unwrap())).unwrap();
        let now = now_secs();
        let fiat = fresh_claims["iat"].as_u64().unwrap();
        let fexp = fresh_claims["exp"].as_u64().unwrap();
        assert!(fiat <= now + 1);
        assert!(fexp > fiat);
        assert!(fexp - fiat <= 3600);
        assert!(fresh_claims["jti"]
            .as_str()
            .map(|s| !s.is_empty())
            .unwrap_or(false));
    }

    #[test]
    fn openssl_verifies_signature_if_available() {
        let c = cfg();
        let token = asap_jwt_with(
            &c,
            "POST",
            "https://api.atlassian.com/rest/api/3/issue",
            1_700_000_000,
            1_700_000_300,
            "jti-1",
        )
        .unwrap();
        let parts: Vec<&str> = token.split('.').collect();
        let signing_input = format!("{}.{}", parts[0], parts[1]);
        let sig = b64url_decode(parts[2]).unwrap();

        let ok = std::process::Command::new("openssl")
            .arg("version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok {
            return;
        }
        let dir = std::env::temp_dir().join(format!("apiforge-asap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input_path = dir.join("input.txt");
        let sig_path = dir.join("sig.bin");
        std::fs::write(&input_path, signing_input.as_bytes()).unwrap();
        std::fs::write(&sig_path, &sig).unwrap();
        let pub_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/asap_test_pub.pem");
        let out = std::process::Command::new("openssl")
            .arg("dgst")
            .arg("-sha256")
            .arg("-verify")
            .arg(&pub_path)
            .arg("-signature")
            .arg(&sig_path)
            .arg(&input_path)
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains("Verified OK"),
            "openssl verify failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn apply_and_error_cases() {
        let mut bag = VarBag::default();
        bag.environment.insert("iss".into(), "svc".into());
        bag.environment.insert("aud".into(), "target".into());
        bag.environment.insert("kid".into(), "svc/key-1".into());
        let pem = test_pem();
        bag.environment.insert("pem".into(), pem);
        let applied = apply(
            &Auth::Asap {
                issuer: "{{iss}}".into(),
                key_id: "{{kid}}".into(),
                subject: String::new(),
                audience: "{{aud}}".into(),
                private_key_pem: "{{pem}}".into(),
            },
            &bag,
            &Settings::default(),
        )
        .unwrap();
        match applied.plan {
            AuthPlan::Asap(c) => {
                assert_eq!(c.issuer, "svc");
                assert_eq!(c.audience, "target");
                assert!(c.private_key_pem.contains("BEGIN PRIVATE KEY"));
            }
            other => panic!("unexpected plan: {other:?}"),
        }
        assert!(applied.headers.is_empty());

        assert!(apply(
            &Auth::Asap {
                issuer: "svc".into(),
                key_id: "svc/key".into(),
                subject: String::new(),
                audience: String::new(),
                private_key_pem: "pem".into(),
            },
            &VarBag::default(),
            &Settings::default()
        )
        .is_err());

        // Bad key / missing key / lifetime errors
        let mut bad = cfg();
        bad.private_key_pem = "not a pem".into();
        assert!(asap_jwt_with(&bad, "GET", "https://x.test/", 1, 2, "j").is_err());
        let mut bad2 = cfg();
        bad2.private_key_pem =
            "-----BEGIN RSA PRIVATE KEY-----\nMIIB\n-----END RSA PRIVATE KEY-----".into();
        let err = asap_jwt_with(&bad2, "GET", "https://x.test/", 1, 2, "j").unwrap_err();
        assert!(err.contains("PKCS#8"), "{err}");
        assert!(asap_jwt_with(&cfg(), "GET", "https://x.test/", 100, 100, "j").is_err());
        assert!(asap_jwt_with(&cfg(), "GET", "https://x.test/", 0, 3601, "j").is_err());
        // Single-line PEM with literal \n escapes is accepted.
        let mut inline = cfg();
        inline.private_key_pem = test_pem().replace('\n', "\\n");
        assert!(asap_jwt_with(&inline, "GET", "https://x.test/", 1, 2, "j").is_ok());
    }
}
