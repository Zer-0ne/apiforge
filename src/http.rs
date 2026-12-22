//! Request preparation and HTTP execution (blocking reqwest).

use crate::auth::{self, AuthPlan, DigestCred, NtlmCred};
use crate::model::*;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct PreparedPart {
    pub name: String,
    pub text: Option<String>,
    pub file: Option<(String, Vec<u8>)>,
    pub content_type: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub enum PreparedBody {
    #[default]
    None,
    Bytes(Vec<u8>),
    Multipart(Vec<PreparedPart>),
}

#[derive(Clone, Debug, Default)]
pub struct PreparedRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: PreparedBody,
    pub digest: Option<DigestCred>,
    pub ntlm: Option<NtlmCred>,
    /// Human-readable body for snippets / raw view.
    pub body_preview: String,
}

#[allow(dead_code)]
impl PreparedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn set_header(&mut self, name: &str, value: String) {
        if let Some(existing) = self
            .headers
            .iter_mut()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
        {
            existing.1 = value;
        } else {
            self.headers.push((name.to_string(), value));
        }
    }

    fn has_header(&self, name: &str) -> bool {
        self.headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case(name))
    }
}

#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub duration_ms: u64,
    pub size: usize,
    pub final_url: String,
    pub content_type: Option<String>,
    /// When the body was too large to buffer, it was streamed to this file
    /// (absolute path under `<data_dir>/downloads/`). `body` is then empty and
    /// `size` holds the full byte count on disk.
    pub body_file: Option<String>,
}

impl HttpResponse {
    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn headers_text(&self) -> String {
        let mut out = format!("HTTP {} {}\n", self.status, self.status_text);
        for (k, v) in &self.headers {
            out.push_str(&format!("{k}: {v}\n"));
        }
        out
    }

    pub fn is_json(&self) -> bool {
        if let Some(ct) = &self.content_type {
            if ct.to_ascii_lowercase().contains("json") {
                return true;
            }
        }
        let text = self.body_text();
        let t = text.trim_start();
        if !(t.starts_with('{') || t.starts_with('[')) {
            return false;
        }
        serde_json::from_str::<serde_json::Value>(text.trim()).is_ok()
    }

    pub fn set_cookie_headers(&self) -> Vec<(String, String)> {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
            .cloned()
            .collect()
    }
}

pub fn build_client(
    settings: &Settings,
    timeout_secs: u64,
) -> Result<reqwest::blocking::Client, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs.max(1)))
        .user_agent(concat!("ApiForge/", env!("CARGO_PKG_VERSION")));
    builder = if settings.follow_redirects {
        builder.redirect(reqwest::redirect::Policy::limited(10))
    } else {
        builder.redirect(reqwest::redirect::Policy::none())
    };
    if settings.insecure_tls {
        builder = builder.danger_accept_invalid_certs(true);
    }
    // TCP keepalive and connection pooling keep re-requests cheap and let
    // keep-alive-only auth handshakes reuse a socket.
    builder = builder
        .tcp_keepalive(std::time::Duration::from_secs(30))
        .pool_idle_timeout(std::time::Duration::from_secs(90));

    let proxy = settings.proxy.trim();
    if !proxy.is_empty() {
        let p = reqwest::Proxy::all(proxy).map_err(|e| format!("Invalid proxy URL: {e}"))?;
        builder = builder.proxy(p);
    }
    // Custom CA bundle + mTLS client certificate/key (PEM files on disk).
    let ca_path = settings.ca_cert_path.trim();
    if !ca_path.is_empty() {
        let pem = std::fs::read(ca_path)
            .map_err(|e| format!("Could not read CA certificate \"{ca_path}\": {e}"))?;
        let certs = reqwest::Certificate::from_pem_bundle(&pem)
            .map_err(|e| format!("Invalid CA certificate bundle \"{ca_path}\": {e}"))?;
        if certs.is_empty() {
            return Err(format!(
                "CA certificate file \"{ca_path}\" contains no certificates"
            ));
        }
        for cert in certs {
            builder = builder.add_root_certificate(cert);
        }
    }
    let cert_path = settings.client_cert_path.trim();
    let key_path = settings.client_key_path.trim();
    if !cert_path.is_empty() || !key_path.is_empty() {
        if cert_path.is_empty() || key_path.is_empty() {
            return Err("mTLS requires both a client certificate and a client key path".into());
        }
        let mut pem = std::fs::read(cert_path)
            .map_err(|e| format!("Could not read client certificate \"{cert_path}\": {e}"))?;
        pem.push(b'\n');
        pem.extend(
            std::fs::read(key_path)
                .map_err(|e| format!("Could not read client key \"{key_path}\": {e}"))?,
        );
        let ident = reqwest::Identity::from_pem(&pem)
            .map_err(|e| format!("Invalid client certificate/key PEM: {e}"))?;
        builder = builder.identity(ident);
    }
    builder
        .build()
        .map_err(|e| format!("Could not initialise HTTP client: {e}"))
}

/// Best-effort client for non-critical traffic (OAuth token fetch).
fn client_for(settings: &Settings) -> Result<reqwest::blocking::Client, String> {
    build_client(settings, settings.timeout_secs.max(1))
}

/// Substitute `:name` path segments with `path_vars` values (already resolved + encoded).
fn substitute_path_vars(url: &str, spec: &RequestSpec, bag: &VarBag) -> String {
    if spec.path_vars.is_empty() {
        return url.to_string();
    }
    let values: Vec<(String, String)> = spec
        .path_vars
        .iter()
        .filter(|r| r.enabled && !r.key.trim().is_empty())
        .map(|r| (r.key.trim().to_string(), url_encode(&bag.resolve(&r.value))))
        .collect();
    if values.is_empty() {
        return url.to_string();
    }
    // Work on path portion only; keep any trailing ?query and leading scheme+host intact.
    let (prefix, rest) = match url.find("://") {
        Some(pos) => {
            let after = &url[pos + 3..];
            match after.find('/') {
                Some(slash) => (&url[..pos + 3 + slash], &after[slash..]),
                None => return url.to_string(),
            }
        }
        None => ("", url),
    };
    let (path, query) = match rest.find('?') {
        Some(q) => (&rest[..q], &rest[q..]),
        None => (rest, ""),
    };
    let new_path: Vec<String> = path
        .split('/')
        .map(|seg| match seg.strip_prefix(':') {
            Some(name) => values
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| seg.to_string()),
            None => seg.to_string(),
        })
        .collect();
    format!("{prefix}{}{query}", new_path.join("/"))
}

/// Build a request from a spec: resolves variables, applies auth, bodies, cookies and signing.
pub fn prepare(
    spec: &RequestSpec,
    effective_auth: &Auth,
    bag: &VarBag,
    cookie_header: Option<&str>,
    settings: &Settings,
) -> Result<PreparedRequest, String> {
    let resolved_url_raw = bag.resolve(&spec.url);
    let with_path_vars = substitute_path_vars(&resolved_url_raw, spec, bag);
    let url = spec.normalized_url(&with_path_vars);
    if url.is_empty() {
        return Err("Enter a URL to send this request".to_string());
    }
    let mut parsed = reqwest::Url::parse(&url).map_err(|e| format!("Invalid URL: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!(
            "Unsupported URL scheme \"{}\" (use http:// or https://)",
            parsed.scheme()
        ));
    }

    // Auth (may do a network call for OAuth2 token fetching).
    let applied = auth::apply(effective_auth, bag, settings)?;

    // Query params: explicit rows first, then auth query (e.g. API key in query).
    let mut query: Vec<(String, String)> = Vec::new();
    for (k, v) in active_kv(&spec.params) {
        query.push((bag.resolve(k), bag.resolve(v)));
    }
    query.extend(applied.query.iter().cloned());

    // Headers: user headers override auth headers.
    let mut headers: Vec<(String, String)> = Vec::new();
    for (k, v) in &applied.headers {
        set_header_pairs(&mut headers, k, v.clone());
    }
    for (k, v) in active_kv(&spec.headers) {
        let name = bag.resolve(k);
        let value = bag.resolve(v);
        if name.eq_ignore_ascii_case("content-length") || name.eq_ignore_ascii_case("host") {
            // Let the HTTP client compute these.
            continue;
        }
        set_header_pairs(&mut headers, name.trim(), value);
    }

    // Body
    let mut body = PreparedBody::None;
    let mut body_preview = String::new();
    let mut default_content_type: Option<String> = None;
    match &spec.body {
        Body::None => {}
        Body::Raw { lang, text } => {
            let text = bag.resolve(text);
            if !text.is_empty() {
                body = PreparedBody::Bytes(text.clone().into_bytes());
            }
            body_preview = text;
            default_content_type = Some(lang.content_type().to_string());
        }
        Body::UrlEncoded { rows } => {
            let pairs: Vec<(String, String)> = rows
                .iter()
                .filter(|r| r.enabled && !r.key.trim().is_empty())
                .map(|r| (bag.resolve(r.key.trim()), bag.resolve(&r.value)))
                .collect();
            let encoded = pairs
                .iter()
                .map(|(k, v)| format!("{}={}", url_encode(k), url_encode(v)))
                .collect::<Vec<_>>()
                .join("&");
            if !encoded.is_empty() {
                body = PreparedBody::Bytes(encoded.clone().into_bytes());
            }
            body_preview = pairs
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("&");
            default_content_type = Some("application/x-www-form-urlencoded".to_string());
        }
        Body::FormData { rows } => {
            let mut parts = Vec::new();
            let mut preview_lines = Vec::new();
            for r in rows
                .iter()
                .filter(|r| r.enabled && !r.key.trim().is_empty())
            {
                let name = bag.resolve(r.key.trim());
                let value = bag.resolve(&r.value);
                let ct = {
                    let s = bag.resolve(&r.content_type);
                    if s.trim().is_empty() {
                        None
                    } else {
                        Some(s.trim().to_string())
                    }
                };
                if r.file {
                    let path = value.trim();
                    let data = std::fs::read(path)
                        .map_err(|e| format!("Could not read file \"{path}\": {e}"))?;
                    let filename = std::path::Path::new(path)
                        .file_name()
                        .map(|f| f.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "file".into());
                    preview_lines.push(format!("{name}: @{filename} ({} bytes)", data.len()));
                    parts.push(PreparedPart {
                        name,
                        text: None,
                        file: Some((filename, data)),
                        content_type: ct,
                    });
                } else {
                    preview_lines.push(format!("{name}: {value}"));
                    parts.push(PreparedPart {
                        name,
                        text: Some(value),
                        file: None,
                        content_type: ct,
                    });
                }
            }
            body_preview = preview_lines.join("\n");
            if !parts.is_empty() {
                body = PreparedBody::Multipart(parts);
            }
        }
        Body::File { path } => {
            let path = bag.resolve(path);
            let path = path.trim();
            if path.is_empty() {
                return Err("Binary body: enter a file path".into());
            }
            let data =
                std::fs::read(path).map_err(|e| format!("Could not read file \"{path}\": {e}"))?;
            body_preview = format!("<binary file: {path} ({} bytes)>", data.len());
            body = PreparedBody::Bytes(data);
            default_content_type = Some("application/octet-stream".to_string());
        }
        Body::Graphql { query, variables } => {
            let q = bag.resolve(query);
            let vars_raw = bag.resolve(variables);
            let vars_value: serde_json::Value = if vars_raw.trim().is_empty() {
                serde_json::json!({})
            } else {
                serde_json::from_str(&vars_raw)
                    .map_err(|e| format!("GraphQL variables are not valid JSON: {e}"))?
            };
            let payload = serde_json::json!({ "query": q, "variables": vars_value });
            let text = serde_json::to_string(&payload).unwrap_or_default();
            body_preview = format!("{q}\n\n{vars_raw}");
            body = PreparedBody::Bytes(text.into_bytes());
            default_content_type = Some("application/json".to_string());
        }
    }

    if let Some(ct) = default_content_type {
        if !has_header_pairs(&headers, "content-type") {
            set_header_pairs(&mut headers, "Content-Type", ct);
        }
    }
    if let Some(cookie) = cookie_header {
        if !has_header_pairs(&headers, "cookie") && !cookie.trim().is_empty() {
            set_header_pairs(&mut headers, "Cookie", cookie.to_string());
        }
    }

    // Merge query into the URL.
    if !query.is_empty() {
        let mut pairs = parsed.query_pairs().into_owned().collect::<Vec<_>>();
        pairs.extend(query);
        parsed.query_pairs_mut().clear().extend_pairs(pairs);
    }
    let final_url = parsed.to_string();

    // AWS SigV4 signing needs the final URL + bytes payload.
    if let AuthPlan::Aws(cfg) = &applied.plan {
        let payload: &[u8] = match &body {
            PreparedBody::Bytes(b) => b,
            PreparedBody::None => b"",
            PreparedBody::Multipart(_) => {
                return Err("AWS Signature v4 is not supported with multipart bodies".into())
            }
        };
        auth::aws_sign_v4(cfg, spec.method.as_str(), &final_url, &mut headers, payload)?;
    }

    // Hawk signing needs final URL + body bytes.
    if let AuthPlan::Hawk(cfg) = &applied.plan {
        let payload: &[u8] = match &body {
            PreparedBody::Bytes(b) => b,
            PreparedBody::None => b"",
            PreparedBody::Multipart(_) => b"",
        };
        let header_val = auth::hawk_authorization(cfg, spec.method.as_str(), &final_url, payload)?;
        set_header_pairs(&mut headers, "Authorization", header_val);
    }
    if let AuthPlan::OAuth1(cfg) = &applied.plan {
        let payload: &[u8] = match &body {
            PreparedBody::Bytes(b) => b,
            PreparedBody::None | PreparedBody::Multipart(_) => b"",
        };
        let content_type = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.clone());
        let header_val = auth::oauth1_authorization(
            cfg,
            spec.method.as_str(),
            &final_url,
            payload,
            content_type.as_deref(),
        )?;
        set_header_pairs(&mut headers, "Authorization", header_val);
    }

    // Akamai EdgeGrid signs the final URL/method/body (and content-type + host headers).
    if let AuthPlan::EdgeGrid(cfg) = &applied.plan {
        let payload: &[u8] = match &body {
            PreparedBody::Bytes(b) => b,
            PreparedBody::None => b"",
            PreparedBody::Multipart(_) => {
                return Err("EdgeGrid signing is not supported with multipart bodies".into())
            }
        };
        let header_val =
            auth::edgegrid_authorization(cfg, spec.method.as_str(), &final_url, &headers, payload)?;
        set_header_pairs(&mut headers, "Authorization", header_val);
    }

    // Atlassian ASAP signs a short-lived RS256 JWT bound to the final URL/method.
    if let AuthPlan::Asap(cfg) = &applied.plan {
        let header_val = auth::asap_authorization(cfg, spec.method.as_str(), &final_url)?;
        set_header_pairs(&mut headers, "Authorization", header_val);
    }

    Ok(PreparedRequest {
        method: spec.method.as_str().to_string(),
        url: final_url,
        headers,
        body,
        digest: match &applied.plan {
            AuthPlan::Digest(cred) => Some(cred.clone()),
            _ => None,
        },
        ntlm: match &applied.plan {
            AuthPlan::Ntlm(cred) => Some(cred.clone()),
            _ => None,
        },
        body_preview,
    })
}

/// Never fails; used for code snippets where a partial request is still useful.
pub fn prepare_lenient(
    spec: &RequestSpec,
    effective_auth: &Auth,
    bag: &VarBag,
    cookie_header: Option<&str>,
    settings: &Settings,
) -> PreparedRequest {
    match prepare(spec, effective_auth, bag, cookie_header, settings) {
        Ok(p) => p,
        Err(_) => {
            let url = spec.normalized_url(&bag.resolve(&spec.url));
            let headers = active_kv(&spec.headers)
                .into_iter()
                .map(|(k, v)| (bag.resolve(k), bag.resolve(v)))
                .collect();
            let mut preview = spec.body.preview_text();
            if !preview.is_empty() {
                preview = bag.resolve(&preview);
            }
            PreparedRequest {
                method: spec.method.as_str().to_string(),
                url,
                headers,
                body: if preview.is_empty() {
                    PreparedBody::None
                } else {
                    PreparedBody::Bytes(preview.clone().into_bytes())
                },
                digest: None,
                ntlm: None,
                body_preview: preview,
            }
        }
    }
}

fn set_header_pairs(headers: &mut Vec<(String, String)>, name: &str, value: String) {
    if let Some(existing) = headers
        .iter_mut()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
    {
        existing.1 = value;
    } else {
        headers.push((name.to_string(), value));
    }
}

fn has_header_pairs(headers: &[(String, String)], name: &str) -> bool {
    headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
}

fn build_reqwest(
    client: &reqwest::blocking::Client,
    prepared: &PreparedRequest,
    extra_auth: Option<&str>,
) -> Result<reqwest::blocking::RequestBuilder, String> {
    use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
    let method = reqwest::Method::from_bytes(prepared.method.as_bytes())
        .map_err(|_| format!("Invalid HTTP method: {}", prepared.method))?;
    let mut map = HeaderMap::new();
    for (k, v) in &prepared.headers {
        let name = HeaderName::from_bytes(k.as_bytes())
            .map_err(|_| format!("Invalid header name: \"{k}\""))?;
        let value =
            HeaderValue::from_str(v).map_err(|_| format!("Invalid header value for \"{k}\""))?;
        map.insert(name, value);
    }
    if let Some(authz) = extra_auth {
        let value = HeaderValue::from_str(authz)
            .map_err(|_| "Digest credentials contain invalid header characters".to_string())?;
        map.insert(reqwest::header::AUTHORIZATION, value);
    }
    let mut builder = client.request(method, prepared.url.as_str()).headers(map);
    match &prepared.body {
        PreparedBody::None => {}
        PreparedBody::Bytes(bytes) => {
            if !bytes.is_empty() && prepared.method != "HEAD" {
                builder = builder.body(bytes.clone());
            }
        }
        PreparedBody::Multipart(parts) => {
            if prepared.method != "HEAD" {
                let mut form = reqwest::blocking::multipart::Form::new();
                for part in parts {
                    let mut p = match (&part.text, &part.file) {
                        (_, Some((filename, bytes))) => {
                            reqwest::blocking::multipart::Part::bytes(bytes.clone())
                                .file_name(filename.clone())
                        }
                        (Some(text), None) => {
                            reqwest::blocking::multipart::Part::text(text.clone())
                        }
                        (None, None) => reqwest::blocking::multipart::Part::text(String::new()),
                    };
                    if let Some(ct) = &part.content_type {
                        p = p.mime_str(ct).map_err(|e| {
                            format!("Invalid content type \"{ct}\" for part {}: {e}", part.name)
                        })?;
                    }
                    form = form.part(part.name.clone(), p);
                }
                builder = builder.multipart(form);
            }
        }
    }
    Ok(builder)
}

fn send_once(
    client: &reqwest::blocking::Client,
    prepared: &PreparedRequest,
    extra_auth: Option<&str>,
    timeout_secs: u64,
) -> Result<reqwest::blocking::Response, String> {
    let req = build_reqwest(client, prepared, extra_auth)?;
    let started = Instant::now();
    let resp = req.send().map_err(|e| friendly_error(&e, timeout_secs))?;
    let _ = started;
    Ok(resp)
}

/// Send once, retrying transient transport errors and 502/503/504 responses.
fn send_once_retry(
    client: &reqwest::blocking::Client,
    prepared: &PreparedRequest,
    extra_auth: Option<&str>,
    settings: &Settings,
) -> Result<reqwest::blocking::Response, String> {
    let max = settings.retry_count.min(10) as usize;
    let mut last_err: Option<String> = None;
    for attempt in 0..=max {
        match send_once(client, prepared, extra_auth, settings.timeout_secs) {
            Ok(resp) => {
                let transient = matches!(resp.status().as_u16(), 502..=504);
                if transient && attempt < max {
                    std::thread::sleep(Duration::from_millis(settings.retry_delay_ms));
                    continue;
                }
                return Ok(resp);
            }
            Err(e) => {
                let retryable = !e.starts_with("Invalid request");
                last_err = Some(e);
                if retryable && attempt < max {
                    std::thread::sleep(Duration::from_millis(settings.retry_delay_ms));
                    continue;
                }
                break;
            }
        }
    }
    Err(last_err.unwrap_or_else(|| "Request failed".into()))
}

fn to_http_response(
    mut resp: reqwest::blocking::Response,
    started: Instant,
    stream_threshold: u64,
) -> Result<HttpResponse, String> {
    let elapsed = started.elapsed();
    let status = resp.status();
    let final_url = resp.url().to_string();
    let mut header_pairs: Vec<(String, String)> = Vec::new();
    let mut content_type = None;
    for (name, value) in resp.headers() {
        let v = value.to_str().unwrap_or("<binary>").to_string();
        if name.as_str().eq_ignore_ascii_case("content-type") {
            content_type = Some(v.clone());
        }
        header_pairs.push((name.as_str().to_string(), v));
    }
    let content_length = resp.content_length();
    let dest_path = unique_download_path("response", "bin");
    let (body, body_file, size) =
        read_body_with_spill(&mut resp, content_length, stream_threshold, &dest_path)
            .map_err(|e| format!("Could not read the response — {e}"))?;
    Ok(HttpResponse {
        status: status.as_u16(),
        status_text: status.canonical_reason().unwrap_or("").to_string(),
        headers: header_pairs,
        body,
        duration_ms: elapsed.as_millis() as u64,
        size,
        final_url,
        content_type,
        body_file,
    })
}

/// Execute a prepared request. Handles Digest 401 challenge/retry. Call from a worker thread.
pub fn send(prepared: &PreparedRequest, settings: &Settings) -> Result<HttpResponse, String> {
    if settings.http3 && prepared.url.trim_start().starts_with("https://") {
        return crate::http3::send(prepared, settings);
    }
    let client = build_client(settings, settings.timeout_secs)?;
    send_with_client(&client, prepared, settings)
}

/// Execute a prepared request on an existing client, so callers that send
/// repeatedly (load tests, runners) reuse connections instead of opening a
/// new pool per request.
pub fn send_with_client(
    client: &reqwest::blocking::Client,
    prepared: &PreparedRequest,
    settings: &Settings,
) -> Result<HttpResponse, String> {
    if settings.http3 && prepared.url.trim_start().starts_with("https://") {
        return crate::http3::send(prepared, settings);
    }
    let started = Instant::now();
    if let Some(cred) = &prepared.ntlm {
        let type1_b64 = auth::base64_encode(&auth::ntlm_type1_message());
        let type1_auth = format!("NTLM {type1_b64}");
        let first = send_once_retry(client, prepared, Some(&type1_auth), settings)?;
        if first.status() == reqwest::StatusCode::UNAUTHORIZED {
            if let Some(www) = first
                .headers()
                .get(reqwest::header::WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string())
            {
                if www.to_ascii_lowercase().starts_with("ntlm") {
                    let token = www[4..].trim();
                    if !token.is_empty() {
                        match auth::base64_decode(token) {
                            Some(challenge) => {
                                let type3 = auth::ntlm_type3_message(
                                    &cred.username,
                                    &cred.password,
                                    &cred.domain,
                                    &challenge,
                                )?;
                                let authz = format!("NTLM {}", auth::base64_encode(&type3));
                                let second =
                                    send_once_retry(client, prepared, Some(&authz), settings)?;
                                return to_http_response(
                                    second,
                                    started,
                                    settings.stream_threshold_bytes,
                                );
                            }
                            None => return Err("NTLM: server challenge is not valid base64".into()),
                        }
                    }
                }
            }
        }
        return to_http_response(first, started, settings.stream_threshold_bytes);
    }
    let first = send_once_retry(client, prepared, None, settings)?;
    if let Some(cred) = &prepared.digest {
        if first.status() == reqwest::StatusCode::UNAUTHORIZED {
            if let Some(www) = first
                .headers()
                .get(reqwest::header::WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string())
            {
                if www.to_ascii_lowercase().starts_with("digest") {
                    if let Some(uri) = reqwest::Url::parse(&prepared.url).ok().map(|u| {
                        let mut s = u.path().to_string();
                        if let Some(q) = u.query() {
                            s.push('?');
                            s.push_str(q);
                        }
                        s
                    }) {
                        if let Some(authz) =
                            auth::digest_authorization(cred, &prepared.method, &uri, &www)
                        {
                            let second = send_once_retry(client, prepared, Some(&authz), settings)?;
                            return to_http_response(
                                second,
                                started,
                                settings.stream_threshold_bytes,
                            );
                        }
                    }
                }
            }
        }
    }
    to_http_response(first, started, settings.stream_threshold_bytes)
}

fn friendly_error(err: &reqwest::Error, timeout_secs: u64) -> String {
    if err.is_timeout() {
        return format!("Request timed out after {timeout_secs}s");
    }
    if err.is_connect() {
        return format!("Connection failed — {}", root_cause(err));
    }
    if err.is_redirect() {
        return format!("Too many redirects — {}", root_cause(err));
    }
    if err.is_body() || err.is_decode() {
        return format!("Could not read the response — {}", root_cause(err));
    }
    if err.is_builder() {
        return format!("Invalid request — {}", root_cause(err));
    }
    format!("Request failed — {}", root_cause(err))
}

fn root_cause(err: &dyn std::error::Error) -> String {
    let mut current: &dyn std::error::Error = err;
    while let Some(next) = current.source() {
        current = next;
    }
    let msg = current.to_string();
    if let Some(rest) = msg.strip_prefix("error sending request for url (") {
        if let Some((_, tail)) = rest.split_once("): ") {
            return tail.to_string();
        }
    }
    msg
}

pub fn human_size(bytes: usize) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{:.2} MB", b / (KB * KB))
    }
}

// ---------------------------------------------------------------------------
// Large-body streaming to disk + binary save-to-file
// ---------------------------------------------------------------------------

/// Directory where spilled response bodies and user-saved binary downloads live.
pub fn downloads_dir() -> PathBuf {
    data_dir().join("downloads")
}

fn unique_path_in(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let stamp = now_millis();
    let ext = ext.trim_start_matches('.');
    if ext.is_empty() {
        dir.join(format!("{stem}-{stamp}-{seq}"))
    } else {
        dir.join(format!("{stem}-{stamp}-{seq}.{ext}"))
    }
}

/// Build a unique path under `<data_dir>/downloads/` without touching the disk.
pub fn unique_download_path(stem: &str, ext: &str) -> PathBuf {
    unique_path_in(&downloads_dir(), stem, ext)
}

fn create_spill_file(path: &Path) -> std::io::Result<(std::fs::File, String)> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(path)?;
    Ok((file, path.to_string_lossy().into_owned()))
}

/// How many leading bytes of a spilled response stay in memory for scripts,
/// saved examples and `body_text()` (the full body is on disk).
pub const SPILL_HEAD_BYTES: usize = 1024 * 1024;

/// Read a response body from `reader`, buffering in memory until `threshold`
/// bytes are exceeded (or immediately when `content_length` is known to exceed
/// it), then spilling the remaining bytes to `dest_path`.
///
/// Returns `(body, body_file, total_size)`. When the body was spilled,
/// `body_file` holds the destination path and `body` keeps the first
/// `SPILL_HEAD_BYTES` bytes (so post-response scripts and saved examples can
/// still inspect the start of large payloads). A `threshold` of 0 disables
/// spilling entirely and `body` holds everything.
pub fn read_body_with_spill(
    reader: &mut dyn Read,
    content_length: Option<u64>,
    threshold: u64,
    dest_path: &Path,
) -> std::io::Result<(Vec<u8>, Option<String>, usize)> {
    let mut buf: Vec<u8> = Vec::new();
    let mut file: Option<(std::fs::File, String)> = None;
    let mut total: usize = 0;
    let known_large = threshold > 0 && content_length.map(|cl| cl > threshold).unwrap_or(false);
    if known_large {
        file = Some(create_spill_file(dest_path)?);
    }
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        total += n;
        if let Some((f, _)) = file.as_mut() {
            f.write_all(&chunk[..n])?;
            if buf.len() < SPILL_HEAD_BYTES {
                let take = (SPILL_HEAD_BYTES - buf.len()).min(n);
                buf.extend_from_slice(&chunk[..take]);
            }
        } else {
            buf.extend_from_slice(&chunk[..n]);
            if threshold > 0 && total as u64 > threshold {
                let (mut f, path) = create_spill_file(dest_path)?;
                f.write_all(&buf)?;
                if buf.len() > SPILL_HEAD_BYTES {
                    buf.truncate(SPILL_HEAD_BYTES);
                }
                file = Some((f, path));
            }
        }
    }
    if let Some((mut f, path)) = file {
        f.flush()?;
        return Ok((buf, Some(path), total));
    }
    Ok((buf, None, total))
}

/// Pick a sensible file extension from magic bytes, falling back to content type.
pub fn download_extension(content_type: Option<&str>, bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "gif"
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp"
    } else if bytes.starts_with(b"%PDF-") {
        "pdf"
    } else if bytes.starts_with(b"PK\x03\x04") {
        "zip"
    } else if bytes.starts_with(&[0x1F, 0x8B]) {
        "gz"
    } else if bytes.starts_with(b"ID3") || bytes.starts_with(&[0xFF, 0xFB]) {
        "mp3"
    } else if bytes.starts_with(b"OggS") {
        "ogg"
    } else if bytes.starts_with(b"fLaC") {
        "flac"
    } else if bytes.starts_with(b"BZh") {
        "bz2"
    } else if bytes.starts_with(b"wOFF") || bytes.starts_with(b"wOF2") {
        "woff"
    } else if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        "ico"
    } else if bytes.starts_with(b"BM") && bytes.len() > 14 {
        "bmp"
    } else if let Some(ct) = content_type {
        let mime = ct
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match mime.as_str() {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            "image/svg+xml" => "svg",
            "image/bmp" => "bmp",
            "application/pdf" => "pdf",
            "application/zip" => "zip",
            "application/gzip" => "gz",
            "application/wasm" => "wasm",
            "application/json" => "json",
            "audio/mpeg" => "mp3",
            "audio/ogg" => "ogg",
            "video/mp4" => "mp4",
            "video/webm" => "webm",
            "text/plain" => "txt",
            "text/html" => "html",
            _ => "bin",
        }
    } else {
        "bin"
    }
}

/// Write `bytes` to a unique file in `dir` and return its path.
pub fn save_bytes_to_dir(
    dir: &Path,
    bytes: &[u8],
    content_type: Option<&str>,
) -> std::io::Result<PathBuf> {
    let ext = download_extension(content_type, bytes);
    let path = unique_path_in(dir, "response", ext);
    std::fs::create_dir_all(dir)?;
    std::fs::write(&path, bytes)?;
    Ok(path)
}

/// Write `bytes` to a unique file under `<data_dir>/downloads/` and return its path.
pub fn save_bytes_to_downloads(
    bytes: &[u8],
    content_type: Option<&str>,
) -> std::io::Result<PathBuf> {
    save_bytes_to_dir(&downloads_dir(), bytes, content_type)
}

/// Save a response's body bytes to `<data_dir>/downloads/` (copies the spilled
/// file when the body was already streamed to disk). Returns the new path.
pub fn save_response_to_downloads(resp: &HttpResponse) -> std::io::Result<PathBuf> {
    if let Some(existing) = &resp.body_file {
        let src = PathBuf::from(existing);
        let ext = src
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_else(|| "bin".into());
        let dest = unique_download_path("response", &ext);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&src, &dest)?;
        return Ok(dest);
    }
    save_bytes_to_downloads(&resp.body, resp.content_type.as_deref())
}

// A tiny helper kept for legacy imports in tests / codegen.
#[allow(dead_code)]
pub fn build_client_unchecked(settings: &Settings) -> Option<reqwest::blocking::Client> {
    client_for(settings).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_size_formats() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(2048), "2.0 KB");
        assert_eq!(human_size(3 * 1024 * 1024), "3.00 MB");
    }

    #[test]
    fn prepare_substitutes_path_vars_and_query() {
        let mut spec = RequestSpec {
            method: Method::GET,
            url: "https://api.test/users/:userId/posts/:slug?x=1".into(),
            params: vec![
                Kv::new("q", "a b"),
                Kv {
                    enabled: false,
                    key: "skip".into(),
                    value: "1".into(),
                },
            ],
            headers: vec![Kv::new("X-Test", "{{tok}}")],
            auth: Auth::None,
            ..Default::default()
        };
        spec.path_vars = vec![Kv::new("userId", "{{uid}}"), Kv::new("slug", "hello world")];
        let mut bag = VarBag::default();
        bag.environment.insert("uid".into(), "42".into());
        bag.environment.insert("tok".into(), "abc".into());
        let p = prepare(&spec, &Auth::None, &bag, None, &Settings::default()).unwrap();
        assert_eq!(
            p.url,
            "https://api.test/users/42/posts/hello%20world?x=1&q=a+b"
        );
        assert_eq!(p.header("X-Test"), Some("abc"));
        assert_eq!(p.header("Cookie"), None);
    }

    #[test]
    fn prepare_graphql_and_form_and_cookie() {
        let spec = RequestSpec {
            method: Method::POST,
            url: "https://api.test/graphql".into(),
            body: Body::Graphql {
                query: "query { me { id } }".into(),
                variables: "{\"a\": 1}".into(),
            },
            auth: Auth::None,
            ..Default::default()
        };
        let p = prepare(
            &spec,
            &Auth::None,
            &VarBag::default(),
            Some("sid=1"),
            &Settings::default(),
        )
        .unwrap();
        assert_eq!(p.header("Content-Type"), Some("application/json"));
        assert_eq!(p.header("Cookie"), Some("sid=1"));
        let PreparedBody::Bytes(b) = &p.body else {
            panic!("bytes expected")
        };
        let v: serde_json::Value = serde_json::from_slice(b).unwrap();
        assert_eq!(v["query"], "query { me { id } }");
        assert_eq!(v["variables"]["a"], 1);

        let bad = RequestSpec {
            method: Method::POST,
            url: "https://api.test/g".into(),
            body: Body::Graphql {
                query: "q".into(),
                variables: "{not json".into(),
            },
            auth: Auth::None,
            ..Default::default()
        };
        assert!(prepare(
            &bad,
            &Auth::None,
            &VarBag::default(),
            None,
            &Settings::default()
        )
        .unwrap_err()
        .contains("GraphQL variables"));
    }

    #[test]
    fn prepare_urlencoded_and_formdata_and_file() {
        let spec = RequestSpec {
            method: Method::POST,
            url: "https://api.test/form".into(),
            body: Body::UrlEncoded {
                rows: vec![Kv::new("a b", "c&d"), Kv::new("e", "f")],
            },
            auth: Auth::None,
            ..Default::default()
        };
        let p = prepare(
            &spec,
            &Auth::None,
            &VarBag::default(),
            None,
            &Settings::default(),
        )
        .unwrap();
        assert_eq!(
            p.header("Content-Type"),
            Some("application/x-www-form-urlencoded")
        );
        let PreparedBody::Bytes(b) = &p.body else {
            panic!()
        };
        assert_eq!(String::from_utf8_lossy(b), "a%20b=c%26d&e=f");

        let dir = std::env::temp_dir().join(format!("apiforge-form-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("hello.txt");
        std::fs::write(&file, b"hello file").unwrap();
        let spec = RequestSpec {
            method: Method::POST,
            url: "https://api.test/upload".into(),
            body: Body::FormData {
                rows: vec![
                    FormPart::new_text("field", "value"),
                    FormPart {
                        enabled: true,
                        key: "upload".into(),
                        value: file.to_string_lossy().into(),
                        file: true,
                        content_type: "text/plain".into(),
                    },
                ],
            },
            auth: Auth::None,
            ..Default::default()
        };
        let p = prepare(
            &spec,
            &Auth::None,
            &VarBag::default(),
            None,
            &Settings::default(),
        )
        .unwrap();
        let PreparedBody::Multipart(parts) = &p.body else {
            panic!("multipart expected")
        };
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].text.as_deref(), Some("value"));
        assert_eq!(parts[1].file.as_ref().unwrap().0, "hello.txt");
        assert_eq!(parts[1].file.as_ref().unwrap().1, b"hello file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lenient_prepare_never_fails() {
        let spec = RequestSpec {
            url: String::new(),
            ..Default::default()
        };
        let p = prepare_lenient(
            &spec,
            &Auth::None,
            &VarBag::default(),
            None,
            &Settings::default(),
        );
        assert_eq!(p.method, "GET");
    }

    #[test]
    fn prepare_signs_edgegrid_at_send_time() {
        let spec = RequestSpec {
            method: Method::POST,
            url: "https://akab-test.luna.akamaiapis.net/papi/v1/groups".into(),
            params: vec![Kv::new("contractId", "ctr_1")],
            body: Body::Raw {
                lang: RawLang::Json,
                text: "{\"groupName\":\"demo\"}".into(),
            },
            ..Default::default()
        };
        let auth = Auth::EdgeGrid {
            client_token: "akab-client-token".into(),
            client_secret: "client-secret".into(),
            access_token: "akab-access-token".into(),
        };
        let p = prepare(&spec, &auth, &VarBag::default(), None, &Settings::default()).unwrap();
        let h = p.header("Authorization").expect("Authorization header");
        assert!(
            h.starts_with(
                "EG1-HMAC-SHA256 client_token=akab-client-token;access_token=akab-access-token;timestamp="
            ),
            "{h}"
        );
        assert!(h.contains(";nonce="), "{h}");
        assert!(h.contains(";signature="), "{h}");
        // Signature is deterministic for the same final URL/method/body only when
        // timestamp+nonce match; recompute with the exact header values and verify.
        let ts = h
            .split("timestamp=")
            .nth(1)
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let nonce = h.split("nonce=").nth(1).unwrap().split(';').next().unwrap();
        let cfg = crate::auth::EdgeGridConfig {
            client_token: "akab-client-token".into(),
            client_secret: "client-secret".into(),
            access_token: "akab-access-token".into(),
        };
        let mut recompute_headers = p.headers.clone();
        recompute_headers.push(("Host".into(), "akab-test.luna.akamaiapis.net".into()));
        let expected = crate::auth::edgegrid_authorization_with(
            &cfg,
            "POST",
            &p.url,
            &recompute_headers,
            b"{\"groupName\":\"demo\"}",
            &["content-type".to_string(), "host".to_string()],
            ts,
            nonce,
        )
        .unwrap();
        assert_eq!(h, expected);
        // Final URL (params merged) is bound into the signature.
        assert!(p.url.contains("contractId=ctr_1"), "{}", p.url);

        // Missing credentials surface as a prepare error.
        let bad = Auth::EdgeGrid {
            client_token: String::new(),
            client_secret: "s".into(),
            access_token: "a".into(),
        };
        assert!(prepare(&spec, &bad, &VarBag::default(), None, &Settings::default()).is_err());
    }

    #[test]
    fn prepare_signs_asap_bearer_jwt() {
        let pem_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/asap_test_key.pem");
        let pem = std::fs::read_to_string(pem_path).unwrap();
        let spec = RequestSpec {
            method: Method::GET,
            url: "https://api.atlassian.com/rest/api/3/issue?expand=names".into(),
            ..Default::default()
        };
        let auth = Auth::Asap {
            issuer: "my-service".into(),
            key_id: "my-service/key-1".into(),
            subject: String::new(),
            audience: "jira".into(),
            private_key_pem: pem,
        };
        let p = prepare(&spec, &auth, &VarBag::default(), None, &Settings::default()).unwrap();
        let h = p.header("Authorization").expect("Authorization header");
        let token = h.strip_prefix("Bearer ").expect("Bearer prefix");
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(
            parts[0],
            "eyJhbGciOiJSUzI1NiIsImtpZCI6Im15LXNlcnZpY2Uva2V5LTEiLCJ0eXAiOiJKV1QifQ"
        );
        // Claims include qsh bound to the final URL and standard ASAP claims.
        let claims = crate::auth::jwt_decode_payload(token).unwrap();
        assert!(claims.contains("\"iss\": \"my-service\""), "{claims}");
        assert!(claims.contains("\"sub\": \"my-service\""), "{claims}");
        assert!(claims.contains("\"aud\": \"jira\""), "{claims}");
        assert!(claims.contains("\"qsh\""), "{claims}");
        assert!(claims.contains("\"jti\""), "{claims}");
        assert!(claims.contains("\"exp\""), "{claims}");
    }
}

#[cfg(test)]
mod mtls_tests {
    use super::*;
    use crate::model::Settings;

    fn fixtures() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
    }

    #[test]
    fn build_client_with_client_cert_key_and_ca() {
        let dir = fixtures();
        let s = Settings {
            client_cert_path: dir.join("client.crt").to_string_lossy().into(),
            client_key_path: dir.join("client.key").to_string_lossy().into(),
            ca_cert_path: dir.join("client.crt").to_string_lossy().into(),
            ..Settings::default()
        };
        let client = build_client(&s, 5);
        assert!(client.is_ok(), "{:?}", client.err());
    }

    #[test]
    fn mtls_errors_are_reported() {
        let s = Settings {
            client_cert_path: "/nonexistent/cert.pem".into(),
            client_key_path: "/nonexistent/key.pem".into(),
            ..Settings::default()
        };
        let err = build_client(&s, 5).unwrap_err();
        assert!(err.contains("client certificate"), "{err}");

        let s = Settings {
            client_cert_path: "only-cert".into(),
            ..Settings::default()
        };
        let err = build_client(&s, 5).unwrap_err();
        assert!(
            err.contains("both a client certificate and a client key"),
            "{err}"
        );

        let s = Settings {
            ca_cert_path: "/nonexistent/ca.pem".into(),
            ..Settings::default()
        };
        let err = build_client(&s, 5).unwrap_err();
        assert!(err.contains("CA certificate"), "{err}");

        let dir = std::env::temp_dir().join(format!("apiforge-mtls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("bad.pem");
        std::fs::write(&bad, b"garbage not pem").unwrap();
        let s = Settings {
            ca_cert_path: bad.to_string_lossy().into(),
            ..Settings::default()
        };
        assert!(build_client(&s, 5).is_err());
        let s = Settings {
            client_cert_path: bad.to_string_lossy().into(),
            client_key_path: bad.to_string_lossy().into(),
            ..Settings::default()
        };
        assert!(build_client(&s, 5).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_mtls_defaults_and_serde_backcompat() {
        let s = Settings::default();
        assert!(s.client_cert_path.is_empty());
        assert!(s.client_key_path.is_empty());
        assert!(s.ca_cert_path.is_empty());
        let legacy = r#"{"timeout_secs":10,"follow_redirects":true,"insecure_tls":false,"history_limit":50,"max_display_bytes":1000}"#;
        let parsed: Settings = serde_json::from_str(legacy).unwrap();
        assert!(parsed.client_cert_path.is_empty());
        assert!(parsed.ca_cert_path.is_empty());
    }
}

// ---------------------------------------------------------------------------
// Binary response detection / sniffing
// ---------------------------------------------------------------------------

impl HttpResponse {
    /// True when the response should be shown in the binary viewer (image, audio,
    /// video, PDF, archives, fonts, octet-stream, or non-UTF-8 payloads).
    pub fn is_binary(&self) -> bool {
        if let Some(ct) = &self.content_type {
            let ct = ct.to_ascii_lowercase();
            let trimmed = ct.split(';').next().unwrap_or("").trim();
            if trimmed.starts_with("image/")
                || trimmed.starts_with("audio/")
                || trimmed.starts_with("video/")
                || trimmed.starts_with("font/")
                || matches!(
                    trimmed,
                    "application/octet-stream"
                        | "application/pdf"
                        | "application/zip"
                        | "application/gzip"
                        | "application/x-protobuf"
                        | "application/protobuf"
                        | "application/wasm"
                        | "application/x-bzip2"
                        | "application/x-xz"
                )
            {
                return true;
            }
            let texty = trimmed.starts_with("text/")
                || trimmed.ends_with("json")
                || trimmed.ends_with("+json")
                || trimmed.ends_with("xml")
                || trimmed.ends_with("+xml")
                || trimmed.contains("javascript")
                || trimmed.contains("graphql")
                || trimmed == "application/x-www-form-urlencoded"
                || trimmed == "application/x-ndjson";
            if texty {
                return !self.body.is_empty() && std::str::from_utf8(&self.body).is_err();
            }
        }
        !self.body.is_empty() && std::str::from_utf8(&self.body).is_err()
    }
}

/// Human-readable description of a binary payload from magic bytes (falling back
/// to the content type).
pub fn sniff_binary(content_type: Option<&str>, bytes: &[u8]) -> String {
    let magic = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("PNG image")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("JPEG image")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("GIF image")
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("WebP image")
    } else if bytes.starts_with(b"%PDF-") {
        Some("PDF document")
    } else if bytes.starts_with(b"PK\x03\x04") {
        Some("ZIP archive")
    } else if bytes.starts_with(&[0x1F, 0x8B]) {
        Some("gzip archive")
    } else if bytes.starts_with(b"ID3") || bytes.starts_with(&[0xFF, 0xFB]) {
        Some("MP3 audio")
    } else if bytes.starts_with(b"OggS") {
        Some("Ogg media")
    } else if bytes.starts_with(b"fLaC") {
        Some("FLAC audio")
    } else if bytes.starts_with(b"BZh") {
        Some("bzip2 archive")
    } else if bytes.starts_with(b"wOFF") || bytes.starts_with(b"wOF2") {
        Some("WOFF font")
    } else if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        Some("ICO icon")
    } else if bytes.starts_with(b"BM") && bytes.len() > 14 {
        Some("BMP image")
    } else {
        None
    };
    match magic {
        Some(m) => m.to_string(),
        None => match content_type {
            Some(ct) if !ct.trim().is_empty() => {
                format!("binary · {}", ct.split(';').next().unwrap_or(ct).trim())
            }
            Some(_) => "binary data".to_string(),
            None => "binary data".to_string(),
        },
    }
}

#[cfg(test)]
mod binary_tests {
    use super::*;

    fn resp(ct: Option<&str>, body: &[u8]) -> HttpResponse {
        HttpResponse {
            status: 200,
            status_text: "OK".into(),
            headers: vec![],
            body: body.to_vec(),
            duration_ms: 1,
            size: body.len(),
            final_url: "http://localhost/".into(),
            content_type: ct.map(|s| s.to_string()),
            body_file: None,
        }
    }

    #[test]
    fn binary_detection_rules() {
        assert!(resp(Some("image/png"), b"\x89PNG\r\n\x1a\nrest").is_binary());
        assert!(resp(Some("application/octet-stream"), &[0, 1, 2, 255]).is_binary());
        assert!(resp(Some("application/pdf"), b"%PDF-1.7").is_binary());
        assert!(resp(Some("audio/mpeg"), &[0xFF, 0xFB, 0x90]).is_binary());
        assert!(!resp(Some("application/json"), b"{\"a\":1}").is_binary());
        assert!(!resp(Some("text/html; charset=utf-8"), b"<h1>hi</h1>").is_binary());
        assert!(resp(Some("text/plain"), &[0xFF, 0xFE, 0x00, 0x01]).is_binary());
        assert!(!resp(Some("application/x-custom"), b"plain ascii").is_binary());
        assert!(!resp(None, b"hello").is_binary());
        assert!(resp(None, &[0x80, 0xFF]).is_binary());
    }

    #[test]
    fn magic_sniffing() {
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        assert_eq!(sniff_binary(Some("image/png"), png), "PNG image");
        assert_eq!(sniff_binary(None, &[0xFF, 0xD8, 0xFF, 0xE0]), "JPEG image");
        assert_eq!(sniff_binary(None, b"GIF89a..."), "GIF image");
        assert_eq!(sniff_binary(None, b"%PDF-1.7"), "PDF document");
        assert_eq!(sniff_binary(None, b"PK\x03\x04rest"), "ZIP archive");
        assert_eq!(sniff_binary(None, &[0x1F, 0x8B, 0x08, 0]), "gzip archive");
        assert_eq!(sniff_binary(None, b"ID3\x04"), "MP3 audio");
        assert_eq!(sniff_binary(None, b"OggS"), "Ogg media");
        assert_eq!(
            sniff_binary(None, b"RIFF\x00\x00\x00\x00WEBPVP8 "),
            "WebP image"
        );
        assert_eq!(
            sniff_binary(Some("application/octet-stream"), b"hello"),
            "binary · application/octet-stream"
        );
        assert_eq!(sniff_binary(None, b"hello"), "binary data");
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;
    use crate::model::Settings;

    fn temp_dest(tag: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("apiforge-stream-{}-{}", tag, new_id("t")))
            .join("response.bin")
    }

    #[test]
    fn spill_helper_known_content_length_streams_immediately() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        let dest = temp_dest("known");
        let mut cur = std::io::Cursor::new(data.clone());
        let (body, file, size) =
            read_body_with_spill(&mut cur, Some(data.len() as u64), 1024, &dest).unwrap();
        assert_eq!(body, data);
        assert_eq!(size, data.len());
        let path = file.expect("body_file set");
        assert_eq!(PathBuf::from(&path), dest);
        assert_eq!(std::fs::read(&path).unwrap(), data);
        let _ = std::fs::remove_dir_all(dest.parent().unwrap());
    }

    #[test]
    fn spill_helper_keeps_bounded_head_prefix_in_memory() {
        let total = SPILL_HEAD_BYTES + 200_000;
        let data: Vec<u8> = (0..total).map(|i| (i % 251) as u8).collect();
        let dest = temp_dest("head");
        let mut cur = std::io::Cursor::new(data.clone());
        let (body, file, size) =
            read_body_with_spill(&mut cur, Some(data.len() as u64), 1024, &dest).unwrap();
        assert_eq!(body.len(), SPILL_HEAD_BYTES);
        assert_eq!(body, data[..SPILL_HEAD_BYTES]);
        assert_eq!(size, total);
        let path = file.expect("body_file set");
        assert_eq!(std::fs::read(&path).unwrap(), data);
        let _ = std::fs::remove_dir_all(dest.parent().unwrap());
    }

    #[test]
    fn spill_helper_unknown_length_spills_mid_stream() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 199) as u8).collect();
        let dest = temp_dest("unknown");
        let mut cur = std::io::Cursor::new(data.clone());
        let (body, file, size) = read_body_with_spill(&mut cur, None, 1024, &dest).unwrap();
        assert_eq!(body, data);
        assert_eq!(size, data.len());
        let path = file.expect("body_file set");
        assert_eq!(std::fs::read(&path).unwrap(), data);
        let _ = std::fs::remove_dir_all(dest.parent().unwrap());
    }

    #[test]
    fn spill_helper_below_threshold_buffers_in_memory() {
        let data = vec![b'x'; 500];
        let dest = temp_dest("small");
        let mut cur = std::io::Cursor::new(data.clone());
        let (body, file, size) = read_body_with_spill(&mut cur, Some(500), 1024, &dest).unwrap();
        assert_eq!(body, data);
        assert!(file.is_none());
        assert_eq!(size, 500);
        assert!(!dest.exists());
    }

    #[test]
    fn spill_helper_zero_threshold_never_spills() {
        let data = vec![7u8; 5000];
        let dest = temp_dest("zero");
        let mut cur = std::io::Cursor::new(data.clone());
        let (body, file, size) =
            read_body_with_spill(&mut cur, Some(data.len() as u64), 0, &dest).unwrap();
        assert_eq!(body, data);
        assert!(file.is_none());
        assert_eq!(size, data.len());
        assert!(!dest.exists());
    }

    #[test]
    fn binary_save_helper_writes_exact_bytes() {
        let dir = std::env::temp_dir().join(format!("apiforge-dl-{}", new_id("t")));
        let png = b"\x89PNG\r\n\x1a\nbinary-payload-\x00\xff".to_vec();
        let path = save_bytes_to_dir(&dir, &png, Some("image/png")).unwrap();
        assert_eq!(path.extension().unwrap(), "png");
        assert!(path.starts_with(&dir));
        assert_eq!(std::fs::read(&path).unwrap(), png);

        let blob = vec![0u8, 1, 2, 3, 250, 251];
        let p2 = save_bytes_to_dir(&dir, &blob, Some("application/octet-stream")).unwrap();
        assert_eq!(p2.extension().unwrap(), "bin");
        assert_eq!(std::fs::read(&p2).unwrap(), blob);
        assert_ne!(p2, path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_stream_threshold_default_and_serde_backcompat() {
        let s = Settings::default();
        assert_eq!(s.stream_threshold_bytes, 10 * 1024 * 1024);
        let legacy = r#"{"timeout_secs":10,"follow_redirects":true,"insecure_tls":false,"history_limit":50,"max_display_bytes":1000}"#;
        let parsed: Settings = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.stream_threshold_bytes, 10 * 1024 * 1024);
        let zero: Settings =
            serde_json::from_str(r#"{"timeout_secs":1,"follow_redirects":true,"insecure_tls":false,"history_limit":1,"stream_threshold_bytes":0}"#).unwrap();
        assert_eq!(zero.stream_threshold_bytes, 0);
    }
}
