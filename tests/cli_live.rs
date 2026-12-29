//! End-to-end tests for the headless CLI (`apiforge run …`) using the built binary.

use apiforge::model::*;
use apiforge::vault;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

struct Server {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Server {
    fn start() -> Server {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_t = stop.clone();
        let handle = thread::spawn(move || {
            while !stop_t.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        // Handle each connection off the accept loop so a
                        // keep-alive connection cannot block other clients.
                        thread::spawn(move || {
                            let _ = handle_req(stream);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Server {
            port,
            stop,
            handle: Some(handle),
        }
    }

    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn handle_req(stream: TcpStream) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(stream);
    loop {
        let mut lines = Vec::new();
        loop {
            let mut buf = Vec::new();
            let n = reader.read_until(b'\n', &mut buf)?;
            if n == 0 {
                return Ok(());
            }
            let line = String::from_utf8_lossy(&buf).trim().to_string();
            if line.is_empty() {
                break;
            }
            lines.push(line);
        }
        let first = lines.first().cloned().unwrap_or_default();
        let mut parts = first.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("").to_string();
        let mut clen = 0usize;
        let mut auth = String::new();
        for l in lines.iter().skip(1) {
            if let Some((k, v)) = l.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    clen = v.trim().parse().unwrap_or(0);
                }
                if k.trim().eq_ignore_ascii_case("authorization") {
                    auth = v.trim().to_string();
                }
            }
        }
        let mut body = vec![0u8; clen];
        if clen > 0 {
            reader.read_exact(&mut body)?;
        }
        let (status, reply) = if path.starts_with("/secret") {
            if auth == "Bearer vault-token-xyz" {
                (200, r#"{"ok":true,"secret":"matched"}"#.to_string())
            } else {
                (401, r#"{"ok":false,"error":"bad secret"}"#.to_string())
            }
        } else if path.starts_with("/ok") {
            (200, format!("{{\"ok\":true,\"method\":\"{method}\"}}"))
        } else {
            (500, r#"{"ok":false}"#.to_string())
        };
        let resp = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
            reply.len(),
            reply
        );
        let s = reader.get_mut();
        s.write_all(resp.as_bytes())?;
        s.flush()?;
    }
}

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "apiforge-cli-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_store(home: &Path, store: &Store) {
    let mut s = store.clone();
    if s.version == 0 {
        s.version = STORE_VERSION;
    }
    s.save(&home.join("store.json")).unwrap();
}

fn req_named(name: &str, method: Method, url: &str) -> SavedRequest {
    let spec = RequestSpec {
        name: name.into(),
        method,
        url: url.into(),
        ..Default::default()
    };
    SavedRequest::new(spec)
}

fn run_cli(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_apiforge"))
        .args(args)
        .env("APIFORGE_HOME", home)
        .env_remove("APIFORGE_VAULT_PASSPHRASE")
        .output()
        .expect("run apiforge binary")
}

#[test]
fn cli_run_collection_json_report_and_failure_exit_code() {
    let server = Server::start();
    let home = temp_home("run");
    let mut store = Store::default();
    let mut col = Collection::new("Cli API");
    col.id = "col_cli".into();
    col.items.push(Node::Request(req_named(
        "ok get",
        Method::GET,
        &format!("{}/ok", server.base()),
    )));
    col.items.push(Node::Request(req_named(
        "failing",
        Method::GET,
        &format!("{}/boom", server.base()),
    )));
    store.collections.push(col);
    // Put a second collection with only passing requests.
    let mut good = Collection::new("Good API");
    good.items.push(Node::Request(req_named(
        "ok",
        Method::GET,
        &format!("{}/ok", server.base()),
    )));
    store.collections.push(good);
    write_store(&home, &store);

    // Failing collection → exit code 1, JSON report has the results.
    let out = run_cli(&home, &["run", "Cli API", "--report", "json"]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("JSON report");
    let results = v["results"].as_array().expect("results array");
    assert_eq!(results.len(), 2, "{stdout}");
    assert_eq!(results[0]["status"], 200);
    assert_eq!(results[0]["passed"], true);
    assert_eq!(results[1]["status"], 500);
    assert_eq!(results[1]["passed"], false);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("1/2 requests passed"), "{stderr}");

    // --no-fail flips the exit code to 0.
    let out = run_cli(&home, &["run", "Cli API", "--no-fail", "--report", "none"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("1/2 requests passed"));

    // Passing collection by id + CSV report to a file.
    let report_path = home.join("report.csv");
    let out = run_cli(
        &home,
        &[
            "run",
            "col_cli",
            "--report",
            "csv",
            "--output",
            report_path.to_str().unwrap(),
        ],
    );
    // Wait: col_cli contains the failing request too, so exit 1 but report written.
    assert_eq!(out.status.code(), Some(1));
    let csv = std::fs::read_to_string(&report_path).unwrap();
    assert!(csv.starts_with("iteration,name,method,url,status"), "{csv}");
    assert!(csv.contains("ok get"), "{csv}");

    let out = run_cli(&home, &["run", "good api", "--report", "json"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("1/1 requests passed"));

    // Unknown collection / environment → exit 2 with helpful error.
    let out = run_cli(&home, &["run", "Nope"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("collection not found"));
    let out = run_cli(&home, &["run", "Good API", "--env", "MissingEnv"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("environment not found"));

    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn cli_env_selection_vault_unlock_iterations_and_misc() {
    let server = Server::start();
    let home = temp_home("env");
    let mut store = Store::default();

    // Environment "Staging" points at the live local server; "Local" points at a dead port.
    let dead_port = {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let p = l.local_addr().unwrap().port();
        drop(l);
        p
    };
    let mut staging = Environment::new("Staging");
    staging.vars = vec![Kv::new("base", &server.base())];
    let mut local = Environment::new("Local");
    local.vars = vec![Kv::new("base", &format!("http://127.0.0.1:{dead_port}"))];
    store.environments = vec![local, staging];
    store.active_env = Some("Local".into());

    let mut col = Collection::new("Env API");
    let spec = RequestSpec {
        name: "uses base".into(),
        method: Method::GET,
        url: "{{base}}/ok".into(),
        ..Default::default()
    };
    col.items.push(Node::Request(SavedRequest::new(spec)));
    store.collections.push(col);

    // Vault-backed request: only succeeds when the vault is unlocked.
    let mut secret_col = Collection::new("Secret API");
    let sspec = RequestSpec {
        name: "needs secret".into(),
        method: Method::GET,
        url: format!("{}/secret", server.base()),
        headers: vec![Kv::new("Authorization", "Bearer {{vault:token}}")],
        ..Default::default()
    };
    secret_col
        .items
        .push(Node::Request(SavedRequest::new(sspec)));
    store.collections.push(secret_col);
    write_store(&home, &store);

    // Default active env (Local) is unreachable → failure exit 1.
    let out = run_cli(&home, &["run", "Env API", "--report", "none"]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );

    // --env Staging overrides → pass.
    let out = run_cli(
        &home,
        &["run", "Env API", "--env", "Staging", "--report", "none"],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("1/1 requests passed"));

    // Without the vault passphrase, {{vault:token}} stays unresolved → 401 → exit 1.
    let out = run_cli(&home, &["run", "Secret API", "--report", "none"]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Create the vault file (low iterations for test speed) and unlock via env var.
    let mut entries = BTreeMap::new();
    entries.insert("token".to_string(), "vault-token-xyz".to_string());
    vault::save_vault_with_iterations(&home.join("vault.json"), "s3cret-pass", &entries, 50)
        .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_apiforge"))
        .args(["run", "Secret API", "--report", "none"])
        .env("APIFORGE_HOME", &home)
        .env("APIFORGE_VAULT_PASSPHRASE", "s3cret-pass")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("1/1 requests passed"));

    // Wrong vault passphrase → config error exit 2.
    let out = Command::new(env!("CARGO_BIN_EXE_apiforge"))
        .args(["run", "Secret API"])
        .env("APIFORGE_HOME", &home)
        .env("APIFORGE_VAULT_PASSPHRASE", "wrong")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("wrong passphrase"));

    // Iterations multiply results.
    let out = run_cli(
        &home,
        &[
            "run",
            "Env API",
            "--env",
            "Staging",
            "--iterations",
            "3",
            "--report",
            "json",
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["results"].as_array().unwrap().len(), 3);

    // collections listing + --version + --help.
    let out = run_cli(&home, &["collections"]);
    assert_eq!(out.status.code(), Some(0));
    let listing = String::from_utf8_lossy(&out.stdout);
    assert!(
        listing.contains("Env API") && listing.contains("Secret API"),
        "{listing}"
    );
    assert!(listing.contains("Staging"));
    let out = run_cli(&home, &["--version"]);
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("apiforge "));
    let out = run_cli(&home, &["--help"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("USAGE:"));
    // Unknown flag → exit 2.
    let out = run_cli(&home, &["run", "Env API", "--bogus"]);
    assert_eq!(out.status.code(), Some(2));

    let _ = std::fs::remove_dir_all(&home);
}
#[test]
fn cli_flow_and_load_subcommands() {
    let server = Server::start();
    let home = temp_home("flowload");
    let mut store = Store::default();
    let mut col = Collection::new("Load API");
    col.id = "col_load".into();
    col.items.push(Node::Request(req_named(
        "ok",
        Method::GET,
        &format!("{}/ok", server.base()),
    )));
    store.collections.push(col);
    let mut bad = Collection::new("Bad Load API");
    bad.id = "col_bad".into();
    bad.items.push(Node::Request(req_named(
        "boom",
        Method::GET,
        &format!("{}/boom", server.base()),
    )));
    store.collections.push(bad);
    write_store(&home, &store);

    // Flow from a JSON file: extract value then use it in the next step.
    let flow_path = home.join("flow.json");
    std::fs::write(
        &flow_path,
        format!(
            r#"{{
  "name": "CLI flow",
  "steps": [
    {{"name": "first", "method": "GET", "url": "{base}/ok", "extract": [{{"var": "okval", "source": "json", "path": "$.ok"}}], "expect_status": 200}},
    {{"name": "second", "method": "GET", "url": "{base}/ok?flag={{{{okval}}}}", "expect_status": 200, "run_if": {{"var": "okval", "equals": "true"}}}}
  ]
}}"#,
            base = server.base()
        ),
    )
    .unwrap();
    let out = run_cli(&home, &["flow", flow_path.to_str().unwrap(), "--json"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("flow JSON report");
    assert_eq!(v["passed"], true, "{v}");
    assert_eq!(v["steps"].as_array().unwrap().len(), 2);
    assert_eq!(v["steps"][0]["extracted"]["okval"], "true");
    assert_eq!(v["variables"]["okval"], "true");

    // Failing flow expectation → exit code 1.
    let bad_flow = home.join("bad-flow.json");
    std::fs::write(
        &bad_flow,
        format!(
            r#"{{"name":"bad","steps":[{{"name":"nope","method":"GET","url":"{}/ok","expect_status":201}}]}}"#,
            server.base()
        ),
    )
    .unwrap();
    let out = run_cli(&home, &["flow", bad_flow.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("FAIL"));
    // Invalid flow JSON → config error exit 2.
    let broken = home.join("broken.json");
    std::fs::write(&broken, "{bad json").unwrap();
    let out = run_cli(&home, &["flow", broken.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(2));
    // Unknown flow name → exit 2.
    let out = run_cli(&home, &["flow", "does-not-exist"]);
    assert_eq!(out.status.code(), Some(2));

    // Load test against a passing collection → exit 0 and JSON fields present.
    let out = run_cli(
        &home,
        &[
            "load",
            "Load API",
            "--vus",
            "2",
            "--duration",
            "1",
            "--json",
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("load JSON");
    assert!(v["total"].as_u64().unwrap() > 0, "{v}");
    assert_eq!(v["failed"], 0, "{v}");
    assert!(v["rps"].as_f64().unwrap() > 0.0);
    assert!(v["latency_ms"]["p95"].is_u64());
    // Failing load → exit 1.
    let out = run_cli(
        &home,
        &[
            "load",
            "Bad Load API",
            "--vus",
            "1",
            "--duration",
            "1",
            "--json",
        ],
    );
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["failed"].as_u64().unwrap() > 0, "{v}");
    // Validation and missing collection → exit 2.
    let out = run_cli(&home, &["load", "Load API", "--vus", "0"]);
    assert_eq!(out.status.code(), Some(2));
    let out = run_cli(&home, &["load", "No Such API"]);
    assert_eq!(out.status.code(), Some(2));

    let _ = std::fs::remove_dir_all(&home);
}
