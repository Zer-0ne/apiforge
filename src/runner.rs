//! Collection runner (iterations, data files, delays, stop flag) used by the UI and monitors.

use crate::model::*;
use crate::pipeline::{self, RunInput, VarUpdates};
use crate::scripts::{ScriptInfo, TestResult};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct RunnerConfig {
    pub collection_id: String,
    pub folder_id: Option<String>,
    pub iterations: u32,
    pub delay_ms: u64,
    pub data_rows: Vec<BTreeMap<String, String>>,
}

impl RunnerConfig {
    pub fn new(collection_id: &str) -> Self {
        RunnerConfig {
            collection_id: collection_id.to_string(),
            folder_id: None,
            iterations: 1,
            delay_ms: 0,
            data_rows: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct RunnerResult {
    pub iteration: u32,
    pub name: String,
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub status_text: String,
    pub duration_ms: Option<u64>,
    pub size: Option<usize>,
    pub tests: Vec<TestResult>,
    pub logs: Vec<String>,
    pub error: Option<String>,
}

impl RunnerResult {
    /// True when the request ran without error and every test passed.
    pub fn passed(&self) -> bool {
        self.error.is_none() && self.tests.iter().all(|t| t.passed)
    }
}

/// Build the pipeline input for one saved request inside a collection.
pub fn run_input_for(
    store: &Store,
    collection: &Collection,
    saved: &SavedRequest,
    data: BTreeMap<String, String>,
    iteration: u32,
    iteration_count: u32,
    event: &str,
) -> Option<RunInput> {
    let eff = collection.effective_for(&saved.id)?;
    let mut bag = store.var_bag_for(Some(&collection.id));
    bag.data = data;
    Some(RunInput {
        spec: saved.spec.clone(),
        auth: eff.auth,
        pre_scripts: eff.pre_scripts,
        post_scripts: eff.post_scripts,
        bag,
        info: ScriptInfo {
            request_name: saved.spec.display_name(),
            event: event.to_string(),
            iteration,
            iteration_count,
        },
        settings: store.settings.clone(),
        cookies: store.cookies.clone(),
    })
}

/// Replace a scope's rows with the map returned by scripts (preserving disabled rows'
/// enabled flags where keys still exist).
pub fn apply_scope_map(rows: &mut Vec<Kv>, map: &BTreeMap<String, String>) {
    for row in rows.iter_mut() {
        if !row.key.trim().is_empty() {
            if let Some(v) = map.get(row.key.trim()) {
                row.value = v.clone();
                row.enabled = true;
            }
        }
    }
    let existing: Vec<String> = rows.iter().map(|r| r.key.trim().to_string()).collect();
    for (k, v) in map {
        if !existing.iter().any(|e| e == k) {
            rows.push(Kv::new(k, v));
        }
    }
    // Remove rows whose keys were unset by scripts (not present in the map anymore).
    rows.retain(|r| r.key.trim().is_empty() || map.contains_key(r.key.trim()));
    if rows.is_empty() {
        rows.push(Kv::blank());
    }
}

/// Persist script-driven variable changes back into the store.
pub fn apply_var_updates(store: &mut Store, collection_id: &str, updates: &VarUpdates) {
    if let Some(map) = &updates.environment {
        let active = store.active_env.clone();
        if let Some(env) = store
            .environments
            .iter_mut()
            .find(|e| Some(&e.name) == active.as_ref())
        {
            apply_scope_map(&mut env.vars, map);
        }
    }
    if let Some(map) = &updates.collection {
        if let Some(col) = store.collections.iter_mut().find(|c| c.id == collection_id) {
            apply_scope_map(&mut col.variables, map);
        }
    }
    if let Some(map) = &updates.globals {
        apply_scope_map(&mut store.globals, map);
    }
}

/// Run a collection/folder N times, calling `on_result` for every executed request.
pub fn run_collection(
    store: &mut Store,
    cfg: &RunnerConfig,
    stop: &AtomicBool,
    on_result: &mut dyn FnMut(&RunnerResult),
) -> Vec<RunnerResult> {
    let mut results: Vec<RunnerResult> = Vec::new();
    let iterations = cfg.iterations.max(1);
    let Some(collection) = store.find_collection(&cfg.collection_id).cloned() else {
        return results;
    };
    let requests = collection.collect_requests_in(cfg.folder_id.as_deref());
    if requests.is_empty() {
        return results;
    }
    let data_len = cfg.data_rows.len();
    for it in 1..=iterations {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let data = if data_len == 0 {
            BTreeMap::new()
        } else {
            cfg.data_rows[((it - 1) as usize) % data_len].clone()
        };
        for saved in &requests {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            // Refresh collection snapshot (scripts may change collection variables).
            let collection = match store.find_collection(&cfg.collection_id) {
                Some(c) => c.clone(),
                None => break,
            };
            let Some(input) = run_input_for(
                store,
                &collection,
                saved,
                data.clone(),
                it,
                iterations,
                "test",
            ) else {
                continue;
            };
            let out = pipeline::run(&input);
            apply_var_updates(store, &cfg.collection_id, &out.var_updates);
            if !out.set_cookies.is_empty() {
                store.store_response_cookies(&out.cookie_url, &out.set_cookies);
            }
            let (status, status_text, duration_ms, size, error) = match &out.response {
                Ok(resp) => (
                    Some(resp.status),
                    resp.status_text.clone(),
                    Some(resp.duration_ms),
                    Some(resp.size),
                    out.script_error.clone(),
                ),
                Err(e) => (None, String::new(), None, None, Some(e.clone())),
            };
            let url = out
                .prepared
                .as_ref()
                .map(|p| p.url.clone())
                .unwrap_or_else(|| {
                    let bag = store.var_bag_for(Some(&cfg.collection_id));
                    saved.spec.normalized_url(&bag.resolve(&saved.spec.url))
                });
            let res = RunnerResult {
                iteration: it,
                name: saved.spec.display_name(),
                method: saved.spec.method.as_str().to_string(),
                url,
                status,
                status_text,
                duration_ms,
                size,
                tests: out.tests.clone(),
                logs: out.logs.clone(),
                error,
            };
            on_result(&res);
            results.push(res);
            if cfg.delay_ms > 0 && !stop.load(Ordering::Relaxed) {
                let until = Instant::now() + Duration::from_millis(cfg.delay_ms);
                while Instant::now() < until {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }
    results
}

/// Parse a data file for the runner: JSON (array of objects) or CSV (header row + rows).
pub fn parse_data(text: &str) -> Result<Vec<BTreeMap<String, String>>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        let value: serde_json::Value =
            serde_json::from_str(trimmed).map_err(|e| format!("Invalid JSON data file: {e}"))?;
        let arr = match value {
            serde_json::Value::Array(a) => a,
            serde_json::Value::Object(o) => vec![serde_json::Value::Object(o)],
            _ => return Err("JSON data file must be an array of objects".into()),
        };
        let mut rows = Vec::new();
        for item in arr {
            let serde_json::Value::Object(obj) = item else {
                return Err("Every JSON data row must be an object".into());
            };
            let mut map = BTreeMap::new();
            for (k, v) in obj {
                let s = match v {
                    serde_json::Value::String(s) => s,
                    other => other.to_string(),
                };
                map.insert(k, s);
            }
            rows.push(map);
        }
        return Ok(rows);
    }
    parse_csv(text)
}

fn parse_csv(text: &str) -> Result<Vec<BTreeMap<String, String>>, String> {
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
        } else {
            match c {
                '"' => in_quotes = true,
                ',' => {
                    cur.push(std::mem::take(&mut field));
                }
                '\r' => {}
                '\n' => {
                    cur.push(std::mem::take(&mut field));
                    if !(cur.len() == 1 && cur[0].is_empty()) {
                        records.push(std::mem::take(&mut cur));
                    } else {
                        cur.clear();
                    }
                }
                other => field.push(other),
            }
        }
    }
    if !field.is_empty() || !cur.is_empty() {
        cur.push(field);
        records.push(cur);
    }
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let headers = records.remove(0);
    if headers.iter().all(|h| h.trim().is_empty()) {
        return Err("CSV data file has no header row".into());
    }
    let rows = records
        .into_iter()
        .filter(|r| !(r.len() == 1 && r[0].trim().is_empty()))
        .map(|rec| {
            let mut map = BTreeMap::new();
            for (i, h) in headers.iter().enumerate() {
                let v = rec.get(i).cloned().unwrap_or_default();
                map.insert(h.trim().to_string(), v);
            }
            map
        })
        .collect();
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_csv_with_quotes() {
        let rows = parse_data("name,note\n\"Doe, John\",hello\nJane,\"say \"\"hi\"\"\"\n").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get("name").unwrap(), "Doe, John");
        assert_eq!(rows[0].get("note").unwrap(), "hello");
        assert_eq!(rows[1].get("note").unwrap(), "say \"hi\"");
    }

    #[test]
    fn parse_json_array() {
        let rows = parse_data(r#"[{"a":"1","n":2},{"a":"x"}]"#).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get("a").unwrap(), "1");
        assert_eq!(rows[0].get("n").unwrap(), "2");
        assert_eq!(rows[1].get("a").unwrap(), "x");
    }

    #[test]
    fn apply_scope_map_updates_adds_and_removes() {
        let mut rows = vec![Kv::new("a", "1"), Kv::new("b", "2"), Kv::blank()];
        let mut map = BTreeMap::new();
        map.insert("a".into(), "10".into());
        map.insert("c".into(), "3".into());
        apply_scope_map(&mut rows, &map);
        let pairs: Vec<(&str, &str)> = active_kv(&rows);
        assert_eq!(pairs, vec![("a", "10"), ("c", "3")]);
    }
}

// ---------------------------------------------------------------------------
// Runner reports (CSV / JSON)
// ---------------------------------------------------------------------------

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// CSV report: one row per request result, header row first (RFC-4180 escaping).
pub fn results_csv(results: &[RunnerResult]) -> String {
    let mut out = String::from(
        "iteration,name,method,url,status,status_text,passed,tests_passed,tests_total,duration_ms,size_bytes,error\n",
    );
    for r in results {
        let tests_total = r.tests.len();
        let tests_passed = r.tests.iter().filter(|t| t.passed).count();
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{}\n",
            r.iteration,
            csv_escape(&r.name),
            csv_escape(&r.method),
            csv_escape(&r.url),
            r.status.map(|s| s.to_string()).unwrap_or_default(),
            csv_escape(&r.status_text),
            if r.passed() { "PASS" } else { "FAIL" },
            tests_passed,
            tests_total,
            r.duration_ms.map(|d| d.to_string()).unwrap_or_default(),
            r.size.map(|s| s.to_string()).unwrap_or_default(),
            csv_escape(r.error.as_deref().unwrap_or(""))
        ));
    }
    out
}

/// JSON report: `{ summary: { total, passed, failed }, results: [...] }`.
pub fn results_json(results: &[RunnerResult]) -> String {
    let rows: Vec<serde_json::Value> = results
        .iter()
        .map(|r| {
            serde_json::json!({
                "iteration": r.iteration,
                "name": r.name,
                "method": r.method,
                "url": r.url,
                "status": r.status,
                "status_text": r.status_text,
                "passed": r.passed(),
                "duration_ms": r.duration_ms,
                "size": r.size,
                "tests": r.tests.iter().map(|t| serde_json::json!({
                    "name": t.name,
                    "passed": t.passed,
                    "error": t.error,
                })).collect::<Vec<_>>(),
                "logs": r.logs,
                "error": r.error,
            })
        })
        .collect();
    let total = results.len();
    let passed = results.iter().filter(|r| r.passed()).count();
    serde_json::to_string_pretty(&serde_json::json!({
        "summary": {"total": total, "passed": passed, "failed": total - passed},
        "results": rows
    }))
    .unwrap_or_default()
}

#[cfg(test)]
mod report_tests {
    use super::*;

    fn res(
        iter: u32,
        name: &str,
        status: Option<u16>,
        tests: Vec<TestResult>,
        error: Option<&str>,
    ) -> RunnerResult {
        RunnerResult {
            iteration: iter,
            name: name.into(),
            method: "GET".into(),
            url: "https://api.test/items?x=1".into(),
            status,
            status_text: "OK".into(),
            duration_ms: Some(12),
            size: Some(345),
            tests,
            logs: vec!["log line".into()],
            error: error.map(String::from),
        }
    }

    fn test(name: &str, passed: bool, error: Option<&str>) -> TestResult {
        TestResult {
            name: name.into(),
            passed,
            error: error.map(String::from),
        }
    }

    #[test]
    fn csv_report_headers_rows_and_escaping() {
        let results = vec![
            res(
                1,
                "List, items \"quoted\"",
                Some(200),
                vec![
                    test("status is 200", true, None),
                    test("has body", true, None),
                ],
                None,
            ),
            res(
                2,
                "Create\nitem",
                None,
                vec![test("status is 200", false, Some("expected 200, got 500"))],
                Some("connection failed, retry"),
            ),
        ];
        let csv = results_csv(&results);
        assert!(csv.starts_with("iteration,name,method,url,status,status_text,passed,tests_passed,tests_total,duration_ms,size_bytes,error\n"), "{csv}");
        assert!(
            csv.contains("1,\"List, items \"\"quoted\"\"\",GET,https://api.test/items?x=1,200,OK,PASS,2,2,12,345,"),
            "{csv}"
        );
        // multi-line name/error is quoted (the raw newline stays inside the quoted field)
        assert!(csv.contains("\"Create\nitem\""), "{csv}");
        assert!(
            csv.contains("FAIL,0,1,12,345,\"connection failed, retry\""),
            "{csv}"
        );
        // header + 2 records + 1 embedded newline inside a quoted field
        assert_eq!(csv.matches('\n').count(), 4, "{csv}");
        assert_eq!(results_csv(&[]).matches('\n').count(), 1);
    }

    #[test]
    fn json_report_has_summary_and_details() {
        let results = vec![
            res(1, "first", Some(200), vec![test("ok", true, None)], None),
            res(
                2,
                "second",
                Some(500),
                vec![test("ok", false, Some("boom"))],
                None,
            ),
            res(3, "third", None, vec![], Some("boom")),
        ];
        let json = results_json(&results);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["summary"]["total"], 3);
        assert_eq!(v["summary"]["passed"], 1);
        assert_eq!(v["summary"]["failed"], 2);
        let rows = v["results"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["passed"], true);
        assert_eq!(rows[0]["tests"][0]["name"], "ok");
        assert_eq!(rows[1]["passed"], false);
        assert_eq!(rows[1]["tests"][0]["error"], "boom");
        assert_eq!(rows[2]["error"], "boom");
        assert_eq!(rows[2]["status"], serde_json::Value::Null);
        let empty: serde_json::Value = serde_json::from_str(&results_json(&[])).unwrap();
        assert_eq!(empty["summary"]["total"], 0);
    }
}
