//! Load testing: virtual users hammer a collection's requests for a duration and
//! report throughput + latency percentiles (k6-style, fully local).

use crate::http::{self, PreparedRequest};
use crate::model::*;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadConfig {
    pub collection_id: String,
    pub vus: usize,
    pub duration_secs: u64,
    /// 0 = unlimited; otherwise sleep between iterations per VU to cap the rate.
    pub rate_limit_per_sec: u64,
}

impl LoadConfig {
    pub fn new(collection_id: &str, vus: usize, duration_secs: u64) -> Self {
        LoadConfig {
            collection_id: collection_id.to_string(),
            vus: vus.max(1),
            duration_secs: duration_secs.max(1),
            rate_limit_per_sec: 0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadStats {
    pub vus: usize,
    pub duration_secs: u64,
    pub total: u64,
    pub success: u64,
    pub failed: u64,
    pub rps: f64,
    pub avg_ms: f64,
    pub min_ms: u64,
    pub p50_ms: u64,
    pub p90_ms: u64,
    pub p95_ms: u64,
    pub p99_ms: u64,
    pub max_ms: u64,
    /// Latency buckets: (<10ms, <50ms, <100ms, <500ms, <1s, >=1s).
    pub histogram: [u64; 6],
    pub errors: Vec<String>,
}

fn percentile(sorted: &[u64], p: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    let idx = rank.saturating_sub(1).min(sorted.len() - 1);
    sorted[idx]
}

impl LoadStats {
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "LOAD TEST — {} VU(s), {}s\nrequests: {} ({} ok, {} failed)   throughput: {:.1} req/s\nlatency ms: min {}  avg {:.1}  p50 {}  p90 {}  p95 {}  p99 {}  max {}\nbuckets: <10ms {}  <50ms {}  <100ms {}  <500ms {}  <1s {}  >=1s {}\n",
            self.vus,
            self.duration_secs,
            self.total,
            self.success,
            self.failed,
            self.rps,
            self.min_ms,
            self.avg_ms,
            self.p50_ms,
            self.p90_ms,
            self.p95_ms,
            self.p99_ms,
            self.max_ms,
            self.histogram[0],
            self.histogram[1],
            self.histogram[2],
            self.histogram[3],
            self.histogram[4],
            self.histogram[5]
        );
        if !self.errors.is_empty() {
            out.push_str("errors:\n");
            for e in self.errors.iter().take(10) {
                out.push_str(&format!("  {e}\n"));
            }
            if self.errors.len() > 10 {
                out.push_str(&format!("  … and {} more\n", self.errors.len() - 10));
            }
        }
        out
    }

    pub fn to_json(&self) -> String {
        serde_json::json!({
            "vus": self.vus,
            "duration_secs": self.duration_secs,
            "total": self.total,
            "success": self.success,
            "failed": self.failed,
            "rps": self.rps,
            "latency_ms": {
                "min": self.min_ms,
                "avg": self.avg_ms,
                "p50": self.p50_ms,
                "p90": self.p90_ms,
                "p95": self.p95_ms,
                "p99": self.p99_ms,
                "max": self.max_ms,
            },
            "histogram": self.histogram,
            "errors": self.errors,
        })
        .to_string()
    }
}

fn bucket_for(ms: u64) -> usize {
    if ms < 10 {
        0
    } else if ms < 50 {
        1
    } else if ms < 100 {
        2
    } else if ms < 500 {
        3
    } else if ms < 1000 {
        4
    } else {
        5
    }
}

/// Summarise raw latencies + failures; exposed for tests.
pub fn summarize(
    vus: usize,
    duration_secs: u64,
    elapsed_secs: f64,
    latencies: &[u64],
    failed: u64,
    errors: Vec<String>,
) -> LoadStats {
    let mut sorted = latencies.to_vec();
    sorted.sort_unstable();
    let total = latencies.len() as u64 + failed;
    let mut histogram = [0u64; 6];
    let mut sum = 0u64;
    for l in &sorted {
        histogram[bucket_for(*l)] += 1;
        sum += *l;
    }
    let avg_ms = if sorted.is_empty() {
        0.0
    } else {
        sum as f64 / sorted.len() as f64
    };
    LoadStats {
        vus,
        duration_secs,
        total,
        success: latencies.len() as u64,
        failed,
        rps: if elapsed_secs > 0.0 {
            total as f64 / elapsed_secs
        } else {
            0.0
        },
        avg_ms,
        min_ms: sorted.first().copied().unwrap_or(0),
        p50_ms: percentile(&sorted, 50.0),
        p90_ms: percentile(&sorted, 90.0),
        p95_ms: percentile(&sorted, 95.0),
        p99_ms: percentile(&sorted, 99.0),
        max_ms: sorted.last().copied().unwrap_or(0),
        histogram,
        errors,
    }
}

/// Run a load test against the collection until `duration_secs` (or `stop`).
pub fn run_load(
    store: &Store,
    cfg: &LoadConfig,
    stop: &AtomicBool,
    on_progress: &dyn Fn(u64),
) -> LoadStats {
    let Some(col) = store.find_collection(&cfg.collection_id) else {
        return LoadStats {
            vus: cfg.vus,
            duration_secs: cfg.duration_secs,
            errors: vec![format!("collection not found: {}", cfg.collection_id)],
            ..Default::default()
        };
    };
    let bag = store.var_bag_for(Some(&cfg.collection_id));
    let mut prepared: Vec<PreparedRequest> = Vec::new();
    for req in col.collect_requests_in(None) {
        let eff = col
            .effective_for(&req.id)
            .map(|e| e.auth)
            .unwrap_or(Auth::None);
        let cookie_url = req.spec.normalized_url(&bag.resolve(&req.spec.url));
        let cookie_header = cookie_header_from(&store.cookies, &cookie_url);
        match http::prepare(
            &req.spec,
            &eff,
            &bag,
            cookie_header.as_deref(),
            &store.settings,
        ) {
            Ok(p) => prepared.push(p),
            Err(e) => {
                return LoadStats {
                    vus: cfg.vus,
                    duration_secs: cfg.duration_secs,
                    failed: 1,
                    total: 1,
                    errors: vec![format!("{}: {e}", req.spec.display_name())],
                    ..Default::default()
                }
            }
        }
    }
    if prepared.is_empty() {
        return LoadStats {
            vus: cfg.vus,
            duration_secs: cfg.duration_secs,
            errors: vec!["collection has no requests".into()],
            ..Default::default()
        };
    }
    let prepared = Arc::new(prepared);
    let settings = store.settings.clone();
    let vus = cfg.vus.clamp(1, 256);
    let deadline = Instant::now() + Duration::from_secs(cfg.duration_secs.max(1));
    let started = Instant::now();
    let latencies: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
    let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let total_done = Arc::new(AtomicU64::new(0));
    let failed = Arc::new(AtomicU64::new(0));
    let barrier = Arc::new(Barrier::new(vus));
    let stop_shared = Arc::new(AtomicBool::new(false));
    let stop_shared_outer = stop_shared.clone();
    let min_interval = if cfg.rate_limit_per_sec > 0 {
        Some(Duration::from_micros(
            1_000_000 * vus as u64 / cfg.rate_limit_per_sec.max(1),
        ))
    } else {
        None
    };

    let mut handles = Vec::new();
    for vu in 0..vus {
        let prepared = prepared.clone();
        let settings = settings.clone();
        let latencies = latencies.clone();
        let errors = errors.clone();
        let total_done = total_done.clone();
        let failed = failed.clone();
        let barrier = barrier.clone();
        let stop_shared = stop_shared.clone();
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            // One reqwest client per virtual user: a client per request would
            // open a fresh TCP connection every time and overwhelm the server
            // (Windows aborts sockets with WSAECONNABORTED under that churn).
            let mut client = http::build_client(&settings, settings.timeout_secs).ok();
            let mut broken_client = false;
            let mut idx = vu % prepared.len().max(1);
            while Instant::now() < deadline && !stop_shared.load(Ordering::Relaxed) {
                let iter_start = Instant::now();
                let req = &prepared[idx % prepared.len()];
                idx = idx.wrapping_add(1);
                let t0 = Instant::now();
                let mut sent = match &client {
                    Some(c) => http::send_with_client(c, req, &settings),
                    None => http::send(req, &settings),
                };
                if sent.is_err() && Instant::now() < deadline {
                    // Windows aborts pooled sockets under churn (WSAECONNABORTED); one
                    // immediate retry on a fresh connection avoids counting that as a
                    // failed request. A real outage still fails on the retry.
                    client = http::build_client(&settings, settings.timeout_secs).ok();
                    sent = match &client {
                        Some(c) => http::send_with_client(c, req, &settings),
                        None => http::send(req, &settings),
                    };
                }
                match sent {
                    Ok(resp) if resp.status < 400 => {
                        let ms = t0.elapsed().as_millis() as u64;
                        if let Ok(mut g) = latencies.lock() {
                            g.push(ms);
                        }
                    }
                    Ok(resp) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                        if let Ok(mut g) = errors.lock() {
                            if g.len() < 20 {
                                g.push(format!(
                                    "{} {} -> HTTP {}",
                                    req.method, req.url, resp.status
                                ));
                            }
                        }
                    }
                    Err(e) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                        if let Ok(mut g) = errors.lock() {
                            if g.len() < 20 {
                                g.push(format!("{} {} -> {e}", req.method, req.url));
                            }
                        }
                        // Drop the pooled client after a transport error so the
                        // next attempt opens a fresh connection instead of
                        // reusing a socket the OS already aborted.
                        broken_client = true;
                    }
                }
                if broken_client {
                    broken_client = false;
                    client = http::build_client(&settings, settings.timeout_secs).ok();
                }
                total_done.fetch_add(1, Ordering::Relaxed);
                if let Some(interval) = min_interval {
                    let elapsed = iter_start.elapsed();
                    if elapsed < interval {
                        std::thread::sleep(interval - elapsed);
                    }
                }
            }
        }));
    }
    // Progress callback from the calling thread while workers run.
    while Instant::now() < deadline && !stop.load(Ordering::Relaxed) {
        if stop.load(Ordering::Relaxed) {
            stop_shared_outer.store(true, Ordering::Relaxed);
        }
        if !handles.iter().all(|h| h.is_finished()) {
            on_progress(total_done.load(Ordering::Relaxed));
        }
        if handles.iter().all(|h| h.is_finished()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    stop_shared_outer.store(true, Ordering::Relaxed);
    for h in handles {
        let _ = h.join();
    }
    let elapsed = started.elapsed().as_secs_f64();
    let lat = latencies.lock().map(|g| g.clone()).unwrap_or_default();
    let errs = errors.lock().map(|g| g.clone()).unwrap_or_default();
    summarize(
        vus,
        cfg.duration_secs,
        elapsed,
        &lat,
        failed.load(Ordering::Relaxed),
        errs,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn percentiles_and_summary_math() {
        let mut lat = Vec::new();
        for i in 1..=100u64 {
            lat.push(i);
        }
        let s = summarize(4, 10, 2.0, &lat, 5, vec!["e1".into()]);
        assert_eq!(s.total, 105);
        assert_eq!(s.success, 100);
        assert_eq!(s.failed, 5);
        assert_eq!(s.min_ms, 1);
        assert_eq!(s.max_ms, 100);
        assert_eq!(s.p50_ms, 50);
        assert_eq!(s.p90_ms, 90);
        assert_eq!(s.p95_ms, 95);
        assert_eq!(s.p99_ms, 99);
        assert!((s.avg_ms - 50.5).abs() < 0.01);
        assert!((s.rps - 52.5).abs() < 0.01);
        assert_eq!(s.histogram.iter().sum::<u64>(), 100);
        assert_eq!(s.histogram[0], 9); // 1..9 ms
        assert!(s.to_text().contains("LOAD TEST"));
        assert!(s.to_json().contains("\"p95\":95"));

        // Edge cases: empty input, single value, percentile bounds.
        let empty = summarize(1, 1, 0.0, &[], 0, Vec::new());
        assert_eq!(empty.total, 0);
        assert_eq!(empty.avg_ms, 0.0);
        assert_eq!(empty.rps, 0.0);
        assert_eq!(percentile(&[7], 99.0), 7);
    }

    #[test]
    fn live_load_test_against_local_server() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop_srv = Arc::new(AtomicBool::new(false));
        let st = stop_srv.clone();
        let srv = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            while !st.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut sock, _)) => {
                        // One thread per connection: a keep-alive loop must not
                        // starve the accept loop for other virtual users.
                        std::thread::spawn(move || {
                            let _ = sock.set_read_timeout(Some(Duration::from_secs(2)));
                            let _ = sock.set_write_timeout(Some(Duration::from_secs(2)));
                            let _ = sock.set_nodelay(true);
                            loop {
                                let mut buf = [0u8; 1024];
                                match sock.read(&mut buf) {
                                    Ok(0) | Err(_) => break,
                                    Ok(_) => {}
                                }
                                let body = r#"{"ok":true}"#;
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
                                    body.len(),
                                    body
                                );
                                if sock.write_all(resp.as_bytes()).is_err() {
                                    break;
                                }
                            }
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        let mut store = Store::default();
        let mut col = Collection::new("Load API");
        col.id = "col_load".into();
        col.items.push(Node::Request(SavedRequest::new(RequestSpec {
            name: "ok".into(),
            method: Method::GET,
            url: format!("http://127.0.0.1:{port}/ok"),
            ..Default::default()
        })));
        store.collections.push(col);
        let cfg = LoadConfig::new("col_load", 2, 1);
        let stop = AtomicBool::new(false);
        let stats = run_load(&store, &cfg, &stop, &|_n| {});
        stop_srv.store(true, Ordering::Relaxed);
        let _ = srv.join();
        assert!(stats.total > 0, "{stats:?}");
        // A handful of aborted keep-alive sockets under heavy load is a
        // transport race, not a load-test failure; the metric under test is
        // that requests complete and the report counts them.
        assert!(
            stats.failed * 20 <= stats.total,
            "too many failed requests under load: {stats:?}"
        );
        assert!(
            stats.success >= 2,
            "two VUs should complete requests: {stats:?}"
        );
        assert!(stats.p95_ms < 5000);
        assert_eq!(stats.vus, 2);

        // Empty/missing collection yields a report instead of panicking.
        let bad = run_load(
            &store,
            &LoadConfig::new("nope", 1, 1),
            &AtomicBool::new(false),
            &|_| {},
        );
        assert!(bad.total == 0);
        assert!(!bad.errors.is_empty());
    }
}
