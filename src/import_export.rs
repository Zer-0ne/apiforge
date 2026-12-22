//! Import/export: Postman Collection v2.1, cURL commands, OpenAPI 3, environments.

use crate::codegen::{self, SnippetLang};
use crate::http;
use crate::model::*;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

// ---------------------------------------------------------------------------
// Postman Collection v2.1 — export
// ---------------------------------------------------------------------------

fn auth_to_postman(auth: &Auth) -> Value {
    match auth {
        Auth::None | Auth::Inherit => json!({ "type": "noauth" }),
        Auth::Bearer { token } => json!({
            "type": "bearer",
            "bearer": [{ "key": "token", "value": token, "type": "string" }]
        }),
        Auth::Basic { username, password } => json!({
            "type": "basic",
            "basic": [
                { "key": "username", "value": username, "type": "string" },
                { "key": "password", "value": password, "type": "string" }
            ]
        }),
        Auth::ApiKey {
            key,
            value,
            location,
        } => json!({
            "type": "apikey",
            "apikey": [
                { "key": "key", "value": key, "type": "string" },
                { "key": "value", "value": value, "type": "string" },
                { "key": "in", "value": match location { ApiKeyLocation::Header => "header", ApiKeyLocation::Query => "query" }, "type": "string" }
            ]
        }),
        Auth::OAuth2 {
            grant,
            token_url,
            auth_url,
            client_id,
            client_secret,
            scope,
            username,
            password,
            token,
            header_prefix,
            redirect_uri,
            refresh_token,
            ..
        } => json!({
            "type": "oauth2",
            "oauth2": [
                { "key": "grant_type", "value": match grant { OAuthGrant::ClientCredentials => "client_credentials", OAuthGrant::Password => "password_credentials", OAuthGrant::AuthorizationCode => "authorization_code" }, "type": "string" },
                { "key": "accessTokenUrl", "value": token_url, "type": "string" },
                { "key": "authUrl", "value": auth_url, "type": "string" },
                { "key": "clientId", "value": client_id, "type": "string" },
                { "key": "clientSecret", "value": client_secret, "type": "string" },
                { "key": "scope", "value": scope, "type": "string" },
                { "key": "username", "value": username, "type": "string" },
                { "key": "password", "value": password, "type": "string" },
                { "key": "accessToken", "value": token, "type": "string" },
                { "key": "headerPrefix", "value": header_prefix, "type": "string" },
                { "key": "redirect_uri", "value": redirect_uri, "type": "string" },
                { "key": "refreshToken", "value": refresh_token, "type": "string" }
            ]
        }),
        Auth::AwsSigV4 {
            access_key,
            secret_key,
            session_token,
            region,
            service,
        } => json!({
            "type": "awsv4",
            "awsv4": [
                { "key": "accessKey", "value": access_key, "type": "string" },
                { "key": "secretKey", "value": secret_key, "type": "string" },
                { "key": "sessionToken", "value": session_token, "type": "string" },
                { "key": "region", "value": region, "type": "string" },
                { "key": "service", "value": service, "type": "string" }
            ]
        }),
        Auth::Digest { username, password } => json!({
            "type": "digest",
            "digest": [
                { "key": "username", "value": username, "type": "string" },
                { "key": "password", "value": password, "type": "string" }
            ]
        }),
        Auth::Jwt { token, .. } => json!({
            "type": "bearer",
            "bearer": [{ "key": "token", "value": token, "type": "string" }]
        }),
        Auth::Hawk { .. } | Auth::OAuth1 { .. } => json!({ "type": "noauth" }),
        Auth::EdgeGrid { .. } | Auth::Asap { .. } => json!({ "type": "noauth" }),
        Auth::Ntlm {
            username,
            password,
            domain,
        } => json!({
            "type": "ntlm",
            "ntlm": [
                { "key": "username", "value": username, "type": "string" },
                { "key": "password", "value": password, "type": "string" },
                { "key": "domain", "value": domain, "type": "string" }
            ]
        }),
    }
}

fn scripts_to_events(s: &Scripts) -> Value {
    let mut events = Vec::new();
    if !s.pre_request.trim().is_empty() {
        events.push(json!({
            "listen": "prerequest",
            "script": { "type": "text/javascript", "exec": s.pre_request.lines().collect::<Vec<_>>() }
        }));
    }
    if !s.post_response.trim().is_empty() {
        events.push(json!({
            "listen": "test",
            "script": { "type": "text/javascript", "exec": s.post_response.lines().collect::<Vec<_>>() }
        }));
    }
    Value::Array(events)
}

fn url_to_postman(raw: &str) -> Value {
    let (host, path) = if let Some((scheme, rest)) = raw.split_once("://") {
        match rest.find('/') {
            Some(slash) => (
                format!("{scheme}://{}", &rest[..slash]),
                rest[slash + 1..].to_string(),
            ),
            None => (format!("{scheme}://{rest}"), String::new()),
        }
    } else if let Some(slash) = raw.find('/') {
        (raw[..slash].to_string(), raw[slash + 1..].to_string())
    } else {
        (raw.to_string(), String::new())
    };
    let path_only = path.split('?').next().unwrap_or("");
    let host_parts: Vec<&str> = host.split('.').collect();
    let path_parts: Vec<&str> = if path_only.is_empty() {
        vec![]
    } else {
        path_only.split('/').collect()
    };
    json!({
        "raw": raw,
        "host": host_parts,
        "path": path_parts,
    })
}

fn body_to_postman(b: &Body) -> Value {
    match b {
        Body::None => Value::Null,
        Body::Raw { lang, text } => json!({
            "mode": "raw",
            "raw": text,
            "options": { "raw": { "language": match lang {
                RawLang::Json => "json", RawLang::Text => "text", RawLang::Xml => "xml", RawLang::Html => "html", RawLang::JavaScript => "javascript" } } }
        }),
        Body::UrlEncoded { rows } => json!({
            "mode": "urlencoded",
            "urlencoded": rows.iter().filter(|r| !r.key.trim().is_empty()).map(|r| json!({"key": r.key, "value": r.value, "type": "text", "disabled": !r.enabled})).collect::<Vec<_>>()
        }),
        Body::FormData { rows } => json!({
            "mode": "formdata",
            "formdata": rows.iter().filter(|r| !r.key.trim().is_empty()).map(|r| json!({"key": r.key, "value": r.value, "type": if r.file { "file" } else { "text" }, "contentType": r.content_type, "disabled": !r.enabled})).collect::<Vec<_>>()
        }),
        Body::File { path } => json!({ "mode": "file", "file": { "src": path } }),
        Body::Graphql { query, variables } => json!({
            "mode": "graphql",
            "graphql": { "query": query, "variables": variables }
        }),
    }
}

fn request_to_postman_item(r: &SavedRequest) -> Value {
    let spec = &r.spec;
    let mut url = url_to_postman(&spec.url);
    if let Some(obj) = url.as_object_mut() {
        let q: Vec<Value> = spec
            .params
            .iter()
            .filter(|p| !p.key.trim().is_empty())
            .map(|p| json!({"key": p.key, "value": p.value, "disabled": !p.enabled}))
            .collect();
        if !q.is_empty() {
            obj.insert("query".into(), Value::Array(q));
        }
        let pv: Vec<Value> = spec
            .path_vars
            .iter()
            .filter(|p| !p.key.trim().is_empty())
            .map(|p| json!({"key": p.key, "value": p.value}))
            .collect();
        if !pv.is_empty() {
            obj.insert("variable".into(), Value::Array(pv));
        }
    }
    let mut request = json!({
        "method": spec.method.as_str(),
        "header": spec.headers.iter().filter(|h| !h.key.trim().is_empty()).map(|h| json!({
            "key": h.key, "value": h.value, "type": "text", "disabled": !h.enabled
        })).collect::<Vec<_>>(),
        "url": url,
        "description": spec.description,
    });
    if !matches!(spec.body, Body::None) {
        request["body"] = body_to_postman(&spec.body);
    }
    if !matches!(spec.auth, Auth::None | Auth::Inherit) {
        request["auth"] = auth_to_postman(&spec.auth);
    }
    let mut item = json!({
        "name": spec.display_name(),
        "request": request,
    });
    let events = scripts_to_events(&spec.scripts);
    if events.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
        item["event"] = events;
    }
    if !r.examples.is_empty() {
        item["response"] = Value::Array(
            r.examples
                .iter()
                .map(|ex| {
                    json!({
                        "name": ex.name,
                        "originalRequest": { "method": spec.method.as_str(), "url": url_to_postman(&spec.url) },
                        "status": ex.response.status_text,
                        "code": ex.response.status,
                        "header": ex.response.headers.iter().map(|(k, v)| json!({"key": k, "value": v})).collect::<Vec<_>>(),
                        "body": ex.response.body,
                    })
                })
                .collect(),
        );
    }
    item
}

fn items_to_postman(items: &[Node]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|n| match n {
                Node::Request(r) => request_to_postman_item(r),
                Node::Folder(f) => {
                    let mut folder = json!({
                        "name": f.name,
                        "description": f.description,
                        "item": items_to_postman(&f.items),
                    });
                    if !matches!(f.auth, Auth::None | Auth::Inherit) {
                        folder["auth"] = auth_to_postman(&f.auth);
                    }
                    let events = scripts_to_events(&f.scripts);
                    if events.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
                        folder["event"] = events;
                    }
                    folder
                }
            })
            .collect(),
    )
}

/// Export a collection as a Postman Collection v2.1 JSON string.
pub fn export_postman_collection(col: &Collection) -> String {
    let vars: Vec<Value> = col
        .variables
        .iter()
        .filter(|v| !v.key.trim().is_empty())
        .map(|v| json!({"key": v.key, "value": v.value, "type": "string", "disabled": !v.enabled}))
        .collect();
    let mut root = json!({
        "info": {
            "name": col.name,
            "description": col.description,
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json",
        },
        "item": items_to_postman(&col.items),
    });
    if !vars.is_empty() {
        root["variable"] = Value::Array(vars);
    }
    if !matches!(col.auth, Auth::None | Auth::Inherit) {
        root["auth"] = auth_to_postman(&col.auth);
    }
    let events = scripts_to_events(&col.scripts);
    if events.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
        root["event"] = events;
    }
    serde_json::to_string_pretty(&root).unwrap_or_else(|_| "{}".into())
}

// ---------------------------------------------------------------------------
// Postman Collection v2.1 — import
// ---------------------------------------------------------------------------

fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(o)) => o
            .get("content")
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .to_string(),
        _ => String::new(),
    }
}

fn exec_text(script: &Value) -> String {
    if let Some(s) = script.as_str() {
        return s.to_string();
    }
    match script.get("exec") {
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| x.as_str().unwrap_or("").to_string())
            .collect::<Vec<_>>()
            .join("\n"),
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn events_to_scripts(v: Option<&Value>) -> Scripts {
    let mut out = Scripts::default();
    let Some(Value::Array(events)) = v else {
        return out;
    };
    for ev in events {
        let listen = ev.get("listen").and_then(|l| l.as_str()).unwrap_or("");
        let script = ev.get("script").cloned().unwrap_or(Value::Null);
        let text = exec_text(&script);
        if listen == "prerequest" && out.pre_request.is_empty() {
            out.pre_request = text;
        } else if listen == "test" && out.post_response.is_empty() {
            out.post_response = text;
        }
    }
    out
}

fn pm_list_get<'a>(list: &'a Value, key: &str) -> Option<&'a str> {
    list.as_array()
        .and_then(|a| {
            a.iter()
                .find(|item| item.get("key").and_then(|k| k.as_str()) == Some(key))
        })
        .and_then(|item| item.get("value"))
        .and_then(|v| v.as_str())
}

fn auth_from_postman(v: Option<&Value>, default: Auth) -> Auth {
    let Some(a) = v else { return default };
    let kind = a.get("type").and_then(|t| t.as_str()).unwrap_or("noauth");
    let list = a.get(kind).cloned().unwrap_or(Value::Null);
    match kind {
        "noauth" => Auth::None,
        "bearer" => Auth::Bearer {
            token: pm_list_get(&list, "token").unwrap_or("").to_string(),
        },
        "basic" => Auth::Basic {
            username: pm_list_get(&list, "username").unwrap_or("").to_string(),
            password: pm_list_get(&list, "password").unwrap_or("").to_string(),
        },
        "apikey" => Auth::ApiKey {
            key: pm_list_get(&list, "key").unwrap_or("").to_string(),
            value: pm_list_get(&list, "value").unwrap_or("").to_string(),
            location: if pm_list_get(&list, "in") == Some("query") {
                ApiKeyLocation::Query
            } else {
                ApiKeyLocation::Header
            },
        },
        "oauth2" => Auth::OAuth2 {
            grant: match pm_list_get(&list, "grant_type") {
                Some("password_credentials") | Some("password") => OAuthGrant::Password,
                Some("authorization_code") | Some("authorization_code_with_pkce") => {
                    OAuthGrant::AuthorizationCode
                }
                _ => OAuthGrant::ClientCredentials,
            },
            token_url: pm_list_get(&list, "accessTokenUrl")
                .unwrap_or("")
                .to_string(),
            auth_url: pm_list_get(&list, "authUrl").unwrap_or("").to_string(),
            client_id: pm_list_get(&list, "clientId").unwrap_or("").to_string(),
            client_secret: pm_list_get(&list, "clientSecret").unwrap_or("").to_string(),
            scope: pm_list_get(&list, "scope").unwrap_or("").to_string(),
            username: pm_list_get(&list, "username").unwrap_or("").to_string(),
            password: pm_list_get(&list, "password").unwrap_or("").to_string(),
            token: pm_list_get(&list, "accessToken").unwrap_or("").to_string(),
            header_prefix: pm_list_get(&list, "headerPrefix")
                .unwrap_or("Bearer")
                .to_string(),
            redirect_uri: pm_list_get(&list, "redirect_uri").unwrap_or("").to_string(),
            refresh_token: pm_list_get(&list, "refreshToken").unwrap_or("").to_string(),
            expires_at: 0,
            auto_refresh: true,
        },
        "awsv4" => Auth::AwsSigV4 {
            access_key: pm_list_get(&list, "accessKey").unwrap_or("").to_string(),
            secret_key: pm_list_get(&list, "secretKey").unwrap_or("").to_string(),
            session_token: pm_list_get(&list, "sessionToken").unwrap_or("").to_string(),
            region: pm_list_get(&list, "region")
                .unwrap_or("us-east-1")
                .to_string(),
            service: pm_list_get(&list, "service").unwrap_or("").to_string(),
        },
        "digest" => Auth::Digest {
            username: pm_list_get(&list, "username").unwrap_or("").to_string(),
            password: pm_list_get(&list, "password").unwrap_or("").to_string(),
        },
        _ => default,
    }
}

fn kv_rows_from_pm(list: Option<&Value>, file: bool) -> Vec<Kv> {
    let mut rows = Vec::new();
    if let Some(Value::Array(arr)) = list {
        for item in arr {
            let key = item
                .get("key")
                .and_then(|k| k.as_str())
                .unwrap_or("")
                .to_string();
            let value = match item.get("value") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Null) | None => String::new(),
                Some(other) => other.to_string(),
            };
            let disabled = item
                .get("disabled")
                .and_then(|d| d.as_bool())
                .unwrap_or(false);
            rows.push(Kv {
                enabled: !disabled,
                key,
                value,
            });
        }
    }
    rows.push(Kv::blank());
    let _ = file;
    rows
}

fn form_rows_from_pm(list: Option<&Value>) -> Vec<FormPart> {
    let mut rows = Vec::new();
    if let Some(Value::Array(arr)) = list {
        for item in arr {
            let disabled = item
                .get("disabled")
                .and_then(|d| d.as_bool())
                .unwrap_or(false);
            let is_file = item.get("type").and_then(|t| t.as_str()) == Some("file");
            let value = match item.get("value") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Null) | None => String::new(),
                Some(other) => other.to_string(),
            };
            rows.push(FormPart {
                enabled: !disabled,
                key: item
                    .get("key")
                    .and_then(|k| k.as_str())
                    .unwrap_or("")
                    .to_string(),
                value,
                file: is_file,
                content_type: item
                    .get("contentType")
                    .and_then(|c| c.as_str())
                    .unwrap_or("")
                    .to_string(),
            });
        }
    }
    rows.push(FormPart::blank());
    rows
}

fn url_from_postman(url: &Value) -> (String, Vec<Kv>, Vec<Kv>) {
    match url {
        Value::String(s) => (s.clone(), vec![Kv::blank()], vec![]),
        Value::Object(o) => {
            let raw = o.get("raw").and_then(|r| r.as_str()).unwrap_or("");
            let built = if raw.is_empty() {
                let proto = o
                    .get("protocol")
                    .and_then(|p| p.as_str())
                    .unwrap_or("https");
                let host = match o.get("host") {
                    Some(Value::Array(a)) => a
                        .iter()
                        .map(|h| h.as_str().unwrap_or(""))
                        .collect::<Vec<_>>()
                        .join("."),
                    Some(Value::String(s)) => s.clone(),
                    _ => String::new(),
                };
                let path = match o.get("path") {
                    Some(Value::Array(a)) => a
                        .iter()
                        .map(|seg| match seg {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .collect::<Vec<_>>()
                        .join("/"),
                    Some(Value::String(s)) => s.clone(),
                    _ => String::new(),
                };
                format!("{proto}://{host}/{path}")
            } else {
                raw.to_string()
            };
            let (base_url, raw_query) = match built.split_once('?') {
                Some((u, q)) => (u.to_string(), Some(q.to_string())),
                None => (built, None),
            };
            let mut params = Vec::new();
            if let Some(Value::Array(q)) = o.get("query") {
                for item in q {
                    params.push(Kv {
                        enabled: !item
                            .get("disabled")
                            .and_then(|d| d.as_bool())
                            .unwrap_or(false),
                        key: item
                            .get("key")
                            .and_then(|k| k.as_str())
                            .unwrap_or("")
                            .to_string(),
                        value: item
                            .get("value")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                    });
                }
            } else if let Some(q) = raw_query {
                for pair in q.split('&') {
                    if pair.is_empty() {
                        continue;
                    }
                    let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                    params.push(Kv::new(k, v));
                }
            }
            params.push(Kv::blank());
            let path_vars: Vec<Kv> = o
                .get("variable")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|it| {
                            Kv::new(
                                it.get("key").and_then(|k| k.as_str()).unwrap_or(""),
                                it.get("value").and_then(|v| v.as_str()).unwrap_or(""),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            (base_url, params, path_vars)
        }
        _ => (String::new(), vec![Kv::blank()], vec![]),
    }
}

fn body_from_postman(b: Option<&Value>) -> Body {
    let Some(b) = b else { return Body::None };
    let mode = b.get("mode").and_then(|m| m.as_str()).unwrap_or("none");
    match mode {
        "raw" => {
            let lang = b
                .get("options")
                .and_then(|o| o.get("raw"))
                .and_then(|r| r.get("language"))
                .and_then(|l| l.as_str())
                .unwrap_or("text");
            let lang = match lang {
                "json" => RawLang::Json,
                "xml" => RawLang::Xml,
                "html" => RawLang::Html,
                "javascript" => RawLang::JavaScript,
                _ => RawLang::Text,
            };
            let text = b
                .get("raw")
                .and_then(|r| r.as_str())
                .unwrap_or("")
                .to_string();
            if text.is_empty() {
                Body::None
            } else {
                Body::Raw { lang, text }
            }
        }
        "urlencoded" => Body::UrlEncoded {
            rows: kv_rows_from_pm(b.get("urlencoded"), false),
        },
        "formdata" => Body::FormData {
            rows: form_rows_from_pm(b.get("formdata")),
        },
        "file" => {
            let src = b
                .get("file")
                .and_then(|f| f.get("src"))
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            Body::File { path: src }
        }
        "graphql" => Body::Graphql {
            query: b
                .get("graphql")
                .and_then(|g| g.get("query"))
                .and_then(|q| q.as_str())
                .unwrap_or("")
                .to_string(),
            variables: b
                .get("graphql")
                .and_then(|g| g.get("variables"))
                .and_then(|q| q.as_str())
                .unwrap_or("")
                .to_string(),
        },
        _ => Body::None,
    }
}

fn request_from_postman(item: &Value) -> RequestSpec {
    let req = item.get("request").cloned().unwrap_or(Value::Null);
    if let Some(url) = req.as_str() {
        return RequestSpec {
            name: item
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("Imported")
                .to_string(),
            url: url.to_string(),
            auth: Auth::None,
            ..Default::default()
        };
    }
    let (url, params, path_vars) = url_from_postman(req.get("url").unwrap_or(&Value::Null));
    let headers = kv_rows_from_pm(req.get("header"), false);
    let method = match req
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or("GET")
        .to_uppercase()
        .as_str()
    {
        "POST" => Method::POST,
        "PUT" => Method::PUT,
        "PATCH" => Method::PATCH,
        "DELETE" => Method::DELETE,
        "HEAD" => Method::HEAD,
        "OPTIONS" => Method::OPTIONS,
        _ => Method::GET,
    };
    RequestSpec {
        name: item
            .get("name")
            .and_then(|n| n.as_str())
            .unwrap_or("Imported")
            .to_string(),
        description: text_of(req.get("description")),
        method,
        url,
        params: {
            let mut p = params;
            p.push(Kv::blank());
            // keep a single trailing blank row
            let mut dedup = Vec::new();
            for r in p {
                if r.key.is_empty() && r.value.is_empty() {
                    if !dedup
                        .iter()
                        .any(|x: &Kv| x.key.is_empty() && x.value.is_empty())
                    {
                        dedup.push(r);
                    }
                } else {
                    dedup.push(r);
                }
            }
            dedup
        },
        path_vars,
        headers,
        body: body_from_postman(req.get("body")),
        auth: auth_from_postman(req.get("auth"), Auth::Inherit),
        scripts: events_to_scripts(item.get("event")),
    }
}

fn examples_from_postman(item: &Value, spec: &RequestSpec) -> Vec<Example> {
    let mut out = Vec::new();
    if let Some(Value::Array(responses)) = item.get("response") {
        for (i, r) in responses.iter().enumerate() {
            let headers: Vec<(String, String)> = r
                .get("header")
                .and_then(|h| h.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|h| {
                            (
                                h.get("key")
                                    .and_then(|k| k.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                h.get("value")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            let body = r
                .get("body")
                .and_then(|b| b.as_str())
                .unwrap_or("")
                .to_string();
            let status_text = r
                .get("status")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            let status = r.get("code").and_then(|c| c.as_u64()).unwrap_or(200) as u16;
            out.push(Example {
                id: new_id("ex"),
                name: r
                    .get("name")
                    .and_then(|n| n.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("Example {}", i + 1)),
                request: spec.clone(),
                response: ExampleResponse {
                    status,
                    status_text,
                    headers,
                    size: body.len(),
                    body,
                    duration_ms: 0,
                },
            });
        }
    }
    out
}

fn nodes_from_postman(items: &Value) -> Vec<Node> {
    let mut out = Vec::new();
    let Some(Value::Array(arr)) = Some(items) else {
        return out;
    };
    for item in arr {
        if item.get("item").is_some() {
            let mut folder = Folder::new(
                item.get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or("Folder"),
            );
            folder.description = text_of(item.get("description"));
            folder.auth = auth_from_postman(item.get("auth"), Auth::None);
            folder.scripts = events_to_scripts(item.get("event"));
            folder.items = nodes_from_postman(item.get("item").unwrap_or(&Value::Null));
            out.push(Node::Folder(folder));
        } else if item.get("request").is_some() {
            let spec = request_from_postman(item);
            let examples = examples_from_postman(item, &spec);
            out.push(Node::Request(SavedRequest {
                id: new_id("req"),
                spec,
                examples,
                pinned: false,
            }));
        }
    }
    out
}

/// Import a Postman collection: auto-detects Collection v2.x JSON and legacy
/// Collection v1 JSON (flat `requests` + `folders` arrays with `order` IDs).
pub fn import_postman_collection(text: &str) -> Result<Collection, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| format!("Not valid JSON: {e}"))?;
    if root.get("item").is_none() && root.get("info").is_none() {
        if root.get("requests").is_some() && root.get("folders").is_some() {
            return import_postman_v1_value(&root);
        }
        return Err("This doesn't look like a Postman collection (no item/info)".into());
    }
    let info = root.get("info").cloned().unwrap_or(Value::Null);
    let mut col = Collection::new(
        info.get("name")
            .and_then(|n| n.as_str())
            .unwrap_or("Imported collection"),
    );
    col.description = text_of(info.get("description"));
    col.auth = auth_from_postman(root.get("auth"), Auth::None);
    col.scripts = events_to_scripts(root.get("event"));
    if let Some(Value::Array(vars)) = root.get("variable") {
        for v in vars {
            let key = v
                .get("key")
                .and_then(|k| k.as_str())
                .unwrap_or("")
                .to_string();
            if key.is_empty() {
                continue;
            }
            col.variables.push(Kv {
                enabled: !v.get("disabled").and_then(|d| d.as_bool()).unwrap_or(false),
                key,
                value: v
                    .get("value")
                    .map(|x| {
                        x.as_str()
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| x.to_string())
                    })
                    .unwrap_or_default(),
            });
        }
    }
    col.items = nodes_from_postman(root.get("item").unwrap_or(&Value::Array(vec![])));
    Ok(col)
}

// ---------------------------------------------------------------------------
// Postman Collection v1 (legacy) — import
// ---------------------------------------------------------------------------

fn pm_v1_str(v: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(x) = v.get(*key) {
            return match x {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
        }
    }
    String::new()
}

fn pm_v1_order(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["order", "folders_order"] {
        if let Some(Value::Array(arr)) = v.get(key) {
            for x in arr {
                if let Some(s) = x.as_str() {
                    if !out.iter().any(|e| e == s) {
                        out.push(s.to_string());
                    }
                }
            }
        }
    }
    out
}

/// Parent folder id for a v1 folder/request. Returns "" for collection root.
fn pm_v1_parent_ref(v: &Value, col_id: &str) -> String {
    for key in ["folder", "collection_id", "collectionId", "collection"] {
        if let Some(s) = v.get(key).and_then(|x| x.as_str()) {
            let s = s.trim();
            if !s.is_empty() && s != col_id {
                return s.to_string();
            }
        }
    }
    String::new()
}

fn pm_v1_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn pm_v1_percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (pm_v1_hex(bytes[i + 1]), pm_v1_hex(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Split a v1 URL string into base URL and query params.
fn pm_v1_url_parts(url: &str) -> (String, Vec<Kv>) {
    let raw = url.trim();
    let (base, query) = match raw.split_once('?') {
        Some((b, q)) => (b.to_string(), Some(q)),
        None => (raw.to_string(), None),
    };
    let mut params = Vec::new();
    if let Some(q) = query {
        for pair in q.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            params.push(Kv::new(&pm_v1_percent_decode(k), &pm_v1_percent_decode(v)));
        }
    }
    params.push(Kv::blank());
    (base, params)
}

/// v1 headers are usually a newline-delimited "Key: Value" string, but some
/// exports use an array of `{key, value}` rows.
fn pm_v1_headers(v: &Value) -> Vec<Kv> {
    let mut rows = Vec::new();
    match v.get("headers") {
        Some(Value::String(s)) => {
            for line in s.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with("//") {
                    continue;
                }
                if let Some((k, val)) = line.split_once(':') {
                    let k = k.trim();
                    if k.is_empty() {
                        continue;
                    }
                    rows.push(Kv::new(k, val.trim()));
                }
            }
        }
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    if let Some((k, val)) = s.split_once(':') {
                        if !k.trim().is_empty() {
                            rows.push(Kv::new(k.trim(), val.trim()));
                        }
                    }
                } else {
                    let key = pm_v1_str(item, &["key", "name"]);
                    if key.trim().is_empty() {
                        continue;
                    }
                    let disabled = item
                        .get("disabled")
                        .and_then(|d| d.as_bool())
                        .unwrap_or(false)
                        || item.get("enabled").and_then(|e| e.as_bool()) == Some(false);
                    rows.push(Kv {
                        enabled: !disabled,
                        key,
                        value: pm_v1_str(item, &["value"]),
                    });
                }
            }
        }
        _ => {}
    }
    rows.push(Kv::blank());
    rows
}

fn pm_v1_raw_lang(text: &str, content_type: &str) -> RawLang {
    let ct = content_type.to_ascii_lowercase();
    if ct.contains("json") {
        return RawLang::Json;
    }
    if ct.contains("xml") {
        return RawLang::Xml;
    }
    if ct.contains("html") {
        return RawLang::Html;
    }
    if ct.contains("javascript") || ct.contains("ecmascript") {
        return RawLang::JavaScript;
    }
    if ct.contains("text/plain") {
        return RawLang::Text;
    }
    let t = text.trim_start();
    if (t.starts_with('{') || t.starts_with('[')) && serde_json::from_str::<Value>(text).is_ok() {
        RawLang::Json
    } else {
        RawLang::Text
    }
}

fn pm_v1_body(req: &Value, headers: &[Kv]) -> Body {
    let mut mode = pm_v1_str(req, &["dataMode"]).to_ascii_lowercase();
    let raw = pm_v1_str(req, &["rawModeData"]);
    let data = req.get("data");
    if mode.is_empty() {
        if !raw.trim().is_empty() {
            mode = "raw".into();
        } else if matches!(data, Some(Value::Array(_))) {
            mode = "urlencoded".into();
        }
    }
    let content_type = headers
        .iter()
        .find(|h| h.enabled && h.key.eq_ignore_ascii_case("content-type"))
        .map(|h| h.value.clone())
        .unwrap_or_default();
    match mode.as_str() {
        "raw" => {
            let text = if !raw.is_empty() {
                raw
            } else {
                match data {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Array(arr)) => arr
                        .iter()
                        .map(|x| match x {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .collect::<Vec<_>>()
                        .join(""),
                    _ => String::new(),
                }
            };
            if text.is_empty() {
                Body::None
            } else {
                let lang = pm_v1_raw_lang(&text, &content_type);
                Body::Raw { lang, text }
            }
        }
        "urlencoded" | "params" => {
            let mut rows = Vec::new();
            if let Some(Value::Array(arr)) = data {
                for item in arr {
                    let key = pm_v1_str(item, &["key", "name"]);
                    let enabled = !item
                        .get("disabled")
                        .and_then(|d| d.as_bool())
                        .unwrap_or(false)
                        && item.get("enabled").and_then(|e| e.as_bool()) != Some(false);
                    rows.push(Kv {
                        enabled,
                        key,
                        value: pm_v1_str(item, &["value"]),
                    });
                }
            }
            rows.push(Kv::blank());
            Body::UrlEncoded { rows }
        }
        "formdata" => {
            let mut rows = Vec::new();
            if let Some(Value::Array(arr)) = data {
                for item in arr {
                    let ty = pm_v1_str(item, &["type"]).to_ascii_lowercase();
                    let enabled = !item
                        .get("disabled")
                        .and_then(|d| d.as_bool())
                        .unwrap_or(false);
                    rows.push(FormPart {
                        enabled,
                        key: pm_v1_str(item, &["key", "name"]),
                        value: pm_v1_str(item, &["value"]),
                        file: ty == "file",
                        content_type: pm_v1_str(item, &["contentType", "content_type"]),
                    });
                }
            }
            rows.push(FormPart::blank());
            Body::FormData { rows }
        }
        "binary" => Body::File {
            path: pm_v1_str(req, &["data", "rawModeData", "fileName"]),
        },
        _ => Body::None,
    }
}

fn pm_v1_attr(attrs: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(x) = attrs.get(*key) {
            return match x {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
        }
    }
    // Some v1 exports nest the helper payload: {"basicAuth": {"username": ...}}.
    if let Some(obj) = attrs.as_object() {
        for child in obj.values() {
            if child.is_object() {
                for key in keys {
                    if let Some(x) = child.get(*key) {
                        return match x {
                            Value::String(s) => s.clone(),
                            Value::Null => String::new(),
                            other => other.to_string(),
                        };
                    }
                }
            }
        }
    }
    String::new()
}

fn pm_v1_auth(req: &Value) -> Auth {
    let helper = pm_v1_str(req, &["currentHelper"]).to_ascii_lowercase();
    let attrs = match req.get("helperAttributes") {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
        Some(v) => v.clone(),
        None => Value::Null,
    };
    if helper.contains("basic") {
        Auth::Basic {
            username: pm_v1_attr(&attrs, &["username"]),
            password: pm_v1_attr(&attrs, &["password"]),
        }
    } else if helper.contains("bearer") {
        Auth::Bearer {
            token: pm_v1_attr(
                &attrs,
                &["token", "bearerToken", "accessToken", "authToken"],
            ),
        }
    } else {
        Auth::Inherit
    }
}

fn request_from_postman_v1(req: &Value) -> RequestSpec {
    let name = pm_v1_str(req, &["name"]);
    let (url, params) = pm_v1_url_parts(&pm_v1_str(req, &["url"]));
    let headers = pm_v1_headers(req);
    let body = pm_v1_body(req, &headers);
    let method = method_from_str(&pm_v1_str(req, &["method"])).unwrap_or(Method::GET);
    let mut spec = RequestSpec {
        name: if name.trim().is_empty() {
            "Imported".into()
        } else {
            name
        },
        description: text_of(req.get("description")),
        method,
        url,
        params,
        headers,
        body,
        auth: pm_v1_auth(req),
        ..Default::default()
    };
    spec.sync_path_vars();
    spec
}

struct PmV1Folder {
    id: String,
    name: String,
    description: String,
    parent: String,
    order: Vec<String>,
}

fn pm_v1_folder_order(
    container: &str,
    root_order: &[String],
    folders: &[PmV1Folder],
) -> Vec<String> {
    if container.is_empty() {
        root_order.to_vec()
    } else {
        folders
            .iter()
            .find(|f| f.id == container)
            .map(|f| f.order.clone())
            .unwrap_or_default()
    }
}

#[allow(clippy::too_many_arguments)]
fn push_pm_v1_folder(
    f: &PmV1Folder,
    root_order: &[String],
    folders: &[PmV1Folder],
    req_specs: &mut HashMap<String, RequestSpec>,
    req_parent: &HashMap<String, String>,
    req_def_order: &[String],
    visited: &mut HashSet<String>,
    out: &mut Vec<Node>,
    done: &mut HashSet<String>,
) {
    if !done.insert(f.id.clone()) {
        return;
    }
    let mut folder = Folder::new(&f.name);
    folder.description = f.description.clone();
    folder.items = build_postman_v1_nodes(
        &f.id,
        root_order,
        folders,
        req_specs,
        req_parent,
        req_def_order,
        visited,
    );
    out.push(Node::Folder(folder));
}

#[allow(clippy::too_many_arguments)]
fn build_postman_v1_nodes(
    container: &str,
    root_order: &[String],
    folders: &[PmV1Folder],
    req_specs: &mut HashMap<String, RequestSpec>,
    req_parent: &HashMap<String, String>,
    req_def_order: &[String],
    visited: &mut HashSet<String>,
) -> Vec<Node> {
    if !container.is_empty() && !visited.insert(container.to_string()) {
        return Vec::new();
    }
    let order = pm_v1_folder_order(container, root_order, folders);
    let folder_children: Vec<&PmV1Folder> =
        folders.iter().filter(|f| f.parent == container).collect();
    let req_children: Vec<String> = req_def_order
        .iter()
        .filter(|id| req_parent.get(*id).map(|p| p.as_str()).unwrap_or("") == container)
        .cloned()
        .collect();

    let mut out = Vec::new();
    let mut done_folders: HashSet<String> = HashSet::new();
    let mut done_reqs: HashSet<String> = HashSet::new();

    for id in &order {
        if done_folders.contains(id) || done_reqs.contains(id) {
            continue;
        }
        if let Some(f) = folder_children.iter().find(|f| &f.id == id) {
            push_pm_v1_folder(
                f,
                root_order,
                folders,
                req_specs,
                req_parent,
                req_def_order,
                visited,
                &mut out,
                &mut done_folders,
            );
        } else if req_children.iter().any(|r| r == id) && done_reqs.insert(id.clone()) {
            if let Some(spec) = req_specs.remove(id) {
                out.push(Node::Request(SavedRequest::new(spec)));
            }
        }
    }
    for f in &folder_children {
        push_pm_v1_folder(
            f,
            root_order,
            folders,
            req_specs,
            req_parent,
            req_def_order,
            visited,
            &mut out,
            &mut done_folders,
        );
    }
    for id in &req_children {
        if done_reqs.insert(id.clone()) {
            if let Some(spec) = req_specs.remove(id) {
                out.push(Node::Request(SavedRequest::new(spec)));
            }
        }
    }
    out
}

fn import_postman_v1_value(root: &Value) -> Result<Collection, String> {
    if root.get("requests").is_none() && root.get("folders").is_none() {
        return Err(
            "This doesn't look like a Postman Collection v1 document (no requests/folders)".into(),
        );
    }
    let col_id = pm_v1_str(root, &["id"]);
    let name = pm_v1_str(root, &["name"]);
    let mut col = Collection::new(if name.trim().is_empty() {
        "Imported collection"
    } else {
        &name
    });
    col.description = text_of(root.get("description"));

    let mut req_specs: HashMap<String, RequestSpec> = HashMap::new();
    let mut req_parent: HashMap<String, String> = HashMap::new();
    let mut req_def_order: Vec<String> = Vec::new();
    if let Some(Value::Array(reqs)) = root.get("requests") {
        for (i, r) in reqs.iter().enumerate() {
            let id = {
                let id = pm_v1_str(r, &["id"]);
                if id.is_empty() {
                    format!("__req_{i}")
                } else {
                    id
                }
            };
            let parent = pm_v1_parent_ref(r, &col_id);
            req_specs.insert(id.clone(), request_from_postman_v1(r));
            req_parent.insert(id.clone(), parent);
            req_def_order.push(id);
        }
    }

    let mut folders: Vec<PmV1Folder> = Vec::new();
    let mut folder_ids: HashSet<String> = HashSet::new();
    if let Some(Value::Array(fs)) = root.get("folders") {
        for (i, f) in fs.iter().enumerate() {
            let id = {
                let id = pm_v1_str(f, &["id"]);
                if id.is_empty() {
                    format!("__folder_{i}")
                } else {
                    id
                }
            };
            let fname = pm_v1_str(f, &["name"]);
            folder_ids.insert(id.clone());
            folders.push(PmV1Folder {
                id,
                name: if fname.trim().is_empty() {
                    "Folder".into()
                } else {
                    fname
                },
                description: text_of(f.get("description")),
                parent: pm_v1_parent_ref(f, &col_id),
                order: pm_v1_order(f),
            });
        }
    }
    // Only references to known folders are nested; everything else is root-level.
    for f in &mut folders {
        if f.parent == f.id || !folder_ids.contains(&f.parent) {
            f.parent.clear();
        }
    }
    for parent in req_parent.values_mut() {
        if !folder_ids.contains(parent.as_str()) {
            parent.clear();
        }
    }

    let root_order = pm_v1_order(root);
    let mut visited: HashSet<String> = HashSet::new();
    col.items = build_postman_v1_nodes(
        "",
        &root_order,
        &folders,
        &mut req_specs,
        &req_parent,
        &req_def_order,
        &mut visited,
    );
    Ok(col)
}

/// Import a legacy Postman Collection v1 JSON document.
pub fn import_postman_v1(text: &str) -> Result<Collection, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| format!("Not valid JSON: {e}"))?;
    import_postman_v1_value(&root)
}

// ---------------------------------------------------------------------------
// Environments (Postman format)
// ---------------------------------------------------------------------------

pub fn export_environment(env: &Environment) -> String {
    let values: Vec<Value> = env
        .vars
        .iter()
        .filter(|v| !v.key.trim().is_empty())
        .map(|v| json!({"key": v.key, "value": v.value, "enabled": v.enabled, "type": "default"}))
        .collect();
    serde_json::to_string_pretty(&json!({ "name": env.name, "values": values }))
        .unwrap_or_else(|_| "{}".into())
}

pub fn import_environment(text: &str) -> Result<Environment, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| format!("Not valid JSON: {e}"))?;
    let name = root
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap_or("Imported environment");
    let mut env = Environment::new(name);
    if let Some(Value::Array(values)) = root.get("values") {
        for v in values {
            let key = v
                .get("key")
                .and_then(|k| k.as_str())
                .unwrap_or("")
                .to_string();
            if key.is_empty() {
                continue;
            }
            env.vars.push(Kv {
                enabled: v.get("enabled").and_then(|e| e.as_bool()).unwrap_or(true),
                key,
                value: v
                    .get("value")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
            });
        }
    }
    Ok(env)
}

// ---------------------------------------------------------------------------
// cURL
// ---------------------------------------------------------------------------

/// Split a shell command line into tokens (supports single/double quotes and backslash).
fn shell_split(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = cmd.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if !in_single => {
                if let Some(next) = chars.next() {
                    if next == '\n' {
                        continue; // line continuation
                    }
                    cur.push(next);
                }
            }
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if c.is_whitespace() && !in_single && !in_double => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            other => cur.push(other),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Import a `curl ...` command into a RequestSpec.
pub fn import_curl(cmd: &str) -> Result<RequestSpec, String> {
    let tokens = shell_split(cmd.trim());
    if tokens.is_empty() {
        return Err("Empty curl command".into());
    }
    let mut spec = RequestSpec {
        name: "Imported from cURL".into(),
        auth: Auth::None,
        ..Default::default()
    };
    let mut headers: Vec<Kv> = Vec::new();
    let mut data: Vec<String> = Vec::new();
    let mut forms: Vec<FormPart> = Vec::new();
    let mut method: Option<Method> = None;
    let mut force_get = false;
    let mut url: Option<String> = None;
    let mut json_body = false;

    let mut i = 0;
    let next = |i: &mut usize, tokens: &[String]| -> String {
        *i += 1;
        tokens.get(*i).cloned().unwrap_or_default()
    };
    while i < tokens.len() {
        let tok = tokens[i].clone();
        match tok.as_str() {
            "-X" | "--request" => {
                let m = next(&mut i, &tokens).to_uppercase();
                method = Some(match m.as_str() {
                    "POST" => Method::POST,
                    "PUT" => Method::PUT,
                    "PATCH" => Method::PATCH,
                    "DELETE" => Method::DELETE,
                    "HEAD" => Method::HEAD,
                    "OPTIONS" => Method::OPTIONS,
                    _ => Method::GET,
                });
            }
            "-H" | "--header" => {
                let h = next(&mut i, &tokens);
                if let Some((k, v)) = h.split_once(':') {
                    headers.push(Kv::new(k.trim(), v.trim()));
                }
            }
            "-d" | "--data" | "--data-raw" | "--data-binary" | "--data-ascii" => {
                data.push(next(&mut i, &tokens));
            }
            "--json" => {
                data.push(next(&mut i, &tokens));
                json_body = true;
            }
            "--data-urlencode" => {
                data.push(next(&mut i, &tokens));
            }
            "-F" | "--form" => {
                let f = next(&mut i, &tokens);
                let (k, v) = f.split_once('=').unwrap_or((f.as_str(), ""));
                if let Some(rest) = v.strip_prefix('@') {
                    let (path, ct) = match rest.split_once(';') {
                        Some((p, opt)) => (
                            p.to_string(),
                            opt.split_once("type=")
                                .map(|(_, t)| t.to_string())
                                .unwrap_or_default(),
                        ),
                        None => (rest.to_string(), String::new()),
                    };
                    forms.push(FormPart {
                        enabled: true,
                        key: k.to_string(),
                        value: path,
                        file: true,
                        content_type: ct,
                    });
                } else if let Some(rest) = v.strip_prefix('<') {
                    forms.push(FormPart {
                        enabled: true,
                        key: k.to_string(),
                        value: rest.to_string(),
                        file: true,
                        content_type: String::new(),
                    });
                } else {
                    forms.push(FormPart::new_text(k, v));
                }
            }
            "-u" | "--user" => {
                let cred = next(&mut i, &tokens);
                let (u, p) = cred.split_once(':').unwrap_or((cred.as_str(), ""));
                spec.auth = Auth::Basic {
                    username: u.to_string(),
                    password: p.to_string(),
                };
            }
            "-b" | "--cookie" => {
                let val = next(&mut i, &tokens);
                if val.contains('=') {
                    headers.push(Kv::new("Cookie", &val));
                }
            }
            "-A" | "--user-agent" => {
                let val = next(&mut i, &tokens);
                headers.push(Kv::new("User-Agent", &val));
            }
            "-e" | "--referer" => {
                let val = next(&mut i, &tokens);
                headers.push(Kv::new("Referer", &val));
            }
            "--url" => {
                url = Some(next(&mut i, &tokens));
            }
            "-G" | "--get" => force_get = true,
            "-I" | "--head" => method = Some(Method::HEAD),
            "-k" | "--insecure" | "-L" | "--location" | "-s" | "--silent" | "-v" | "--verbose"
            | "--compressed" | "-i" | "--include" | "-S" | "--show-error" | "-f" | "--fail"
            | "--http2" | "--http1.1" | "-#" => {}
            other => {
                if let Some(rest) = other.strip_prefix("--data=") {
                    data.push(rest.to_string());
                } else if let Some(rest) = other.strip_prefix("-H") {
                    if !rest.is_empty() {
                        if let Some((k, v)) = rest.split_once(':') {
                            headers.push(Kv::new(k.trim(), v.trim()));
                        }
                    }
                } else if let Some(rest) = other.strip_prefix("-u") {
                    if !rest.is_empty() {
                        let (u, p) = rest.split_once(':').unwrap_or((rest, ""));
                        spec.auth = Auth::Basic {
                            username: u.to_string(),
                            password: p.to_string(),
                        };
                    }
                } else if let Some(rest) = other.strip_prefix("--data-urlencode=") {
                    data.push(rest.to_string());
                } else if other.starts_with("http://")
                    || other.starts_with("https://")
                    || other.contains("://")
                {
                    if url.is_none() {
                        url = Some(other.to_string());
                    }
                } else if !other.starts_with('-') && other.contains('.') && url.is_none() {
                    url = Some(other.to_string());
                }
            }
        }
        i += 1;
    }

    spec.url = url.ok_or("No URL found in the curl command")?;
    if let Some((base, q)) = spec.url.clone().split_once('?') {
        if !q.is_empty() {
            spec.url = base.to_string();
            for pair in q.split('&') {
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                spec.params.push(Kv::new(k, v));
            }
        }
    }
    if !headers.is_empty() {
        headers.push(Kv::blank());
        spec.headers = headers;
    }
    let has_json_ct = spec.headers.iter().any(|h| {
        h.enabled
            && h.key.eq_ignore_ascii_case("content-type")
            && h.value.to_lowercase().contains("json")
    });
    if force_get {
        for d in &data {
            for pair in d.split('&') {
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                spec.params.push(Kv::new(k, v));
            }
        }
    } else if !forms.is_empty() {
        forms.push(FormPart::blank());
        spec.body = Body::FormData { rows: forms };
    } else if !data.is_empty() {
        let joined = if data.len() == 1 {
            data[0].clone()
        } else {
            data.join("&")
        };
        let looks_json = json_body
            || has_json_ct
            || joined.trim_start().starts_with('{')
            || joined.trim_start().starts_with('[');
        spec.body = if looks_json {
            Body::Raw {
                lang: RawLang::Json,
                text: joined,
            }
        } else if joined.contains('=') {
            let mut rows: Vec<Kv> = Vec::new();
            for pair in joined.split('&') {
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                rows.push(Kv::new(k, v));
            }
            rows.push(Kv::blank());
            Body::UrlEncoded { rows }
        } else {
            Body::Raw {
                lang: RawLang::Text,
                text: joined,
            }
        };
    }
    if method.is_none() {
        method = Some(if matches!(spec.body, Body::None) {
            Method::GET
        } else {
            Method::POST
        });
    }
    spec.method = method.unwrap_or(Method::GET);
    // trailing blank rows for the editors
    spec.params.push(Kv::blank());
    Ok(spec)
}

/// Render a request spec as a cURL command (resolved with `bag`, no network).
pub fn export_curl(spec: &RequestSpec, auth: &Auth, bag: &VarBag) -> String {
    let settings = Settings::default();
    let prepared = http::prepare_lenient(spec, auth, bag, None, &settings);
    codegen::snippet(SnippetLang::Curl, &prepared)
}

// ---------------------------------------------------------------------------
// OpenAPI 3 import
// ---------------------------------------------------------------------------

fn schema_sample(schema: &Value, root: &Value, depth: usize) -> Value {
    if depth > 6 {
        return Value::Null;
    }
    if let Some(ex) = schema.get("example") {
        return ex.clone();
    }
    if let Some(examples) = schema.get("examples").and_then(|e| e.as_array()) {
        if let Some(first) = examples.first() {
            return first.clone();
        }
    }
    if let Some(d) = schema.get("default") {
        return d.clone();
    }
    if let Some(en) = schema.get("enum").and_then(|e| e.as_array()) {
        if let Some(first) = en.first() {
            return first.clone();
        }
    }
    if let Some(r) = schema.get("$ref").and_then(|r| r.as_str()) {
        if let Some(name) = r.rsplit('/').next() {
            if let Some(target) = root
                .get("components")
                .and_then(|c| c.get("schemas"))
                .and_then(|s| s.get(name))
            {
                return schema_sample(target, root, depth + 1);
            }
        }
        return Value::Null;
    }
    if let Some(all_of) = schema.get("allOf").and_then(|a| a.as_array()) {
        let mut merged = serde_json::Map::new();
        for part in all_of {
            if let Value::Object(o) = schema_sample(part, root, depth + 1) {
                merged.extend(o);
            }
        }
        return Value::Object(merged);
    }
    let ty = schema
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or_else(|| {
            if schema.get("properties").is_some() {
                "object"
            } else if schema.get("items").is_some() {
                "array"
            } else {
                "string"
            }
        });
    match ty {
        "object" => {
            let mut map = serde_json::Map::new();
            if let Some(props) = schema.get("properties").and_then(|p| p.as_object()) {
                for (name, ps) in props {
                    map.insert(name.clone(), schema_sample(ps, root, depth + 1));
                }
            }
            Value::Object(map)
        }
        "array" => {
            let items = schema.get("items").cloned().unwrap_or(Value::Null);
            Value::Array(vec![schema_sample(&items, root, depth + 1)])
        }
        "integer" | "number" => json!(0),
        "boolean" => json!(false),
        _ => Value::String("string".into()),
    }
}

fn method_from_str(s: &str) -> Option<Method> {
    Some(match s.to_lowercase().as_str() {
        "get" => Method::GET,
        "post" => Method::POST,
        "put" => Method::PUT,
        "patch" => Method::PATCH,
        "delete" => Method::DELETE,
        "head" => Method::HEAD,
        "options" => Method::OPTIONS,
        _ => return None,
    })
}

/// Import an OpenAPI 3 document (JSON or YAML) as a collection.
pub fn import_openapi(text: &str) -> Result<Collection, String> {
    let root: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => {
            let y: serde_yaml::Value =
                serde_yaml::from_str(text).map_err(|e| format!("Not valid JSON or YAML: {e}"))?;
            serde_json::to_value(y).map_err(|e| format!("Could not convert YAML: {e}"))?
        }
    };
    let root = swagger2_to_openapi(root);
    let paths = root
        .get("paths")
        .and_then(|p| p.as_object())
        .ok_or("No \"paths\" object found (is this an OpenAPI 3 or Swagger 2 document?)")?;
    let info = root.get("info").cloned().unwrap_or(Value::Null);
    let mut col = Collection::new(
        info.get("title")
            .and_then(|t| t.as_str())
            .unwrap_or("Imported API"),
    );
    col.description = info
        .get("description")
        .and_then(|d| d.as_str())
        .unwrap_or("")
        .to_string();
    let server = root
        .get("servers")
        .and_then(|s| s.as_array())
        .and_then(|a| a.first())
        .and_then(|s| s.get("url"))
        .and_then(|u| u.as_str())
        .unwrap_or("http://localhost:8080")
        .to_string();
    col.variables.push(Kv::new("base_url", &server));

    for (path, item) in paths {
        let Some(item_obj) = item.as_object() else {
            continue;
        };
        for (method_key, op) in item_obj {
            let Some(method) = method_from_str(method_key) else {
                continue;
            };
            if !op.is_object() {
                continue;
            }
            let op_id = op.get("operationId").and_then(|o| o.as_str());
            let summary = op.get("summary").and_then(|s| s.as_str()).unwrap_or("");
            let name = op_id
                .or(if !summary.is_empty() {
                    Some(summary)
                } else {
                    None
                })
                .unwrap_or(method.as_str())
                .to_string();
            let mut spec = RequestSpec {
                name: format!("{} {}", method.as_str(), name),
                description: format!(
                    "{}\n{}",
                    summary,
                    op.get("description").and_then(|d| d.as_str()).unwrap_or("")
                )
                .trim()
                .to_string(),
                method,
                url: format!(
                    "{{{{base_url}}}}{}",
                    path.replace('{', ":").replace('}', "")
                ),
                auth: Auth::None,
                ..Default::default()
            };
            // path params
            for seg in path.split('/') {
                if seg.starts_with('{') && seg.ends_with('}') && seg.len() > 2 {
                    spec.path_vars.push(Kv::new(&seg[1..seg.len() - 1], ""));
                }
            }
            if let Some(Value::Array(params)) = op.get("parameters") {
                for p in params {
                    let loc = p.get("in").and_then(|l| l.as_str()).unwrap_or("");
                    let key = p.get("name").and_then(|n| n.as_str()).unwrap_or("");
                    if key.is_empty() {
                        continue;
                    }
                    let example = p
                        .get("example")
                        .or_else(|| {
                            p.get("schema")
                                .and_then(|s| s.get("example"))
                                .or_else(|| p.get("schema").and_then(|s| s.get("default")))
                        })
                        .map(|v| {
                            v.as_str()
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| v.to_string())
                        })
                        .unwrap_or_default();
                    match loc {
                        "query" => spec.params.push(Kv::new(key, &example)),
                        "header" => spec.headers.push(Kv::new(key, &example)),
                        "path" => {
                            if let Some(row) = spec.path_vars.iter_mut().find(|r| r.key == key) {
                                row.value = example;
                            }
                        }
                        _ => {}
                    }
                }
            }
            if let Some(rb) = op.get("requestBody") {
                if let Some(content) = rb.get("content").and_then(|c| c.as_object()) {
                    if let Some(media) = content.get("application/x-www-form-urlencoded") {
                        if let Some(props) = media
                            .pointer("/schema/properties")
                            .and_then(|p| p.as_object())
                        {
                            let mut rows: Vec<Kv> = Vec::new();
                            for (name, ps) in props {
                                let sample = schema_sample(ps, &root, 0);
                                let val = sample
                                    .as_str()
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| sample.to_string());
                                rows.push(Kv::new(name, &val));
                            }
                            rows.push(Kv::blank());
                            spec.body = Body::UrlEncoded { rows };
                        }
                    } else if let Some(media) = content.get("multipart/form-data") {
                        if let Some(props) = media
                            .pointer("/schema/properties")
                            .and_then(|p| p.as_object())
                        {
                            let mut rows: Vec<FormPart> = Vec::new();
                            for (name, ps) in props {
                                let ty = ps.get("type").and_then(|t| t.as_str()).unwrap_or("");
                                let fmt = ps.get("format").and_then(|t| t.as_str()).unwrap_or("");
                                if ty == "file" || fmt == "binary" {
                                    rows.push(FormPart {
                                        enabled: true,
                                        key: name.clone(),
                                        value: String::new(),
                                        file: true,
                                        content_type: String::new(),
                                    });
                                } else {
                                    rows.push(FormPart::new_text(name, "string"));
                                }
                            }
                            rows.push(FormPart::blank());
                            spec.body = Body::FormData { rows };
                        }
                    } else if let Some(media) = content
                        .get("application/json")
                        .or_else(|| content.values().next())
                    {
                        let sample = if let Some(ex) = media.get("example") {
                            ex.clone()
                        } else if let Some(exs) = media.get("examples").and_then(|e| e.as_object())
                        {
                            exs.values()
                                .next()
                                .and_then(|e| e.get("value"))
                                .cloned()
                                .unwrap_or(Value::Null)
                        } else if let Some(schema) = media.get("schema") {
                            schema_sample(schema, &root, 0)
                        } else {
                            Value::Null
                        };
                        if !sample.is_null() {
                            let text = serde_json::to_string_pretty(&sample).unwrap_or_default();
                            spec.body = Body::Raw {
                                lang: RawLang::Json,
                                text,
                            };
                        }
                    }
                }
            }
            col.items.push(Node::Request(SavedRequest::new(spec)));
        }
    }
    if col.items.is_empty() {
        return Err("No operations found in the OpenAPI document".into());
    }
    Ok(col)
}

// ---------------------------------------------------------------------------
// Swagger 2.0 -> OpenAPI 3 normalisation
// ---------------------------------------------------------------------------

/// Schema for a non-body Swagger 2 parameter (type/format/items/enum live on the param).
fn swagger_param_schema(p: &Value) -> Value {
    let mut m = serde_json::Map::new();
    for k in [
        "type",
        "format",
        "items",
        "enum",
        "default",
        "example",
        "description",
        "minimum",
        "maximum",
        "pattern",
    ] {
        if let Some(v) = p.get(k) {
            m.insert(k.to_string(), v.clone());
        }
    }
    if m.is_empty() {
        m.insert("type".into(), json!("string"));
    }
    Value::Object(m)
}

/// Convert a Swagger 2.0 document into the OpenAPI 3 shape the importer understands.
/// Returns the input unchanged when it is not Swagger 2.
pub fn swagger2_to_openapi(root: Value) -> Value {
    if root.get("swagger").and_then(|s| s.as_str()) != Some("2.0") {
        return root;
    }
    let host = root
        .get("host")
        .and_then(|h| h.as_str())
        .unwrap_or("localhost");
    let base = root
        .get("basePath")
        .and_then(|b| b.as_str())
        .unwrap_or("")
        .trim_end_matches('/')
        .to_string();
    let scheme = root
        .get("schemes")
        .and_then(|s| s.as_array())
        .and_then(|a| a.first())
        .and_then(|s| s.as_str())
        .unwrap_or("https");
    let server = if host.contains("://") {
        host.to_string()
    } else {
        format!("{scheme}://{host}{base}")
    };
    let mut out_paths = serde_json::Map::new();
    if let Some(paths) = root.get("paths").and_then(|p| p.as_object()) {
        for (path, item) in paths {
            let mut out_item = serde_json::Map::new();
            if let Some(ops) = item.as_object() {
                let path_level_params = ops.get("parameters").cloned();
                for (method, op) in ops {
                    if !matches!(
                        method.as_str(),
                        "get" | "post" | "put" | "patch" | "delete" | "head" | "options"
                    ) {
                        continue;
                    }
                    let mut new_op = op.clone();
                    let mut all_params: Vec<Value> = Vec::new();
                    let op_params = op.get("parameters");
                    for src in [path_level_params.as_ref(), op_params] {
                        if let Some(Value::Array(a)) = src {
                            all_params.extend(a.iter().cloned());
                        }
                    }
                    let mut params_out: Vec<Value> = Vec::new();
                    let mut body_schema: Option<Value> = None;
                    let mut form_props = serde_json::Map::new();
                    let mut form_required: Vec<Value> = Vec::new();
                    let mut has_form = false;
                    for mut p in all_params {
                        // Preserve Swagger 2 vendor `x-example` as an OpenAPI `example`.
                        if p.get("example").is_none() {
                            if let Some(xe) = p.get("x-example").cloned() {
                                if let Some(obj) = p.as_object_mut() {
                                    obj.insert("example".into(), xe);
                                }
                            }
                        }
                        let loc = p.get("in").and_then(|i| i.as_str()).unwrap_or("");
                        match loc {
                            "body" => {
                                body_schema = Some(
                                    p.get("schema")
                                        .cloned()
                                        .unwrap_or(json!({"type": "object"})),
                                );
                            }
                            "formData" => {
                                has_form = true;
                                let name = p
                                    .get("name")
                                    .and_then(|n| n.as_str())
                                    .unwrap_or("field")
                                    .to_string();
                                let sch = p
                                    .get("schema")
                                    .cloned()
                                    .unwrap_or_else(|| swagger_param_schema(&p));
                                form_props.insert(name.clone(), sch);
                                if p.get("required").and_then(|r| r.as_bool()).unwrap_or(false) {
                                    form_required.push(Value::String(name));
                                }
                            }
                            _ => {
                                let mut np = p.clone();
                                if np.get("schema").is_none() {
                                    let sch = swagger_param_schema(&p);
                                    if let Some(obj) = np.as_object_mut() {
                                        obj.insert("schema".into(), sch);
                                    }
                                }
                                params_out.push(np);
                            }
                        }
                    }
                    if let Some(obj) = new_op.as_object_mut() {
                        obj.remove("parameters");
                        if !params_out.is_empty() {
                            obj.insert("parameters".into(), Value::Array(params_out));
                        }
                        obj.remove("consumes");
                        if has_form {
                            obj.insert(
                                "requestBody".into(),
                                json!({ "content": { "application/x-www-form-urlencoded": { "schema": {
                                    "type": "object", "properties": form_props, "required": form_required
                                } } } }),
                            );
                        } else if let Some(bs) = body_schema {
                            obj.insert(
                                "requestBody".into(),
                                json!({ "content": { "application/json": { "schema": bs } } }),
                            );
                        }
                    }
                    out_item.insert(method.clone(), new_op);
                }
            }
            out_paths.insert(path.clone(), Value::Object(out_item));
        }
    }
    let mut oa = json!({
        "openapi": "3.0.0",
        "info": root.get("info").cloned().unwrap_or_else(|| json!({})),
        "servers": [{ "url": server }],
        "paths": Value::Object(out_paths),
    });
    if let Some(defs) = root.get("definitions").cloned() {
        oa["components"] = json!({ "schemas": defs });
    }
    let text = serde_json::to_string(&oa)
        .unwrap_or_default()
        .replace("#/definitions/", "#/components/schemas/");
    serde_json::from_str(&text).unwrap_or(oa)
}

// ---------------------------------------------------------------------------
// HAR 1.2 import
// ---------------------------------------------------------------------------

fn decode_component(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hv = |c: u8| -> Option<u8> {
                match c {
                    b'0'..=b'9' => Some(c - b'0'),
                    b'a'..=b'f' => Some(c - b'a' + 10),
                    b'A'..=b'F' => Some(c - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(h), Some(l)) = (hv(b[i + 1]), hv(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Import a HAR 1.2 (browser devtools / proxy export) JSON file as a collection.
pub fn import_har(text: &str) -> Result<Collection, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| format!("Not valid JSON: {e}"))?;
    let entries = root
        .pointer("/log/entries")
        .and_then(|e| e.as_array())
        .ok_or("No log.entries in this HAR file")?;
    let creator = root
        .pointer("/log/creator/name")
        .and_then(|n| n.as_str())
        .map(|n| format!("{n} HAR"))
        .unwrap_or_else(|| "Imported HAR".into());
    let mut col = Collection::new(&creator);
    for (i, e) in entries.iter().enumerate() {
        let Some(req) = e.get("request") else {
            continue;
        };
        let raw_url = req.get("url").and_then(|u| u.as_str()).unwrap_or("");
        if raw_url.trim().is_empty() {
            continue;
        }
        let method = method_from_str(req.get("method").and_then(|m| m.as_str()).unwrap_or("GET"))
            .unwrap_or(Method::GET);
        let (url, query) = match raw_url.split_once('?') {
            Some((u, q)) => (u.to_string(), Some(q.to_string())),
            None => (raw_url.to_string(), None),
        };
        let leaf = url
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_string();
        let mut spec = RequestSpec {
            method,
            url,
            auth: Auth::None,
            ..Default::default()
        };
        if let Some(q) = query {
            for pair in q.split('&') {
                if pair.is_empty() {
                    continue;
                }
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                spec.params
                    .push(Kv::new(&decode_component(k), &decode_component(v)));
            }
        }
        spec.params.push(Kv::blank());
        if let Some(hs) = req.get("headers").and_then(|h| h.as_array()) {
            for h in hs {
                let name = h.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let val = h.get("value").and_then(|v| v.as_str()).unwrap_or("");
                if name.trim().is_empty() || name.starts_with(':') {
                    continue; // skip HTTP/2 pseudo headers
                }
                spec.headers.push(Kv::new(name, val));
            }
        }
        if !spec.headers.is_empty() {
            spec.headers.push(Kv::blank());
        }
        if let Some(pd) = req.get("postData") {
            let mime = pd
                .get("mimeType")
                .and_then(|m| m.as_str())
                .unwrap_or("")
                .to_lowercase();
            let body_text = pd
                .get("text")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_string();
            if mime.contains("x-www-form-urlencoded") {
                let mut rows: Vec<Kv> = Vec::new();
                if let Some(ps) = pd.get("params").and_then(|p| p.as_array()) {
                    for p in ps {
                        rows.push(Kv::new(
                            p.get("name").and_then(|n| n.as_str()).unwrap_or(""),
                            p.get("value").and_then(|v| v.as_str()).unwrap_or(""),
                        ));
                    }
                }
                if rows.is_empty() && !body_text.is_empty() {
                    for pair in body_text.split('&') {
                        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                        rows.push(Kv::new(&decode_component(k), &decode_component(v)));
                    }
                }
                rows.push(Kv::blank());
                spec.body = Body::UrlEncoded { rows };
            } else if mime.contains("json")
                || body_text.trim_start().starts_with('{')
                || body_text.trim_start().starts_with('[')
            {
                if !body_text.is_empty() {
                    spec.body = Body::Raw {
                        lang: RawLang::Json,
                        text: body_text,
                    };
                }
            } else if !body_text.is_empty() {
                spec.body = Body::Raw {
                    lang: RawLang::Text,
                    text: body_text,
                };
            }
        }
        let base_name = if leaf.is_empty() || leaf.contains("://") {
            format!("Request {}", i + 1)
        } else {
            truncate_chars_ie(&leaf, 36)
        };
        spec.name = format!("{} {}", method.as_str(), base_name);
        col.items.push(Node::Request(SavedRequest::new(spec)));
    }
    if col.items.is_empty() {
        return Err("HAR file has no entries with requests".into());
    }
    Ok(col)
}

fn truncate_chars_ie(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n).collect()
    }
}

#[cfg(test)]
mod more_tests {
    use super::*;

    #[test]
    fn swagger2_import() {
        let doc = r##"{
          "swagger": "2.0",
          "info": {"title": "Legacy API", "description": "old style"},
          "host": "legacy.test",
          "basePath": "/v2",
          "schemes": ["https"],
          "paths": {
            "/pets/{petId}": {
              "get": {
                "summary": "Get pet",
                "parameters": [
                  {"name": "petId", "in": "path", "required": true, "type": "string"},
                  {"name": "verbose", "in": "query", "type": "boolean", "default": true}
                ],
                "responses": {"200": {"description": "ok"}}
              },
              "post": {
                "summary": "Update pet",
                "parameters": [
                  {"name": "petId", "in": "path", "type": "string"},
                  {"name": "body", "in": "body", "schema": {"$ref": "#/definitions/Pet"}}
                ]
              }
            },
            "/pets/{petId}/photo": {
              "post": {
                "summary": "Upload photo",
                "parameters": [
                  {"name": "petId", "in": "path", "type": "string"},
                  {"name": "caption", "in": "formData", "type": "string"},
                  {"name": "file", "in": "formData", "type": "file", "required": true}
                ]
              }
            }
          },
          "definitions": {
            "Pet": {"type": "object", "properties": {"name": {"type": "string"}, "age": {"type": "integer"}}}
          }
        }"##;
        let col = import_openapi(doc).unwrap();
        assert_eq!(col.name, "Legacy API");
        assert_eq!(
            col.variables[0],
            Kv::new("base_url", "https://legacy.test/v2")
        );
        let reqs = col.all_requests();
        assert_eq!(reqs.len(), 3);
        let get = reqs.iter().find(|r| r.spec.name == "GET Get pet").unwrap();
        assert_eq!(get.spec.url, "{{base_url}}/pets/:petId");
        assert_eq!(active_kv(&get.spec.params), vec![("verbose", "true")]);
        assert_eq!(get.spec.path_vars, vec![Kv::new("petId", "")]);
        let post = reqs
            .iter()
            .find(|r| r.spec.name == "POST Update pet")
            .unwrap();
        let Body::Raw { text, .. } = &post.spec.body else {
            panic!("raw body expected")
        };
        let v: Value = serde_json::from_str(text).unwrap();
        assert_eq!(v["name"], "string");
        assert_eq!(v["age"], 0);
        let photo = reqs
            .iter()
            .find(|r| r.spec.name == "POST Upload photo")
            .unwrap();
        let Body::UrlEncoded { rows } = &photo.spec.body else {
            panic!("form body expected")
        };
        assert_eq!(
            active_kv(rows),
            vec![("caption", "string"), ("file", "string")]
        );
    }

    #[test]
    fn har_import_builds_requests() {
        let har = r##"{
          "log": {
            "creator": {"name": "Chrome DevTools"},
            "entries": [
              {"request": {
                "method": "GET",
                "url": "https://api.test/users?page=2&q=a%20b",
                "headers": [{"name": ":authority", "value": "api.test"}, {"name": "Accept", "value": "application/json"}]
              }},
              {"request": {
                "method": "POST",
                "url": "https://api.test/users",
                "headers": [{"name": "Content-Type", "value": "application/json"}],
                "postData": {"mimeType": "application/json", "text": "{\"name\":\"Ada\"}"}
              }},
              {"request": {
                "method": "POST",
                "url": "https://api.test/login",
                "postData": {"mimeType": "application/x-www-form-urlencoded", "params": [{"name": "user", "value": "a"}, {"name": "pw", "value": "b"}]}
              }}
            ]
          }
        }"##;
        let col = import_har(har).unwrap();
        assert_eq!(col.name, "Chrome DevTools HAR");
        let reqs = col.all_requests();
        assert_eq!(reqs.len(), 3);
        let get = reqs.iter().find(|r| r.spec.method == Method::GET).unwrap();
        assert_eq!(get.spec.url, "https://api.test/users");
        assert_eq!(
            active_kv(&get.spec.params),
            vec![("page", "2"), ("q", "a b")]
        );
        assert_eq!(
            active_kv(&get.spec.headers),
            vec![("Accept", "application/json")]
        );
        let post = reqs
            .iter()
            .find(|r| r.spec.method == Method::POST && r.spec.url == "https://api.test/users")
            .unwrap();
        assert_eq!(
            post.spec.body,
            Body::Raw {
                lang: RawLang::Json,
                text: "{\"name\":\"Ada\"}".into()
            }
        );
        let login = reqs
            .iter()
            .find(|r| r.spec.url == "https://api.test/login")
            .unwrap();
        let Body::UrlEncoded { rows } = &login.spec.body else {
            panic!()
        };
        assert_eq!(active_kv(rows), vec![("user", "a"), ("pw", "b")]);
        assert!(import_har("{\"log\":{\"entries\":[]}}").is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postman_export_import_roundtrip() {
        let mut col = Collection::new("Roundtrip");
        col.description = "desc".into();
        col.variables.push(Kv::new("base", "http://x"));
        col.auth = Auth::Bearer { token: "t0".into() };
        let mut folder = Folder::new("Users");
        let spec = RequestSpec {
            name: "Create user".into(),
            description: "makes a user".into(),
            method: Method::POST,
            url: "https://api.test/users/:id".into(),
            params: vec![Kv::new("dry", "1"), Kv::blank()],
            path_vars: vec![Kv::new("id", "7")],
            headers: vec![Kv::new("X-A", "b"), Kv::blank()],
            body: Body::Raw {
                lang: RawLang::Json,
                text: "{\"a\":1}".into(),
            },
            auth: Auth::ApiKey {
                key: "X-Key".into(),
                value: "v".into(),
                location: ApiKeyLocation::Query,
            },
            scripts: Scripts {
                pre_request: "// pre\nconsole.log('pre');".into(),
                post_response: "pm.test('ok', function(){});".into(),
            },
        };
        let mut saved = SavedRequest::new(spec.clone());
        saved.examples.push(Example::new(
            "ok",
            spec.clone(),
            ExampleResponse {
                status: 201,
                status_text: "Created".into(),
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: "{\"id\":7}".into(),
                duration_ms: 0,
                size: 8,
            },
        ));
        folder.items.push(Node::Request(saved));
        col.items.push(Node::Folder(folder));
        col.items.push(Node::Request(SavedRequest::new(RequestSpec {
            name: "Ping".into(),
            method: Method::GET,
            url: "https://api.test/ping".into(),
            body: Body::UrlEncoded {
                rows: vec![Kv::new("a", "1"), Kv::blank()],
            },
            auth: Auth::Basic {
                username: "u".into(),
                password: "p".into(),
            },
            ..Default::default()
        })));

        let exported = export_postman_collection(&col);
        let v: Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(
            v["info"]["schema"],
            "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
        );
        let back = import_postman_collection(&exported).unwrap();
        assert_eq!(back.name, "Roundtrip");
        assert_eq!(back.auth, Auth::Bearer { token: "t0".into() });
        assert_eq!(back.variables.len(), 1);
        assert_eq!(back.items.len(), 2);
        let reqs = back.all_requests();
        assert_eq!(reqs.len(), 2);
        let r = reqs.iter().find(|r| r.spec.name == "Create user").unwrap();
        assert_eq!(r.spec.method, Method::POST);
        assert_eq!(r.spec.url, "https://api.test/users/:id");
        assert_eq!(r.spec.path_vars, vec![Kv::new("id", "7")]);
        assert_eq!(active_kv(&r.spec.params), vec![("dry", "1")]);
        assert_eq!(active_kv(&r.spec.headers), vec![("X-A", "b")]);
        assert_eq!(
            r.spec.body,
            Body::Raw {
                lang: RawLang::Json,
                text: "{\"a\":1}".into()
            }
        );
        assert_eq!(
            r.spec.auth,
            Auth::ApiKey {
                key: "X-Key".into(),
                value: "v".into(),
                location: ApiKeyLocation::Query
            }
        );
        assert_eq!(r.spec.scripts.pre_request, "// pre\nconsole.log('pre');");
        assert_eq!(r.spec.scripts.post_response, "pm.test('ok', function(){});");
        assert_eq!(r.examples.len(), 1);
        assert_eq!(r.examples[0].response.status, 201);
        let ping = reqs.iter().find(|r| r.spec.name == "Ping").unwrap();
        assert_eq!(
            ping.spec.body,
            Body::UrlEncoded {
                rows: vec![Kv::new("a", "1"), Kv::blank()]
            }
        );
        assert_eq!(
            ping.spec.auth,
            Auth::Basic {
                username: "u".into(),
                password: "p".into()
            }
        );
    }

    #[test]
    fn curl_import_json_and_form_and_query() {
        let spec = import_curl(
            "curl 'https://api.test/v1/items?page=2' -H 'Content-Type: application/json' -H \"X-Token: abc\" -d '{\"name\":\"x\"}'",
        )
        .unwrap();
        assert_eq!(spec.method, Method::POST);
        assert_eq!(spec.url, "https://api.test/v1/items");
        assert_eq!(active_kv(&spec.params), vec![("page", "2")]);
        assert_eq!(
            active_kv(&spec.headers),
            vec![("Content-Type", "application/json"), ("X-Token", "abc")]
        );
        assert_eq!(
            spec.body,
            Body::Raw {
                lang: RawLang::Json,
                text: "{\"name\":\"x\"}".into()
            }
        );

        let spec = import_curl("curl -X PUT -u alice:pw -F 'file=@/tmp/a.txt;type=text/plain' -F 'note=hi' https://api.test/upload").unwrap();
        assert_eq!(spec.method, Method::PUT);
        assert_eq!(
            spec.auth,
            Auth::Basic {
                username: "alice".into(),
                password: "pw".into()
            }
        );
        let Body::FormData { rows } = &spec.body else {
            panic!("formdata expected")
        };
        assert_eq!(rows[0].key, "file");
        assert!(rows[0].file);
        assert_eq!(rows[0].value, "/tmp/a.txt");
        assert_eq!(rows[0].content_type, "text/plain");
        assert_eq!(rows[1].key, "note");
        assert!(!rows[1].file);

        let spec = import_curl("curl -d 'a=1' -d 'b=two words' https://api.test/f").unwrap();
        assert_eq!(spec.method, Method::POST);
        let Body::UrlEncoded { rows } = &spec.body else {
            panic!("urlencoded expected")
        };
        assert_eq!(active_kv(rows), vec![("a", "1"), ("b", "two words")]);

        let spec = import_curl("curl -G --data-urlencode 'q=a b' https://api.test/search").unwrap();
        assert_eq!(spec.method, Method::GET);
        assert!(matches!(spec.body, Body::None));

        assert!(import_curl("curl -X POST").is_err());
    }

    #[test]
    fn curl_export_uses_vars_and_auth() {
        let mut bag = VarBag::default();
        bag.environment
            .insert("base".into(), "https://api.test".into());
        let spec = RequestSpec {
            method: Method::POST,
            url: "{{base}}/login".into(),
            headers: vec![Kv::new("Accept", "application/json")],
            body: Body::Raw {
                lang: RawLang::Json,
                text: "{\"u\":\"a\"}".into(),
            },
            auth: Auth::Bearer {
                token: "tok".into(),
            },
            ..Default::default()
        };
        let cmd = export_curl(
            &spec,
            &Auth::Bearer {
                token: "tok".into(),
            },
            &bag,
        );
        assert!(
            cmd.contains("curl -X POST 'https://api.test/login'"),
            "{cmd}"
        );
        assert!(cmd.contains("-H 'Authorization: Bearer tok'"));
        assert!(cmd.contains("--data-raw '{\"u\":\"a\"}'"));
    }

    #[test]
    fn openapi_import_json_builds_requests() {
        let doc = r##"{
          "openapi": "3.0.0",
          "info": {"title": "Pet API", "description": "pets"},
          "servers": [{"url": "https://petstore.test/v1"}],
          "paths": {
            "/pets": {
              "get": {"summary": "List pets", "parameters": [{"name": "limit", "in": "query", "example": 10}]},
              "post": {
                "operationId": "createPet",
                "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/Pet"}}}}
              }
            },
            "/pets/{petId}": {
              "get": {"summary": "Get pet", "parameters": [{"name": "petId", "in": "path", "example": "42"}]}
            }
          },
          "components": {"schemas": {"Pet": {"type": "object", "properties": {"name": {"type": "string"}, "age": {"type": "integer"}, "tags": {"type": "array", "items": {"type": "string"}}}}}}
        }"##;
        let col = import_openapi(doc).unwrap();
        assert_eq!(col.name, "Pet API");
        assert_eq!(
            col.variables[0],
            Kv::new("base_url", "https://petstore.test/v1")
        );
        let reqs = col.all_requests();
        assert_eq!(reqs.len(), 3);
        let list = reqs
            .iter()
            .find(|r| r.spec.name == "GET List pets")
            .unwrap();
        assert_eq!(list.spec.url, "{{base_url}}/pets");
        assert_eq!(active_kv(&list.spec.params), vec![("limit", "10")]);
        let create = reqs
            .iter()
            .find(|r| r.spec.name == "POST createPet")
            .unwrap();
        let Body::Raw { text, .. } = &create.spec.body else {
            panic!()
        };
        let v: Value = serde_json::from_str(text).unwrap();
        assert_eq!(v["name"], "string");
        assert_eq!(v["age"], 0);
        assert_eq!(v["tags"][0], "string");
        let get = reqs.iter().find(|r| r.spec.name == "GET Get pet").unwrap();
        assert_eq!(get.spec.url, "{{base_url}}/pets/:petId");
        assert_eq!(get.spec.path_vars, vec![Kv::new("petId", "42")]);
    }

    #[test]
    fn openapi_import_yaml() {
        let doc = "openapi: 3.0.0\ninfo:\n  title: Mini\nservers:\n  - url: http://localhost:3000\npaths:\n  /ping:\n    get:\n      summary: Ping\n";
        let col = import_openapi(doc).unwrap();
        assert_eq!(col.name, "Mini");
        assert_eq!(col.all_requests()[0].spec.url, "{{base_url}}/ping");
    }

    #[test]
    fn environment_roundtrip() {
        let mut env = Environment::new("Staging");
        env.vars.push(Kv::new("base", "https://staging.test"));
        env.vars.push(Kv {
            enabled: false,
            key: "off".into(),
            value: "1".into(),
        });
        let json = export_environment(&env);
        let back = import_environment(&json).unwrap();
        assert_eq!(back.name, "Staging");
        assert_eq!(back.vars, env.vars);
    }
}

// ---------------------------------------------------------------------------
// OpenAPI 3.0 — export
// ---------------------------------------------------------------------------

fn openapi_templatize_path(path: &str) -> String {
    let chars: Vec<char> = path.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '{' && i + 1 < chars.len() && chars[i + 1] == '{' {
            let mut end = None;
            let mut k = i + 2;
            while k + 1 < chars.len() {
                if chars[k] == '}' && chars[k + 1] == '}' {
                    end = Some(k);
                    break;
                }
                k += 1;
            }
            if let Some(end) = end {
                let name: String = chars[i + 2..end]
                    .iter()
                    .collect::<String>()
                    .trim()
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || c == '_' {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect();
                out.push('{');
                out.push_str(if name.is_empty() { "var" } else { &name });
                out.push('}');
                i = end + 2;
                continue;
            }
        }
        if chars[i] == ':' && (i == 0 || chars[i - 1] == '/') {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j > i + 1 {
                out.push('{');
                out.extend(&chars[i + 1..j]);
                out.push('}');
                i = j;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Split a request URL into an OpenAPI path template + server base (scheme://host).
fn openapi_path_and_base(url: &str) -> (String, String) {
    let u = url.trim();
    let (raw_path, base) = if let Some((scheme, rest)) = u.split_once("://") {
        match rest.find('/') {
            Some(i) => (&rest[i..], format!("{scheme}://{}", &rest[..i])),
            None => ("/", format!("{scheme}://{rest}")),
        }
    } else {
        (u, String::new())
    };
    let path_only = raw_path
        .split('?')
        .next()
        .unwrap_or(raw_path)
        .split('#')
        .next()
        .unwrap_or(raw_path);
    let with_slash = if path_only.is_empty() {
        "/".to_string()
    } else if path_only.starts_with('/') {
        path_only.to_string()
    } else {
        format!("/{path_only}")
    };
    (openapi_templatize_path(&with_slash), base)
}

fn openapi_body(body: &Body) -> Option<Value> {
    match body {
        Body::None => None,
        Body::Raw { lang, text } => {
            let ct = match lang {
                RawLang::Json => "application/json",
                RawLang::Xml => "application/xml",
                RawLang::Html => "text/html",
                RawLang::JavaScript => "application/javascript",
                RawLang::Text => "text/plain",
            };
            let (schema, example) = if matches!(lang, RawLang::Json) {
                (
                    json!({"type": "object"}),
                    serde_json::from_str::<Value>(text)
                        .unwrap_or_else(|_| Value::String(text.clone())),
                )
            } else {
                (json!({"type": "string"}), Value::String(text.clone()))
            };
            Some(json!({"content": { ct: {"schema": schema, "example": example} }}))
        }
        Body::UrlEncoded { rows } => {
            let mut props = serde_json::Map::new();
            let mut ex = serde_json::Map::new();
            for r in rows
                .iter()
                .filter(|r| r.enabled && !r.key.trim().is_empty())
            {
                props.insert(r.key.trim().to_string(), json!({"type": "string"}));
                ex.insert(r.key.trim().to_string(), Value::String(r.value.clone()));
            }
            Some(json!({
                "content": {
                    "application/x-www-form-urlencoded": {
                        "schema": {"type": "object", "properties": Value::Object(props)},
                        "example": Value::Object(ex)
                    }
                }
            }))
        }
        Body::FormData { rows } => {
            let mut props = serde_json::Map::new();
            for r in rows
                .iter()
                .filter(|r| r.enabled && !r.key.trim().is_empty())
            {
                if r.file {
                    props.insert(
                        r.key.trim().to_string(),
                        json!({"type": "string", "format": "binary"}),
                    );
                } else {
                    props.insert(r.key.trim().to_string(), json!({"type": "string"}));
                }
            }
            Some(json!({
                "content": {
                    "multipart/form-data": {
                        "schema": {"type": "object", "properties": Value::Object(props)}
                    }
                }
            }))
        }
        Body::File { path } => Some(json!({
            "content": {
                "application/octet-stream": {
                    "schema": {"type": "string", "format": "binary"},
                    "example": path
                }
            }
        })),
        Body::Graphql { query, variables } => {
            let vars = serde_json::from_str::<Value>(variables).unwrap_or(Value::Null);
            Some(json!({
                "content": {
                    "application/json": {
                        "schema": {"type": "object"},
                        "example": {"query": query, "variables": vars}
                    }
                }
            }))
        }
    }
}

/// Export a collection as an OpenAPI 3.0.3 document (JSON).
pub fn export_openapi_collection(col: &Collection) -> String {
    let mut paths = serde_json::Map::new();
    let mut server_base: Option<String> = None;
    for req in col.all_requests() {
        let spec = &req.spec;
        let (path, base) = openapi_path_and_base(&spec.url);
        if server_base.is_none() && !base.is_empty() {
            server_base = Some(base);
        }
        let mut params: Vec<Value> = Vec::new();
        for p in spec
            .path_vars
            .iter()
            .filter(|k| k.enabled && !k.key.trim().is_empty())
        {
            params.push(json!({
                "name": p.key.trim(), "in": "path", "required": true,
                "schema": {"type": "string"}, "example": p.value
            }));
        }
        for p in spec
            .params
            .iter()
            .filter(|k| k.enabled && !k.key.trim().is_empty())
        {
            params.push(json!({
                "name": p.key.trim(), "in": "query", "required": false,
                "schema": {"type": "string"}, "example": p.value
            }));
        }
        for h in spec
            .headers
            .iter()
            .filter(|k| k.enabled && !k.key.trim().is_empty())
        {
            params.push(json!({
                "name": h.key.trim(), "in": "header", "required": false,
                "schema": {"type": "string"}, "example": h.value
            }));
        }
        let mut op = serde_json::Map::new();
        let summary = if spec.name.trim().is_empty() {
            format!("{} {}", spec.method.as_str(), path)
        } else {
            spec.name.clone()
        };
        op.insert("summary".into(), Value::String(summary));
        if !spec.description.trim().is_empty() {
            op.insert(
                "description".into(),
                Value::String(spec.description.clone()),
            );
        }
        if !params.is_empty() {
            op.insert("parameters".into(), Value::Array(params));
        }
        if let Some(rb) = openapi_body(&spec.body) {
            op.insert("requestBody".into(), rb);
        }
        let mut responses = serde_json::Map::new();
        for ex in req.examples.iter().take(6) {
            let code = if ex.response.status >= 100 {
                ex.response.status.to_string()
            } else {
                "200".to_string()
            };
            let ct = ex
                .response
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                .map(|(_, v)| {
                    v.split(';')
                        .next()
                        .unwrap_or("application/json")
                        .trim()
                        .to_string()
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "application/json".to_string());
            let is_json = ct.contains("json");
            let body_val = if is_json {
                serde_json::from_str::<Value>(&ex.response.body)
                    .unwrap_or_else(|_| Value::String(ex.response.body.clone()))
            } else {
                Value::String(ex.response.body.clone())
            };
            let schema = if is_json {
                json!({"type": "object"})
            } else {
                json!({"type": "string"})
            };
            let mut content = serde_json::Map::new();
            content.insert(ct, json!({"schema": schema, "example": body_val}));
            responses.insert(
                code,
                json!({
                    "description": if ex.name.trim().is_empty() { "Example response".to_string() } else { ex.name.clone() },
                    "content": Value::Object(content)
                }),
            );
        }
        if responses.is_empty() {
            responses.insert("200".into(), json!({"description": "Successful response"}));
        }
        op.insert("responses".into(), Value::Object(responses));

        let entry = paths
            .entry(path)
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Value::Object(map) = entry {
            map.insert(spec.method.as_str().to_ascii_lowercase(), Value::Object(op));
        }
    }
    let servers = match server_base {
        Some(base) => json!([{"url": base}]),
        None => json!([{"url": "http://localhost"}]),
    };
    let title = if col.name.trim().is_empty() {
        "ApiForge Collection"
    } else {
        col.name.as_str()
    };
    let doc = json!({
        "openapi": "3.0.3",
        "info": {
            "title": title,
            "version": "1.0.0",
            "description": col.description
        },
        "servers": servers,
        "paths": Value::Object(paths)
    });
    serde_json::to_string_pretty(&doc).unwrap_or_else(|_| doc.to_string())
}

// ---------------------------------------------------------------------------
// Swagger 2.0 — export
// ---------------------------------------------------------------------------

/// Derive `(schemes, host, basePath)` from the collection `base_url` variable
/// or the first absolute request URL.
fn swagger2_server_parts(col: &Collection) -> (Vec<String>, String, String) {
    let base_var = col
        .variables
        .iter()
        .find(|v| {
            v.enabled
                && v.key.trim() == "base_url"
                && !v.value.contains("{{")
                && v.value.contains("://")
        })
        .map(|v| v.value.trim().to_string());
    let (raw, allow_path) = match base_var {
        Some(v) => (v, true),
        None => match col.all_requests().iter().find_map(|r| {
            let u = r.spec.url.trim();
            if u.contains("://") && !u.starts_with("{{") {
                Some(u.to_string())
            } else {
                None
            }
        }) {
            Some(v) => (v, false),
            None => return (vec!["http".into()], "localhost".into(), "/".into()),
        },
    };
    let (scheme, rest) = raw.split_once("://").unwrap_or(("http", raw.as_str()));
    let scheme = if scheme.trim().is_empty() {
        "https".to_string()
    } else {
        scheme.trim().to_ascii_lowercase()
    };
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let path_only = path.split('?').next().unwrap_or(path);
    let mut base = if allow_path {
        path_only.trim_end_matches('/').to_string()
    } else {
        String::new()
    };
    if base.is_empty() {
        base = "/".into();
    } else if !base.starts_with('/') {
        base = format!("/{base}");
    }
    let host = if host.trim().is_empty() {
        "localhost".to_string()
    } else {
        host.to_string()
    };
    (vec![scheme], host, base)
}

fn swagger2_strip_base(path: &str, base_path: &str) -> String {
    if base_path != "/" {
        if let Some(rest) = path.strip_prefix(base_path) {
            if rest.is_empty() {
                return "/".into();
            }
            if rest.starts_with('/') {
                return rest.to_string();
            }
        }
    }
    if path.is_empty() {
        "/".into()
    } else {
        path.to_string()
    }
}

/// Infer a Swagger 2 schema from a JSON example value.
fn swagger2_schema_from_value(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut props = serde_json::Map::new();
            let mut required = Vec::new();
            for (k, val) in map {
                props.insert(k.clone(), swagger2_schema_from_value(val));
                if !val.is_null() {
                    required.push(Value::String(k.clone()));
                }
            }
            let mut s = serde_json::Map::new();
            s.insert("type".into(), json!("object"));
            if !props.is_empty() {
                s.insert("properties".into(), Value::Object(props));
                s.insert("required".into(), Value::Array(required));
            }
            Value::Object(s)
        }
        Value::Array(arr) => {
            let items = arr
                .first()
                .map(swagger2_schema_from_value)
                .unwrap_or_else(|| json!({"type": "string"}));
            json!({"type": "array", "items": items})
        }
        Value::String(_) => json!({"type": "string"}),
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                json!({"type": "integer"})
            } else {
                json!({"type": "number"})
            }
        }
        Value::Bool(_) => json!({"type": "boolean"}),
        Value::Null => json!({"type": "object"}),
    }
}

fn swagger2_body_param(value: &Value) -> Value {
    let mut schema = swagger2_schema_from_value(value);
    if let Some(obj) = schema.as_object_mut() {
        // Carry the example alongside the inferred schema so round-trips keep values.
        obj.insert("example".into(), value.clone());
    }
    json!({
        "name": "body",
        "in": "body",
        "required": true,
        "schema": schema
    })
}

fn swagger2_non_body_param(name: &str, location: &str, required: bool, value: &str) -> Value {
    let mut p = serde_json::Map::new();
    p.insert("name".into(), Value::String(name.to_string()));
    p.insert("in".into(), Value::String(location.to_string()));
    p.insert("required".into(), Value::Bool(required));
    p.insert("type".into(), Value::String("string".into()));
    if !value.is_empty() {
        p.insert("x-example".into(), Value::String(value.to_string()));
        if location != "path" {
            p.insert("default".into(), Value::String(value.to_string()));
        }
    }
    Value::Object(p)
}

/// Export a collection as a Swagger 2.0 document (JSON).
pub fn export_swagger2_collection(col: &Collection) -> String {
    let (schemes, host, base_path) = swagger2_server_parts(col);
    let mut paths = serde_json::Map::new();
    for req in col.all_requests() {
        let spec = &req.spec;
        let (raw_path, _) = openapi_path_and_base(&spec.url);
        let path = swagger2_strip_base(&raw_path, &base_path);
        let mut params: Vec<Value> = Vec::new();
        for p in spec
            .path_vars
            .iter()
            .filter(|k| k.enabled && !k.key.trim().is_empty())
        {
            params.push(swagger2_non_body_param(
                p.key.trim(),
                "path",
                true,
                p.value.trim(),
            ));
        }
        for p in spec
            .params
            .iter()
            .filter(|k| k.enabled && !k.key.trim().is_empty())
        {
            params.push(swagger2_non_body_param(
                p.key.trim(),
                "query",
                false,
                p.value.trim(),
            ));
        }
        for h in spec
            .headers
            .iter()
            .filter(|k| k.enabled && !k.key.trim().is_empty())
        {
            params.push(swagger2_non_body_param(
                h.key.trim(),
                "header",
                false,
                h.value.trim(),
            ));
        }

        let mut consumes: Option<Vec<String>> = None;
        match &spec.body {
            Body::None => {}
            Body::Raw { lang, text } => {
                if !text.trim().is_empty() {
                    let ct = match lang {
                        RawLang::Json => "application/json",
                        RawLang::Xml => "application/xml",
                        RawLang::Html => "text/html",
                        RawLang::JavaScript => "application/javascript",
                        RawLang::Text => "text/plain",
                    };
                    consumes = Some(vec![ct.to_string()]);
                    let body_param = if matches!(lang, RawLang::Json) {
                        match serde_json::from_str::<Value>(text) {
                            Ok(v) => swagger2_body_param(&v),
                            Err(_) => json!({
                                "name": "body", "in": "body", "required": true,
                                "schema": {"type": "string", "example": text}
                            }),
                        }
                    } else {
                        json!({
                            "name": "body", "in": "body", "required": true,
                            "schema": {"type": "string", "example": text}
                        })
                    };
                    params.push(body_param);
                }
            }
            Body::UrlEncoded { rows } => {
                let active: Vec<&Kv> = rows
                    .iter()
                    .filter(|r| r.enabled && !r.key.trim().is_empty())
                    .collect();
                if !active.is_empty() {
                    consumes = Some(vec!["application/x-www-form-urlencoded".into()]);
                    for r in active {
                        params.push(swagger2_non_body_param(
                            r.key.trim(),
                            "formData",
                            false,
                            r.value.trim(),
                        ));
                    }
                }
            }
            Body::FormData { rows } => {
                let active: Vec<&FormPart> = rows
                    .iter()
                    .filter(|r| r.enabled && !r.key.trim().is_empty())
                    .collect();
                if !active.is_empty() {
                    consumes = Some(vec!["multipart/form-data".into()]);
                    for r in active {
                        if r.file {
                            params.push(json!({
                                "name": r.key.trim(),
                                "in": "formData",
                                "required": false,
                                "type": "file"
                            }));
                        } else {
                            params.push(swagger2_non_body_param(
                                r.key.trim(),
                                "formData",
                                false,
                                r.value.trim(),
                            ));
                        }
                    }
                }
            }
            Body::File { path: file_path } => {
                consumes = Some(vec!["application/octet-stream".into()]);
                params.push(json!({
                    "name": "body", "in": "body", "required": true,
                    "schema": {"type": "string", "format": "binary", "example": file_path}
                }));
            }
            Body::Graphql { query, variables } => {
                let vars = serde_json::from_str::<Value>(variables).unwrap_or(Value::Null);
                let example = json!({"query": query, "variables": vars});
                consumes = Some(vec!["application/json".into()]);
                params.push(swagger2_body_param(&example));
            }
        }

        let mut op = serde_json::Map::new();
        let summary = if spec.name.trim().is_empty() {
            format!("{} {}", spec.method.as_str(), path)
        } else {
            spec.name.clone()
        };
        op.insert("summary".into(), Value::String(summary));
        if !spec.description.trim().is_empty() {
            op.insert(
                "description".into(),
                Value::String(spec.description.clone()),
            );
        }
        if let Some(c) = consumes {
            op.insert("consumes".into(), json!(c));
        }
        if !params.is_empty() {
            op.insert("parameters".into(), Value::Array(params));
        }

        let mut responses = serde_json::Map::new();
        let mut produces: Vec<String> = Vec::new();
        for ex in req.examples.iter().take(6) {
            let code = if ex.response.status >= 100 {
                ex.response.status.to_string()
            } else {
                "200".to_string()
            };
            let ct = ex
                .response
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                .map(|(_, v)| {
                    v.split(';')
                        .next()
                        .unwrap_or("application/json")
                        .trim()
                        .to_string()
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "application/json".to_string());
            if !produces.contains(&ct) {
                produces.push(ct.clone());
            }
            let is_json = ct.contains("json");
            let body_val = if is_json {
                serde_json::from_str::<Value>(&ex.response.body)
                    .unwrap_or_else(|_| Value::String(ex.response.body.clone()))
            } else {
                Value::String(ex.response.body.clone())
            };
            let schema = if is_json {
                json!({"type": "object"})
            } else {
                json!({"type": "string"})
            };
            let mut examples = serde_json::Map::new();
            examples.insert(ct, body_val);
            responses.insert(
                code,
                json!({
                    "description": if ex.name.trim().is_empty() { "Example response".to_string() } else { ex.name.clone() },
                    "schema": schema,
                    "examples": Value::Object(examples)
                }),
            );
        }
        if responses.is_empty() {
            responses.insert("200".into(), json!({"description": "Successful response"}));
        }
        if produces.is_empty() {
            produces.push("application/json".to_string());
        }
        op.insert("produces".into(), json!(produces));
        op.insert("responses".into(), Value::Object(responses));

        let entry = paths
            .entry(path)
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Value::Object(map) = entry {
            map.insert(spec.method.as_str().to_ascii_lowercase(), Value::Object(op));
        }
    }
    let title = if col.name.trim().is_empty() {
        "ApiForge Collection"
    } else {
        col.name.as_str()
    };
    let doc = json!({
        "swagger": "2.0",
        "info": {
            "title": title,
            "version": "1.0.0",
            "description": col.description
        },
        "host": host,
        "basePath": base_path,
        "schemes": schemes,
        "paths": Value::Object(paths)
    });
    serde_json::to_string_pretty(&doc).unwrap_or_else(|_| doc.to_string())
}

// ---------------------------------------------------------------------------
// Insomnia — import (JSON exports v3/v4 and YAML exports v5)
// ---------------------------------------------------------------------------

struct InsomniaGroup {
    id: String,
    name: String,
    parent: Option<String>,
}

struct InsomniaReq {
    parent: Option<String>,
    spec: RequestSpec,
}

fn ins_str(v: &Value, names: &[&str]) -> String {
    names
        .iter()
        .find_map(|n| v.get(*n).and_then(|x| x.as_str()))
        .unwrap_or("")
        .to_string()
}

fn ins_disabled(v: &Value) -> bool {
    ["disabled", "isDisabled"]
        .iter()
        .any(|n| v.get(*n).and_then(|x| x.as_bool()).unwrap_or(false))
}

fn build_insomnia_nodes(
    parent: Option<&str>,
    groups: &[InsomniaGroup],
    reqs: &[InsomniaReq],
    depth: usize,
) -> Vec<Node> {
    let mut items: Vec<Node> = Vec::new();
    for g in groups.iter().filter(|g| g.parent.as_deref() == parent) {
        let mut folder = Folder::new(&g.name);
        if depth < 30 {
            folder.items = build_insomnia_nodes(Some(&g.id), groups, reqs, depth + 1);
        }
        items.push(Node::Folder(folder));
    }
    for r in reqs.iter().filter(|r| r.parent.as_deref() == parent) {
        items.push(Node::Request(SavedRequest::new(r.spec.clone())));
    }
    items
}

/// Import an Insomnia export (JSON v3/v4 or YAML v5). Returns the collection plus
/// any sub-environments found in the export.
pub fn import_insomnia_with_envs(text: &str) -> Result<(Collection, Vec<Environment>), String> {
    let val: Value = serde_json::from_str(text)
        .or_else(|_| serde_yaml::from_str::<Value>(text))
        .map_err(|e| format!("Not valid Insomnia JSON/YAML: {e}"))?;
    let resources = val
        .get("resources")
        .and_then(|r| r.as_array())
        .ok_or("Not an Insomnia export (missing `resources` array)")?;
    let mut col_name = String::new();
    let mut groups: Vec<InsomniaGroup> = Vec::new();
    let mut reqs: Vec<InsomniaReq> = Vec::new();
    let mut envs: Vec<Environment> = Vec::new();
    for r in resources {
        if !r.is_object() {
            continue;
        }
        let ty = ins_str(r, &["_type", "type"]).to_ascii_lowercase();
        let id = ins_str(r, &["_id", "id"]);
        let name = ins_str(r, &["name"]);
        let parent = r
            .get("parentId")
            .or_else(|| r.get("parent_id"))
            .and_then(|p| p.as_str())
            .filter(|s| !s.is_empty())
            .map(String::from);
        match ty.as_str() {
            "workspace" => {
                if col_name.is_empty() && !name.trim().is_empty() {
                    col_name = name;
                }
            }
            "request_group" | "folder" => {
                if !id.is_empty() {
                    groups.push(InsomniaGroup {
                        id,
                        name: if name.trim().is_empty() {
                            "Folder".into()
                        } else {
                            name
                        },
                        parent,
                    });
                }
            }
            "environment" => {
                if let Some(Value::Object(data)) = r.get("data") {
                    let mut vars: Vec<Kv> = Vec::new();
                    for (k, v) in data {
                        if let Some(s) = v.as_str() {
                            vars.push(Kv::new(k, s));
                        } else if let Some(n) = v.as_f64() {
                            let s = if n.fract() == 0.0 {
                                format!("{n:.0}")
                            } else {
                                n.to_string()
                            };
                            vars.push(Kv::new(k, &s));
                        } else if let Some(b) = v.as_bool() {
                            vars.push(Kv::new(k, if b { "true" } else { "false" }));
                        }
                    }
                    if !vars.is_empty() && !name.eq_ignore_ascii_case("Base Environment") {
                        let mut env = Environment::new(if name.trim().is_empty() {
                            "Insomnia environment"
                        } else {
                            &name
                        });
                        env.vars = vars;
                        envs.push(env);
                    }
                }
            }
            "request" | "http_request" => {
                let method_s = ins_str(r, &["method"]).to_ascii_uppercase();
                let mut spec = RequestSpec {
                    name: if name.trim().is_empty() {
                        "Request".into()
                    } else {
                        name.clone()
                    },
                    description: ins_str(r, &["description"]),
                    method: match method_s.as_str() {
                        "POST" => Method::POST,
                        "PUT" => Method::PUT,
                        "PATCH" => Method::PATCH,
                        "DELETE" => Method::DELETE,
                        "HEAD" => Method::HEAD,
                        "OPTIONS" => Method::OPTIONS,
                        _ => Method::GET,
                    },
                    url: ins_str(r, &["url"]),
                    ..RequestSpec::default()
                };
                if let Some(arr) = r.get("parameters").and_then(|x| x.as_array()) {
                    let mut rows: Vec<Kv> = Vec::new();
                    for p in arr {
                        let key = ins_str(p, &["name", "key"]);
                        if key.trim().is_empty() {
                            continue;
                        }
                        let mut kv = Kv::new(&key, &ins_str(p, &["value"]));
                        kv.enabled = !ins_disabled(p);
                        rows.push(kv);
                    }
                    if !rows.is_empty() {
                        spec.params = rows;
                    }
                }
                if let Some(arr) = r.get("headers").and_then(|x| x.as_array()) {
                    let mut rows: Vec<Kv> = Vec::new();
                    for h in arr {
                        let key = ins_str(h, &["name", "key"]);
                        if key.trim().is_empty() {
                            continue;
                        }
                        let mut kv = Kv::new(&key, &ins_str(h, &["value"]));
                        kv.enabled = !ins_disabled(h);
                        rows.push(kv);
                    }
                    if !rows.is_empty() {
                        spec.headers = rows;
                    }
                }
                if let Some(body) = r.get("body") {
                    let mime = ins_str(body, &["mimeType", "mime_type"]).to_ascii_lowercase();
                    let text = ins_str(body, &["text"]);
                    if !text.is_empty() || !mime.is_empty() {
                        if mime.contains("json") {
                            spec.body = Body::Raw {
                                lang: RawLang::Json,
                                text,
                            };
                        } else if mime.contains("xml") {
                            spec.body = Body::Raw {
                                lang: RawLang::Xml,
                                text,
                            };
                        } else if mime.contains("x-www-form-urlencoded") {
                            let mut rows: Vec<Kv> = Vec::new();
                            if let Some(arr) = body.get("params").and_then(|x| x.as_array()) {
                                for p in arr {
                                    let key = ins_str(p, &["name", "key"]);
                                    if key.trim().is_empty() {
                                        continue;
                                    }
                                    let mut kv = Kv::new(&key, &ins_str(p, &["value"]));
                                    kv.enabled = !ins_disabled(p);
                                    rows.push(kv);
                                }
                            } else {
                                for pair in text.split('&') {
                                    if let Some((k, v)) = pair.split_once('=') {
                                        rows.push(Kv::new(k, v));
                                    }
                                }
                            }
                            spec.body = Body::UrlEncoded { rows };
                        } else if mime.contains("multipart") {
                            let mut rows: Vec<FormPart> = Vec::new();
                            if let Some(arr) = body.get("params").and_then(|x| x.as_array()) {
                                for p in arr {
                                    let key = ins_str(p, &["name", "key"]);
                                    if key.trim().is_empty() {
                                        continue;
                                    }
                                    let ptype = ins_str(p, &["type"]).to_ascii_lowercase();
                                    rows.push(FormPart {
                                        enabled: !ins_disabled(p),
                                        key,
                                        value: ins_str(p, &["value"]),
                                        file: ptype.contains("file"),
                                        content_type: ins_str(p, &["contentType", "content_type"]),
                                    });
                                }
                            }
                            spec.body = Body::FormData { rows };
                        } else if !text.is_empty() {
                            spec.body = Body::Raw {
                                lang: RawLang::Text,
                                text,
                            };
                        }
                    }
                }
                if let Some(auth) = r.get("authentication") {
                    let at = ins_str(auth, &["type"]).to_ascii_lowercase();
                    spec.auth = match at.as_str() {
                        "bearer" => Auth::Bearer {
                            token: ins_str(auth, &["token"]),
                        },
                        "basic" => Auth::Basic {
                            username: ins_str(auth, &["username"]),
                            password: ins_str(auth, &["password"]),
                        },
                        "apikey" => {
                            let add_to = ins_str(auth, &["addTo", "add_to"]).to_ascii_lowercase();
                            Auth::ApiKey {
                                key: ins_str(auth, &["key"]),
                                value: ins_str(auth, &["value"]),
                                location: if add_to.contains("query") {
                                    ApiKeyLocation::Query
                                } else {
                                    ApiKeyLocation::Header
                                },
                            }
                        }
                        _ => Auth::Inherit,
                    };
                }
                let parent = parent.filter(|p| groups.iter().any(|g| &g.id == p));
                reqs.push(InsomniaReq { parent, spec });
            }
            _ => {}
        }
    }
    if reqs.is_empty() {
        return Err("Insomnia export contains no requests".into());
    }
    // Folders whose parent is a workspace / unknown id (or a cycle) become root folders.
    let group_ids: Vec<String> = groups.iter().map(|g| g.id.clone()).collect();
    for g in groups.iter_mut() {
        if let Some(p) = g.parent.clone() {
            if p == g.id || !group_ids.contains(&p) {
                g.parent = None;
            }
        }
    }
    let mut col = Collection::new(if col_name.trim().is_empty() {
        "Insomnia import"
    } else {
        col_name.trim()
    });
    col.name = if col_name.trim().is_empty() {
        "Insomnia import".into()
    } else {
        col_name.trim().to_string()
    };
    col.items = build_insomnia_nodes(None, &groups, &reqs, 0);
    Ok((col, envs))
}

/// Import an Insomnia export as a collection (sub-environments are ignored here;
/// use `import_insomnia_with_envs` to receive them as well).
pub fn import_insomnia(text: &str) -> Result<Collection, String> {
    import_insomnia_with_envs(text).map(|(col, _)| col)
}

#[cfg(test)]
mod openapi_insomnia_tests {
    use super::*;

    #[test]
    fn openapi_export_builds_paths_params_bodies_and_examples() {
        let mut col = Collection::new("Orders API");
        col.description = "Demo collection".into();
        let mut folder = Folder::new("Orders");
        let spec = RequestSpec {
            name: "Get order".into(),
            method: Method::GET,
            url: "https://api.example.com/orders/{{id}}".into(),
            params: vec![Kv::new("expand", "items")],
            path_vars: vec![Kv::new("id", "42")],
            headers: vec![Kv::new("X-Trace", "abc")],
            ..RequestSpec::default()
        };
        folder.items.push(Node::Request(SavedRequest::new(spec)));

        let post = RequestSpec {
            name: "Create order".into(),
            method: Method::POST,
            url: "https://api.example.com/orders".into(),
            body: Body::Raw {
                lang: RawLang::Json,
                text: r#"{"item":"book","qty":2}"#.into(),
            },
            ..RequestSpec::default()
        };
        let mut saved = SavedRequest::new(post);
        let mut ex = Example::new(
            "201 created",
            saved.spec.clone(),
            ExampleResponse {
                status: 201,
                status_text: "Created".into(),
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: r#"{"id":7}"#.into(),
                duration_ms: 12,
                size: 8,
            },
        );
        ex.name = "201 created".into();
        saved.examples.push(ex);
        folder.items.push(Node::Request(saved));
        col.items.push(Node::Folder(folder));

        let out = export_openapi_collection(&col);
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(doc["openapi"], "3.0.3");
        assert_eq!(doc["info"]["title"], "Orders API");
        assert_eq!(doc["servers"][0]["url"], "https://api.example.com");
        let get_op = &doc["paths"]["/orders/{id}"]["get"];
        assert_eq!(get_op["summary"], "Get order");
        let params = get_op["parameters"].as_array().unwrap();
        assert!(params
            .iter()
            .any(|p| p["name"] == "id" && p["in"] == "path" && p["required"] == true));
        assert!(params
            .iter()
            .any(|p| p["name"] == "expand" && p["in"] == "query"));
        assert!(params
            .iter()
            .any(|p| p["name"] == "X-Trace" && p["in"] == "header"));
        assert!(get_op["responses"]["200"]["description"].is_string());
        let post_op = &doc["paths"]["/orders"]["post"];
        assert_eq!(
            post_op["requestBody"]["content"]["application/json"]["example"]["item"],
            "book"
        );
        assert_eq!(
            post_op["responses"]["201"]["content"]["application/json"]["example"]["id"],
            7
        );

        // relative URL + form body + graphql body + empty collection
        let mut col2 = Collection::new("Forms");
        let s2 = RequestSpec {
            name: "login".into(),
            method: Method::POST,
            url: "/auth/:user".into(),
            body: Body::UrlEncoded {
                rows: vec![Kv::new("user", "a"), Kv::new("pass", "b")],
            },
            ..RequestSpec::default()
        };
        col2.items.push(Node::Request(SavedRequest::new(s2)));
        let doc2: Value = serde_json::from_str(&export_openapi_collection(&col2)).unwrap();
        assert_eq!(doc2["servers"][0]["url"], "http://localhost");
        assert!(doc2["paths"]["/auth/{user}"]["post"].is_object());
        assert_eq!(
            doc2["paths"]["/auth/{user}"]["post"]["requestBody"]["content"]
                ["application/x-www-form-urlencoded"]["example"]["user"],
            "a"
        );
        let empty: Value =
            serde_json::from_str(&export_openapi_collection(&Collection::new("Empty"))).unwrap();
        assert!(empty["paths"].as_object().unwrap().is_empty());
    }

    #[test]
    fn insomnia_json_export_imports_tree_requests_and_envs() {
        let fixture = r#"{
          "resources": [
            {"_id": "wrk_1", "_type": "workspace", "name": "Shop API"},
            {"_id": "env_base", "_type": "environment", "parentId": "wrk_1", "name": "Base Environment", "data": {"base_url": "http://localhost:4000"}},
            {"_id": "env_1", "_type": "environment", "parentId": "env_base", "name": "Staging", "data": {"base_url": "https://staging.shop.test", "retries": 3, "debug": true}},
            {"_id": "fld_1", "_type": "request_group", "parentId": "wrk_1", "name": "Users"},
            {"_id": "fld_2", "_type": "request_group", "parentId": "fld_1", "name": "Admin"},
            {"_id": "req_1", "_type": "request", "parentId": "fld_2", "name": "List users", "method": "GET", "url": "{{ _.base_url }}/users",
              "headers": [{"name": "Accept", "value": "application/json"}, {"name": "X-Off", "value": "1", "disabled": true}],
              "parameters": [{"name": "page", "value": "1"}],
              "authentication": {"type": "bearer", "token": "tok-123"}},
            {"_id": "req_2", "_type": "request", "parentId": "wrk_1", "name": "Create user", "method": "POST", "url": "https://staging.shop.test/users",
              "body": {"mimeType": "application/json", "text": "{\"name\":\"Ada\"}"},
              "authentication": {"type": "basic", "username": "u", "password": "p"}},
            {"_id": "req_3", "_type": "request", "name": "Root ping", "method": "HEAD", "url": "https://example.com/ping"}
          ]
        }"#;
        let (col, envs) = import_insomnia_with_envs(fixture).unwrap();
        assert_eq!(col.name, "Shop API");
        assert_eq!(envs.len(), 1);
        assert_eq!(envs[0].name, "Staging");
        assert_eq!(envs[0].vars.len(), 3);
        assert!(envs[0]
            .vars
            .iter()
            .any(|v| v.key == "retries" && v.value == "3"));
        assert!(envs[0]
            .vars
            .iter()
            .any(|v| v.key == "debug" && v.value == "true"));
        let all = col.all_requests();
        assert_eq!(all.len(), 3);
        // nested folder tree: Users -> Admin -> List users
        let Node::Folder(users) = &col.items[0] else {
            panic!("expected folder first")
        };
        assert_eq!(users.name, "Users");
        let Node::Folder(admin) = &users.items[0] else {
            panic!("expected nested folder")
        };
        assert_eq!(admin.name, "Admin");
        let Node::Request(list) = &admin.items[0] else {
            panic!("expected request in nested folder")
        };
        assert_eq!(list.spec.name, "List users");
        assert_eq!(list.spec.method, Method::GET);
        assert_eq!(list.spec.url, "{{ _.base_url }}/users");
        assert!(matches!(list.spec.auth, Auth::Bearer { ref token } if token == "tok-123"));
        assert_eq!(list.spec.headers.len(), 2);
        assert!(!list.spec.headers[1].enabled);
        assert_eq!(list.spec.params[0].key, "page");
        // root request (no parent)
        assert!(col.items.iter().any(|n| matches!(n, Node::Request(r) if r.spec.name == "Root ping" && r.spec.method == Method::HEAD)));
        // POST json body + basic auth
        let create = all.iter().find(|r| r.spec.name == "Create user").unwrap();
        assert!(
            matches!(&create.spec.body, Body::Raw { lang: RawLang::Json, text } if text.contains("Ada"))
        );
        assert!(
            matches!(&create.spec.auth, Auth::Basic { username, password } if username == "u" && password == "p")
        );
    }

    #[test]
    fn insomnia_yaml_export_imports_and_bad_input_errors() {
        let yaml = r#"type: export
resources:
  - type: workspace
    id: wrk_1
    name: "YAML API"
  - type: request_group
    id: fld_1
    parentId: wrk_1
    name: Pets
  - type: request
    id: req_1
    parentId: fld_1
    name: List pets
    method: GET
    url: "https://api.pets.test/pets"
    headers:
      - name: X-Api-Key
        value: abc
    body:
      mimeType: application/x-www-form-urlencoded
      params:
        - name: limit
          value: "10"
  - type: environment
    id: env_1
    name: Prod
    data:
      base: "https://api.pets.test"
"#;
        let (col, envs) = import_insomnia_with_envs(yaml).unwrap();
        assert_eq!(col.name, "YAML API");
        assert_eq!(envs.len(), 1);
        assert_eq!(envs[0].vars[0].value, "https://api.pets.test");
        let all = col.all_requests();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].spec.name, "List pets");
        assert_eq!(all[0].spec.headers[0].key, "X-Api-Key");
        assert!(
            matches!(&all[0].spec.body, Body::UrlEncoded { rows } if rows[0].key == "limit" && rows[0].value == "10")
        );
        assert!(import_insomnia("{}").is_err());
        assert!(import_insomnia(r#"{"resources": []}"#).is_err());
        assert!(import_insomnia("not json or yaml: [").is_err());
    }

    #[test]
    fn edgegrid_and_asap_export_as_noauth() {
        let mut col = Collection::new("EdgeGrid+ASAP");
        let mut req = RequestSpec {
            name: "EdgeGrid req".into(),
            method: Method::GET,
            url: "https://akab-test.luna.akamaiapis.net/papi/v1/groups".into(),
            auth: Auth::EdgeGrid {
                client_token: "ct".into(),
                client_secret: "cs".into(),
                access_token: "at".into(),
            },
            ..Default::default()
        };
        col.items
            .push(Node::Request(SavedRequest::new(req.clone())));
        req.name = "ASAP req".into();
        req.auth = Auth::Asap {
            issuer: "iss".into(),
            key_id: "kid".into(),
            subject: String::new(),
            audience: "aud".into(),
            private_key_pem: "pem".into(),
        };
        col.items.push(Node::Request(SavedRequest::new(req)));
        let exported = export_postman_collection(&col);
        let v: Value = serde_json::from_str(&exported).unwrap();
        let items = v["item"].as_array().unwrap();
        assert_eq!(items[0]["request"]["auth"]["type"], "noauth");
        assert_eq!(items[1]["request"]["auth"]["type"], "noauth");
    }

    #[test]
    fn postman_v1_import_builds_nested_folders_requests_and_bodies() {
        let fixture = r##"{
          "id": "col-1",
          "name": "Legacy Shop",
          "description": "Exported from Postman v1",
          "order": ["req-root", "fld-users"],
          "folders_order": ["fld-users"],
          "folders": [
            {
              "id": "fld-users",
              "name": "Users",
              "description": "User endpoints",
              "collection_id": "col-1",
              "order": ["req-list", "fld-admin", "req-create"],
              "folders_order": ["fld-admin"]
            },
            {
              "id": "fld-admin",
              "name": "Admin",
              "description": "",
              "folder": "fld-users",
              "collection_id": "col-1",
              "order": ["req-admin"]
            }
          ],
          "requests": [
            {
              "id": "req-root",
              "name": "Health",
              "description": "Ping",
              "url": "https://api.test/health?verbose=true",
              "method": "GET",
              "headers": "Accept: application/json\nX-Trace: root",
              "collectionId": "col-1"
            },
            {
              "id": "req-list",
              "name": "List users",
              "url": "https://api.test/users?page=2&q=a%20b",
              "method": "GET",
              "headers": "Accept: application/json\nX-Off: 1",
              "folder": "fld-users",
              "collectionId": "col-1",
              "currentHelper": "basicAuth",
              "helperAttributes": {"username": "alice", "password": "secret"}
            },
            {
              "id": "req-create",
              "name": "Create user",
              "url": "https://api.test/users",
              "method": "POST",
              "headers": "Content-Type: application/json",
              "dataMode": "raw",
              "rawModeData": "{\"name\":\"Ada\"}",
              "folder": "fld-users",
              "collectionId": "col-1",
              "currentHelper": "bearerAuth",
              "helperAttributes": {"token": "tok-123"}
            },
            {
              "id": "req-admin",
              "name": "Admin login",
              "url": "https://api.test/admin/login",
              "method": "POST",
              "headers": "Content-Type: application/x-www-form-urlencoded",
              "dataMode": "urlencoded",
              "data": [
                {"key": "user", "value": "a"},
                {"key": "pw", "value": "b"}
              ],
              "folder": "fld-admin",
              "collectionId": "col-1"
            }
          ]
        }"##;
        let col = import_postman_v1(fixture).unwrap();
        assert_eq!(col.name, "Legacy Shop");
        assert_eq!(col.description, "Exported from Postman v1");

        // root order: request then folder
        assert_eq!(col.items.len(), 2);
        let Node::Request(root_req) = &col.items[0] else {
            panic!("expected root request first")
        };
        assert_eq!(root_req.spec.name, "Health");
        assert_eq!(root_req.spec.method, Method::GET);
        assert_eq!(root_req.spec.url, "https://api.test/health");
        assert_eq!(active_kv(&root_req.spec.params), vec![("verbose", "true")]);
        assert_eq!(
            active_kv(&root_req.spec.headers),
            vec![("Accept", "application/json"), ("X-Trace", "root")]
        );
        let Node::Folder(users) = &col.items[1] else {
            panic!("expected Users folder")
        };
        assert_eq!(users.name, "Users");
        assert_eq!(users.description, "User endpoints");

        // Users folder order: request, nested folder, request
        assert_eq!(users.items.len(), 3);
        let Node::Request(list) = &users.items[0] else {
            panic!("expected List users first")
        };
        assert_eq!(list.spec.name, "List users");
        assert_eq!(
            active_kv(&list.spec.params),
            vec![("page", "2"), ("q", "a b")]
        );
        assert_eq!(
            active_kv(&list.spec.headers),
            vec![("Accept", "application/json"), ("X-Off", "1")]
        );
        assert!(
            matches!(&list.spec.auth, Auth::Basic { username, password } if username == "alice" && password == "secret")
        );
        let Node::Folder(admin) = &users.items[1] else {
            panic!("expected nested Admin folder")
        };
        assert_eq!(admin.name, "Admin");
        assert_eq!(admin.items.len(), 1);
        let Node::Request(admin_req) = &admin.items[0] else {
            panic!("expected admin request")
        };
        assert_eq!(admin_req.spec.name, "Admin login");
        assert_eq!(admin_req.spec.method, Method::POST);
        let Body::UrlEncoded { rows } = &admin_req.spec.body else {
            panic!("urlencoded body expected")
        };
        assert_eq!(active_kv(rows), vec![("user", "a"), ("pw", "b")]);
        let Node::Request(create) = &users.items[2] else {
            panic!("expected Create user last")
        };
        assert_eq!(create.spec.method, Method::POST);
        assert!(
            matches!(&create.spec.body, Body::Raw { lang: RawLang::Json, text } if text.contains("Ada"))
        );
        assert!(matches!(&create.spec.auth, Auth::Bearer { token } if token == "tok-123"));
        assert_eq!(col.all_requests().len(), 4);

        // generic Postman import path auto-detects the v1 shape
        let auto = import_postman_collection(fixture).unwrap();
        assert_eq!(auto.name, "Legacy Shop");
        assert_eq!(auto.all_requests().len(), 4);
        assert!(import_postman_v1("{}").is_err());
        assert!(import_postman_collection(r#"{"foo": 1}"#).is_err());
    }

    #[test]
    fn swagger2_export_builds_document_and_roundtrips() {
        let mut col = Collection::new("Orders API");
        col.description = "Demo collection".into();
        let mut folder = Folder::new("Orders");
        let get = RequestSpec {
            name: "Get order".into(),
            method: Method::GET,
            url: "https://api.example.com/orders/{{id}}".into(),
            params: vec![Kv::new("expand", "items")],
            path_vars: vec![Kv::new("id", "42")],
            headers: vec![Kv::new("X-Trace", "abc")],
            ..RequestSpec::default()
        };
        folder.items.push(Node::Request(SavedRequest::new(get)));

        let mut post = SavedRequest::new(RequestSpec {
            name: "Create order".into(),
            method: Method::POST,
            url: "https://api.example.com/orders".into(),
            body: Body::Raw {
                lang: RawLang::Json,
                text: r#"{"item":"book","qty":2}"#.into(),
            },
            ..RequestSpec::default()
        });
        post.examples.push(Example::new(
            "201 created",
            post.spec.clone(),
            ExampleResponse {
                status: 201,
                status_text: "Created".into(),
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: r#"{"id":7}"#.into(),
                duration_ms: 12,
                size: 8,
            },
        ));
        folder.items.push(Node::Request(post));
        col.items.push(Node::Folder(folder));

        let out = export_swagger2_collection(&col);
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(doc["swagger"], "2.0");
        assert_eq!(doc["info"]["title"], "Orders API");
        assert_eq!(doc["info"]["description"], "Demo collection");
        assert_eq!(doc["host"], "api.example.com");
        assert_eq!(doc["basePath"], "/");
        assert_eq!(doc["schemes"][0], "https");
        let get_op = &doc["paths"]["/orders/{id}"]["get"];
        assert_eq!(get_op["summary"], "Get order");
        assert!(get_op["produces"]
            .as_array()
            .unwrap()
            .contains(&json!("application/json")));
        let params = get_op["parameters"].as_array().unwrap();
        assert!(params.iter().any(|p| p["name"] == "id"
            && p["in"] == "path"
            && p["required"] == true
            && p["type"] == "string"
            && p["x-example"] == "42"));
        assert!(params
            .iter()
            .any(|p| p["name"] == "expand" && p["in"] == "query" && p["x-example"] == "items"));
        assert!(params
            .iter()
            .any(|p| p["name"] == "X-Trace" && p["in"] == "header" && p["x-example"] == "abc"));
        assert!(get_op["responses"]["200"]["description"].is_string());
        let post_op = &doc["paths"]["/orders"]["post"];
        assert_eq!(post_op["consumes"][0], "application/json");
        let body_param = post_op["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["in"] == "body")
            .unwrap();
        assert_eq!(body_param["schema"]["type"], "object");
        assert_eq!(body_param["schema"]["properties"]["item"]["type"], "string");
        assert_eq!(body_param["schema"]["properties"]["qty"]["type"], "integer");
        assert_eq!(body_param["schema"]["example"]["item"], "book");
        assert_eq!(
            post_op["responses"]["201"]["examples"]["application/json"]["id"],
            7
        );

        // roundtrip: Swagger 2 -> OpenAPI 3 -> collection
        let back = import_openapi(&export_swagger2_collection(&col)).unwrap();
        assert_eq!(back.name, "Orders API");
        assert_eq!(
            back.variables[0],
            Kv::new("base_url", "https://api.example.com")
        );
        let reqs = back.all_requests();
        assert_eq!(reqs.len(), 2);
        let back_get = reqs
            .iter()
            .find(|r| r.spec.name == "GET Get order")
            .unwrap();
        assert_eq!(back_get.spec.url, "{{base_url}}/orders/:id");
        assert_eq!(active_kv(&back_get.spec.params), vec![("expand", "items")]);
        assert_eq!(back_get.spec.path_vars, vec![Kv::new("id", "42")]);
        assert_eq!(active_kv(&back_get.spec.headers), vec![("X-Trace", "abc")]);
        let back_post = reqs
            .iter()
            .find(|r| r.spec.name == "POST Create order")
            .unwrap();
        let Body::Raw {
            lang: RawLang::Json,
            text,
        } = &back_post.spec.body
        else {
            panic!("json body expected")
        };
        let body: Value = serde_json::from_str(text).unwrap();
        assert_eq!(body["item"], "book");
        assert_eq!(body["qty"], 2);

        // form body + basePath from base_url variable
        let mut col2 = Collection::new("Legacy V2");
        col2.variables
            .push(Kv::new("base_url", "https://legacy.test/v2"));
        let login = RequestSpec {
            name: "login".into(),
            method: Method::POST,
            url: "https://legacy.test/v2/auth".into(),
            body: Body::UrlEncoded {
                rows: vec![Kv::new("user", "a"), Kv::new("pass", "b")],
            },
            ..RequestSpec::default()
        };
        col2.items.push(Node::Request(SavedRequest::new(login)));
        let doc2: Value = serde_json::from_str(&export_swagger2_collection(&col2)).unwrap();
        assert_eq!(doc2["host"], "legacy.test");
        assert_eq!(doc2["basePath"], "/v2");
        let op2 = &doc2["paths"]["/auth"]["post"];
        assert_eq!(op2["consumes"][0], "application/x-www-form-urlencoded");
        let p2 = op2["parameters"].as_array().unwrap();
        assert!(p2
            .iter()
            .any(|p| p["name"] == "user" && p["in"] == "formData" && p["x-example"] == "a"));
        assert!(p2
            .iter()
            .any(|p| p["name"] == "pass" && p["in"] == "formData" && p["x-example"] == "b"));
        let back2 = import_openapi(&export_swagger2_collection(&col2)).unwrap();
        let login_back = back2.all_requests().into_iter().next().unwrap();
        let Body::UrlEncoded { rows } = &login_back.spec.body else {
            panic!("urlencoded body expected")
        };
        let mut kv = active_kv(rows);
        kv.sort_unstable();
        assert_eq!(kv, vec![("pass", "b"), ("user", "a")]);

        // empty collection fallback
        let empty: Value =
            serde_json::from_str(&export_swagger2_collection(&Collection::new("Empty"))).unwrap();
        assert_eq!(empty["swagger"], "2.0");
        assert_eq!(empty["host"], "localhost");
        assert_eq!(empty["basePath"], "/");
        assert_eq!(empty["schemes"][0], "http");
        assert!(empty["paths"].as_object().unwrap().is_empty());
    }
}
