//! Headless CLI mode (CI / scripting):
//!   apiforge run <collection-name-or-id> [--env NAME] [--iterations N]
//!                [--data FILE] [--delay-ms N] [--report json|csv|none]
//!                [--output PATH] [--no-fail] [--verbose]
//!   apiforge collections        list collections and environments
//!   apiforge --version | --help
//!
//! Exit codes: 0 = all requests passed, 1 = at least one request/test failed,
//! 2 = usage / configuration error. Vault secrets unlock automatically when
//! `APIFORGE_VAULT_PASSPHRASE` is set in the environment.

use crate::model::*;
use crate::runner::{self, RunnerConfig};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const USAGE: &str = "\
ApiForge — native API client (headless CLI)

USAGE:
  apiforge                                      launch the desktop app
  apiforge run <collection>[, ...] [OPTIONS]    run a saved collection headlessly
  apiforge collections                          list collections and environments
  apiforge --version | --help | help

RUN OPTIONS:
  --env <NAME>          activate this environment for the run
  --iterations <N>      repeat the collection N times (default 1)
  --data <FILE>         CSV or JSON array of data rows (runner data file)
  --delay-ms <N>        delay between requests in milliseconds
  --report <json|csv|none>  report format printed to stdout (default json)
  --output <PATH>       write the report to a file instead of stdout
  --no-fail             always exit 0 even when tests/requests fail
  --verbose             print per-request progress lines to stderr

ENVIRONMENT:
  APIFORGE_HOME               data directory (default ~/.apiforge)
  APIFORGE_VAULT_PASSPHRASE   unlock the encrypted secret vault for {{vault:NAME}}

EXIT CODES: 0 ok, 1 failure, 2 usage/config error
(A request fails when it errors, a script test fails, or the HTTP status is >= 400.)
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportFormat {
    Json,
    Csv,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunArgs {
    pub collections: Vec<String>,
    pub env: Option<String>,
    pub iterations: u32,
    pub data_file: Option<PathBuf>,
    pub delay_ms: u64,
    pub report: ReportFormat,
    pub output: Option<PathBuf>,
    pub fail_on_failure: bool,
    pub verbose: bool,
}

impl Default for RunArgs {
    fn default() -> Self {
        RunArgs {
            collections: Vec::new(),
            env: None,
            iterations: 1,
            data_file: None,
            delay_ms: 0,
            report: ReportFormat::Json,
            output: None,
            fail_on_failure: true,
            verbose: false,
        }
    }
}

/// Parse arguments that follow the `run` subcommand.
pub fn parse_run_args(args: &[String]) -> Result<RunArgs, String> {
    let mut out = RunArgs::default();
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--help" | "-h" => return Err("help".into()),
            "--env" => {
                i += 1;
                let v = args.get(i).ok_or("--env needs a value")?;
                out.env = Some(v.trim().to_string());
            }
            "--iterations" => {
                i += 1;
                let v = args.get(i).ok_or("--iterations needs a value")?;
                let n: u32 = v
                    .parse()
                    .map_err(|_| format!("invalid --iterations value: {v}"))?;
                if n == 0 {
                    return Err("--iterations must be >= 1".into());
                }
                out.iterations = n;
            }
            "--data" => {
                i += 1;
                let v = args.get(i).ok_or("--data needs a value")?;
                out.data_file = Some(PathBuf::from(v));
            }
            "--delay-ms" => {
                i += 1;
                let v = args.get(i).ok_or("--delay-ms needs a value")?;
                out.delay_ms = v
                    .parse()
                    .map_err(|_| format!("invalid --delay-ms value: {v}"))?;
            }
            "--report" => {
                i += 1;
                let v = args.get(i).ok_or("--report needs a value")?;
                out.report = match v.to_ascii_lowercase().as_str() {
                    "json" => ReportFormat::Json,
                    "csv" => ReportFormat::Csv,
                    "none" => ReportFormat::None,
                    other => return Err(format!("unknown --report format: {other}")),
                };
            }
            "--output" => {
                i += 1;
                let v = args.get(i).ok_or("--output needs a value")?;
                out.output = Some(PathBuf::from(v));
            }
            "--no-fail" => out.fail_on_failure = false,
            "--verbose" | "-v" => out.verbose = true,
            other if other.starts_with('-') => {
                return Err(format!("unknown option: {other}"));
            }
            positional => {
                for name in positional.split(',') {
                    let n = name.trim();
                    if !n.is_empty() {
                        out.collections.push(n.to_string());
                    }
                }
            }
        }
        i += 1;
    }
    if out.collections.is_empty() {
        return Err("run needs a collection name or id".into());
    }
    Ok(out)
}

/// Resolve a collection by exact id, exact name, or case-insensitive name.
pub fn find_collection<'a>(store: &'a Store, query: &str) -> Option<&'a Collection> {
    let q = query.trim();
    store
        .collections
        .iter()
        .find(|c| c.id == q)
        .or_else(|| store.collections.iter().find(|c| c.name == q))
        .or_else(|| {
            store
                .collections
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(q))
        })
}

fn report_text(fmt: ReportFormat, results: &[runner::RunnerResult]) -> String {
    match fmt {
        ReportFormat::Json => {
            // Align the JSON "passed" flags/summary with CLI failure semantics
            // (HTTP >= 400 counts as a failure).
            let mut v: serde_json::Value =
                serde_json::from_str(&runner::results_json(results)).unwrap_or_default();
            if let Some(arr) = v.get_mut("results").and_then(|r| r.as_array_mut()) {
                for (i, row) in arr.iter_mut().enumerate() {
                    if let Some(r) = results.get(i) {
                        row["passed"] = serde_json::Value::Bool(!result_failed(r));
                        if matches!(r.status, Some(s) if s >= 400) {
                            row["error"] = serde_json::Value::String(format!(
                                "HTTP error status {}",
                                r.status.unwrap_or(0)
                            ));
                        }
                    }
                }
            }
            let passed = results.iter().filter(|r| !result_failed(r)).count();
            if let Some(sum) = v.get_mut("summary").and_then(|s| s.as_object_mut()) {
                sum.insert("passed".into(), serde_json::Value::from(passed));
                sum.insert(
                    "failed".into(),
                    serde_json::Value::from(results.len() - passed),
                );
            }
            serde_json::to_string_pretty(&v).unwrap_or_default()
        }
        ReportFormat::Csv => runner::results_csv(results),
        ReportFormat::None => String::new(),
    }
}

/// Execute a parsed `run` command against the store at `store_path`.
/// Returns the process exit code.
pub fn execute_run(args: &RunArgs, store_path: &std::path::Path) -> i32 {
    if !store_path.exists() {
        eprintln!(
            "error: no ApiForge store at {} (set APIFORGE_HOME or launch the app once)",
            store_path.display()
        );
        return 2;
    }
    let mut store = Store::load_or_seed(store_path);
    let mut ids: Vec<String> = Vec::new();
    for query in &args.collections {
        match find_collection(&store, query) {
            Some(c) => ids.push(c.id.clone()),
            None => {
                let names: Vec<String> = store
                    .collections
                    .iter()
                    .map(|c| format!("{} ({})", c.name, c.id))
                    .collect();
                eprintln!(
                    "error: collection not found: \"{query}\"\navailable: {}",
                    if names.is_empty() {
                        "(none)".to_string()
                    } else {
                        names.join(", ")
                    }
                );
                return 2;
            }
        }
    }
    if let Some(env) = &args.env {
        if store.active_env.as_deref() != Some(env.as_str()) {
            if !store.environments.iter().any(|e| e.name == *env) {
                let names: Vec<String> =
                    store.environments.iter().map(|e| e.name.clone()).collect();
                eprintln!(
                    "error: environment not found: \"{env}\" (available: {})",
                    if names.is_empty() {
                        "(none)".to_string()
                    } else {
                        names.join(", ")
                    }
                );
                return 2;
            }
            store.active_env = Some(env.clone());
        }
    }
    let data_rows = match &args.data_file {
        Some(p) => match std::fs::read_to_string(p) {
            Ok(text) => match runner::parse_data(&text) {
                Ok(rows) => rows,
                Err(e) => {
                    eprintln!("error: {}: {e}", p.display());
                    return 2;
                }
            },
            Err(e) => {
                eprintln!("error: could not read {}: {e}", p.display());
                return 2;
            }
        },
        None => Vec::new(),
    };
    if let Ok(pass) = std::env::var("APIFORGE_VAULT_PASSPHRASE") {
        if !pass.is_empty() {
            let vp = crate::vault::vault_path();
            if crate::vault::exists(&vp) {
                match crate::vault::unlock(&vp, &pass) {
                    Ok(entries) => store.vault = entries,
                    Err(e) => {
                        eprintln!("error: {e}");
                        return 2;
                    }
                }
            }
        }
    }

    let mut all_results: Vec<runner::RunnerResult> = Vec::new();
    for cid in &ids {
        let mut cfg = RunnerConfig::new(cid);
        cfg.iterations = args.iterations;
        cfg.delay_ms = args.delay_ms;
        cfg.data_rows = data_rows.clone();
        let stop = AtomicBool::new(false);
        let mut on_result = |r: &runner::RunnerResult| {
            if args.verbose {
                let status = r
                    .status
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "ERR".into());
                eprintln!(
                    "[{}] {} {} -> {} {}{}",
                    r.iteration,
                    r.method,
                    r.url,
                    status,
                    if result_failed(r) { "FAIL" } else { "PASS" },
                    r.error
                        .as_ref()
                        .map(|e| format!(" ({e})"))
                        .unwrap_or_default()
                );
            }
        };
        let results = runner::run_collection(&mut store, &cfg, &stop, &mut on_result);
        if results.is_empty() {
            let name = store
                .find_collection(cid)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| cid.clone());
            eprintln!("error: collection \"{name}\" has no requests to run");
            return 2;
        }
        all_results.extend(results);
    }

    let failed: Vec<&runner::RunnerResult> =
        all_results.iter().filter(|r| result_failed(r)).collect();
    let passed = all_results.len() - failed.len();
    let text = report_text(args.report, &all_results);
    if let Some(path) = &args.output {
        if let Err(e) = std::fs::write(path, &text) {
            eprintln!("error: could not write {}: {e}", path.display());
            return 2;
        }
        eprintln!(
            "ApiForge: {}/{} requests passed — report written to {}",
            passed,
            all_results.len(),
            path.display()
        );
    } else if matches!(args.report, ReportFormat::None) {
        eprintln!("ApiForge: {}/{} requests passed", passed, all_results.len());
    } else {
        println!("{text}");
        eprintln!("ApiForge: {}/{} requests passed", passed, all_results.len());
    }
    if !failed.is_empty() {
        if args.verbose || matches!(args.report, ReportFormat::None) {
            for f in &failed {
                eprintln!("  FAIL {}", failure_detail(f));
            }
        }
        if args.fail_on_failure {
            return 1;
        }
    }
    0
}

/// CLI failure predicate: transport/script error, failed test, or HTTP status >= 400.
fn result_failed(r: &runner::RunnerResult) -> bool {
    !r.passed() || matches!(r.status, Some(s) if s >= 400)
}

/// One-line failure description for stderr.
fn failure_detail(f: &runner::RunnerResult) -> String {
    let base = format!(
        "{} {} {}",
        f.method,
        f.url,
        f.status
            .map(|s| s.to_string())
            .unwrap_or_else(|| "ERR".into())
    );
    if let Some(err) = &f.error {
        return format!("{base} — {err}");
    }
    let failed_tests: Vec<String> = f
        .tests
        .iter()
        .filter(|t| !t.passed)
        .map(|t| t.name.clone())
        .collect();
    if !failed_tests.is_empty() {
        return format!("{base} — tests failed: {}", failed_tests.join(", "));
    }
    if matches!(f.status, Some(s) if s >= 400) {
        return format!("{base} — HTTP error status");
    }
    base
}

fn print_collections(store_path: &std::path::Path) -> i32 {
    if !store_path.exists() {
        eprintln!(
            "error: no ApiForge store at {} (set APIFORGE_HOME or launch the app once)",
            store_path.display()
        );
        return 2;
    }
    let store = Store::load_or_seed(store_path);
    println!(
        "Active environment: {}",
        store.active_env.clone().unwrap_or_else(|| "(none)".into())
    );
    if store.collections.is_empty() {
        println!("(no collections)");
    }
    for c in &store.collections {
        println!(
            "collection  {}  {}  ({} requests)",
            c.id,
            c.name,
            c.all_requests().len()
        );
    }
    for e in &store.environments {
        println!("environment {}  ({} vars)", e.name, e.vars.len());
    }
    0
}

/// Dispatch CLI arguments. Returns `Some(exit_code)` for a CLI invocation and
/// `None` when the desktop GUI should start (no arguments).
pub fn maybe_run(args: &[String]) -> Option<i32> {
    let first = args.first()?.as_str();
    match first {
        "--help" | "-h" | "help" => {
            println!("{USAGE}");
            Some(0)
        }
        "--version" | "-V" | "version" => {
            println!("apiforge {VERSION}");
            Some(0)
        }
        "collections" | "list" => {
            if args.iter().skip(1).any(|a| a == "--help" || a == "-h") {
                println!("{USAGE}");
                return Some(0);
            }
            let path = store_path();
            Some(print_collections(&path))
        }
        "run" => {
            let rest: Vec<String> = args.iter().skip(1).cloned().collect();
            match parse_run_args(&rest) {
                Ok(parsed) => {
                    let path = store_path();
                    Some(execute_run(&parsed, &path))
                }
                Err(e) if e == "help" => {
                    println!("{USAGE}");
                    Some(0)
                }
                Err(e) => {
                    eprintln!("error: {e}\n\n{USAGE}");
                    Some(2)
                }
            }
        }
        other => {
            eprintln!("error: unknown command \"{other}\"\n\n{USAGE}");
            Some(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn parse_run_args_defaults_and_flags() {
        let a = parse_run_args(&s(&["My Collection"])).unwrap();
        assert_eq!(a.collections, vec!["My Collection"]);
        assert_eq!(a.iterations, 1);
        assert_eq!(a.report, ReportFormat::Json);
        assert!(a.fail_on_failure);
        assert!(!a.verbose);

        let b = parse_run_args(&s(&[
            "col1,col2",
            "--env",
            "Staging",
            "--iterations",
            "3",
            "--data",
            "rows.csv",
            "--delay-ms",
            "25",
            "--report",
            "csv",
            "--output",
            "out/report.csv",
            "--no-fail",
            "--verbose",
        ]))
        .unwrap();
        assert_eq!(b.collections, vec!["col1", "col2"]);
        assert_eq!(b.env.as_deref(), Some("Staging"));
        assert_eq!(b.iterations, 3);
        assert_eq!(b.data_file, Some(PathBuf::from("rows.csv")));
        assert_eq!(b.delay_ms, 25);
        assert_eq!(b.report, ReportFormat::Csv);
        assert_eq!(b.output, Some(PathBuf::from("out/report.csv")));
        assert!(!b.fail_on_failure);
        assert!(b.verbose);
    }

    #[test]
    fn parse_run_args_errors() {
        assert!(parse_run_args(&s(&[])).is_err());
        assert!(parse_run_args(&s(&["--bogus"])).is_err());
        assert!(parse_run_args(&s(&["c", "--iterations"])).is_err());
        assert!(parse_run_args(&s(&["c", "--iterations", "0"])).is_err());
        assert!(parse_run_args(&s(&["c", "--iterations", "x"])).is_err());
        assert!(parse_run_args(&s(&["c", "--report", "xml"])).is_err());
        assert_eq!(parse_run_args(&s(&["--help"])).unwrap_err(), "help");
    }

    #[test]
    fn maybe_run_handles_help_version_and_unknown() {
        assert!(maybe_run(&[]).is_none());
        assert_eq!(maybe_run(&s(&["--help"])), Some(0));
        assert_eq!(maybe_run(&s(&["--version"])), Some(0));
        assert_eq!(maybe_run(&s(&["nonsense"])), Some(2));
        assert_eq!(maybe_run(&s(&["run"])), Some(2));
    }

    #[test]
    fn find_collection_by_id_name_and_case() {
        let mut store = Store::default();
        let mut c = Collection::new("Payments API");
        c.id = "col_pay".into();
        store.collections.push(c);
        assert_eq!(find_collection(&store, "col_pay").unwrap().id, "col_pay");
        assert_eq!(
            find_collection(&store, "Payments API").unwrap().id,
            "col_pay"
        );
        assert_eq!(
            find_collection(&store, "payments api").unwrap().id,
            "col_pay"
        );
        assert!(find_collection(&store, "nope").is_none());
    }
}
