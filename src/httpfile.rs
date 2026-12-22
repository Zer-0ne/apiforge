//! `.http` (VS Code REST Client / JetBrains HTTP Client) and `.bru` (Bruno)
//! import, plus `.http` export. Multi-request documents become folders.

use crate::model::*;

fn parse_body_from_text(text: &str) -> Body {
    let t = text.trim();
    if t.is_empty() {
        return Body::None;
    }
    let trimmed = t.trim_start();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
    {
        return Body::Raw {
            lang: RawLang::Json,
            text: t.to_string(),
        };
    }
    Body::Raw {
        lang: RawLang::Text,
        text: t.to_string(),
    }
}

/// Export a collection as a `.http` file (`###` separated request blocks).
pub fn export_http_collection(col: &Collection) -> String {
    let mut out = String::new();
    fn walk(items: &[Node], out: &mut String, prefix: &str) {
        for node in items {
            match node {
                Node::Folder(f) => {
                    let p = if prefix.is_empty() {
                        f.name.clone()
                    } else {
                        format!("{prefix} / {}", f.name)
                    };
                    walk(&f.items, out, &p);
                }
                Node::Request(r) => {
                    let name = r.spec.display_name();
                    if !out.is_empty() {
                        out.push_str("\n###\n");
                    }
                    out.push_str(&format!("# @name {name}\n"));
                    if !prefix.is_empty() {
                        out.push_str(&format!("# @folder {prefix}\n"));
                    }
                    out.push_str(&format!(
                        "{} {}\n",
                        r.spec.method.as_str(),
                        r.spec.url.trim()
                    ));
                    for (k, v) in active_kv(&r.spec.headers) {
                        out.push_str(&format!("{k}: {v}\n"));
                    }
                    let body = r.spec.body.preview_text();
                    if !body.trim().is_empty() {
                        out.push('\n');
                        out.push_str(&body);
                        out.push('\n');
                    }
                }
            }
        }
    }
    walk(&col.items, &mut out, "");
    out.trim_end().to_string() + "\n"
}

fn looks_like_request_line(line: &str) -> Option<(Method, String)> {
    let mut parts = line.split_whitespace();
    let verb = parts.next()?;
    if verb.starts_with('#') || verb.starts_with("//") {
        return None;
    }
    let method = Method::parse(verb)?;
    let rest: Vec<&str> = parts.collect();
    if rest.is_empty() {
        return None;
    }
    Some((method, rest.join(" ")))
}

/// Parse a `.http` document (one or more `###`-separated requests).
pub fn import_http(text: &str) -> Result<Collection, String> {
    let mut col = Collection::new("Imported .http");
    // Variables declared at the top: `@base = http://...`
    let mut top_vars: Vec<Kv> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix('@') {
            if let Some((k, v)) = rest.split_once('=') {
                top_vars.push(Kv::new(k.trim(), v.trim()));
            }
        }
    }
    // Split into blocks whenever a line starts with ### (keep line content after).
    let mut blocks: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for line in text.lines() {
        let t = line.trim_start();
        if t.starts_with("###") {
            if !current.is_empty() {
                blocks.push(std::mem::take(&mut current));
            }
            let after = t.trim_start_matches('#').trim();
            if !after.is_empty() {
                current.push(format!("# {after}"));
            }
        } else {
            current.push(line.to_string());
        }
    }
    if !current.is_empty() {
        blocks.push(current);
    }
    let mut count = 0usize;
    let mut folder_map: Vec<(String, String)> = Vec::new(); // name -> id
    for block in blocks {
        let mut name = String::new();
        let mut folder_name: Option<String> = None;
        let block_refs: Vec<&str> = block.iter().map(|s| s.as_str()).collect();
        let mut lines = block_refs.into_iter().peekable();
        // Leading comments: @name, @folder, plain title
        while let Some(l) = lines.peek() {
            let t = l.trim();
            if t.is_empty() {
                lines.next();
                continue;
            }
            if let Some(rest) = t.strip_prefix("#") {
                let rest = rest.trim();
                if let Some(v) = rest.strip_prefix("@name") {
                    name = v.trim().trim_start_matches('=').trim().to_string();
                } else if let Some(v) = rest.strip_prefix("@folder") {
                    folder_name = Some(v.trim().trim_start_matches('=').trim().to_string());
                } else if name.is_empty() && !rest.is_empty() {
                    name = rest.to_string();
                }
                lines.next();
                continue;
            }
            if let Some(rest) = t.strip_prefix("//") {
                if name.is_empty() && !rest.trim().is_empty() {
                    name = rest.trim().to_string();
                }
                lines.next();
                continue;
            }
            if t.starts_with('@') && t.contains('=') {
                lines.next();
                continue;
            }
            break;
        }
        // Find the request line (skip blank lines)
        let mut req_line = None;
        for l in lines.by_ref() {
            let t = l.trim();
            if t.is_empty() {
                continue;
            }
            if t.starts_with('#') || t.starts_with("//") || t.starts_with('@') {
                continue;
            }
            req_line = Some((t.to_string(), l));
            break;
        }
        let Some((line_text, _)) = req_line else {
            continue;
        };
        let Some((method, url)) = looks_like_request_line(&line_text) else {
            continue;
        };
        let mut headers: Vec<Kv> = Vec::new();
        let mut body_lines: Vec<String> = Vec::new();
        let mut in_body = false;
        for l in lines {
            let t = l.trim();
            if !in_body {
                if t.is_empty() {
                    in_body = true;
                    continue;
                }
                if t.starts_with('#') || t.starts_with("//") {
                    continue;
                }
                if let Some((k, v)) = l.split_once(':') {
                    if !k.trim().is_empty() && !k.trim().contains(char::is_whitespace) {
                        headers.push(Kv::new(k.trim(), v.trim()));
                        continue;
                    }
                }
                // No header separator => treat as body start.
                in_body = true;
                body_lines.push(l.to_string());
            } else {
                body_lines.push(l.to_string());
            }
        }
        let body_text = body_lines.join("\n");
        let body = parse_body_from_text(&body_text);
        let spec = RequestSpec {
            name: if name.trim().is_empty() {
                format!("{} {}", method.as_str(), url)
            } else {
                name.trim().to_string()
            },
            method,
            url,
            headers: if headers.is_empty() {
                vec![Kv::blank()]
            } else {
                let mut h = headers;
                h.push(Kv::blank());
                h
            },
            body,
            ..Default::default()
        };
        let saved = SavedRequest::new(spec);
        count += 1;
        match folder_name {
            Some(fname) if !fname.trim().is_empty() => {
                let fname = fname.trim().to_string();
                let id = if let Some((_, id)) = folder_map.iter().find(|(n, _)| *n == fname) {
                    id.clone()
                } else {
                    let f = Folder::new(&fname);
                    let id = f.id.clone();
                    col.items.push(Node::Folder(f));
                    folder_map.push((fname, id.clone()));
                    id
                };
                if let Some(Node::Folder(f)) = col
                    .items
                    .iter_mut()
                    .find(|n| matches!(n, Node::Folder(x) if x.id == id))
                {
                    f.items.push(Node::Request(saved));
                }
            }
            _ => col.items.push(Node::Request(saved)),
        }
    }
    if count == 0 {
        return Err("No HTTP requests found in .http document".into());
    }
    if !top_vars.is_empty() {
        col.variables = top_vars;
    }
    Ok(col)
}

/// Import a Bruno `.bru` request document (best-effort parser for the
/// `meta`, `post`/`get`/..., `headers` and `body:*` blocks).
pub fn import_bru(text: &str) -> Result<Collection, String> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Top,
        Meta,
        Http,
        Headers,
        Body,
        Ignored,
    }
    let mut col = Collection::new("Imported Bruno");
    let mut name = String::new();
    let mut method = Method::GET;
    let mut url = String::new();
    let mut headers: Vec<Kv> = Vec::new();
    let mut body_kind = String::new();
    let mut body_lines: Vec<String> = Vec::new();
    let mut meta_kind = String::new();
    let mut section = Section::Top;
    let mut in_block = false;
    let mut saw_http = false;
    let mut pending_body: Vec<String> = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        if in_block {
            if raw == "}" || (line == "}" && !raw.starts_with(' ')) {
                in_block = false;
                section = Section::Top;
                continue;
            }
            match section {
                Section::Http => {
                    if let Some(v) = line.strip_prefix("url:") {
                        url = v.trim().to_string();
                    } else if let Some(v) = line.strip_prefix("method:") {
                        if let Some(m) = Method::parse(v.trim()) {
                            method = m;
                        }
                    } else if let Some(v) = line.strip_prefix("body:") {
                        let v = v.trim();
                        if !v.is_empty() {
                            pending_body.push(v.to_string());
                        }
                    }
                }
                Section::Headers => {
                    if !line.starts_with('~') {
                        if let Some((k, v)) = line.split_once(':') {
                            if !k.trim().is_empty() {
                                headers.push(Kv::new(k.trim(), v.trim()));
                            }
                        }
                    }
                }
                Section::Body => body_lines.push(raw.to_string()),
                Section::Meta => {
                    if let Some(v) = line.strip_prefix("name:") {
                        name = v.trim().to_string();
                    } else if let Some(v) = line.strip_prefix("type:") {
                        meta_kind = v.trim().to_string();
                    }
                }
                Section::Top | Section::Ignored => {}
            }
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(head) = line.strip_suffix('{').map(str::trim) else {
            continue;
        };
        let head = head.trim();
        if let Some(kind) = head.strip_prefix("body:") {
            body_kind = kind.trim().to_string();
            section = Section::Body;
        } else if head == "headers" {
            section = Section::Headers;
        } else if head == "meta" {
            section = Section::Meta;
        } else if head == "http" || Method::parse(head).is_some() {
            section = Section::Http;
            saw_http = true;
            if let Some(m) = Method::parse(head) {
                // `post {` style (Bruno's real request block header).
                method = m;
                if head != "http" {
                    // keep http section too (url lives there)
                }
            } else {
                // `http { method: POST ... }` style
                meta_kind.clear();
            }
        } else {
            section = Section::Ignored;
        }
        in_block = true;
    }
    if !saw_http || url.trim().is_empty() {
        return Err("Not a Bruno request document (missing http/url)".into());
    }
    let body_text = if body_lines.is_empty() {
        pending_body.join("\n")
    } else {
        body_lines.join("\n")
    };
    let body = if body_text.trim().is_empty() {
        Body::None
    } else if body_kind.eq_ignore_ascii_case("json")
        || serde_json::from_str::<serde_json::Value>(body_text.trim()).is_ok()
    {
        Body::Raw {
            lang: RawLang::Json,
            text: body_text.trim().to_string(),
        }
    } else {
        Body::Raw {
            lang: RawLang::Text,
            text: body_text.trim().to_string(),
        }
    };
    if name.trim().is_empty() {
        name = format!("{} {}", method.as_str(), url);
    }
    let spec = RequestSpec {
        name: name.trim().to_string(),
        method,
        url: url.trim().to_string(),
        headers: if headers.is_empty() {
            vec![Kv::blank()]
        } else {
            let mut h = headers;
            h.push(Kv::blank());
            h
        },
        body,
        ..Default::default()
    };
    col.items.push(Node::Request(SavedRequest::new(spec)));
    Ok(col)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_import_and_export_roundtrip() {
        let doc = r#"
@base = https://api.test

### Create user
POST {{base}}/users
Content-Type: application/json
Authorization: Bearer {{token}}

{"name":"Ada","role":"admin"}

### Get user
# @name Fetch user
GET {{base}}/users/1
Accept: application/json

### Delete user
# @folder Users
DELETE {{base}}/users/1
"#;
        let col = import_http(doc).unwrap();
        let reqs = col.all_requests();
        assert_eq!(
            reqs.len(),
            3,
            "{:?}",
            reqs.iter().map(|r| &r.spec.name).collect::<Vec<_>>()
        );
        let create = reqs.iter().find(|r| r.spec.method == Method::POST).unwrap();
        assert_eq!(create.spec.name, "Create user");
        assert_eq!(create.spec.url, "{{base}}/users");
        assert!(matches!(
            create.spec.body,
            Body::Raw {
                lang: RawLang::Json,
                ..
            }
        ));
        assert!(create.spec.body.preview_text().contains("\"Ada\""));
        let headers: Vec<(&str, &str)> = active_kv(&create.spec.headers);
        assert!(headers.contains(&("Content-Type", "application/json")));
        let fetch = reqs.iter().find(|r| r.spec.name == "Fetch user").unwrap();
        assert_eq!(fetch.spec.method, Method::GET);
        // @folder request lands inside a Users folder.
        assert!(col
            .items
            .iter()
            .any(|n| matches!(n, Node::Folder(f) if f.name == "Users" && !f.items.is_empty())));
        assert_eq!(col.variables[0].key, "base");

        let exported = export_http_collection(&col);
        assert!(exported.contains("###") || exported.contains("# @name Create user"));
        assert!(exported.contains("POST {{base}}/users"));
        let back = import_http(&exported).unwrap();
        assert_eq!(back.all_requests().len(), 3);
        // Empty doc errors cleanly.
        assert!(import_http("").is_err());
        assert!(import_http("# just comments\n").is_err());
    }

    #[test]
    fn bru_import_parses_http_headers_body_and_name() {
        let bru = r#"meta {
  name: Create charge
  type: http
  seq: 1
}

post {
  url: https://api.test/charges
  body: json
  auth: none
}

body:json {
  {
    "amount": 500,
    "currency": "usd"
  }
}

headers {
  Content-Type: application/json
  X-Idem: abc
}
"#;
        let col = import_bru(bru).unwrap();
        let reqs = col.all_requests();
        assert_eq!(reqs.len(), 1);
        let spec = &reqs[0].spec;
        assert_eq!(spec.name, "Create charge");
        assert_eq!(spec.method, Method::POST);
        assert_eq!(spec.url, "https://api.test/charges");
        let hs: Vec<(&str, &str)> = active_kv(&spec.headers);
        assert!(hs.contains(&("X-Idem", "abc")));
        assert!(spec.body.preview_text().contains("\"amount\""));
        assert!(matches!(
            spec.body,
            Body::Raw {
                lang: RawLang::Json,
                ..
            }
        ));
        assert!(import_bru("not a bru file").is_err());
    }
}
