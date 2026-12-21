//! SOAP 1.1/1.2 helpers: WSDL 1.1/2.0 parsing (endpoint, operations, SOAPAction),
//! envelope building from JSON/XML params with optional WS-Security UsernameToken,
//! MTOM/XOP response parsing, response + Fault parsing, and sending.

use crate::auth;
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WsdlService {
    pub target_ns: String,
    pub endpoint: String,
    pub operations: Vec<WsdlOperation>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WsdlOperation {
    pub name: String,
    pub soap_action: String,
    pub input_message: String,
    pub soap12: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SoapAttachment {
    pub cid: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SoapResult {
    pub status: u16,
    pub fault: Option<String>,
    pub body_xml: String,
    pub attachments: Vec<SoapAttachment>,
    pub xop_refs: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PasswordType {
    #[default]
    PasswordText,
    PasswordDigest,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WsSecurity {
    pub username: String,
    pub password: String,
    pub password_type: PasswordType,
}

const WSSE_NS: &str =
    "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd";
const WSU_NS: &str =
    "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd";
const WSSE_PASSWORD_TEXT: &str = "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordText";
const WSSE_PASSWORD_DIGEST: &str = "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest";
const WSSE_NONCE_ENCODING: &str = "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary";

fn local_name(name: &str) -> &str {
    name.trim().rsplit(':').next().unwrap_or(name).trim()
}

pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Extract attribute `name` (namespace-prefix agnostic) from a raw attribute string.
pub fn attr(attrs: &str, name: &str) -> String {
    let b = attrs.as_bytes();
    let mut i = 0usize;
    while i < b.len() {
        while i < b.len() && (b[i] as char).is_whitespace() {
            i += 1;
        }
        let ks = i;
        while i < b.len() && b[i] != b'=' && !(b[i] as char).is_whitespace() {
            i += 1;
        }
        let key = &attrs[ks..i];
        while i < b.len() && (b[i] as char).is_whitespace() {
            i += 1;
        }
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && (b[i] as char).is_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                i += 1;
                let vs = i;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                let val = &attrs[vs..i];
                if i < b.len() {
                    i += 1;
                }
                if local_name(key).eq_ignore_ascii_case(name) {
                    return xml_unescape(val);
                }
                continue;
            }
        }
        if i == ks {
            i += 1;
        }
    }
    String::new()
}

/// Find all element blocks whose local name is `local`; returns `(attrs, inner_xml)`.
pub fn find_elements<'a>(xml: &'a str, local: &str) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    let bytes = xml.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(rel) = xml[i..].find('<') else { break };
        let start = i + rel;
        let rest = &xml[start..];
        if rest.starts_with("</") || rest.starts_with("<?") || rest.starts_with("<!") {
            i = start + 1;
            continue;
        }
        let Some(gt_rel) = rest.find('>') else { break };
        let mut open = &rest[1..gt_rel];
        let self_closing = open.trim_end().ends_with('/');
        open = open.trim().trim_end_matches('/').trim();
        let name_end = open.find(|c: char| c.is_whitespace()).unwrap_or(open.len());
        let tag = &open[..name_end];
        let attrs = open[name_end..].trim();
        if local_name(tag) == local {
            if self_closing {
                out.push((attrs, ""));
                i = start + gt_rel + 1;
                continue;
            }
            let body_start = start + gt_rel + 1;
            let close_exact = format!("</{tag}>");
            let close = match xml[body_start..].find(&close_exact) {
                Some(cr) => Some((cr, close_exact.len())),
                None => {
                    // tolerate prefix mismatch in closing tag
                    let mut found = None;
                    let mut j = body_start;
                    while let Some(p) = xml[j..].find("</") {
                        let s = j + p;
                        if let Some(g) = xml[s..].find('>') {
                            let nm = xml[s + 2..s + g].trim();
                            if local_name(nm) == local {
                                found = Some((s - body_start, g + 1));
                                break;
                            }
                        }
                        j = s + 2;
                    }
                    found
                }
            };
            if let Some((cr, clen)) = close {
                out.push((attrs, &xml[body_start..body_start + cr]));
                i = body_start + cr + clen;
            } else {
                out.push((attrs, &xml[body_start..]));
                break;
            }
        } else {
            i = start + gt_rel + 1;
        }
    }
    out
}

/// Strip all tags and return collapsed text content of an XML fragment.
pub fn inner_text(xml: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in xml.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    xml_unescape(&out.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn root_local_name(xml: &str) -> String {
    let mut i = 0usize;
    while let Some(rel) = xml[i..].find('<') {
        let start = i + rel;
        let rest = &xml[start..];
        if rest.starts_with("<?") {
            match rest.find("?>") {
                Some(p) => {
                    i = start + p + 2;
                    continue;
                }
                None => return String::new(),
            }
        }
        if rest.starts_with("<!--") {
            match rest.find("-->") {
                Some(p) => {
                    i = start + p + 3;
                    continue;
                }
                None => return String::new(),
            }
        }
        if rest.starts_with("<!") {
            match rest.find('>') {
                Some(p) => {
                    i = start + p + 1;
                    continue;
                }
                None => return String::new(),
            }
        }
        if rest.starts_with("</") {
            i = start + 2;
            continue;
        }
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        return local_name(&rest[1..end]).to_string();
    }
    String::new()
}

/// Parse a WSDL 1.1 or WSDL 2.0 document.
pub fn parse_wsdl(xml: &str) -> Result<WsdlService, String> {
    let root = root_local_name(xml);
    if root == "description" || xml.contains("http://www.w3.org/ns/wsdl") {
        return parse_wsdl_20(xml);
    }
    if !xml.contains("<definitions") && !xml.to_ascii_lowercase().contains("wsdl") {
        return Err("Not a WSDL document (no <definitions> or <description> element)".into());
    }
    let target_ns = find_elements(xml, "definitions")
        .first()
        .map(|(a, _)| attr(a, "targetNamespace"))
        .unwrap_or_default();
    let endpoint = find_elements(xml, "address")
        .into_iter()
        .find_map(|(a, _)| {
            let loc = attr(a, "location");
            if loc.is_empty() {
                None
            } else {
                Some(loc)
            }
        })
        .unwrap_or_default();
    if endpoint.is_empty() {
        return Err("WSDL has no <soap:address location=\"…\"> endpoint".into());
    }
    let wsdl_soap12 = xml.contains("soap12:") || xml.contains("schemas.xmlsoap.org/wsdl/soap12");
    let mut operations: Vec<WsdlOperation> = Vec::new();
    let port_types = find_elements(xml, "portType");
    let scopes: Vec<&str> = if port_types.is_empty() {
        vec![xml]
    } else {
        port_types.iter().map(|(_, i)| *i).collect()
    };
    for scope in scopes {
        for (attrs, inner) in find_elements(scope, "operation") {
            let name = attr(attrs, "name");
            if name.is_empty() || operations.iter().any(|o| o.name == name) {
                continue;
            }
            let input_message = find_elements(inner, "input")
                .first()
                .map(|(a, _)| {
                    let m = attr(a, "message");
                    local_name(&m).to_string()
                })
                .unwrap_or_default();
            operations.push(WsdlOperation {
                name,
                soap_action: String::new(),
                input_message,
                soap12: wsdl_soap12,
            });
        }
    }
    // Enrich with SOAPAction / soap12 from bindings.
    for (battrs, binner) in find_elements(xml, "binding") {
        let binding_12 = battrs.contains("soap12")
            || local_name(battrs.split_whitespace().next().unwrap_or("")).contains("binding")
                && binner.contains("soap12:");
        let binding_12 = binding_12 || binner.contains("<soap12:") || battrs.contains("soap12");
        for (oattrs, oinner) in find_elements(binner, "operation") {
            let name = attr(oattrs, "name");
            let action = find_elements(oinner, "operation")
                .first()
                .map(|(a, _)| attr(a, "soapAction"))
                .unwrap_or_default();
            if let Some(op) = operations.iter_mut().find(|o| o.name == name) {
                if !action.is_empty() {
                    op.soap_action = action;
                }
                if binding_12 {
                    op.soap12 = true;
                }
            }
        }
    }
    if operations.is_empty() {
        return Err("WSDL defines no operations".into());
    }
    Ok(WsdlService {
        target_ns,
        endpoint,
        operations,
    })
}

/// Parse a WSDL 2.0 document (`<description>` root): targetNamespace, `<interface>`
/// operations with input message refs, SOAP 1.1/1.2 `<binding>` SOAPActions and
/// `<service>/<endpoint>` address.
fn parse_wsdl_20(xml: &str) -> Result<WsdlService, String> {
    let desc = find_elements(xml, "description");
    if desc.is_empty() {
        return Err("Not a WSDL 2.0 document (no <description> element)".into());
    }
    let target_ns = attr(desc[0].0, "targetNamespace");
    let endpoint = find_elements(xml, "address")
        .into_iter()
        .find_map(|(a, _)| {
            let loc = attr(a, "location");
            (!loc.is_empty()).then_some(loc)
        })
        .or_else(|| {
            find_elements(xml, "endpoint")
                .into_iter()
                .find_map(|(a, _)| {
                    let loc = attr(a, "address");
                    (!loc.is_empty()).then_some(loc)
                })
        })
        .unwrap_or_default();
    if endpoint.is_empty() {
        return Err("WSDL has no <soap:address location=\"…\"> endpoint".into());
    }
    let mut operations: Vec<WsdlOperation> = Vec::new();
    for (_, iinner) in find_elements(xml, "interface") {
        for (oattrs, oinner) in find_elements(iinner, "operation") {
            let name = attr(oattrs, "name");
            if name.is_empty() || operations.iter().any(|o| o.name == name) {
                continue;
            }
            let input_message = find_elements(oinner, "input")
                .first()
                .map(|(a, _)| local_name(&attr(a, "message")).to_string())
                .unwrap_or_default();
            operations.push(WsdlOperation {
                name,
                soap_action: String::new(),
                input_message,
                soap12: false,
            });
        }
    }
    for (battrs, binner) in find_elements(xml, "binding") {
        let btype = attr(battrs, "type");
        let binding_12 = btype.to_ascii_lowercase().contains("soap12")
            || binner.to_ascii_lowercase().contains("soap12:")
            || binner.to_ascii_lowercase().contains("wsdl/soap12");
        let is_soap = btype.to_ascii_lowercase().contains("soap")
            || binner.to_ascii_lowercase().contains("<soap:")
            || binner.to_ascii_lowercase().contains("<soap12:");
        let default_action = find_elements(binner, "binding")
            .first()
            .map(|(a, _)| attr(a, "soapActionDefault"))
            .unwrap_or_default();
        for (oattrs, oinner) in find_elements(binner, "operation") {
            let mut name = attr(oattrs, "name");
            if name.is_empty() {
                name = local_name(&attr(oattrs, "ref")).to_string();
            }
            let mut action = find_elements(oinner, "operation")
                .first()
                .map(|(a, _)| attr(a, "soapAction"))
                .unwrap_or_default();
            if action.is_empty() && is_soap {
                action = default_action.clone();
            }
            if let Some(op) = operations.iter_mut().find(|o| o.name == name) {
                if !action.is_empty() {
                    op.soap_action = action;
                }
                if binding_12 {
                    op.soap12 = true;
                }
            }
        }
    }
    if operations.is_empty() {
        return Err("WSDL defines no operations".into());
    }
    Ok(WsdlService {
        target_ns,
        endpoint,
        operations,
    })
}

fn json_to_xml(name: &str, v: &Value) -> Result<String, String> {
    let tag = local_name(name.trim());
    if tag.is_empty()
        || !tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Err(format!("Invalid XML element name \"{name}\""));
    }
    match v {
        Value::Null => Ok(format!("<{tag}/>")),
        Value::Bool(b) => Ok(format!("<{tag}>{b}</{tag}>")),
        Value::Number(n) => Ok(format!("<{tag}>{n}</{tag}>")),
        Value::String(s) => Ok(format!("<{tag}>{}</{tag}>", xml_escape(s))),
        Value::Array(arr) => {
            let mut out = String::new();
            for item in arr {
                out.push_str(&json_to_xml(tag, item)?);
            }
            Ok(out)
        }
        Value::Object(map) => {
            let mut out = String::new();
            for (k, val) in map {
                out.push_str(&json_to_xml(k, val)?);
            }
            Ok(format!("<{tag}>{out}</{tag}>"))
        }
    }
}

/// Format a Unix timestamp (seconds) as ISO-8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn format_utc_iso8601(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

/// OASIS WS-Security UsernameToken PasswordDigest:
/// `Base64(SHA-1(nonce_bytes || created_utf8 || password_utf8))`.
pub fn password_digest(nonce_bytes: &[u8], created: &str, password: &str) -> String {
    let mut data = Vec::with_capacity(nonce_bytes.len() + created.len() + password.len());
    data.extend_from_slice(nonce_bytes);
    data.extend_from_slice(created.as_bytes());
    data.extend_from_slice(password.as_bytes());
    auth::base64_encode(&auth::sha1(&data))
}

fn random_nonce() -> Result<[u8; 16], String> {
    use ring::rand::SecureRandom;
    let rng = ring::rand::SystemRandom::new();
    let mut nonce = [0u8; 16];
    rng.fill(&mut nonce)
        .map_err(|_| "WS-Security: failed to generate nonce".to_string())?;
    Ok(nonce)
}

fn wsse_security_xml(
    security: &WsSecurity,
    soap12: bool,
    nonce: &[u8],
    created: &str,
) -> Result<String, String> {
    let username = security.username.trim();
    if username.is_empty() {
        return Err("WS-Security username is required".into());
    }
    let env_ns = if soap12 {
        "http://www.w3.org/2003/05/soap-envelope"
    } else {
        "http://schemas.xmlsoap.org/soap/envelope/"
    };
    let (pw_type, pw_value, digest_extra) = match security.password_type {
        PasswordType::PasswordText => {
            (WSSE_PASSWORD_TEXT, security.password.clone(), String::new())
        }
        PasswordType::PasswordDigest => {
            let digest = password_digest(nonce, created, &security.password);
            let nonce_b64 = auth::base64_encode(nonce);
            let extra = format!(
                "<wsse:Nonce EncodingType=\"{}\">{}</wsse:Nonce><wsu:Created>{}</wsu:Created>",
                xml_escape(WSSE_NONCE_ENCODING),
                nonce_b64,
                xml_escape(created)
            );
            (WSSE_PASSWORD_DIGEST, digest, extra)
        }
    };
    Ok(format!(
        "<wsse:Security xmlns:wsse=\"{}\" xmlns:wsu=\"{}\" xmlns:soapenv=\"{}\" soapenv:mustUnderstand=\"1\"><wsse:UsernameToken><wsse:Username>{}</wsse:Username><wsse:Password Type=\"{}\">{}</wsse:Password>{}</wsse:UsernameToken></wsse:Security>",
        WSSE_NS,
        WSU_NS,
        env_ns,
        xml_escape(username),
        pw_type,
        xml_escape(&pw_value),
        digest_extra
    ))
}

/// Build the `<wsse:Security>` header block for a UsernameToken (fresh random
/// nonce and current UTC timestamp for PasswordDigest).
pub fn wsse_username_token(security: &WsSecurity, soap12: bool) -> Result<String, String> {
    let nonce = random_nonce()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    wsse_security_xml(security, soap12, &nonce, &format_utc_iso8601(now))
}

/// Deterministic variant used by tests: fixed nonce bytes and created timestamp.
pub fn wsse_username_token_fixed(
    security: &WsSecurity,
    soap12: bool,
    nonce: &[u8],
    created: &str,
) -> Result<String, String> {
    wsse_security_xml(security, soap12, nonce, created)
}

/// Build a SOAP envelope for `operation`. `params` may be raw child XML (`<a>1</a>…`)
/// or a JSON object (nested objects/arrays become child elements).
pub fn build_envelope(
    target_ns: &str,
    operation: &str,
    params: &str,
    soap12: bool,
) -> Result<String, String> {
    build_envelope_with_options(target_ns, operation, params, soap12, None, "")
}

/// Build an envelope with optional WS-Security UsernameToken and extra raw SOAP
/// header children. Existing `header_xml` is merged with the Security header into
/// a single `<soap:Header>`.
pub fn build_envelope_with_options(
    target_ns: &str,
    operation: &str,
    params: &str,
    soap12: bool,
    security: Option<&WsSecurity>,
    header_xml: &str,
) -> Result<String, String> {
    let op = local_name(operation.trim());
    if op.is_empty()
        || !op
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Err("Operation name is required".into());
    }
    let trimmed = params.trim();
    let child_xml = if trimmed.is_empty() {
        String::new()
    } else if trimmed.starts_with('<') {
        trimmed.to_string()
    } else {
        let v: Value = serde_json::from_str(trimmed)
            .map_err(|e| format!("Params must be raw XML children or a JSON object: {e}"))?;
        match v {
            Value::Object(map) => {
                let mut out = String::new();
                for (k, val) in &map {
                    out.push_str(&json_to_xml(k, val)?);
                }
                out
            }
            _ => return Err("Params JSON must be an object".into()),
        }
    };
    let env_ns = if soap12 {
        "http://www.w3.org/2003/05/soap-envelope"
    } else {
        "http://schemas.xmlsoap.org/soap/envelope/"
    };
    let (tns_attr, op_tag) = if target_ns.trim().is_empty() {
        (String::new(), op.to_string())
    } else {
        (
            format!(" xmlns:tns=\"{}\"", xml_escape(target_ns.trim())),
            format!("tns:{op}"),
        )
    };
    let security_xml = match security {
        Some(s) => wsse_username_token(s, soap12)?,
        None => String::new(),
    };
    let header_inner = format!("{}{}", header_xml.trim(), security_xml);
    let header = if header_inner.is_empty() {
        String::new()
    } else {
        format!("<soap:Header>{header_inner}</soap:Header>")
    };
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><soap:Envelope xmlns:soap=\"{env_ns}\"{tns_attr}>{header}<soap:Body><{op_tag}>{child_xml}</{op_tag}></soap:Body></soap:Envelope>"
    ))
}

/// Parse a SOAP response: returns inner Body XML, or a Fault message when present.
pub fn parse_soap_response(status: u16, body: &str) -> SoapResult {
    let body_inner = find_elements(body, "Body")
        .into_iter()
        .next()
        .map(|(_, i)| i.trim().to_string())
        .unwrap_or_else(|| body.trim().to_string());
    if let Some((_, fault_inner)) = find_elements(&body_inner, "Fault").into_iter().next() {
        let mut msg = String::new();
        for tag in [
            "faultcode",
            "faultstring",
            "Value",
            "Text",
            "faultactor",
            "detail",
        ] {
            if let Some((_, inner)) = find_elements(fault_inner, tag).into_iter().next() {
                let t = inner_text(inner);
                if !t.is_empty() {
                    if !msg.is_empty() {
                        msg.push_str(" · ");
                    }
                    msg.push_str(&format!(
                        "{tag}: {}",
                        t.chars().take(220).collect::<String>()
                    ));
                }
                if msg.len() > 320 {
                    break;
                }
            }
        }
        let fault = if msg.is_empty() {
            format!("SOAP Fault (HTTP {status})")
        } else {
            format!("SOAP Fault (HTTP {status}): {msg}")
        };
        return SoapResult {
            status,
            fault: Some(fault),
            body_xml: body_inner,
            attachments: Vec::new(),
            xop_refs: Vec::new(),
        };
    }
    SoapResult {
        status,
        fault: None,
        body_xml: body_inner,
        attachments: Vec::new(),
        xop_refs: Vec::new(),
    }
}

fn header_param(header: &str, name: &str) -> Option<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in header.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                cur.push(ch);
            }
            ';' if !in_quotes => {
                parts.push(std::mem::take(&mut cur));
            }
            _ => cur.push(ch),
        }
    }
    parts.push(cur);
    for part in parts.into_iter().skip(1) {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        if k.trim().eq_ignore_ascii_case(name) {
            return Some(v.trim().trim_matches('"').trim().to_string());
        }
    }
    None
}

/// True when a response Content-Type indicates MTOM/XOP `multipart/related`.
pub fn is_mtom_response(content_type: &str) -> bool {
    let ct = content_type.to_ascii_lowercase();
    ct.contains("multipart/related") && (ct.contains("application/xop+xml") || ct.contains("xop"))
}

fn find_bytes(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > hay.len() || hay.len() - from < needle.len() {
        return None;
    }
    hay[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

type MimePart = (Vec<(String, String)>, Vec<u8>);

fn split_mime_parts(body: &[u8], boundary: &str) -> Vec<MimePart> {
    let delim = format!("--{boundary}");
    let db = delim.as_bytes();
    let mut positions = Vec::new();
    let mut i = 0usize;
    while i + db.len() <= body.len() {
        if &body[i..i + db.len()] == db {
            let at_line_start = i == 0 || body[i - 1] == b'\n';
            let after = i + db.len();
            let valid_after =
                after >= body.len() || matches!(body[after], b'\r' | b'\n' | b'-' | b' ' | b'\t');
            if at_line_start && valid_after {
                positions.push(i);
            }
            i = after;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    for (idx, &pos) in positions.iter().enumerate() {
        let line_end = find_bytes(body, b"\n", pos).unwrap_or(body.len());
        let delim_line = &body[pos..line_end];
        let closing = delim_line.trim_ascii().ends_with(b"--");
        if closing {
            break;
        }
        let content_start = if line_end < body.len() {
            line_end + 1
        } else {
            body.len()
        };
        let content_end = if idx + 1 < positions.len() {
            let mut end = positions[idx + 1];
            if end >= 2 && &body[end - 2..end] == b"\r\n" {
                end -= 2;
            } else if end >= 1 && body[end - 1] == b'\n' {
                end -= 1;
            }
            end.max(content_start)
        } else {
            body.len()
        };
        let part = &body[content_start..content_end];
        let (head, content) = if let Some(p) = find_bytes(part, b"\r\n\r\n", 0) {
            (&part[..p], &part[p + 4..])
        } else if let Some(p) = find_bytes(part, b"\n\n", 0) {
            (&part[..p], &part[p + 2..])
        } else {
            (&b""[..], part)
        };
        let mut headers = Vec::new();
        for line in String::from_utf8_lossy(head).lines() {
            if let Some((k, v)) = line.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        out.push((headers, content.to_vec()));
    }
    out
}

fn decode_mime_part(cte: &str, content: &[u8]) -> Result<Vec<u8>, String> {
    let enc = cte.trim().to_ascii_lowercase();
    if enc.contains("base64") {
        let s = String::from_utf8_lossy(content);
        let cleaned: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        auth::base64_decode(&cleaned)
            .ok_or_else(|| "MTOM part has invalid base64 content".to_string())
    } else {
        Ok(content.to_vec())
    }
}

fn extract_xop_refs(xml: &str) -> Vec<String> {
    let mut refs = Vec::new();
    for (attrs, _) in find_elements(xml, "Include") {
        let href = attr(attrs, "href");
        let cid = href
            .trim()
            .trim_start_matches("cid:")
            .trim_start_matches("CID:")
            .trim()
            .to_string();
        if !cid.is_empty() && !refs.contains(&cid) {
            refs.push(cid);
        }
    }
    refs
}

/// Parse an MTOM/XOP `multipart/related` SOAP response. The root part (the part
/// with `application/xop+xml` content type, or the first part) is parsed as the
/// SOAP envelope; remaining parts are decoded (Base64 or raw 8bit/binary) and
/// returned as attachments. `xop:Include href="cid:…"` references are recorded.
pub fn parse_mtom_response(
    status: u16,
    content_type: &str,
    body: &[u8],
) -> Result<SoapResult, String> {
    let boundary = header_param(content_type, "boundary")
        .filter(|b| !b.is_empty())
        .ok_or_else(|| "MTOM response Content-Type has no boundary".to_string())?;
    let parts = split_mime_parts(body, &boundary);
    if parts.is_empty() {
        return Err("MTOM response contains no MIME parts".into());
    }
    let mut parsed: Vec<(String, String, String, Vec<u8>)> = Vec::new();
    for (headers, content) in parts {
        let find = |name: &str| -> String {
            headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.trim().to_string())
                .unwrap_or_default()
        };
        let ct = find("Content-Type");
        let cid = find("Content-ID")
            .trim_start_matches('<')
            .trim_end_matches('>')
            .trim()
            .to_string();
        let cte = find("Content-Transfer-Encoding");
        let bytes = decode_mime_part(&cte, &content)?;
        parsed.push((ct, cid, cte, bytes));
    }
    let root_idx = parsed
        .iter()
        .position(|(ct, _, _, _)| ct.to_ascii_lowercase().contains("xop+xml"))
        .unwrap_or(0);
    let root_xml = String::from_utf8_lossy(&parsed[root_idx].3).into_owned();
    let mut attachments = Vec::new();
    for (idx, (ct, cid, _, bytes)) in parsed.into_iter().enumerate() {
        if idx == root_idx {
            continue;
        }
        attachments.push(SoapAttachment {
            cid,
            content_type: ct,
            bytes,
        });
    }
    let mut res = parse_soap_response(status, &root_xml);
    res.xop_refs = extract_xop_refs(&root_xml);
    if !attachments.is_empty() {
        res.body_xml.push_str(&format!(
            "\n\n── MTOM attachments ({}) ──",
            attachments.len()
        ));
        for (i, a) in attachments.iter().enumerate() {
            let ct = if a.content_type.is_empty() {
                "application/octet-stream"
            } else {
                a.content_type.as_str()
            };
            res.body_xml.push_str(&format!(
                "\n#{} cid:{} · {} · {} bytes",
                i + 1,
                if a.cid.is_empty() { "(none)" } else { &a.cid },
                ct,
                a.bytes.len()
            ));
        }
        if !res.xop_refs.is_empty() {
            res.body_xml
                .push_str(&format!("\nxop:Include refs: {}", res.xop_refs.join(", ")));
        }
    }
    res.attachments = attachments;
    Ok(res)
}

/// Parse a raw SOAP HTTP response, dispatching MTOM/XOP multipart responses.
pub fn parse_soap_http_response(
    status: u16,
    content_type: &str,
    body: &[u8],
) -> Result<SoapResult, String> {
    if is_mtom_response(content_type) {
        parse_mtom_response(status, content_type, body)
    } else {
        Ok(parse_soap_response(status, &String::from_utf8_lossy(body)))
    }
}

/// Build an outgoing MTOM/XOP `multipart/related` body with the SOAP envelope
/// as the root part and one binary attachment. Returns `(content_type, body)`.
/// If the envelope references `xop:Include` and lacks `xmlns:xop`, the namespace
/// is declared on `<soap:Envelope>`.
pub fn build_mtom_request(
    envelope: &str,
    attachment: &SoapAttachment,
    soap12: bool,
) -> Result<(String, Vec<u8>), String> {
    if envelope.trim().is_empty() {
        return Err("MTOM request needs a SOAP envelope".into());
    }
    let boundary = "----=_Part_ApiForge_MTOM_7d91c0";
    let cid = attachment
        .cid
        .trim()
        .trim_start_matches("cid:")
        .trim_start_matches("CID:")
        .trim_matches(|c| c == '<' || c == '>')
        .trim();
    let cid = if cid.is_empty() {
        "attachment1@apiforge"
    } else {
        cid
    };
    let root_ct = if soap12 {
        "application/soap+xml"
    } else {
        "text/xml"
    };
    let content_type = format!(
        "multipart/related; type=\"application/xop+xml\"; boundary=\"{boundary}\"; start=\"<root@apiforge>\"; start-info=\"{root_ct}\""
    );
    let mut env = envelope.to_string();
    if env.contains("xop:") && !env.contains("xmlns:xop=") {
        if let Some(pos) = env.find("<soap:Envelope") {
            if let Some(gt) = env[pos..].find('>') {
                env.insert_str(
                    pos + gt,
                    " xmlns:xop=\"http://www.w3.org/2004/08/xop/include\"",
                );
            }
        }
    }
    let att_ct = if attachment.content_type.trim().is_empty() {
        "application/octet-stream"
    } else {
        attachment.content_type.trim()
    };
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Type: application/xop+xml; charset=utf-8; type=\"{root_ct}\"\r\nContent-Transfer-Encoding: 8bit\r\nContent-ID: <root@apiforge>\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(env.as_bytes());
    body.extend_from_slice(b"\r\n");
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Type: {att_ct}\r\nContent-Transfer-Encoding: binary\r\nContent-ID: <{cid}>\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(&attachment.bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Ok((content_type, body))
}

fn soap_client(timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent(concat!("ApiForge/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("HTTP client setup failed: {e}"))
}

/// Fetch a WSDL or any text document (blocking).
pub fn fetch_text(url: &str, timeout_secs: u64) -> Result<String, String> {
    let client = soap_client(timeout_secs)?;
    let r = client
        .get(url)
        .send()
        .map_err(|e| format!("Request failed: {e}"))?;
    let status = r.status();
    let text = r
        .text()
        .map_err(|e| format!("Reading response failed: {e}"))?;
    if !status.is_success() {
        return Err(format!(
            "HTTP {} — {}",
            status.as_u16(),
            text.chars().take(200).collect::<String>()
        ));
    }
    Ok(text)
}

fn send_soap_raw(
    endpoint: &str,
    action: &str,
    content_type: &str,
    envelope_body: Vec<u8>,
    soap12: bool,
    timeout_secs: u64,
) -> Result<SoapResult, String> {
    let client = soap_client(timeout_secs)?;
    let mut req = client.post(endpoint).header("Content-Type", content_type);
    if !soap12 && !action.trim().is_empty() {
        req = req.header(
            "SOAPAction",
            format!("\"{}\"", action.trim().trim_matches('"')),
        );
    }
    let resp = req
        .body(envelope_body)
        .send()
        .map_err(|e| format!("SOAP request failed: {e}"))?;
    let status = resp.status().as_u16();
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let bytes = resp
        .bytes()
        .map_err(|e| format!("Reading SOAP response failed: {e}"))?;
    parse_soap_http_response(status, &content_type, &bytes)
}

/// POST a SOAP envelope to `endpoint` with the right headers (SOAPAction for 1.1).
pub fn send_soap(
    endpoint: &str,
    action: &str,
    envelope: &str,
    soap12: bool,
    timeout_secs: u64,
) -> Result<SoapResult, String> {
    let content_type = if soap12 {
        "application/soap+xml; charset=utf-8"
    } else {
        "text/xml; charset=utf-8"
    };
    send_soap_raw(
        endpoint,
        action,
        content_type,
        envelope.as_bytes().to_vec(),
        soap12,
        timeout_secs,
    )
}

/// POST a SOAP envelope as an MTOM/XOP `multipart/related` request with one
/// binary attachment. The envelope should reference the attachment with
/// `<xop:Include href="cid:<attachment cid>"/>`.
pub fn send_soap_mtom(
    endpoint: &str,
    action: &str,
    envelope: &str,
    soap12: bool,
    timeout_secs: u64,
    attachment: &SoapAttachment,
) -> Result<SoapResult, String> {
    let (content_type, body) = build_mtom_request(envelope, attachment, soap12)?;
    send_soap_raw(endpoint, action, &content_type, body, soap12, timeout_secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WSDL: &str = r#"<?xml version="1.0"?>
<definitions xmlns="http://schemas.xmlsoap.org/wsdl/" xmlns:soap="http://schemas.xmlsoap.org/wsdl/soap/" xmlns:tns="http://tempuri.org/" targetNamespace="http://tempuri.org/">
  <types><xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema"/></types>
  <message name="AddSoapIn"><part name="parameters" element="tns:Add"/></message>
  <portType name="CalculatorSoap">
    <operation name="Add"><documentation>Adds ints</documentation><input message="tns:AddSoapIn"/><output message="tns:AddSoapOut"/></operation>
    <operation name="Subtract"><input message="tns:SubtractSoapIn"/></operation>
  </portType>
  <binding name="CalculatorSoap" type="tns:CalculatorSoap">
    <soap:binding transport="http://schemas.xmlsoap.org/soap/http"/>
    <operation name="Add"><soap:operation soapAction="http://tempuri.org/Add" style="document"/></operation>
    <operation name="Subtract"><soap:operation soapAction="http://tempuri.org/Subtract"/></operation>
  </binding>
  <service name="Calculator">
    <port name="CalculatorSoap" binding="tns:CalculatorSoap"><soap:address location="http://www.dneonline.com/calculator.asmx"/></port>
  </service>
</definitions>"#;

    #[test]
    fn parses_wsdl_endpoint_namespace_and_operations() {
        let svc = parse_wsdl(WSDL).unwrap();
        assert_eq!(svc.target_ns, "http://tempuri.org/");
        assert_eq!(svc.endpoint, "http://www.dneonline.com/calculator.asmx");
        let names: Vec<&str> = svc.operations.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, vec!["Add", "Subtract"]);
        assert_eq!(svc.operations[0].soap_action, "http://tempuri.org/Add");
        assert_eq!(svc.operations[1].soap_action, "http://tempuri.org/Subtract");
        assert_eq!(svc.operations[0].input_message, "AddSoapIn");
        assert!(!svc.operations[0].soap12);
        assert!(parse_wsdl("<html>nope</html>").is_err());
        assert!(parse_wsdl(
            "<definitions><portType><operation name=\"X\"/></portType></definitions>"
        )
        .is_err());
        // SOAP 1.2 binding detection
        let wsdl12 = WSDL
            .replace(
                "xmlns:soap=\"http://schemas.xmlsoap.org/wsdl/soap/\"",
                "xmlns:soap12=\"http://schemas.xmlsoap.org/wsdl/soap12/\"",
            )
            .replace("<soap:binding", "<soap12:binding")
            .replace("<soap:operation", "<soap12:operation");
        let svc12 = parse_wsdl(&wsdl12).unwrap();
        assert!(svc12.operations[0].soap12);
    }

    #[test]
    fn builds_envelopes_json_xml_and_escaping() {
        let env = build_envelope(
            "http://tempuri.org/",
            "Add",
            r#"{"intA": 5, "intB": 7}"#,
            false,
        )
        .unwrap();
        assert!(
            env.contains("xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\""),
            "{env}"
        );
        assert!(env.contains("xmlns:tns=\"http://tempuri.org/\""), "{env}");
        assert!(
            env.contains("<soap:Body><tns:Add><intA>5</intA><intB>7</intB></tns:Add></soap:Body>"),
            "{env}"
        );

        let nested = build_envelope(
            "urn:x",
            "Order",
            r#"{"items":[{"sku":"A&B<1>","qty":2}],"note":null}"#,
            true,
        )
        .unwrap();
        assert!(
            nested.contains("http://www.w3.org/2003/05/soap-envelope"),
            "{nested}"
        );
        assert!(
            nested.contains("<items><qty>2</qty><sku>A&amp;B&lt;1&gt;</sku></items>"),
            "{nested}"
        );
        assert!(nested.contains("<note/>"), "{nested}");

        let raw = build_envelope("", "Ping", "<msg>hi</msg>", false).unwrap();
        assert!(raw.contains("<Ping><msg>hi</msg></Ping>"), "{raw}");
        assert!(!raw.contains("xmlns:tns"), "{raw}");
        assert!(build_envelope("tns", "", "{}", false).is_err());
        assert!(build_envelope("tns", "Bad Name", "{}", false).is_err());
        assert!(build_envelope("tns", "Op", "[1,2]", false).is_err());
    }

    #[test]
    fn parses_soap_success_and_fault() {
        let ok = r#"<?xml version="1.0"?><soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><AddResponse xmlns="http://tempuri.org/"><AddResult>12</AddResult></AddResponse></soap:Body></soap:Envelope>"#;
        let r = parse_soap_response(200, ok);
        assert_eq!(r.status, 200);
        assert!(r.fault.is_none());
        assert!(
            r.body_xml.contains("<AddResult>12</AddResult>"),
            "{}",
            r.body_xml
        );
        assert!(!r.body_xml.contains("Envelope"), "{}", r.body_xml);

        let fault = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring xml:lang="en">Server was unable to process request.</faultstring></s:Fault></s:Body></s:Envelope>"#;
        let f = parse_soap_response(500, fault);
        let msg = f.fault.unwrap();
        assert!(msg.contains("HTTP 500"), "{msg}");
        assert!(msg.contains("Client"), "{msg}");
        assert!(
            msg.contains("Server was unable to process request."),
            "{msg}"
        );
    }

    #[test]
    fn live_send_soap_posts_envelope_and_action() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            sock.set_read_timeout(Some(Duration::from_millis(500))).ok();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 1024];
            loop {
                match sock.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        let s = String::from_utf8_lossy(&buf);
                        if let Some(p) = s.find("\r\n\r\n") {
                            let head = &s[..p];
                            let clen = head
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
            let body = "<?xml version=\"1.0\"?><soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><AddResponse xmlns=\"http://tempuri.org/\"><AddResult>12</AddResult></AddResponse></soap:Body></soap:Envelope>";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/xml; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes());
            req
        });
        let env = build_envelope(
            "http://tempuri.org/",
            "Add",
            r#"{"intA":5,"intB":7}"#,
            false,
        )
        .unwrap();
        let res = send_soap(
            &format!("http://{addr}/calc.asmx"),
            "http://tempuri.org/Add",
            &env,
            false,
            5,
        )
        .unwrap();
        let req = server.join().unwrap();
        assert!(req.starts_with("POST /calc.asmx HTTP/1.1"), "{req}");
        assert!(
            req.to_ascii_lowercase()
                .contains("soapaction: \"http://tempuri.org/add\""),
            "{req}"
        );
        assert!(req.contains("text/xml"), "{req}");
        assert!(req.contains("<tns:Add><intA>5</intA>"), "{req}");
        assert_eq!(res.status, 200);
        assert!(res.fault.is_none());
        assert!(
            res.body_xml.contains("<AddResult>12</AddResult>"),
            "{}",
            res.body_xml
        );
    }

    const WSDL2: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<description xmlns="http://www.w3.org/ns/wsdl"
  xmlns:tns="http://example.org/stock"
  xmlns:soap12="http://schemas.xmlsoap.org/wsdl/soap12/"
  targetNamespace="http://example.org/stock">
  <types><xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema"/></types>
  <interface name="StockQuoteInterface">
    <operation name="GetQuote" pattern="http://www.w3.org/ns/wsdl/in-out">
      <input message="tns:GetQuoteRequest" element="tns:GetQuote"/>
      <output message="tns:GetQuoteResponse"/>
    </operation>
    <operation name="List">
      <input message="tns:ListRequest"/>
    </operation>
  </interface>
  <binding name="StockQuoteSoap12Binding" interface="tns:StockQuoteInterface" type="http://www.w3.org/ns/wsdl/soap12">
    <soap12:binding protocol="http://www.w3.org/ns/wsdl/soap/http" soapActionDefault="http://example.org/stock/default"/>
    <operation ref="tns:GetQuote">
      <soap12:operation soapAction="http://example.org/stock/GetQuote"/>
    </operation>
    <operation ref="tns:List">
      <soap12:operation/>
    </operation>
  </binding>
  <service name="StockQuoteService" interface="tns:StockQuoteInterface">
    <endpoint name="StockQuoteEndpoint" binding="tns:StockQuoteSoap12Binding">
      <soap12:address location="https://stock.example.org/soap12"/>
    </endpoint>
  </service>
</description>"#;

    #[test]
    fn parses_wsdl_2_description_interface_binding_and_endpoint() {
        let svc = parse_wsdl(WSDL2).unwrap();
        assert_eq!(svc.target_ns, "http://example.org/stock");
        assert_eq!(svc.endpoint, "https://stock.example.org/soap12");
        let names: Vec<&str> = svc.operations.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, vec!["GetQuote", "List"]);
        assert_eq!(svc.operations[0].input_message, "GetQuoteRequest");
        assert_eq!(
            svc.operations[0].soap_action,
            "http://example.org/stock/GetQuote"
        );
        assert_eq!(
            svc.operations[1].soap_action,
            "http://example.org/stock/default"
        );
        assert!(svc.operations[0].soap12);
        assert!(svc.operations[1].soap12);

        // SOAP 1.1 WSDL 2.0 binding (soap:binding / type .../wsdl/soap)
        let wsdl11 = WSDL2
            .replace("xmlns:soap12=", "xmlns:soap=")
            .replace(
                "http://www.w3.org/ns/wsdl/soap12",
                "http://www.w3.org/ns/wsdl/soap",
            )
            .replace("soap12:", "soap:");
        let svc11 = parse_wsdl(&wsdl11).unwrap();
        assert!(!svc11.operations[0].soap12);
        assert_eq!(
            svc11.operations[0].soap_action,
            "http://example.org/stock/GetQuote"
        );
        // WSDL 2.0 with no endpoint/operations errors
        assert!(parse_wsdl(
            r#"<description xmlns="http://www.w3.org/ns/wsdl" targetNamespace="urn:x"><interface name="I"><operation name="O"/></interface></description>"#
        )
        .is_err());
    }

    #[test]
    fn ws_security_username_token_text_digest_and_header_merge() {
        let text_sec = WsSecurity {
            username: "alice".into(),
            password: "s3cr<et".into(),
            password_type: PasswordType::PasswordText,
        };
        let nonce = [0u8; 4];
        let xml =
            wsse_username_token_fixed(&text_sec, false, &nonce, "2026-01-01T00:00:00Z").unwrap();
        assert!(xml.starts_with("<wsse:Security "), "{xml}");
        assert!(xml.contains("soapenv:mustUnderstand=\"1\""), "{xml}");
        assert!(
            xml.contains("xmlns:soapenv=\"http://schemas.xmlsoap.org/soap/envelope/\""),
            "{xml}"
        );
        assert!(
            xml.contains("<wsse:Username>alice</wsse:Username>"),
            "{xml}"
        );
        assert!(
            xml.contains("Type=\"http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordText\">s3cr&lt;et</wsse:Password>"),
            "{xml}"
        );
        assert!(!xml.contains("Nonce"), "{xml}");
        assert!(!xml.contains("Created"), "{xml}");

        // PasswordDigest with fixed nonce/created: Base64(SHA-1(nonce || created || password))
        let digest_sec = WsSecurity {
            username: "alice".into(),
            password: "secret".into(),
            password_type: PasswordType::PasswordDigest,
        };
        let nonce_bytes: Vec<u8> = (1u8..=16).collect();
        let created = "2026-12-21T10:00:00Z";
        let expected = "mmvOvsjVYIG3jcTLGMZBlavArdU=";
        let mut raw = Vec::new();
        raw.extend_from_slice(&nonce_bytes);
        raw.extend_from_slice(created.as_bytes());
        raw.extend_from_slice(b"secret");
        assert_eq!(auth::base64_encode(&auth::sha1(&raw)), expected);
        assert_eq!(password_digest(&nonce_bytes, created, "secret"), expected);
        let dxml = wsse_username_token_fixed(&digest_sec, false, &nonce_bytes, created).unwrap();
        assert!(
            dxml.contains("#PasswordDigest\">mmvOvsjVYIG3jcTLGMZBlavArdU=</wsse:Password>"),
            "{dxml}"
        );
        assert!(
            dxml.contains("<wsse:Nonce EncodingType=\"http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary\">AQIDBAUGBwgJCgsMDQ4PEA==</wsse:Nonce>"),
            "{dxml}"
        );
        assert!(
            dxml.contains(&format!("<wsu:Created>{created}</wsu:Created>")),
            "{dxml}"
        );
        assert_eq!(format_utc_iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc_iso8601(1_700_000_000), "2023-11-14T22:13:20Z");

        // Header merge with existing SOAP headers and SOAP 1.2 mustUnderstand namespace
        let merged = build_envelope_with_options(
            "urn:test",
            "Ping",
            r#"{"x":1}"#,
            true,
            Some(&digest_sec),
            r#"<h:Auth xmlns:h="urn:h">tok</h:Auth>"#,
        )
        .unwrap();
        assert_eq!(merged.matches("<soap:Header>").count(), 1, "{merged}");
        assert!(
            merged.contains("<soap:Header><h:Auth xmlns:h=\"urn:h\">tok</h:Auth><wsse:Security "),
            "{merged}"
        );
        assert!(merged.contains("<soap:Body><tns:Ping>"), "{merged}");
        assert!(
            merged.contains("xmlns:soapenv=\"http://www.w3.org/2003/05/soap-envelope\""),
            "{merged}"
        );
        // Live random nonce path produces Nonce + Created and rejects empty username
        let live = wsse_username_token(&digest_sec, true).unwrap();
        assert!(
            live.contains("<wsse:Nonce ") && live.contains("<wsu:Created>"),
            "{live}"
        );
        let empty = WsSecurity::default();
        assert!(wsse_username_token(&empty, false).is_err());
    }

    #[test]
    fn parses_mtom_multipart_with_binary_and_base64_parts() {
        let boundary = "MIMEBoundary_abc123";
        let root = r#"<?xml version="1.0"?><soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" xmlns:xop="http://www.w3.org/2004/08/xop/include"><soap:Body><GetImageResponse xmlns="urn:img"><Image><xop:Include href="cid:image1@example.org"/></Image><Note><xop:Include href="cid:note@example.org"/></Note></GetImageResponse></soap:Body></soap:Envelope>"#;
        let binary: Vec<u8> = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0xFF];
        let note_b64 = auth::base64_encode(b"hello attachment");
        let mut body = Vec::new();
        body.extend_from_slice(format!("--{boundary}\r\nContent-Type: application/xop+xml; charset=UTF-8; type=\"text/xml\"\r\nContent-Transfer-Encoding: 8bit\r\nContent-ID: <root@example.org>\r\n\r\n").as_bytes());
        body.extend_from_slice(root.as_bytes());
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(format!("--{boundary}\r\nContent-Type: image/png\r\nContent-Transfer-Encoding: binary\r\nContent-ID: <image1@example.org>\r\n\r\n").as_bytes());
        body.extend_from_slice(&binary);
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(format!("--{boundary}\r\nContent-Type: text/plain\r\nContent-Transfer-Encoding: base64\r\nContent-ID: <note@example.org>\r\n\r\n{note_b64}\r\n").as_bytes());
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        let ct = format!("multipart/related; type=\"application/xop+xml\"; boundary=\"{boundary}\"; start=\"<root@example.org>\"; start-info=\"text/xml\"");
        assert!(is_mtom_response(&ct));
        let res = parse_soap_http_response(200, &ct, &body).unwrap();
        assert_eq!(res.status, 200);
        assert!(res.fault.is_none());
        assert!(
            res.body_xml.contains("<GetImageResponse"),
            "{}",
            res.body_xml
        );
        assert!(
            res.body_xml.contains("MTOM attachments (2)"),
            "{}",
            res.body_xml
        );
        assert_eq!(res.xop_refs, vec!["image1@example.org", "note@example.org"]);
        assert_eq!(res.attachments.len(), 2);
        assert_eq!(res.attachments[0].cid, "image1@example.org");
        assert_eq!(res.attachments[0].content_type, "image/png");
        assert_eq!(res.attachments[0].bytes, binary);
        assert_eq!(res.attachments[1].cid, "note@example.org");
        assert_eq!(res.attachments[1].content_type, "text/plain");
        assert_eq!(res.attachments[1].bytes, b"hello attachment");
        assert!(!is_mtom_response("text/xml; charset=utf-8"));
        assert!(parse_mtom_response(
            200,
            "multipart/related; type=\"application/xop+xml\"",
            &body
        )
        .is_err());
        assert!(parse_mtom_response(200, &ct, b"no parts here").is_err());
    }

    #[test]
    fn builds_outgoing_mtom_request_with_xop_namespace() {
        let env = build_envelope(
            "urn:img",
            "Upload",
            r#"<data><xop:Include href="cid:attachment1@apiforge"/></data>"#,
            false,
        )
        .unwrap();
        let att = SoapAttachment {
            cid: "attachment1@apiforge".into(),
            content_type: "image/png".into(),
            bytes: vec![0x89, 0x50, 0x00, 0xFF],
        };
        let (ct, body) = build_mtom_request(&env, &att, false).unwrap();
        assert!(
            ct.starts_with("multipart/related; type=\"application/xop+xml\""),
            "{ct}"
        );
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("Content-ID: <root@apiforge>"), "{text}");
        assert!(
            text.contains("xmlns:xop=\"http://www.w3.org/2004/08/xop/include\""),
            "{text}"
        );
        assert!(text.contains("Content-Type: image/png"), "{text}");
        assert!(
            text.contains("Content-ID: <attachment1@apiforge>"),
            "{text}"
        );
        assert!(text.contains("Content-Transfer-Encoding: binary"), "{text}");
        // Parse our own multipart request back as a MTOM response structure
        let parsed = parse_mtom_response(200, &ct, &body).unwrap();
        assert_eq!(parsed.attachments.len(), 1);
        assert_eq!(parsed.attachments[0].bytes, att.bytes);
        assert_eq!(parsed.xop_refs, vec!["attachment1@apiforge"]);
    }

    #[test]
    fn live_send_soap_parses_mtom_multipart_response() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let binary: Vec<u8> = vec![0x00, 0x01, 0x02, 0xFE, 0xFF, b'\r', b'\n', b'x'];
        let boundary = "LiveMtomBoundary_9f";
        let root = r#"<?xml version="1.0"?><soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" xmlns:xop="http://www.w3.org/2004/08/xop/include"><soap:Body><DownloadResponse xmlns="urn:files"><File><xop:Include href="cid:file1@live"/></File></DownloadResponse></soap:Body></soap:Envelope>"#;
        let mut resp_body = Vec::new();
        resp_body.extend_from_slice(format!("--{boundary}\r\nContent-Type: application/xop+xml; charset=UTF-8; type=\"text/xml\"\r\nContent-Transfer-Encoding: 8bit\r\nContent-ID: <root@live>\r\n\r\n{root}\r\n").as_bytes());
        resp_body.extend_from_slice(format!("--{boundary}\r\nContent-Type: application/octet-stream\r\nContent-Transfer-Encoding: binary\r\nContent-ID: <file1@live>\r\n\r\n").as_bytes());
        resp_body.extend_from_slice(&binary);
        resp_body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let resp_body_for_server = resp_body.clone();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            sock.set_read_timeout(Some(Duration::from_millis(500))).ok();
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
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: multipart/related; type=\"application/xop+xml\"; boundary=\"{boundary}\"; start=\"<root@live>\"; start-info=\"text/xml\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                resp_body_for_server.len()
            );
            let _ = sock.write_all(head.as_bytes());
            let _ = sock.write_all(&resp_body_for_server);
            String::from_utf8_lossy(&buf).to_string()
        });
        let env = build_envelope("urn:files", "Download", r#"{"id":1}"#, false).unwrap();
        let res = send_soap(
            &format!("http://{addr}/files.svc"),
            "urn:files/Download",
            &env,
            false,
            5,
        )
        .unwrap();
        let req = server.join().unwrap();
        assert!(req.starts_with("POST /files.svc HTTP/1.1"), "{req}");
        assert_eq!(res.status, 200);
        assert!(res.fault.is_none());
        assert!(
            res.body_xml.contains("<DownloadResponse"),
            "{}",
            res.body_xml
        );
        assert_eq!(res.xop_refs, vec!["file1@live"]);
        assert_eq!(res.attachments.len(), 1);
        assert_eq!(res.attachments[0].cid, "file1@live");
        assert_eq!(res.attachments[0].content_type, "application/octet-stream");
        assert_eq!(res.attachments[0].bytes, binary);
    }
}
