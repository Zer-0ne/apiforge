//! Multi-step request flows: chaining with JSONPath/header extraction, conditions,
//! retries and expected-status assertions. Fully local (no cloud Flows).

use crate::http::{self, HttpResponse};
use crate::model::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
pub struct Flow {
    #[serde(default)]
    pub id: Id,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub collection_id: Option<String>,
    /// Flow-local variables available to every step (`{{name}}`).
    #[serde(default)]
    pub variables: BTreeMap<String, String>,
    #[serde(default)]
    pub steps: Vec<FlowStep>,
}

impl Flow {
    pub fn new(name: &str) -> Self {
        Flow {
            id: new_id("flow"),
            name: name.to_string(),
            description: String::new(),
            collection_id: None,
            variables: BTreeMap::new(),
            steps: Vec::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
pub struct FlowStep {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub method: Method,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub headers: Vec<Kv>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub extract: Vec<ExtractRule>,
    #[serde(default)]
    pub run_if: Option<FlowCondition>,
    #[serde(default)]
    pub expect_status: Option<u16>,
    #[serde(default)]
    pub retries: u32,
    #[serde(default)]
    pub retry_delay_ms: u64,
    #[serde(default)]
    pub stop_on_failure: bool,
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExtractSource {
    #[default]
    Json,
    Header,
    Status,
    Body,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
pub struct ExtractRule {
    /// Variable to assign (available to later steps as `{{var}}`).
    #[serde(default)]
    pub var: String,
    #[serde(default)]
    pub source: ExtractSource,
    /// JSONPath (`$.token`, `$.items[0].id`) or header name for `Header`.
    #[serde(default)]
    pub path: String,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
pub struct FlowCondition {
    #[serde(default)]
    pub var: String,
    #[serde(default)]
    pub equals: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepOutcome {
    pub name: String,
    pub status: Option<u16>,
    pub duration_ms: u64,
    pub attempts: u32,
    pub skipped: bool,
    pub passed: bool,
    pub error: Option<String>,
    pub extracted: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowReport {
    pub name: String,
    pub steps: Vec<StepOutcome>,
    pub variables: BTreeMap<String, String>,
    pub duration_ms: u64,
}

impl FlowReport {
    pub fn passed(&self) -> bool {
        self.steps.iter().all(|s| s.passed || s.skipped)
    }

    pub fn to_text(&self) -> String {
        let mut out = format!(
            "FLOW {} — {} ({} ms) — {}\n",
            self.name,
            if self.passed() { "PASS" } else { "FAIL" },
            self.duration_ms,
            self.steps
                .iter()
                .filter(|s| s.passed && !s.skipped)
                .count()
                .to_string()
                + "/"
                + &self.steps.iter().filter(|s| !s.skipped).count().to_string()
        );
        for s in &self.steps {
            if s.skipped {
                out.push_str(&format!("  SKIP {} (condition not met)\n", s.name));
                continue;
            }
            out.push_str(&format!(
                "  {} {} — {} {} — {} ms (attempt {}){}\n",
                if s.passed { "PASS" } else { "FAIL" },
                s.name,
                s.status
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "ERR".into()),
                if s.passed { "ok" } else { "failed" },
                s.duration_ms,
                s.attempts,
                s.error
                    .as_ref()
                    .map(|e| format!(" — {e}"))
                    .unwrap_or_default()
            ));
            for (k, v) in &s.extracted {
                out.push_str(&format!("      extracted {k} = {v}\n"));
            }
        }
        if !self.variables.is_empty() {
            out.push_str("variables: ");
            let pairs: Vec<String> = self
                .variables
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            out.push_str(&pairs.join(", "));
            out.push('\n');
        }
        out
    }
}

/// Minimal JSONPath subset: `$`, `.key`, `['key']`, `[index]`, `[*]` (first match).
/// Returns the selected value (or None).
pub fn json_path<'a>(value: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    let mut cur = value;
    let mut rest = path.trim();
    if let Some(r) = rest.strip_prefix('$') {
        rest = r;
    }
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'.' => {
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != b'.' && bytes[i] != b'[' {
                    i += 1;
                }
                let key = &rest[start..i];
                if key.is_empty() {
                    continue;
                }
                if key == "*" {
                    cur = cur
                        .as_array()?
                        .first()
                        .or_else(|| cur.as_object()?.values().next())?;
                } else {
                    cur = cur.get(key)?;
                }
            }
            b'[' => {
                i += 1;
                if i >= bytes.len() {
                    return None;
                }
                if bytes[i] == b'\'' || bytes[i] == b'"' {
                    let quote = bytes[i];
                    i += 1;
                    let start = i;
                    while i < bytes.len() && bytes[i] != quote {
                        i += 1;
                    }
                    let key = &rest[start..i];
                    if i < bytes.len() {
                        i += 1;
                    }
                    if i < bytes.len() && bytes[i] == b']' {
                        i += 1;
                    }
                    cur = cur.get(key)?;
                } else {
                    let start = i;
                    while i < bytes.len() && bytes[i] != b']' {
                        i += 1;
                    }
                    let idx_str = &rest[start..i];
                    if i < bytes.len() {
                        i += 1;
                    }
                    if idx_str.trim() == "*" {
                        cur = cur.as_array()?.first()?;
                    } else {
                        let idx: usize = idx_str.trim().parse().ok()?;
                        cur = cur.get(idx)?;
                    }
                }
            }
            _ => return None,
        }
    }
    Some(cur)
}

fn json_value_to_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Apply a step's extraction rules against a response.
pub fn extract_rules(
    rules: &[ExtractRule],
    resp: &HttpResponse,
) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    let body_text = resp.body_text();
    let parsed_json: Option<serde_json::Value> = serde_json::from_str(&body_text).ok();
    for rule in rules {
        let var = rule.var.trim();
        if var.is_empty() {
            continue;
        }
        let value = match rule.source {
            ExtractSource::Status => resp.status.to_string(),
            ExtractSource::Body => body_text.clone(),
            ExtractSource::Header => resp
                .header(&rule.path)
                .ok_or_else(|| format!("header `{}` not found", rule.path))?
                .to_string(),
            ExtractSource::Json => {
                let doc = parsed_json
                    .as_ref()
                    .ok_or_else(|| "response body is not JSON".to_string())?;
                let hit = json_path(doc, &rule.path)
                    .ok_or_else(|| format!("JSONPath `{}` not found", rule.path))?;
                json_value_to_string(hit)
            }
        };
        out.insert(var.to_string(), value);
    }
    Ok(out)
}

/// Execute every step of a flow sequentially. Extracted variables feed later steps.
pub fn run_flow(store: &Store, flow: &Flow, settings: &Settings) -> FlowReport {
    let started = Instant::now();
    let mut report = FlowReport {
        name: flow.name.clone(),
        ..Default::default()
    };
    let mut bag = store.var_bag_for(flow.collection_id.as_deref());
    for (k, v) in &flow.variables {
        bag.local.insert(k.clone(), v.clone());
    }
    for step in &flow.steps {
        let step_name = if step.name.trim().is_empty() {
            format!("{} {}", step.method.as_str(), step.url)
        } else {
            step.name.clone()
        };
        if let Some(cond) = &step.run_if {
            if !cond.var.trim().is_empty() {
                let got = bag.resolve(&format!("{{{{{}}}}}", cond.var.trim()));
                if got != cond.equals {
                    report.steps.push(StepOutcome {
                        name: step_name,
                        skipped: true,
                        passed: true,
                        ..Default::default()
                    });
                    continue;
                }
            }
        }
        let t0 = Instant::now();
        let headers: Vec<Kv> = step
            .headers
            .iter()
            .filter(|h| !h.key.trim().is_empty())
            .cloned()
            .collect();
        let spec = RequestSpec {
            name: step_name.clone(),
            method: step.method,
            url: step.url.clone(),
            headers: if headers.is_empty() {
                vec![Kv::blank()]
            } else {
                headers
            },
            body: if step.body.trim().is_empty() {
                Body::None
            } else {
                Body::Raw {
                    lang: RawLang::Text,
                    text: step.body.clone(),
                }
            },
            ..Default::default()
        };
        let max_attempts = step.retries.saturating_add(1);
        let mut outcome = StepOutcome {
            name: step_name.clone(),
            ..Default::default()
        };
        let mut last_err: Option<String> = None;
        for attempt in 1..=max_attempts {
            outcome.attempts = attempt;
            let resolved_url = spec.normalized_url(&bag.resolve(&spec.url));
            let cookie_header = cookie_header_from(&store.cookies, &resolved_url);
            let prepared =
                match http::prepare(&spec, &Auth::None, &bag, cookie_header.as_deref(), settings) {
                    Ok(p) => p,
                    Err(e) => {
                        last_err = Some(e);
                        break;
                    }
                };
            match http::send(&prepared, settings) {
                Ok(resp) => {
                    outcome.status = Some(resp.status);
                    let status_ok = step
                        .expect_status
                        .map(|want| want == resp.status)
                        .unwrap_or(resp.status < 400);
                    let mut err: Option<String> = None;
                    if !status_ok {
                        err = Some(match step.expect_status {
                            Some(want) => format!("expected HTTP {want}, got {}", resp.status),
                            None => format!("HTTP error status {}", resp.status),
                        });
                    }
                    if err.is_none() {
                        match extract_rules(&step.extract, &resp) {
                            Ok(vals) => {
                                for (k, v) in vals {
                                    bag.local.insert(k.clone(), v.clone());
                                    outcome.extracted.insert(k, v);
                                }
                                outcome.passed = true;
                                last_err = None;
                            }
                            Err(e) => err = Some(format!("extract failed: {e}")),
                        }
                    }
                    if let Some(e) = err {
                        last_err = Some(e);
                    }
                }
                Err(e) => {
                    outcome.status = None;
                    last_err = Some(e);
                }
            }
            if outcome.passed {
                break;
            }
            if attempt < max_attempts && step.retry_delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(step.retry_delay_ms));
            }
        }
        outcome.duration_ms = t0.elapsed().as_millis() as u64;
        if !outcome.passed {
            outcome.error = last_err.or_else(|| Some("step failed".into()));
        }
        let stop = !outcome.passed && step.stop_on_failure;
        report.steps.push(outcome);
        if stop {
            break;
        }
    }
    report.variables = bag.local;
    report.duration_ms = started.elapsed().as_millis() as u64;
    report
}

/// Execute a flow parsed from JSON text (used by the Flows modal).
pub fn run_flow_json(
    store: &Store,
    flow_json: &str,
    settings: &Settings,
) -> Result<FlowReport, String> {
    let flow: Flow =
        serde_json::from_str(flow_json).map_err(|e| format!("Invalid flow JSON: {e}"))?;
    if flow.steps.is_empty() {
        return Err("Flow has no steps".into());
    }
    Ok(run_flow(store, &flow, settings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn serve(responses: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for resp in responses {
                let Ok((mut sock, _)) = listener.accept() else {
                    break;
                };
                sock.set_read_timeout(Some(Duration::from_secs(2))).ok();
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
                seen.push(String::from_utf8_lossy(&buf).to_string());
                let _ = sock.write_all(resp.as_bytes());
            }
            seen
        });
        (format!("http://{addr}"), handle)
    }

    fn ok_json(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
    }

    #[test]
    fn json_path_subset() {
        let doc = serde_json::json!({
            "token": "abc",
            "user": {"id": 7, "roles": ["admin", "dev"]},
            "items": [{"sku": "A1"}, {"sku": "B2"}],
            "weird key": true
        });
        assert_eq!(json_path(&doc, "$.token").unwrap(), "abc");
        assert_eq!(json_path(&doc, "$.user.id").unwrap(), 7);
        assert_eq!(json_path(&doc, "$.user.roles[0]").unwrap(), "admin");
        assert_eq!(json_path(&doc, "$.items[1].sku").unwrap(), "B2");
        assert_eq!(json_path(&doc, "$['weird key']").unwrap(), true);
        assert_eq!(json_path(&doc, "$.user.roles[*]").unwrap(), "admin");
        assert!(json_path(&doc, "$.missing").is_none());
        assert!(json_path(&doc, "$.user.roles[9]").is_none());
        assert!(json_path(&doc, "$.user.id.foo").is_none());
    }

    #[test]
    fn flow_chains_extraction_condition_retry_and_assertions() {
        let (base, srv) = serve(vec![
            ok_json(r#"{"token":"tok-1","user":{"id":42}}"#), // step 1
            "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .into(), // step 2 attempt 1 (fails)
            ok_json(r#"{"ok":true}"#),                        // step 2 attempt 2 (retry succeeds)
        ]);
        let flow = Flow {
            id: "flow_test".into(),
            name: "Chain".into(),
            variables: BTreeMap::from([("host".to_string(), base.clone())]),
            collection_id: None,
            description: String::new(),
            steps: vec![
                FlowStep {
                    name: "login".into(),
                    method: Method::POST,
                    url: "{{host}}/login".into(),
                    headers: vec![Kv::new("Content-Type", "application/json")],
                    body: r#"{"user":"a"}"#.into(),
                    extract: vec![
                        ExtractRule {
                            var: "token".into(),
                            source: ExtractSource::Json,
                            path: "$.token".into(),
                        },
                        ExtractRule {
                            var: "uid".into(),
                            source: ExtractSource::Json,
                            path: "$.user.id".into(),
                        },
                    ],
                    expect_status: Some(200),
                    ..Default::default()
                },
                FlowStep {
                    name: "profile".into(),
                    method: Method::GET,
                    url: "{{host}}/me".into(),
                    headers: vec![Kv::new("Authorization", "Bearer {{token}}")],
                    expect_status: Some(200),
                    retries: 1,
                    run_if: Some(FlowCondition {
                        var: "uid".into(),
                        equals: "42".into(),
                    }),
                    ..Default::default()
                },
                FlowStep {
                    name: "skipped".into(),
                    method: Method::GET,
                    url: "{{host}}/never".into(),
                    run_if: Some(FlowCondition {
                        var: "token".into(),
                        equals: "different".into(),
                    }),
                    ..Default::default()
                },
            ],
        };
        let store = Store::default();
        let report = run_flow(&store, &flow, &Settings::default());
        assert!(report.passed(), "{}", report.to_text());
        assert_eq!(report.steps.len(), 3);
        assert_eq!(report.steps[0].status, Some(200));
        assert_eq!(
            report.steps[0].extracted.get("token").map(String::as_str),
            Some("tok-1")
        );
        assert_eq!(report.steps[1].status, Some(200));
        assert_eq!(report.steps[1].attempts, 2, "retry after 500");
        assert!(report.steps[2].skipped);
        assert_eq!(
            report.variables.get("token").map(String::as_str),
            Some("tok-1")
        );
        assert_eq!(report.variables.get("uid").map(String::as_str), Some("42"));
        assert!(report.to_text().contains("extracted token = tok-1"));
        let seen = srv.join().unwrap();
        assert!(seen[0].starts_with("POST /login"), "{}", seen[0]);
        assert!(seen[1].starts_with("GET /me"), "{}", seen[1]);
        assert!(
            seen[1]
                .to_ascii_lowercase()
                .contains("authorization: bearer tok-1"),
            "{}",
            seen[1]
        );
        assert_eq!(seen.len(), 3, "no request for skipped step");
    }

    #[test]
    fn flow_reports_expectation_mismatch_extract_error_and_stop_on_failure() {
        let (base, _srv) = serve(vec![
            ok_json(r#"{"a":1}"#),
            ok_json(r#"{"b":2}"#),
            ok_json(r#"{"c":3}"#),
        ]);
        let flow = Flow {
            id: "f2".into(),
            name: "Fail".into(),
            description: String::new(),
            collection_id: None,
            variables: BTreeMap::new(),
            steps: vec![
                FlowStep {
                    name: "bad status".into(),
                    method: Method::GET,
                    url: format!("{base}/x"),
                    expect_status: Some(201),
                    stop_on_failure: true,
                    ..Default::default()
                },
                FlowStep {
                    name: "never".into(),
                    method: Method::GET,
                    url: format!("{base}/y"),
                    ..Default::default()
                },
            ],
        };
        let report = run_flow(&Store::default(), &flow, &Settings::default());
        assert!(!report.passed());
        assert_eq!(report.steps.len(), 1, "stop_on_failure halts the flow");
        assert!(report.steps[0]
            .error
            .as_deref()
            .unwrap_or("")
            .contains("expected HTTP 201"));

        let flow2 = Flow {
            id: "f3".into(),
            name: "Extract err".into(),
            description: String::new(),
            collection_id: None,
            variables: BTreeMap::new(),
            steps: vec![FlowStep {
                name: "missing path".into(),
                method: Method::GET,
                url: format!("{base}/z"),
                extract: vec![ExtractRule {
                    var: "nope".into(),
                    source: ExtractSource::Json,
                    path: "$.missing".into(),
                }],
                ..Default::default()
            }],
        };
        let report2 = run_flow(&Store::default(), &flow2, &Settings::default());
        assert!(!report2.passed());
        assert!(report2.steps[0]
            .error
            .as_deref()
            .unwrap_or("")
            .contains("extract failed"));

        let bad = run_flow_json(&Store::default(), "{nope", &Settings::default()).unwrap_err();
        assert!(bad.contains("Invalid flow JSON"), "{bad}");
        let empty = run_flow_json(
            &Store::default(),
            r#"{"name":"x","steps":[]}"#,
            &Settings::default(),
        )
        .unwrap_err();
        assert!(empty.contains("no steps"), "{empty}");
    }

    #[test]
    fn flow_json_roundtrip_serde_defaults() {
        let flow: Flow = serde_json::from_str(
            r#"{"name":"Minimal","steps":[{"url":"http://x/","extract":[{"var":"t","path":"$.t"}]}]}"#,
        )
        .unwrap();
        assert_eq!(flow.steps[0].method, Method::GET);
        assert_eq!(flow.steps[0].extract[0].source, ExtractSource::Json);
        let json = serde_json::to_string(&flow).unwrap();
        let back: Flow = serde_json::from_str(&json).unwrap();
        assert_eq!(back.name, "Minimal");
        assert_eq!(back.steps.len(), 1);
    }
}
