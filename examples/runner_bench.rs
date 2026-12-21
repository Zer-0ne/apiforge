//! Collection-runner benchmark: runs the ApiForge runner path against a local HTTP
//! server and exports the identical collection as Postman Collection v2.1 JSON for
//! Newman (`newman run`).
//!
//! Usage:
//!   cargo run --release --example runner_bench -- [url] [n] [postman_out]
//!
//! Defaults: url=http://127.0.0.1:18080/bench n=300 out=/tmp/apiforge-newman-bench.postman_collection.json
//!
//! The collection has N identical GET requests and runs as a single iteration with
//! zero delay, i.e. N sequential requests through `runner::run_collection`.

use apiforge::import_export;
use apiforge::model::*;
use apiforge::runner::{self, RunnerConfig};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let url = args
        .next()
        .unwrap_or_else(|| "http://127.0.0.1:18080/bench".to_string());
    let n: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(300);
    let out = args
        .next()
        .unwrap_or_else(|| "/tmp/apiforge-newman-bench.postman_collection.json".to_string());

    let mut col = Collection::new("ApiForge runner bench");
    for i in 0..n {
        let spec = RequestSpec {
            name: format!("bench-{i}"),
            method: Method::GET,
            url: url.clone(),
            headers: vec![Kv::new("Accept", "application/json")],
            auth: Auth::None,
            ..RequestSpec::default()
        };
        col.items.push(Node::Request(SavedRequest::new(spec)));
    }

    let postman_json = import_export::export_postman_collection(&col);
    if let Err(e) = std::fs::write(&out, postman_json) {
        eprintln!("failed to write Postman collection to {out}: {e}");
        std::process::exit(2);
    }
    println!("exported Postman Collection v2.1: {out} ({n} requests)");

    let collection_id = col.id.clone();
    let mut store = Store {
        version: STORE_VERSION,
        collections: vec![col],
        settings: Settings::default(),
        ..Store::default()
    };
    let cfg = RunnerConfig::new(&collection_id);
    let stop = AtomicBool::new(false);

    let mut latencies_ms: Vec<f64> = Vec::with_capacity(n);
    let mut last_mark: Option<Instant> = None;
    let mut ok = 0usize;
    let mut failed = 0usize;

    let start = Instant::now();
    let results = runner::run_collection(&mut store, &cfg, &stop, &mut |res| {
        let now = Instant::now();
        let delta = match last_mark {
            Some(prev) => now.duration_since(prev).as_secs_f64() * 1000.0,
            None => now.duration_since(start).as_secs_f64() * 1000.0,
        };
        latencies_ms.push(delta);
        last_mark = Some(now);
        if res.passed() && res.status == Some(200) {
            ok += 1;
        } else {
            failed += 1;
        }
    });
    let wall_ms = start.elapsed().as_secs_f64() * 1000.0;

    // Fallback: if callback was not invoked for some reason, results still count.
    let total = results.len();
    if latencies_ms.is_empty() && total > 0 {
        for _ in 0..total {
            latencies_ms.push(wall_ms / total as f64);
        }
    }
    latencies_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let avg = if latencies_ms.is_empty() {
        0.0
    } else {
        latencies_ms.iter().sum::<f64>() / latencies_ms.len() as f64
    };
    let p50 = if latencies_ms.is_empty() {
        0.0
    } else {
        latencies_ms[latencies_ms.len() / 2]
    };
    let p95 = if latencies_ms.is_empty() {
        0.0
    } else {
        latencies_ms[((latencies_ms.len() as f64 * 0.95) as usize).min(latencies_ms.len() - 1)]
    };
    let min = latencies_ms.first().copied().unwrap_or(0.0);
    let max = latencies_ms.last().copied().unwrap_or(0.0);
    let rps = if wall_ms > 0.0 {
        total as f64 / (wall_ms / 1000.0)
    } else {
        0.0
    };

    println!(
        "runner: {total} req · ok {ok} · failed {failed} · wall {wall_ms:.1} ms · {rps:.1} req/s"
    );
    println!(
        "latency_ms: min {min:.3} · avg {avg:.3} · p50 {p50:.3} · p95 {p95:.3} · max {max:.3}"
    );
    println!("RUNNER_TOTAL={total}");
    println!("RUNNER_OK={ok}");
    println!("RUNNER_FAILED={failed}");
    println!("RUNNER_WALL_MS={wall_ms:.3}");
    println!("RUNNER_REQ_PER_SEC={rps:.3}");
    println!("RUNNER_LATENCY_AVG_MS={avg:.3}");
    println!("RUNNER_LATENCY_P50_MS={p50:.3}");
    println!("RUNNER_LATENCY_P95_MS={p95:.3}");
    println!("RUNNER_LATENCY_MIN_MS={min:.3}");
    println!("RUNNER_LATENCY_MAX_MS={max:.3}");

    if failed > 0 || total != n {
        eprintln!("benchmark failed: expected {n} successful requests, got {ok} ok / {failed} failed (total {total})");
        std::process::exit(1);
    }
}
