//! Data model v3, persistence, migration from v1, variable scopes and helpers.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub type Id = String;

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn new_id(prefix: &str) -> Id {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{nanos:x}_{n:x}")
}

// ---------------------------------------------------------------------------
// Method
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum Method {
    #[default]
    GET,
    POST,
    PUT,
    PATCH,
    DELETE,
    HEAD,
    OPTIONS,
}

impl Method {
    pub const ALL: [Method; 7] = [
        Method::GET,
        Method::POST,
        Method::PUT,
        Method::PATCH,
        Method::DELETE,
        Method::HEAD,
        Method::OPTIONS,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Method::GET => "GET",
            Method::POST => "POST",
            Method::PUT => "PUT",
            Method::PATCH => "PATCH",
            Method::DELETE => "DELETE",
            Method::HEAD => "HEAD",
            Method::OPTIONS => "OPTIONS",
        }
    }

    /// Parse an HTTP method name (case-insensitive); None for unknown verbs.
    pub fn parse(s: &str) -> Option<Method> {
        Method::ALL
            .iter()
            .copied()
            .find(|m| m.as_str().eq_ignore_ascii_case(s.trim()))
    }
}

impl std::fmt::Display for Method {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// Key/value rows
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Kv {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
}

fn default_true() -> bool {
    true
}

impl Kv {
    pub fn new(key: &str, value: &str) -> Self {
        Kv {
            enabled: true,
            key: key.to_string(),
            value: value.to_string(),
        }
    }
    pub fn blank() -> Self {
        Kv {
            enabled: false,
            key: String::new(),
            value: String::new(),
        }
    }
}

pub fn active_kv(rows: &[Kv]) -> Vec<(&str, &str)> {
    rows.iter()
        .filter(|r| r.enabled && !r.key.trim().is_empty())
        .map(|r| (r.key.trim(), r.value.as_str()))
        .collect()
}

// ---------------------------------------------------------------------------
// Auth
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum ApiKeyLocation {
    #[default]
    Header,
    Query,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum OAuthGrant {
    #[default]
    ClientCredentials,
    Password,
    AuthorizationCode,
}

impl OAuthGrant {
    pub const ALL: [OAuthGrant; 3] = [
        OAuthGrant::ClientCredentials,
        OAuthGrant::Password,
        OAuthGrant::AuthorizationCode,
    ];
    pub fn as_str(&self) -> &'static str {
        match self {
            OAuthGrant::ClientCredentials => "Client Credentials",
            OAuthGrant::Password => "Password Credentials",
            OAuthGrant::AuthorizationCode => "Authorization Code",
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
#[derive(Default)]
pub enum Auth {
    None,
    #[default]
    Inherit,
    Bearer {
        #[serde(default)]
        token: String,
    },
    Basic {
        #[serde(default)]
        username: String,
        #[serde(default)]
        password: String,
    },
    ApiKey {
        #[serde(default)]
        key: String,
        #[serde(default)]
        value: String,
        #[serde(default)]
        location: ApiKeyLocation,
    },
    OAuth2 {
        #[serde(default)]
        grant: OAuthGrant,
        #[serde(default)]
        token_url: String,
        #[serde(default)]
        auth_url: String,
        #[serde(default)]
        client_id: String,
        #[serde(default)]
        client_secret: String,
        #[serde(default)]
        scope: String,
        #[serde(default)]
        username: String,
        #[serde(default)]
        password: String,
        #[serde(default)]
        token: String,
        #[serde(default)]
        header_prefix: String,
        #[serde(default)]
        redirect_uri: String,
        #[serde(default)]
        refresh_token: String,
        /// Unix seconds when the access token expires (0 = unknown).
        #[serde(default)]
        expires_at: u64,
        /// Refresh automatically shortly before `expires_at` using `refresh_token`.
        #[serde(default = "default_true")]
        auto_refresh: bool,
    },
    OAuth1 {
        #[serde(default)]
        consumer_key: String,
        #[serde(default)]
        consumer_secret: String,
        #[serde(default)]
        token: String,
        #[serde(default)]
        token_secret: String,
        /// "HMAC-SHA1" (default), "RSA-SHA1" or "PLAINTEXT".
        #[serde(default)]
        signature_method: String,
        #[serde(default)]
        realm: String,
        /// PEM private key (PKCS#8 or PKCS#1 RSA) used for RSA-SHA1 signing.
        #[serde(default)]
        rsa_private_key_pem: String,
    },
    AwsSigV4 {
        #[serde(default)]
        access_key: String,
        #[serde(default)]
        secret_key: String,
        #[serde(default)]
        session_token: String,
        #[serde(default)]
        region: String,
        #[serde(default)]
        service: String,
    },
    Digest {
        #[serde(default)]
        username: String,
        #[serde(default)]
        password: String,
    },
    Jwt {
        #[serde(default)]
        token: String,
        #[serde(default = "default_bearer_prefix")]
        prefix: String,
    },
    Hawk {
        #[serde(default)]
        auth_id: String,
        #[serde(default)]
        auth_key: String,
        #[serde(default)]
        ext: String,
        #[serde(default)]
        include_hash: bool,
    },
    Ntlm {
        #[serde(default)]
        username: String,
        #[serde(default)]
        password: String,
        #[serde(default)]
        domain: String,
    },
    /// Akamai EdgeGrid v1 (EG1-HMAC-SHA256) request signing.
    #[serde(rename = "edgegrid")]
    EdgeGrid {
        #[serde(default)]
        client_token: String,
        #[serde(default)]
        client_secret: String,
        #[serde(default)]
        access_token: String,
    },
    /// Atlassian Service-to-Service Authentication Protocol (ASAP) RS256 JWT.
    #[serde(rename = "asap")]
    Asap {
        #[serde(default)]
        issuer: String,
        #[serde(default)]
        key_id: String,
        #[serde(default)]
        subject: String,
        #[serde(default)]
        audience: String,
        #[serde(default)]
        private_key_pem: String,
    },
}

pub fn default_bearer_prefix() -> String {
    "Bearer".to_string()
}

impl Auth {
    pub fn type_key(&self) -> &'static str {
        match self {
            Auth::None => "none",
            Auth::Inherit => "inherit",
            Auth::Bearer { .. } => "bearer",
            Auth::Basic { .. } => "basic",
            Auth::ApiKey { .. } => "apikey",
            Auth::OAuth2 { .. } => "oauth2",
            Auth::AwsSigV4 { .. } => "awsv4",
            Auth::Digest { .. } => "digest",
            Auth::Jwt { .. } => "jwt",
            Auth::Hawk { .. } => "hawk",
            Auth::Ntlm { .. } => "ntlm",
            Auth::OAuth1 { .. } => "oauth1",
            Auth::EdgeGrid { .. } => "edgegrid",
            Auth::Asap { .. } => "asap",
        }
    }

    pub fn type_label(&self) -> &'static str {
        match self {
            Auth::None => "No auth",
            Auth::Inherit => "Inherit auth from parent",
            Auth::Bearer { .. } => "Bearer token",
            Auth::Basic { .. } => "Basic auth",
            Auth::ApiKey { .. } => "API key",
            Auth::OAuth2 { .. } => "OAuth 2.0",
            Auth::AwsSigV4 { .. } => "AWS Signature v4",
            Auth::Digest { .. } => "Digest auth",
            Auth::Jwt { .. } => "JWT bearer",
            Auth::Hawk { .. } => "Hawk auth",
            Auth::Ntlm { .. } => "NTLM auth",
            Auth::OAuth1 { .. } => "OAuth 1.0 auth",
            Auth::EdgeGrid { .. } => "Akamai EdgeGrid",
            Auth::Asap { .. } => "Atlassian ASAP",
        }
    }

    pub fn from_type_key(key: &str) -> Auth {
        match key {
            "inherit" => Auth::Inherit,
            "jwt" => Auth::Jwt {
                token: String::new(),
                prefix: "Bearer".into(),
            },
            "hawk" => Auth::Hawk {
                auth_id: String::new(),
                auth_key: String::new(),
                ext: String::new(),
                include_hash: false,
            },
            "ntlm" => Auth::Ntlm {
                username: String::new(),
                password: String::new(),
                domain: String::new(),
            },
            "oauth1" => Auth::OAuth1 {
                consumer_key: String::new(),
                consumer_secret: String::new(),
                token: String::new(),
                token_secret: String::new(),
                signature_method: "HMAC-SHA1".into(),
                realm: String::new(),
                rsa_private_key_pem: String::new(),
            },
            "edgegrid" => Auth::EdgeGrid {
                client_token: String::new(),
                client_secret: String::new(),
                access_token: String::new(),
            },
            "asap" => Auth::Asap {
                issuer: String::new(),
                key_id: String::new(),
                subject: String::new(),
                audience: String::new(),
                private_key_pem: String::new(),
            },
            "none" => Auth::None,
            "bearer" => Auth::Bearer {
                token: String::new(),
            },
            "basic" => Auth::Basic {
                username: String::new(),
                password: String::new(),
            },
            "apikey" => Auth::ApiKey {
                key: String::new(),
                value: String::new(),
                location: ApiKeyLocation::Header,
            },
            "oauth2" => Auth::OAuth2 {
                grant: OAuthGrant::ClientCredentials,
                token_url: String::new(),
                auth_url: String::new(),
                client_id: String::new(),
                client_secret: String::new(),
                scope: String::new(),
                username: String::new(),
                password: String::new(),
                token: String::new(),
                header_prefix: "Bearer".into(),
                redirect_uri: String::new(),
                refresh_token: String::new(),
                expires_at: 0,
                auto_refresh: true,
            },
            "awsv4" => Auth::AwsSigV4 {
                access_key: String::new(),
                secret_key: String::new(),
                session_token: String::new(),
                region: "us-east-1".into(),
                service: String::new(),
            },
            "digest" => Auth::Digest {
                username: String::new(),
                password: String::new(),
            },
            _ => Auth::Inherit,
        }
    }

    pub fn is_configured(&self) -> bool {
        !matches!(self, Auth::None | Auth::Inherit)
    }
}

// ---------------------------------------------------------------------------
// Body
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum RawLang {
    #[default]
    Text,
    Json,
    Xml,
    Html,
    JavaScript,
}

impl RawLang {
    pub const ALL: [RawLang; 5] = [
        RawLang::Json,
        RawLang::Text,
        RawLang::Xml,
        RawLang::Html,
        RawLang::JavaScript,
    ];
    pub fn as_str(&self) -> &'static str {
        match self {
            RawLang::Text => "Text",
            RawLang::Json => "JSON",
            RawLang::Xml => "XML",
            RawLang::Html => "HTML",
            RawLang::JavaScript => "JavaScript",
        }
    }
    pub fn content_type(&self) -> &'static str {
        match self {
            RawLang::Text => "text/plain",
            RawLang::Json => "application/json",
            RawLang::Xml => "application/xml",
            RawLang::Html => "text/html",
            RawLang::JavaScript => "application/javascript",
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct FormPart {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
    /// When true, `value` is a path to a file sent as a file part.
    #[serde(default)]
    pub file: bool,
    #[serde(default)]
    pub content_type: String,
}

impl FormPart {
    pub fn new_text(key: &str, value: &str) -> Self {
        FormPart {
            enabled: true,
            key: key.into(),
            value: value.into(),
            file: false,
            content_type: String::new(),
        }
    }
    pub fn blank() -> Self {
        FormPart {
            enabled: true,
            key: String::new(),
            value: String::new(),
            file: false,
            content_type: String::new(),
        }
    }
}

/// Request body. Serialized with an internal `mode` tag.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Body {
    #[default]
    None,
    Raw {
        #[serde(default)]
        lang: RawLang,
        #[serde(default)]
        text: String,
    },
    UrlEncoded {
        #[serde(default)]
        rows: Vec<Kv>,
    },
    FormData {
        #[serde(default)]
        rows: Vec<FormPart>,
    },
    File {
        #[serde(default)]
        path: String,
    },
    Graphql {
        #[serde(default)]
        query: String,
        #[serde(default)]
        variables: String,
    },
}

impl Body {
    pub fn mode_key(&self) -> &'static str {
        match self {
            Body::None => "none",
            Body::Raw { .. } => "raw",
            Body::UrlEncoded { .. } => "urlencoded",
            Body::FormData { .. } => "formdata",
            Body::File { .. } => "file",
            Body::Graphql { .. } => "graphql",
        }
    }

    pub fn mode_label(&self) -> &'static str {
        match self {
            Body::None => "none",
            Body::Raw { .. } => "raw",
            Body::UrlEncoded { .. } => "x-www-form-urlencoded",
            Body::FormData { .. } => "form-data",
            Body::File { .. } => "binary file",
            Body::Graphql { .. } => "GraphQL",
        }
    }

    /// Approximate body text for snippets/previews (no variable resolution).
    pub fn preview_text(&self) -> String {
        match self {
            Body::None => String::new(),
            Body::Raw { text, .. } => text.clone(),
            Body::UrlEncoded { rows } => rows
                .iter()
                .filter(|r| r.enabled && !r.key.trim().is_empty())
                .map(|r| format!("{}={}", url_encode(r.key.trim()), url_encode(&r.value)))
                .collect::<Vec<_>>()
                .join("&"),
            Body::FormData { rows } => rows
                .iter()
                .filter(|r| r.enabled && !r.key.trim().is_empty())
                .map(|r| {
                    if r.file {
                        format!("{}: @{}", r.key.trim(), r.value.trim())
                    } else {
                        format!("{}: {}", r.key.trim(), r.value)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Body::File { path } => format!("<file: {path}>"),
            Body::Graphql { query, variables } => {
                if variables.trim().is_empty() {
                    query.clone()
                } else {
                    format!("{query}\n\n// variables\n{variables}")
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Scripts, examples, request spec
// ---------------------------------------------------------------------------

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
pub struct Scripts {
    #[serde(default)]
    pub pre_request: String,
    #[serde(default)]
    pub post_response: String,
}

impl Scripts {
    pub fn is_empty(&self) -> bool {
        self.pre_request.trim().is_empty() && self.post_response.trim().is_empty()
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct ExampleResponse {
    #[serde(default)]
    pub status: u16,
    #[serde(default)]
    pub status_text: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub size: usize,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Example {
    pub id: Id,
    #[serde(default)]
    pub name: String,
    pub request: RequestSpec,
    pub response: ExampleResponse,
}

impl Example {
    pub fn new(name: &str, request: RequestSpec, response: ExampleResponse) -> Self {
        Example {
            id: new_id("ex"),
            name: name.to_string(),
            request,
            response,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct RequestSpec {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub method: Method,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub params: Vec<Kv>,
    #[serde(default)]
    pub path_vars: Vec<Kv>,
    #[serde(default)]
    pub headers: Vec<Kv>,
    #[serde(default)]
    pub body: Body,
    #[serde(default)]
    pub auth: Auth,
    #[serde(default)]
    pub scripts: Scripts,
}

impl Default for RequestSpec {
    fn default() -> Self {
        RequestSpec {
            name: String::new(),
            description: String::new(),
            method: Method::GET,
            url: String::new(),
            params: vec![Kv::blank()],
            path_vars: Vec::new(),
            headers: vec![Kv::blank()],
            body: Body::None,
            auth: Auth::Inherit,
            scripts: Scripts::default(),
        }
    }
}

impl RequestSpec {
    pub fn blank() -> Self {
        RequestSpec::default()
    }

    pub fn display_name(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.trim().to_string();
        }
        let url = self.url.trim();
        if url.is_empty() {
            return "Untitled request".to_string();
        }
        let without_scheme = url.split("://").nth(1).unwrap_or(url);
        let trimmed = without_scheme.trim_end_matches('/');
        if trimmed.chars().count() > 42 {
            let mut s: String = trimmed.chars().take(42).collect();
            s.push('…');
            s
        } else {
            trimmed.to_string()
        }
    }

    /// URL with scheme defaulted so requests like "localhost:3000/api" work.
    pub fn normalized_url(&self, resolved: &str) -> String {
        let u = resolved.trim();
        if u.is_empty() {
            return String::new();
        }
        if u.contains("://") || u.starts_with("http:") || u.starts_with("https:") {
            u.to_string()
        } else {
            format!("http://{u}")
        }
    }

    /// Names of `:var` segments in the URL path (Postman-style path variables).
    pub fn path_var_names(&self) -> Vec<String> {
        let url = self.url.trim();
        let path_part = if let Some((_, rest)) = url.split_once("://") {
            match rest.split_once('/') {
                Some((_, p)) => p,
                None => "",
            }
        } else {
            match url.split_once('/') {
                Some((first, p))
                    if !first.contains('{') && !first.contains(':') || first.contains("{{") =>
                {
                    p
                }
                _ => "",
            }
        };
        let path_only = path_part.split('?').next().unwrap_or("");
        let mut out = Vec::new();
        for seg in path_only.split('/') {
            if let Some(name) = seg.strip_prefix(':') {
                if !name.is_empty() && !name.contains('{') && !out.iter().any(|n| n == name) {
                    out.push(name.to_string());
                }
            }
        }
        out
    }

    /// Ensure `path_vars` has a row for each `:name` in the URL (keeps existing values).
    pub fn sync_path_vars(&mut self) {
        let names = self.path_var_names();
        let old = std::mem::take(&mut self.path_vars);
        let mut rows = Vec::new();
        for name in &names {
            if let Some(found) = old.iter().find(|r| r.key.trim() == name) {
                rows.push(found.clone());
            } else {
                rows.push(Kv::new(name, ""));
            }
        }
        self.path_vars = rows;
    }
}

// ---------------------------------------------------------------------------
// Collections tree
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct SavedRequest {
    pub id: Id,
    #[serde(flatten)]
    pub spec: RequestSpec,
    #[serde(default)]
    pub examples: Vec<Example>,
    /// Pinned requests sort to the top of their collection tree.
    #[serde(default)]
    pub pinned: bool,
}

impl SavedRequest {
    pub fn new(spec: RequestSpec) -> Self {
        SavedRequest {
            id: new_id("req"),
            spec,
            examples: Vec::new(),
            pinned: false,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Folder {
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub auth: Auth,
    #[serde(default)]
    pub scripts: Scripts,
    #[serde(default)]
    pub variables: Vec<Kv>,
    #[serde(default)]
    pub items: Vec<Node>,
}

impl Folder {
    pub fn new(name: &str) -> Self {
        Folder {
            id: new_id("fld"),
            name: name.to_string(),
            description: String::new(),
            auth: Auth::None,
            scripts: Scripts::default(),
            variables: Vec::new(),
            items: Vec::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Node {
    Folder(Folder),
    Request(SavedRequest),
}

impl Node {
    pub fn id(&self) -> &str {
        match self {
            Node::Folder(f) => &f.id,
            Node::Request(r) => &r.id,
        }
    }
    pub fn name(&self) -> &str {
        match self {
            Node::Folder(f) => &f.name,
            Node::Request(r) => &r.spec.name,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Collection {
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub auth: Auth,
    #[serde(default)]
    pub scripts: Scripts,
    #[serde(default)]
    pub variables: Vec<Kv>,
    #[serde(default)]
    pub items: Vec<Node>,
    /// Optional OpenAPI/Swagger document (JSON or YAML) for contract validation
    /// and spec-driven mocks.
    #[serde(default)]
    pub openapi_spec: String,
}

impl Collection {
    pub fn new(name: &str) -> Self {
        Collection {
            id: new_id("col"),
            name: name.to_string(),
            description: String::new(),
            auth: Auth::None,
            scripts: Scripts::default(),
            variables: Vec::new(),
            items: Vec::new(),
            openapi_spec: String::new(),
        }
    }

    pub fn all_requests(&self) -> Vec<&SavedRequest> {
        fn walk<'a>(items: &'a [Node], out: &mut Vec<&'a SavedRequest>) {
            for n in items {
                match n {
                    Node::Request(r) => out.push(r),
                    Node::Folder(f) => walk(&f.items, out),
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.items, &mut out);
        out
    }

    pub fn find_request(&self, id: &str) -> Option<&SavedRequest> {
        fn walk<'a>(items: &'a [Node], id: &str) -> Option<&'a SavedRequest> {
            for n in items {
                match n {
                    Node::Request(r) if r.id == id => return Some(r),
                    Node::Request(_) => {}
                    Node::Folder(f) => {
                        if let Some(hit) = walk(&f.items, id) {
                            return Some(hit);
                        }
                    }
                }
            }
            None
        }
        walk(&self.items, id)
    }

    pub fn find_request_mut(&mut self, id: &str) -> Option<&mut SavedRequest> {
        fn walk<'a>(items: &'a mut [Node], id: &str) -> Option<&'a mut SavedRequest> {
            for n in items {
                match n {
                    Node::Request(r) if r.id == id => return Some(r),
                    Node::Request(_) => {}
                    Node::Folder(f) => {
                        if let Some(hit) = walk(&mut f.items, id) {
                            return Some(hit);
                        }
                    }
                }
            }
            None
        }
        walk(&mut self.items, id)
    }

    /// Remove a node (request or folder) anywhere in the tree.
    pub fn remove_node(&mut self, id: &str) -> bool {
        fn walk(items: &mut Vec<Node>, id: &str) -> bool {
            if let Some(pos) = items.iter().position(|n| n.id() == id) {
                items.remove(pos);
                return true;
            }
            for n in items.iter_mut() {
                if let Node::Folder(f) = n {
                    if walk(&mut f.items, id) {
                        return true;
                    }
                }
            }
            false
        }
        walk(&mut self.items, id)
    }

    pub fn find_folder_mut(&mut self, id: &str) -> Option<&mut Folder> {
        fn walk<'a>(items: &'a mut [Node], id: &str) -> Option<&'a mut Folder> {
            for n in items {
                if let Node::Folder(f) = n {
                    if f.id == id {
                        return Some(f);
                    }
                    if let Some(hit) = walk(&mut f.items, id) {
                        return Some(hit);
                    }
                }
            }
            None
        }
        walk(&mut self.items, id)
    }

    pub fn find_folder(&self, id: &str) -> Option<&Folder> {
        fn walk<'a>(items: &'a [Node], id: &str) -> Option<&'a Folder> {
            for n in items {
                if let Node::Folder(f) = n {
                    if f.id == id {
                        return Some(f);
                    }
                    if let Some(hit) = walk(&f.items, id) {
                        return Some(hit);
                    }
                }
            }
            None
        }
        walk(&self.items, id)
    }

    /// Build the effective (inherited) auth + scripts for a request id.
    pub fn effective_for(&self, request_id: &str) -> Option<Effective> {
        fn resolve_auth(a: &Auth, inherited: &Auth) -> Auth {
            match a {
                Auth::Inherit => inherited.clone(),
                other => other.clone(),
            }
        }
        fn walk(
            items: &[Node],
            request_id: &str,
            inherited_auth: &Auth,
            pre: &mut Vec<String>,
            post: &mut Vec<String>,
        ) -> Option<(Auth, Vec<String>, Vec<String>)> {
            for n in items {
                match n {
                    Node::Request(r) if r.id == request_id => {
                        let auth = resolve_auth(&r.spec.auth, inherited_auth);
                        if !r.spec.scripts.pre_request.trim().is_empty() {
                            pre.push(r.spec.scripts.pre_request.clone());
                        }
                        if !r.spec.scripts.post_response.trim().is_empty() {
                            post.push(r.spec.scripts.post_response.clone());
                        }
                        return Some((auth, pre.clone(), post.clone()));
                    }
                    Node::Request(_) => {}
                    Node::Folder(f) => {
                        let fa = resolve_auth(&f.auth, inherited_auth);
                        let pre_len = pre.len();
                        let post_len = post.len();
                        if !f.scripts.pre_request.trim().is_empty() {
                            pre.push(f.scripts.pre_request.clone());
                        }
                        if !f.scripts.post_response.trim().is_empty() {
                            post.push(f.scripts.post_response.clone());
                        }
                        if let Some(hit) = walk(&f.items, request_id, &fa, pre, post) {
                            return Some(hit);
                        }
                        pre.truncate(pre_len);
                        post.truncate(post_len);
                    }
                }
            }
            None
        }
        let col_auth = resolve_auth(&self.auth, &Auth::None);
        let mut pre = Vec::new();
        let mut post = Vec::new();
        if !self.scripts.pre_request.trim().is_empty() {
            pre.push(self.scripts.pre_request.clone());
        }
        if !self.scripts.post_response.trim().is_empty() {
            post.push(self.scripts.post_response.clone());
        }
        let (auth, pre, post) = walk(&self.items, request_id, &col_auth, &mut pre, &mut post)?;
        Some(Effective {
            auth,
            pre_scripts: pre,
            post_scripts: post,
        })
    }

    /// Inherited auth + ancestor scripts (collection + folder levels) for a request,
    /// excluding the request's own script. Used for edited-but-unsaved specs in the UI.
    pub fn inherited_for(&self, request_id: &str) -> Option<(Auth, Vec<String>, Vec<String>)> {
        fn resolve(a: &Auth, inherited: &Auth) -> Auth {
            match a {
                Auth::Inherit => inherited.clone(),
                other => other.clone(),
            }
        }
        fn walk(
            items: &[Node],
            id: &str,
            inherited: &Auth,
            pre: &mut Vec<String>,
            post: &mut Vec<String>,
        ) -> Option<(Auth, Vec<String>, Vec<String>)> {
            for n in items {
                match n {
                    Node::Request(r) if r.id == id => {
                        return Some((inherited.clone(), pre.clone(), post.clone()))
                    }
                    Node::Request(_) => {}
                    Node::Folder(f) => {
                        let fa = resolve(&f.auth, inherited);
                        let pre_len = pre.len();
                        let post_len = post.len();
                        if !f.scripts.pre_request.trim().is_empty() {
                            pre.push(f.scripts.pre_request.clone());
                        }
                        if !f.scripts.post_response.trim().is_empty() {
                            post.push(f.scripts.post_response.clone());
                        }
                        if let Some(hit) = walk(&f.items, id, &fa, pre, post) {
                            return Some(hit);
                        }
                        pre.truncate(pre_len);
                        post.truncate(post_len);
                    }
                }
            }
            None
        }
        let col_auth = resolve(&self.auth, &Auth::None);
        let mut pre = Vec::new();
        let mut post = Vec::new();
        if !self.scripts.pre_request.trim().is_empty() {
            pre.push(self.scripts.pre_request.clone());
        }
        if !self.scripts.post_response.trim().is_empty() {
            post.push(self.scripts.post_response.clone());
        }
        walk(&self.items, request_id, &col_auth, &mut pre, &mut post)
    }

    /// Folder id containing `id` at any depth (None for root-level items or missing ids).
    pub fn parent_folder_of(&self, id: &str) -> Option<String> {
        fn walk(items: &[Node], id: &str) -> Option<String> {
            for n in items {
                match n {
                    Node::Folder(f) => {
                        if f.items.iter().any(|c| c.id() == id) {
                            return Some(f.id.clone());
                        }
                        if let Some(found) = walk(&f.items, id) {
                            return Some(found);
                        }
                    }
                    Node::Request(_) => {}
                }
            }
            None
        }
        walk(&self.items, id)
    }

    /// Update a saved request in place (anywhere in the tree) or add a new one to
    /// `folder_id` (root when None). Returns the request id.
    pub fn upsert_request(
        &mut self,
        request_id: Option<&str>,
        spec: RequestSpec,
        folder_id: Option<&str>,
    ) -> Option<Id> {
        if let Some(id) = request_id {
            if let Some(existing) = self.find_request_mut(id) {
                let examples = std::mem::take(&mut existing.examples);
                existing.spec = spec;
                existing.examples = examples;
                return Some(id.to_string());
            }
        }
        let saved = SavedRequest::new(spec);
        let id = saved.id.clone();
        match folder_id.and_then(|fid| self.find_folder_mut(fid)) {
            Some(folder) => folder.items.push(Node::Request(saved)),
            None => self.items.push(Node::Request(saved)),
        }
        Some(id)
    }

    /// Collect all requests under a folder (or the whole collection when `folder_id` is None).
    pub fn collect_requests_in(&self, folder_id: Option<&str>) -> Vec<SavedRequest> {
        fn walk(items: &[Node], out: &mut Vec<SavedRequest>) {
            for n in items {
                match n {
                    Node::Request(r) => out.push(r.clone()),
                    Node::Folder(f) => walk(&f.items, out),
                }
            }
        }
        let items: &[Node] = match folder_id {
            None => &self.items,
            Some(fid) => match self.find_folder(fid) {
                Some(f) => &f.items,
                None => return Vec::new(),
            },
        };
        let mut out = Vec::new();
        walk(items, &mut out);
        out
    }

    /// Folder + collection variables visible inside a folder (for resolution).
    pub fn collection_vars(&self) -> BTreeMap<String, String> {
        self.variables
            .iter()
            .filter(|v| v.enabled && !v.key.trim().is_empty())
            .map(|v| (v.key.trim().to_string(), v.value.clone()))
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct Effective {
    pub auth: Auth,
    pub pre_scripts: Vec<String>,
    pub post_scripts: Vec<String>,
}

// ---------------------------------------------------------------------------
// Environments, cookies, history, monitors
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Environment {
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub vars: Vec<Kv>,
}

impl Environment {
    pub fn new(name: &str) -> Self {
        Environment {
            id: new_id("env"),
            name: name.to_string(),
            vars: Vec::new(),
        }
    }
    pub fn pairs(&self) -> Vec<(String, String)> {
        self.vars
            .iter()
            .filter(|v| v.enabled && !v.key.trim().is_empty())
            .map(|v| (v.key.trim().to_string(), v.value.clone()))
            .collect()
    }
    pub fn map(&self) -> BTreeMap<String, String> {
        self.pairs().into_iter().collect()
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub domain: String,
    #[serde(default = "default_slash")]
    pub path: String,
    #[serde(default)]
    pub secure: bool,
    #[serde(default)]
    pub http_only: bool,
    #[serde(default)]
    pub expires: Option<i64>,
}

fn default_slash() -> String {
    "/".to_string()
}

impl Cookie {
    pub fn is_expired(&self, now_ms: i64) -> bool {
        matches!(self.expires, Some(exp) if exp * 1000 < now_ms)
    }
    pub fn domain_matches(&self, host: &str) -> bool {
        let d = self.domain.trim_start_matches('.').to_ascii_lowercase();
        let h = host.to_ascii_lowercase();
        if d.is_empty() {
            return true;
        }
        h == d || h.ends_with(&format!(".{d}"))
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct HistoryItem {
    pub id: Id,
    pub at: i64,
    #[serde(flatten)]
    pub spec: RequestSpec,
    #[serde(default)]
    pub status: Option<u16>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub size: Option<usize>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
pub struct MonitorRun {
    pub at: i64,
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub errors: usize,
    pub duration_ms: u64,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Monitor {
    pub id: Id,
    pub name: String,
    pub collection_id: String,
    #[serde(default)]
    pub folder_id: Option<String>,
    #[serde(default)]
    pub interval_secs: u64,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub runs: Vec<MonitorRun>,
    /// Optional webhook URL POSTed with a JSON summary when a run fails.
    #[serde(default)]
    pub webhook_url: String,
    /// Send a desktop notification on failures.
    #[serde(default = "default_true")]
    pub notify_desktop: bool,
}

impl Monitor {
    pub fn new(
        name: &str,
        collection_id: &str,
        folder_id: Option<String>,
        interval_secs: u64,
    ) -> Self {
        Monitor {
            id: new_id("mon"),
            name: name.to_string(),
            collection_id: collection_id.to_string(),
            folder_id,
            interval_secs,
            enabled: false,
            runs: Vec::new(),
            webhook_url: String::new(),
            notify_desktop: true,
        }
    }
}

/// User-tweakable appearance (presets + custom accent/background + density).
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct ThemeSettings {
    /// "ember" (default), "midnight", "forest", "rose", "light".
    #[serde(default = "default_theme_preset")]
    pub preset: String,
    /// Custom accent colour `#RRGGBB` (empty = preset accent).
    #[serde(default)]
    pub accent: String,
    /// Custom base background `#RRGGBB` (empty = preset background).
    #[serde(default)]
    pub background: String,
    /// UI font scale (0.75–1.6).
    #[serde(default = "default_one_f32")]
    pub font_scale: f32,
    /// Compact spacing/density.
    #[serde(default)]
    pub compact: bool,
}

fn default_theme_preset() -> String {
    "ember".into()
}

fn default_one_f32() -> f32 {
    1.0
}

impl Default for ThemeSettings {
    fn default() -> Self {
        ThemeSettings {
            preset: default_theme_preset(),
            accent: String::new(),
            background: String::new(),
            font_scale: 1.0,
            compact: false,
        }
    }
}

/// Customisable keyboard shortcuts (egui accelerator syntax, e.g. "ctrl+shift+k").
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct ShortcutSettings {
    #[serde(default = "sc_ctrl_enter")]
    pub send: String,
    #[serde(default = "sc_ctrl_s")]
    pub save: String,
    #[serde(default = "sc_ctrl_n")]
    pub new_tab: String,
    #[serde(default = "sc_ctrl_w")]
    pub close_tab: String,
    #[serde(default = "sc_ctrl_k")]
    pub command_palette: String,
    #[serde(default = "sc_ctrl_shift_f")]
    pub global_search: String,
    #[serde(default = "sc_ctrl_shift_p")]
    pub pin_tab: String,
    #[serde(default = "sc_ctrl_comma")]
    pub settings: String,
    #[serde(default = "sc_ctrl_shift_t")]
    pub reopen_tab: String,
    #[serde(default = "sc_ctrl_p")]
    pub quick_open: String,
}

fn sc_ctrl_enter() -> String {
    "ctrl+enter".into()
}
fn sc_ctrl_s() -> String {
    "ctrl+s".into()
}
fn sc_ctrl_n() -> String {
    "ctrl+n".into()
}
fn sc_ctrl_w() -> String {
    "ctrl+w".into()
}
fn sc_ctrl_k() -> String {
    "ctrl+k".into()
}
fn sc_ctrl_shift_f() -> String {
    "ctrl+shift+f".into()
}
fn sc_ctrl_shift_p() -> String {
    "ctrl+shift+p".into()
}
fn sc_ctrl_comma() -> String {
    "ctrl+,".into()
}
fn sc_ctrl_shift_t() -> String {
    "ctrl+shift+t".into()
}
fn sc_ctrl_p() -> String {
    "ctrl+p".into()
}

impl Default for ShortcutSettings {
    fn default() -> Self {
        ShortcutSettings {
            send: sc_ctrl_enter(),
            save: sc_ctrl_s(),
            new_tab: sc_ctrl_n(),
            close_tab: sc_ctrl_w(),
            command_palette: sc_ctrl_k(),
            global_search: sc_ctrl_shift_f(),
            pin_tab: sc_ctrl_shift_p(),
            settings: sc_ctrl_comma(),
            reopen_tab: sc_ctrl_shift_t(),
            quick_open: sc_ctrl_p(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Settings {
    pub timeout_secs: u64,
    pub follow_redirects: bool,
    pub insecure_tls: bool,
    pub history_limit: usize,
    #[serde(default)]
    pub proxy: String,
    #[serde(default)]
    pub max_display_bytes: usize,
    /// Path to a PEM client certificate for mTLS.
    #[serde(default)]
    pub client_cert_path: String,
    /// Path to the PEM private key matching `client_cert_path`.
    #[serde(default)]
    pub client_key_path: String,
    /// Path to an extra PEM CA bundle trusted by the HTTP client.
    #[serde(default)]
    pub ca_cert_path: String,
    /// Responses larger than this many bytes are streamed to disk instead of
    /// being buffered in memory. 0 disables streaming (never stream).
    #[serde(default = "default_stream_threshold_bytes")]
    pub stream_threshold_bytes: u64,
    /// Send `https://` requests over HTTP/3 (QUIC) instead of HTTP/1.1.
    #[serde(default)]
    pub http3: bool,
    /// Force HTTP/2 (prior knowledge for http://, ALPN h2 for https://).
    #[serde(default)]
    pub http2_prior_knowledge: bool,
    /// Auto-lock the secret vault after this many seconds (0 = never).
    #[serde(default)]
    pub vault_auto_lock_secs: u64,
    /// Enabled plugin names (JS files under `<data dir>/plugins/`).
    #[serde(default)]
    pub plugins: Vec<String>,
    /// Appearance: presets + custom accent/background/density.
    #[serde(default)]
    pub theme: ThemeSettings,
    /// Customisable keyboard shortcuts.
    #[serde(default)]
    pub shortcuts: ShortcutSettings,
    /// Keep history entries for this many days (0 = keep by count only).
    #[serde(default)]
    pub keep_history_days: u32,
    /// Show the resolved absolute URL as a tooltip over the URL field.
    #[serde(default = "default_true")]
    pub show_url_tooltip: bool,
    /// Number of times the HTTP client retries 502/503/504 and connection errors.
    #[serde(default)]
    pub retry_count: u32,
    /// Delay between retries, in milliseconds.
    #[serde(default = "default_retry_delay")]
    pub retry_delay_ms: u64,
}

pub const DEFAULT_STREAM_THRESHOLD_BYTES: u64 = 10 * 1024 * 1024;

pub fn default_stream_threshold_bytes() -> u64 {
    DEFAULT_STREAM_THRESHOLD_BYTES
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            timeout_secs: 30,
            follow_redirects: true,
            insecure_tls: false,
            history_limit: 100,
            proxy: String::new(),
            max_display_bytes: 2_000_000,
            client_cert_path: String::new(),
            client_key_path: String::new(),
            ca_cert_path: String::new(),
            stream_threshold_bytes: DEFAULT_STREAM_THRESHOLD_BYTES,
            http3: false,
            http2_prior_knowledge: false,
            vault_auto_lock_secs: 0,
            plugins: Vec::new(),
            theme: ThemeSettings::default(),
            shortcuts: ShortcutSettings::default(),
            keep_history_days: 0,
            show_url_tooltip: true,
            retry_count: 0,
            retry_delay_ms: 500,
        }
    }
}

fn default_retry_delay() -> u64 {
    500
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
pub struct Store {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub collections: Vec<Collection>,
    #[serde(default)]
    pub environments: Vec<Environment>,
    #[serde(default)]
    pub globals: Vec<Kv>,
    #[serde(default)]
    pub active_env: Option<String>,
    #[serde(default)]
    pub history: Vec<HistoryItem>,
    #[serde(default)]
    pub cookies: Vec<Cookie>,
    #[serde(default)]
    pub monitors: Vec<Monitor>,
    #[serde(default)]
    pub settings: Settings,
    /// Saved golden (contract) responses keyed by request id (or `tab:<id>`).
    #[serde(default)]
    pub goldens: BTreeMap<String, GoldenResponse>,
    /// Unlocked vault secrets (never serialised to disk or exports).
    #[serde(skip)]
    pub vault: BTreeMap<String, String>,
    /// Multi-step request flows (chaining / extraction / conditions / retries).
    #[serde(default)]
    pub flows: Vec<crate::flow::Flow>,
}

/// Golden contract snapshot saved for a request.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct GoldenResponse {
    pub status: u16,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub saved_at: u64,
    #[serde(default)]
    pub content_type: Option<String>,
}

pub const STORE_VERSION: u32 = 3;

pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("APIFORGE_HOME") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".apiforge")
}

pub fn store_path() -> PathBuf {
    data_dir().join("store.json")
}

// ---------------------------------------------------------------------------
// Migration from v1
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct V1Store {
    #[serde(default)]
    collections: Vec<V1Collection>,
    #[serde(default)]
    environments: Vec<Environment>,
    #[serde(default)]
    active_env: Option<String>,
    #[serde(default)]
    history: Vec<V1History>,
    #[serde(default)]
    settings: Settings,
}

#[derive(Deserialize)]
struct V1Collection {
    id: Id,
    name: String,
    #[serde(default)]
    requests: Vec<V1Request>,
}

#[derive(Deserialize)]
struct V1Request {
    id: Id,
    #[serde(flatten)]
    spec: V1Spec,
}

#[derive(Deserialize, Clone)]
struct V1Spec {
    #[serde(default)]
    name: String,
    #[serde(default)]
    method: Method,
    #[serde(default)]
    url: String,
    #[serde(default)]
    params: Vec<Kv>,
    #[serde(default)]
    headers: Vec<Kv>,
    #[serde(default = "default_v1_body")]
    body_mode: String,
    #[serde(default)]
    body: String,
    #[serde(default = "default_v1_auth")]
    auth_mode: String,
    #[serde(default)]
    auth_token: String,
    #[serde(default)]
    auth_user: String,
    #[serde(default)]
    auth_pass: String,
}

fn default_v1_body() -> String {
    "None".into()
}
fn default_v1_auth() -> String {
    "None".into()
}

#[derive(Deserialize)]
struct V1History {
    id: Id,
    at: i64,
    #[serde(flatten)]
    spec: V1Spec,
    #[serde(default)]
    status: Option<u16>,
    #[serde(default)]
    duration_ms: Option<u64>,
    #[serde(default)]
    size: Option<usize>,
    #[serde(default)]
    error: Option<String>,
}

fn migrate_v1_spec(s: &V1Spec) -> RequestSpec {
    let body = match s.body_mode.as_str() {
        "Json" | "json" => Body::Raw {
            lang: RawLang::Json,
            text: s.body.clone(),
        },
        "Text" | "text" => Body::Raw {
            lang: RawLang::Text,
            text: s.body.clone(),
        },
        "Form" | "form" => {
            let rows: Vec<Kv> = s
                .body
                .lines()
                .flat_map(|l| l.split('&'))
                .map(|seg| seg.trim())
                .filter(|seg| !seg.is_empty())
                .map(|seg| match seg.split_once('=') {
                    Some((k, v)) => Kv::new(k.trim(), v.trim()),
                    None => Kv::new(seg, ""),
                })
                .collect();
            Body::UrlEncoded { rows }
        }
        _ => Body::None,
    };
    let auth = match s.auth_mode.as_str() {
        "Bearer" | "bearer" => Auth::Bearer {
            token: s.auth_token.clone(),
        },
        "Basic" | "basic" => Auth::Basic {
            username: s.auth_user.clone(),
            password: s.auth_pass.clone(),
        },
        _ => Auth::None,
    };
    let mut spec = RequestSpec {
        name: s.name.clone(),
        method: s.method,
        url: s.url.clone(),
        params: s.params.clone(),
        headers: s.headers.clone(),
        body,
        auth,
        ..Default::default()
    };
    if spec.params.is_empty() {
        spec.params.push(Kv::blank());
    }
    if spec.headers.is_empty() {
        spec.headers.push(Kv::blank());
    }
    spec
}

fn migrate_v1(old: V1Store) -> Store {
    let collections = old
        .collections
        .into_iter()
        .map(|c| {
            let mut col = Collection::new(&c.name);
            col.id = c.id;
            col.items = c
                .requests
                .into_iter()
                .map(|r| {
                    let spec = migrate_v1_spec(&r.spec);
                    Node::Request(SavedRequest {
                        id: r.id,
                        spec,
                        examples: Vec::new(),
                        pinned: false,
                    })
                })
                .collect();
            col
        })
        .collect();
    let history = old
        .history
        .into_iter()
        .map(|h| HistoryItem {
            id: h.id,
            at: h.at,
            spec: migrate_v1_spec(&h.spec),
            status: h.status,
            duration_ms: h.duration_ms,
            size: h.size,
            error: h.error,
        })
        .collect();
    let mut store = Store {
        version: STORE_VERSION,
        collections,
        environments: old.environments,
        globals: Vec::new(),
        active_env: old.active_env,
        history,
        cookies: Vec::new(),
        monitors: Vec::new(),
        settings: old.settings,
        goldens: BTreeMap::new(),
        vault: BTreeMap::new(),
        flows: Vec::new(),
    };
    store.normalize();
    store
}

// ---------------------------------------------------------------------------
// Store implementation
// ---------------------------------------------------------------------------

impl Store {
    pub fn load_or_seed(path: &std::path::Path) -> Store {
        match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(value) => {
                    let version = value.get("version").and_then(|v| v.as_u64()).unwrap_or(0);
                    if version >= STORE_VERSION as u64 {
                        match serde_json::from_value::<Store>(value) {
                            Ok(mut s) => {
                                s.normalize();
                                return s;
                            }
                            Err(e) => {
                                eprintln!("apiforge: store parse failed: {e}");
                                Store::backup_corrupt(path);
                                return Store::seed();
                            }
                        }
                    }
                    match serde_json::from_value::<V1Store>(value) {
                        Ok(old) => migrate_v1(old),
                        Err(e) => {
                            eprintln!("apiforge: could not migrate store: {e}");
                            Store::backup_corrupt(path);
                            Store::seed()
                        }
                    }
                }
                Err(e) => {
                    eprintln!(
                        "apiforge: could not parse {}: {e}; using fresh store",
                        path.display()
                    );
                    Store::backup_corrupt(path);
                    Store::seed()
                }
            },
            Err(_) => Store::seed(),
        }
    }

    fn backup_corrupt(path: &std::path::Path) {
        let backup = path.with_extension(format!("corrupt-{}.json", now_millis()));
        let _ = std::fs::copy(path, &backup);
    }

    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn normalize(&mut self) {
        self.version = STORE_VERSION;
        if self.settings.timeout_secs == 0 {
            self.settings.timeout_secs = 30;
        }
        if self.settings.history_limit == 0 {
            self.settings.history_limit = 100;
        }
        if self.settings.max_display_bytes == 0 {
            self.settings.max_display_bytes = 2_000_000;
        }
        if let Some(active) = self.active_env.clone() {
            if !self.environments.iter().any(|e| e.name == active) {
                self.active_env = None;
            }
        }
        self.drop_expired_cookies();
    }

    pub fn seed() -> Store {
        let mut env = Environment::new("Local");
        env.vars = vec![Kv::new("base_url", "http://localhost:8000")];

        let mut col = Collection::new("Getting started");
        col.description = "Sample requests that ship with ApiForge. Edit or delete freely.".into();

        let get = RequestSpec {
            name: "Get a post".into(),
            method: Method::GET,
            url: "https://jsonplaceholder.typicode.com/posts/1".into(),
            headers: vec![Kv::new("Accept", "application/json"), Kv::blank()],
            auth: Auth::None,
            ..Default::default()
        };

        let post = RequestSpec {
            name: "Create a post".into(),
            description: "POST a JSON body".into(),
            method: Method::POST,
            url: "https://jsonplaceholder.typicode.com/posts".into(),
            body: Body::Raw {
                lang: RawLang::Json,
                text: "{\n  \"title\": \"ApiForge\",\n  \"body\": \"Sent from a native Rust client\",\n  \"userId\": 1\n}"
                    .into(),
            },
            auth: Auth::None,
            ..Default::default()
        };

        let gql = RequestSpec {
            name: "GraphQL example".into(),
            method: Method::POST,
            url: "https://countries.trevorblades.com/graphql".into(),
            body: Body::Graphql {
                query: "query {\n  country(code: \"IN\") {\n    name\n    capital\n    currency\n  }\n}"
                    .into(),
                variables: "{}".into(),
            },
            auth: Auth::None,
            ..Default::default()
        };

        let health = RequestSpec {
            name: "Health check (env vars)".into(),
            description: "Uses {{base_url}} from the Local environment".into(),
            method: Method::GET,
            url: "{{base_url}}/health".into(),
            headers: vec![Kv::new("Accept", "application/json"), Kv::blank()],
            auth: Auth::None,
            ..Default::default()
        };

        let mut folder = Folder::new("Examples");
        folder.items.push(Node::Request(SavedRequest::new(gql)));
        folder.items.push(Node::Request(SavedRequest::new(health)));
        col.items.push(Node::Request(SavedRequest::new(get)));
        col.items.push(Node::Request(SavedRequest::new(post)));
        col.items.push(Node::Folder(folder));

        Store {
            version: STORE_VERSION,
            collections: vec![col],
            environments: vec![env],
            globals: vec![],
            active_env: Some("Local".into()),
            history: Vec::new(),
            cookies: Vec::new(),
            monitors: Vec::new(),
            settings: Settings::default(),
            goldens: BTreeMap::new(),
            vault: BTreeMap::new(),
            flows: Vec::new(),
        }
    }

    pub fn find_collection_mut(&mut self, id: &str) -> Option<&mut Collection> {
        self.collections.iter_mut().find(|c| c.id == id)
    }

    pub fn find_collection(&self, id: &str) -> Option<&Collection> {
        self.collections.iter().find(|c| c.id == id)
    }

    pub fn find_request(&self, collection_id: &str, request_id: &str) -> Option<&SavedRequest> {
        self.find_collection(collection_id)?
            .find_request(request_id)
    }

    pub fn find_request_mut(
        &mut self,
        collection_id: &str,
        request_id: &str,
    ) -> Option<&mut SavedRequest> {
        self.find_collection_mut(collection_id)?
            .find_request_mut(request_id)
    }

    /// Insert a request into a collection (root or a folder). Returns the new id.
    pub fn add_request(
        &mut self,
        collection_id: &str,
        folder_id: Option<&str>,
        spec: RequestSpec,
    ) -> Option<Id> {
        let col = self.find_collection_mut(collection_id)?;
        let saved = SavedRequest::new(spec);
        let id = saved.id.clone();
        match folder_id {
            Some(fid) => {
                let f = col.find_folder_mut(fid)?;
                f.items.push(Node::Request(saved));
            }
            None => col.items.push(Node::Request(saved)),
        }
        Some(id)
    }

    pub fn push_history(&mut self, item: HistoryItem) {
        self.history.insert(0, item);
        let mut limit = self.settings.history_limit.max(1);
        if self.settings.keep_history_days > 0 {
            let cutoff =
                crate::model::now_millis() - self.settings.keep_history_days as i64 * 86_400_000;
            self.history.retain(|h| h.at >= cutoff);
        }
        if self.settings.history_limit == 0 {
            limit = self.history.len();
        }
        self.history.truncate(limit);
    }

    /// Disk space used by this store's data directory (store, vault, downloads).
    pub fn data_dir_usage(&self) -> (u64, usize) {
        fn walk(dir: &std::path::Path, bytes: &mut u64, files: &mut usize) {
            let Ok(rd) = std::fs::read_dir(dir) else {
                return;
            };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, bytes, files);
                } else if let Ok(m) = e.metadata() {
                    *bytes += m.len();
                    *files += 1;
                }
            }
        }
        let mut bytes = 0;
        let mut files = 0;
        walk(&crate::model::data_dir(), &mut bytes, &mut files);
        (bytes, files)
    }

    /// Remove response files saved under `<data dir>/downloads/`.
    pub fn clear_downloads(&self) -> std::io::Result<usize> {
        let dir = crate::model::data_dir().join("downloads");
        let mut removed = 0;
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_file() && std::fs::remove_file(&p).is_ok() {
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }

    pub fn active_vars(&self) -> Vec<(String, String)> {
        self.environments
            .iter()
            .find(|e| Some(&e.name) == self.active_env.as_ref())
            .map(|e| e.pairs())
            .unwrap_or_default()
    }

    /// Variable bag for editing/previews: env + collection + globals.
    pub fn var_bag_for(&self, collection_id: Option<&str>) -> VarBag {
        let mut bag = VarBag::default();
        if let Some(e) = self
            .environments
            .iter()
            .find(|e| Some(&e.name) == self.active_env.as_ref())
        {
            bag.environment = e.map();
        }
        if let Some(cid) = collection_id {
            if let Some(c) = self.find_collection(cid) {
                bag.collection = c.collection_vars();
            }
        }
        bag.globals = self
            .globals
            .iter()
            .filter(|v| v.enabled && !v.key.trim().is_empty())
            .map(|v| (v.key.trim().to_string(), v.value.clone()))
            .collect();
        bag.vault = self.vault.clone();
        bag.env_name = self.active_env.clone();
        bag
    }

    // ---- cookies ---------------------------------------------------------

    pub fn drop_expired_cookies(&mut self) {
        let now = now_millis();
        self.cookies.retain(|c| !c.is_expired(now));
    }

    /// Update the cookie jar from response Set-Cookie headers. Returns the number stored.
    pub fn store_response_cookies(&mut self, url: &str, set_cookies: &[(String, String)]) -> usize {
        let n = store_cookies_from_headers(&mut self.cookies, url, set_cookies);
        self.drop_expired_cookies();
        n
    }

    /// Build the `Cookie` header value for a target URL from stored cookies.
    pub fn cookie_header_for(&self, url: &str) -> Option<String> {
        cookie_header_from(&self.cookies, url)
    }
}

/// Update a cookie list from response headers (Set-Cookie). Returns the number stored.
pub fn store_cookies_from_headers(
    cookies: &mut Vec<Cookie>,
    url: &str,
    headers: &[(String, String)],
) -> usize {
    let host = reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .unwrap_or_default();
    let now = now_millis();
    let mut stored = 0;
    for (name, value) in headers {
        if !name.eq_ignore_ascii_case("set-cookie") {
            continue;
        }
        let mut parts = value.split(';');
        let Some((k, v)) = parts.next().and_then(|p| p.split_once('=')) else {
            continue;
        };
        let k = k.trim();
        if k.is_empty() {
            continue;
        }
        let mut cookie = Cookie {
            name: k.to_string(),
            value: v.trim().to_string(),
            domain: host.clone(),
            path: "/".into(),
            secure: false,
            http_only: false,
            expires: None,
        };
        for attr in parts {
            let attr = attr.trim();
            let lower = attr.to_ascii_lowercase();
            if lower == "secure" {
                cookie.secure = true;
            } else if lower == "httponly" {
                cookie.http_only = true;
            } else if let Some((ak, av)) = attr.split_once('=') {
                let ak = ak.trim().to_ascii_lowercase();
                let av = av.trim();
                match ak.as_str() {
                    "domain" => cookie.domain = av.trim_start_matches('.').to_string(),
                    "path" => cookie.path = av.to_string(),
                    "max-age" => {
                        if let Ok(secs) = av.parse::<i64>() {
                            cookie.expires = Some(now / 1000 + secs);
                            if secs <= 0 {
                                cookie.expires = Some(0);
                            }
                        }
                    }
                    "expires" => {
                        if let Some(exp) = parse_http_date(av) {
                            cookie.expires = Some(exp);
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(pos) = cookies.iter().position(|c| {
            c.name == cookie.name
                && c.domain.eq_ignore_ascii_case(&cookie.domain)
                && c.path == cookie.path
        }) {
            cookies[pos] = cookie;
        } else {
            cookies.push(cookie);
        }
        stored += 1;
    }
    stored
}

/// Build the `Cookie` header value for a target URL from a cookie list.
pub fn cookie_header_from(cookies: &[Cookie], url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    let path = parsed.path();
    let secure = parsed.scheme() == "https";
    let now = now_millis();
    let pairs: Vec<String> = cookies
        .iter()
        .filter(|c| !c.is_expired(now))
        .filter(|c| c.domain_matches(host))
        .filter(|c| path.starts_with(c.path.as_str()))
        .filter(|c| !c.secure || secure)
        .map(|c| format!("{}={}", c.name, c.value))
        .collect();
    if pairs.is_empty() {
        None
    } else {
        Some(pairs.join("; "))
    }
}

/// Parse an HTTP-date like "Mon, 21 Dec 2026 06:34:03 GMT" into unix seconds (best effort).
pub fn parse_http_date(s: &str) -> Option<i64> {
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    let day: i64 = parts[1].parse().ok()?;
    let month = match parts[2].to_ascii_lowercase().as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    };
    let year: i64 = parts[3].parse().ok()?;
    let time: Vec<&str> = parts[4].split(':').collect();
    if time.len() != 3 {
        return None;
    }
    let hour: i64 = time[0].parse().ok()?;
    let min: i64 = time[1].parse().ok()?;
    let sec: i64 = time[2].parse().ok()?;
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + min * 60 + sec)
}

/// Days since 1970-01-01 from a civil date (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

// ---------------------------------------------------------------------------
// Variables
// ---------------------------------------------------------------------------

#[derive(Clone, Default, Debug)]
pub struct VarBag {
    pub local: BTreeMap<String, String>,
    pub data: BTreeMap<String, String>,
    pub environment: BTreeMap<String, String>,
    pub collection: BTreeMap<String, String>,
    pub globals: BTreeMap<String, String>,
    /// Unlocked vault secrets, referenced as `{{vault:NAME}}` (default `vault` scope).
    pub vault: BTreeMap<String, String>,
    /// Active environment name, used for environment-scoped vault keys (`env/NAME`).
    pub env_name: Option<String>,
}

impl VarBag {
    pub fn scope(&self, scope: &str) -> Option<&BTreeMap<String, String>> {
        match scope {
            "local" => Some(&self.local),
            "data" => Some(&self.data),
            "environment" => Some(&self.environment),
            "collection" => Some(&self.collection),
            "global" | "globals" => Some(&self.globals),
            "vault" => Some(&self.vault),
            _ => None,
        }
    }

    pub fn scope_mut(&mut self, scope: &str) -> Option<&mut BTreeMap<String, String>> {
        match scope {
            "local" => Some(&mut self.local),
            "data" => Some(&mut self.data),
            "environment" => Some(&mut self.environment),
            "collection" => Some(&mut self.collection),
            "global" | "globals" => Some(&mut self.globals),
            _ => None,
        }
    }

    pub fn lookup(&self, key: &str) -> Option<&str> {
        let key = key.trim();
        if let Some(name) = key.strip_prefix("vault:") {
            let name = name.trim();
            // Environment-scoped secrets (`<Env>/<NAME>`) win over global ones.
            if let Some(env) = &self.env_name {
                if let Some(v) = self.vault.get(&format!("{env}/{name}")) {
                    return Some(v.as_str());
                }
                if let Some(v) = self.vault.get(&format!(
                    "{}/{}",
                    env.to_ascii_lowercase(),
                    name.to_ascii_lowercase()
                )) {
                    return Some(v.as_str());
                }
            }
            return self.vault.get(name).map(|s| s.as_str());
        }
        self.local
            .get(key)
            .or_else(|| self.data.get(key))
            .or_else(|| self.environment.get(key))
            .or_else(|| self.collection.get(key))
            .or_else(|| self.globals.get(key))
            .map(|s| s.as_str())
    }

    pub fn resolve(&self, input: &str) -> String {
        resolve_with_str(input, |k| self.lookup(k).map(|s| s.to_string()))
    }

    pub fn set(&mut self, scope: &str, key: &str, value: &str) {
        if let Some(map) = self.scope_mut(scope) {
            map.insert(key.trim().to_string(), value.to_string());
        }
    }

    pub fn unset(&mut self, scope: &str, key: &str) {
        if let Some(map) = self.scope_mut(scope) {
            map.remove(key.trim());
        }
    }
}

pub fn resolve(input: &str, vars: &[(String, String)]) -> String {
    resolve_with_str(input, |k| {
        vars.iter()
            .find(|(name, _)| name == k)
            .map(|(_, v)| v.clone())
    })
}

/// Replace `{{name}}` placeholders using `lookup`; unknown placeholders stay literal.
/// Built-ins: {{$timestamp}}, {{$randomInt}}, {{$guid}}, {{$isoTimestamp}}.
pub fn resolve_with_str(input: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    if !input.contains("{{") {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len() + 16);
    let mut rest = input;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find("}}") {
            Some(end) => {
                let raw_key = &after[..end];
                let key = raw_key.trim();
                let replacement = match key {
                    "$timestamp" => Some((now_millis() / 1000).to_string()),
                    "$randomInt" => {
                        let nanos = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.subsec_nanos())
                            .unwrap_or(0);
                        Some(((nanos ^ (nanos >> 9)) % 1000).to_string())
                    }
                    "$guid" => Some(fake_guid()),
                    "$isoTimestamp" => Some(iso_now()),
                    _ => lookup(key),
                };
                match replacement {
                    Some(value) => out.push_str(&value),
                    None => {
                        out.push_str("{{");
                        out.push_str(raw_key);
                        out.push_str("}}");
                    }
                }
                rest = &after[end + 2..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn fake_guid() -> String {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let c = ID_COUNTER.fetch_add(1, Ordering::Relaxed) as u128;
    let x = n ^ (c.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let a = (x & 0xFFFF_FFFF) as u32;
    let b = ((x >> 32) & 0xFFFF) as u16;
    let c2 = (((x >> 48) & 0xFFFF) as u16) | 0x4000;
    let d = ((x >> 61) & 0x3) as u16 | 0x8000;
    let e = ((x >> 64) & 0xFFFF_FFFF_FFFF) as u64;
    format!("{a:08x}-{b:04x}-{c2:04x}-{d:04x}-{e:012x}")
}

fn iso_now() -> String {
    let secs = now_millis() / 1000;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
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

/// Percent-encode for application/x-www-form-urlencoded.
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_known_vars_and_keeps_unknown() {
        let vars = vec![("base_url".to_string(), "https://api.test".to_string())];
        assert_eq!(
            resolve("{{base_url}}/users/{{ user_id }}", &vars),
            "https://api.test/users/{{ user_id }}"
        );
        assert_eq!(resolve("{{ base_url }}", &vars), "https://api.test");
        assert_eq!(resolve("no vars here", &vars), "no vars here");
        assert_eq!(resolve("{{ unclosed", &vars), "{{ unclosed");
    }

    #[test]
    fn resolves_dynamic_vars() {
        let bag = VarBag::default();
        assert!(bag.resolve("{{$timestamp}}").parse::<u64>().unwrap() > 1_600_000_000);
        assert!(bag.resolve("{{$randomInt}}").parse::<u32>().unwrap() < 1000);
        let g = bag.resolve("{{$guid}}");
        assert_eq!(g.len(), 36);
        assert!(bag.resolve("{{$isoTimestamp}}").starts_with("20"));
    }

    #[test]
    fn scope_precedence() {
        let mut bag = VarBag::default();
        bag.globals.insert("a".into(), "global".into());
        bag.collection.insert("a".into(), "collection".into());
        bag.environment.insert("a".into(), "env".into());
        bag.data.insert("a".into(), "data".into());
        bag.local.insert("a".into(), "local".into());
        assert_eq!(bag.resolve("{{a}}"), "local");
        bag.local.clear();
        assert_eq!(bag.resolve("{{a}}"), "data");
        bag.data.clear();
        assert_eq!(bag.resolve("{{a}}"), "env");
        bag.environment.clear();
        assert_eq!(bag.resolve("{{a}}"), "collection");
        bag.collection.clear();
        assert_eq!(bag.resolve("{{a}}"), "global");
        bag.unset("global", "a");
        assert_eq!(bag.resolve("{{a}}"), "{{a}}");
    }

    #[test]
    fn active_kv_skips_disabled_and_blank_keys() {
        let rows = vec![
            Kv::new("A", "1"),
            Kv {
                enabled: false,
                key: "B".into(),
                value: "2".into(),
            },
            Kv {
                enabled: true,
                key: "  ".into(),
                value: "3".into(),
            },
            Kv {
                enabled: true,
                key: " C ".into(),
                value: "4".into(),
            },
        ];
        assert_eq!(active_kv(&rows), vec![("A", "1"), ("C", "4")]);
    }

    #[test]
    fn display_name_falls_back_to_url_tail() {
        let mut spec = RequestSpec {
            url: "https://jsonplaceholder.typicode.com/posts/1".into(),
            ..RequestSpec::default()
        };
        assert_eq!(spec.display_name(), "jsonplaceholder.typicode.com/posts/1");
        spec.name = "My request".into();
        assert_eq!(spec.display_name(), "My request");
        assert_eq!(RequestSpec::default().display_name(), "Untitled request");
    }

    #[test]
    fn normalized_url_adds_scheme() {
        let spec = RequestSpec::default();
        assert_eq!(
            spec.normalized_url("localhost:3000/x"),
            "http://localhost:3000/x"
        );
        assert_eq!(spec.normalized_url("https://a.test"), "https://a.test");
        assert_eq!(spec.normalized_url("  "), "");
    }

    #[test]
    fn path_variables_detected_and_synced() {
        let mut spec = RequestSpec {
            url: "https://api.test/users/:userId/posts/:postId?x=1".into(),
            ..Default::default()
        };
        assert_eq!(
            spec.path_var_names(),
            vec!["userId".to_string(), "postId".to_string()]
        );
        spec.path_vars = vec![Kv::new("userId", "42")];
        spec.sync_path_vars();
        assert_eq!(spec.path_vars.len(), 2);
        assert_eq!(spec.path_vars[0].value, "42");
        assert_eq!(spec.path_vars[1].key, "postId");
        spec.url = "https://api.test/plain".into();
        spec.sync_path_vars();
        assert!(spec.path_vars.is_empty());
    }

    #[test]
    fn tree_helpers_and_effective_auth() {
        let mut col = Collection::new("C");
        col.auth = Auth::Bearer {
            token: "coltok".into(),
        };
        col.scripts.pre_request = "// col pre".into();
        let mut f = Folder::new("F");
        f.auth = Auth::Inherit;
        f.scripts.post_response = "// f post".into();
        let req = RequestSpec {
            name: "r".into(),
            auth: Auth::Inherit,
            scripts: Scripts {
                pre_request: "// req pre".into(),
                post_response: String::new(),
            },
            ..Default::default()
        };
        f.items.push(Node::Request(SavedRequest::new(req)));
        col.items.push(Node::Folder(f));
        assert_eq!(col.collect_requests_in(None).len(), 1);
        let rid = col.collect_requests_in(None)[0].id.clone();
        let eff = col.effective_for(&rid).unwrap();
        assert_eq!(
            eff.auth,
            Auth::Bearer {
                token: "coltok".into()
            }
        );
        assert_eq!(eff.pre_scripts.len(), 2);
        assert_eq!(eff.post_scripts.len(), 1);
        assert_eq!(col.all_requests()[0].spec.name, "r");
        assert!(col.find_request(&rid).is_some());
        assert!(col.remove_node(&rid));
        assert!(col.all_requests().is_empty());
    }

    #[test]
    fn cookie_store_parses_set_cookie_and_matches() {
        let mut store = Store::seed();
        store.cookies.clear();
        let n = store.store_response_cookies(
            "https://api.example.com/v1/login",
            &[(
                "set-cookie".into(),
                "sid=abc123; Path=/; HttpOnly; Secure; Max-Age=3600".into(),
            )],
        );
        assert_eq!(n, 1);
        assert_eq!(
            store
                .cookie_header_for("https://api.example.com/v1/me")
                .as_deref(),
            Some("sid=abc123")
        );
        assert_eq!(
            store.cookie_header_for("http://api.example.com/v1/me"),
            None
        );
        assert_eq!(store.cookie_header_for("https://other.example.org/"), None);
        assert_eq!(
            store.cookie_header_for("https://sub.api.example.com/"),
            Some("sid=abc123".into())
        );
    }

    #[test]
    fn http_date_parses() {
        assert_eq!(
            parse_http_date("Mon, 21 Dec 2026 06:34:03 GMT"),
            Some(1797834843)
        );
    }

    #[test]
    fn store_roundtrip_and_history_limit() {
        let dir = std::env::temp_dir().join(format!("apiforge-test-{}", new_id("t")));
        let path = dir.join("store.json");
        let mut store = Store::seed();
        store.settings.history_limit = 3;
        for i in 0..5 {
            let mut spec = RequestSpec::blank();
            spec.url = format!("https://example.test/{i}");
            store.push_history(HistoryItem {
                id: new_id("h"),
                at: now_millis(),
                spec,
                status: Some(200),
                duration_ms: Some(5),
                size: Some(10),
                error: None,
            });
        }
        store.save(&path).unwrap();
        let loaded = Store::load_or_seed(&path);
        assert_eq!(loaded.version, STORE_VERSION);
        assert_eq!(loaded.history.len(), 3);
        assert_eq!(loaded.history[0].spec.url, "https://example.test/4");
        assert!(loaded.collections[0].all_requests().len() >= 3);
        assert_eq!(loaded.active_env.as_deref(), Some("Local"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrates_v1_store_to_v3() {
        let dir = std::env::temp_dir().join(format!("apiforge-v1-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.json");
        let v1 = r##"{
            "version": 1,
            "collections": [{"id":"col_1","name":"Old","requests":[
                {"id":"req_1","name":"Old post","method":"POST","url":"https://x.test/p",
                 "params":[{"enabled":true,"key":"","value":""}],
                 "headers":[{"enabled":true,"key":"X","value":"1"}],
                 "body_mode":"Json","body":"{\"a\":1}",
                 "auth_mode":"Bearer","auth_token":"tok","auth_user":"","auth_pass":""},
                {"id":"req_2","name":"Old form","method":"POST","url":"https://x.test/f",
                 "params":[],"headers":[],"body_mode":"Form","body":"a=1&b=two words",
                 "auth_mode":"Basic","auth_user":"u","auth_pass":"p"}
            ]}],
            "environments":[{"id":"env_1","name":"Local","vars":[{"enabled":true,"key":"k","value":"v"}]}],
            "active_env":"Local",
            "history":[{"id":"h1","at":1700000000000,"name":"Old post","method":"GET","url":"https://x.test/h",
                "params":[],"headers":[],"body_mode":"None","body":"",
                "auth_mode":"None","auth_token":"","auth_user":"","auth_pass":"",
                "status":200,"duration_ms":12,"size":5,"error":null}],
            "settings":{"timeout_secs":30,"follow_redirects":true,"insecure_tls":false,"history_limit":100}
        }"##;
        std::fs::write(&path, v1).unwrap();
        let store = Store::load_or_seed(&path);
        assert_eq!(store.version, STORE_VERSION);
        assert_eq!(store.collections.len(), 1);
        let reqs = store.collections[0].all_requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].id, "req_1");
        assert_eq!(
            reqs[0].spec.body,
            Body::Raw {
                lang: RawLang::Json,
                text: "{\"a\":1}".into()
            }
        );
        assert_eq!(
            reqs[0].spec.auth,
            Auth::Bearer {
                token: "tok".into()
            }
        );
        assert_eq!(
            reqs[1].spec.auth,
            Auth::Basic {
                username: "u".into(),
                password: "p".into()
            }
        );
        assert_eq!(
            reqs[1].spec.body,
            Body::UrlEncoded {
                rows: vec![Kv::new("a", "1"), Kv::new("b", "two words")]
            }
        );
        assert_eq!(store.history.len(), 1);
        assert_eq!(store.history[0].spec.url, "https://x.test/h");
        assert_eq!(
            store.active_vars(),
            vec![("k".to_string(), "v".to_string())]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn body_preview_text() {
        assert_eq!(
            Body::UrlEncoded {
                rows: vec![Kv::new("a b", "c&d")]
            }
            .preview_text(),
            "a%20b=c%26d"
        );
        assert_eq!(Body::None.preview_text(), "");
        assert_eq!(
            Body::File {
                path: "/tmp/x.bin".into()
            }
            .preview_text(),
            "<file: /tmp/x.bin>"
        );
    }

    #[test]
    fn auth_edgegrid_asap_keys_serde_and_defaults() {
        assert_eq!(Auth::from_type_key("edgegrid").type_key(), "edgegrid");
        assert_eq!(
            Auth::from_type_key("edgegrid").type_label(),
            "Akamai EdgeGrid"
        );
        assert_eq!(Auth::from_type_key("asap").type_key(), "asap");
        assert_eq!(Auth::from_type_key("asap").type_label(), "Atlassian ASAP");
        let eg = Auth::EdgeGrid {
            client_token: "ct".into(),
            client_secret: "cs".into(),
            access_token: "at".into(),
        };
        let json = serde_json::to_string(&eg).unwrap();
        assert!(json.contains("\"type\":\"edgegrid\""), "{json}");
        assert_eq!(serde_json::from_str::<Auth>(&json).unwrap(), eg);
        // Partial/empty objects deserialize with serde defaults.
        let eg_defaults: Auth = serde_json::from_str(r#"{"type":"edgegrid"}"#).unwrap();
        assert_eq!(eg_defaults, Auth::from_type_key("edgegrid"));

        let asap = Auth::Asap {
            issuer: "iss".into(),
            key_id: "kid".into(),
            subject: "sub".into(),
            audience: "aud".into(),
            private_key_pem: "pem".into(),
        };
        let json = serde_json::to_string(&asap).unwrap();
        assert!(json.contains("\"type\":\"asap\""), "{json}");
        assert_eq!(serde_json::from_str::<Auth>(&json).unwrap(), asap);
        let asap_defaults: Auth = serde_json::from_str(r#"{"type":"asap"}"#).unwrap();
        assert_eq!(asap_defaults, Auth::from_type_key("asap"));
        assert!(asap.is_configured());
    }

    #[test]
    fn vault_secrets_resolve_and_are_never_serialized() {
        let mut store = Store::default();
        store.vault.insert("api_key".into(), "sk-secret-123".into());
        let mut bag = store.var_bag_for(None);
        assert_eq!(
            bag.resolve("Bearer {{vault:api_key}}"),
            "Bearer sk-secret-123"
        );
        assert_eq!(bag.lookup("vault:api_key"), Some("sk-secret-123"));
        assert_eq!(bag.resolve("{{vault:missing}}"), "{{vault:missing}}");
        // A vault scope import keeps the secrets in the bag.
        bag.vault.insert("db".into(), "pw".into());
        assert_eq!(bag.resolve("{{vault:db}}"), "pw");

        let json = serde_json::to_string(&store).unwrap();
        assert!(!json.contains("sk-secret-123"), "{json}");
        assert!(!json.contains("\"vault\""), "{json}");

        // Goldens persist in the store and roundtrip.
        store.goldens.insert(
            "req_x".into(),
            GoldenResponse {
                status: 200,
                body: "{\"a\":1}".into(),
                saved_at: 5,
                content_type: Some("application/json".into()),
            },
        );
        let json2 = serde_json::to_string(&store).unwrap();
        let back: Store = serde_json::from_str(&json2).unwrap();
        assert_eq!(back.goldens.get("req_x").unwrap().body, "{\"a\":1}");
        assert!(back.vault.is_empty());
    }
}
