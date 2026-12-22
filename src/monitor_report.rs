//! Monitor analytics (uptime, latency percentiles, SLA text) + failure alerts
//! (desktop notification and/or JSON webhook).

use crate::model::{Monitor, MonitorRun};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MonitorStats {
    pub runs: usize,
    pub total_requests: u64,
    pub passed_requests: u64,
    pub failed_requests: u64,
    pub uptime_pct: f64,
    pub avg_latency_ms: f64,
    pub p95_latency_ms: u64,
    pub last_duration_ms: u64,
    pub consecutive_failures: u32,
}

pub fn stats(runs: &[MonitorRun]) -> MonitorStats {
    if runs.is_empty() {
        return MonitorStats::default();
    }
    // Runs are stored newest-first in the UI; sort by timestamp for trends.
    let mut ordered: Vec<&MonitorRun> = runs.iter().collect();
    ordered.sort_by_key(|r| r.at);
    let mut total = 0u64;
    let mut passed = 0u64;
    for r in &ordered {
        total += r.total as u64;
        passed += r.passed as u64;
    }
    let mut durs: Vec<u64> = ordered.iter().map(|r| r.duration_ms).collect();
    durs.sort_unstable();
    let avg = durs.iter().sum::<u64>() as f64 / durs.len() as f64;
    let p95_idx = ((0.95 * durs.len() as f64).ceil() as usize)
        .saturating_sub(1)
        .min(durs.len() - 1);
    let mut streak = 0u32;
    for r in runs {
        if r.failed > 0 || r.errors > 0 || r.total == 0 {
            streak += 1;
        } else {
            break;
        }
    }
    MonitorStats {
        runs: runs.len(),
        total_requests: total,
        passed_requests: passed,
        failed_requests: total.saturating_sub(passed),
        uptime_pct: if total > 0 {
            passed as f64 / total as f64 * 100.0
        } else {
            0.0
        },
        avg_latency_ms: avg,
        p95_latency_ms: durs[p95_idx],
        last_duration_ms: runs.first().map(|r| r.duration_ms).unwrap_or(0),
        consecutive_failures: streak,
    }
}

/// True when a run counts as a failure worth alerting on.
pub fn should_alert(run: &MonitorRun) -> bool {
    run.failed > 0 || run.errors > 0 || run.total == 0
}

/// Human-readable SLA/uptime report for a monitor.
pub fn sla_text(monitor: &Monitor, now_ms: i64) -> String {
    let st = stats(&monitor.runs);
    let mut out = format!(
        "SLA REPORT — {}\ncollection: {}\ninterval: {}s\truns kept: {}\n",
        monitor.name, monitor.collection_id, monitor.interval_secs, st.runs
    );
    out.push_str(&format!(
        "requests: {} total · {} passed · {} failed ({} errors)\nuptime: {:.2}%\navg latency: {:.1} ms · p95 latency: {:.0} ms\nconsecutive failing runs: {}\n",
        st.total_requests,
        st.passed_requests,
        st.failed_requests,
        monitor.runs.iter().map(|r| r.errors as u64).sum::<u64>(),
        st.uptime_pct,
        st.avg_latency_ms,
        st.p95_latency_ms,
        st.consecutive_failures
    ));
    if let Some(last) = monitor.runs.first() {
        let age_s = ((now_ms - last.at) / 1000).max(0);
        out.push_str(&format!(
            "last run: {}s ago — {}/{} passed, {} ms\n",
            age_s, last.passed, last.total, last.duration_ms
        ));
    }
    if !monitor.webhook_url.trim().is_empty() {
        out.push_str(&format!("webhook: {}\n", monitor.webhook_url));
    }
    if st.uptime_pct >= 99.9 && st.runs > 0 {
        out.push_str("SLO: meeting 99.9% (3 nines)\n");
    } else if st.uptime_pct >= 99.0 && st.runs > 0 {
        out.push_str("SLO: meeting 99.0% (2 nines)\n");
    } else if st.runs > 0 {
        out.push_str("SLO: BELOW 99.0%\n");
    }
    out
}

/// JSON payload sent to monitor webhooks.
pub fn webhook_payload(monitor: &Monitor, run: &MonitorRun) -> serde_json::Value {
    serde_json::json!({
        "event": "monitor.failed",
        "monitor": {"id": monitor.id, "name": monitor.name},
        "collection_id": monitor.collection_id,
        "run": {
            "at": run.at,
            "total": run.total,
            "passed": run.passed,
            "failed": run.failed,
            "errors": run.errors,
            "duration_ms": run.duration_ms,
        },
        "uptime_pct": stats(&monitor.runs).uptime_pct,
    })
}

/// POST a JSON payload to a webhook URL (blocking). Returns the HTTP status code.
pub fn send_webhook(
    url: &str,
    payload: &serde_json::Value,
    timeout_secs: u64,
) -> Result<u16, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs.clamp(1, 30)))
        .user_agent(concat!("ApiForge-Monitor/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("webhook client error: {e}"))?;
    let resp = client
        .post(url)
        .header("Content-Type", "application/json")
        .body(payload.to_string())
        .send()
        .map_err(|e| format!("webhook failed: {e}"))?;
    let status = resp.status().as_u16();
    if status >= 400 {
        return Err(format!("webhook returned HTTP {status}"));
    }
    Ok(status)
}

/// Show a desktop notification via `notify-send` (best effort; returns false when
/// the helper is unavailable, e.g. headless).
pub fn notify_desktop(title: &str, body: &str) -> bool {
    std::process::Command::new("notify-send")
        .arg("--app-name")
        .arg("ApiForge")
        .arg(title)
        .arg(body)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| true)
        .unwrap_or(false)
}

/// Fire alerts for a failed run (spawns background helpers so the monitor loop
/// is never blocked). Returns the payload that was dispatched (if alerting).
pub fn dispatch_alert(
    monitor: &Monitor,
    run: &MonitorRun,
    notify_desktop_enabled: bool,
) -> Option<serde_json::Value> {
    if !should_alert(run) {
        return None;
    }
    let payload = webhook_payload(monitor, run);
    if notify_desktop_enabled {
        let title = format!("ApiForge monitor failed: {}", monitor.name);
        let body = format!(
            "{}/{} passed, {} failed, {} errors",
            run.passed, run.total, run.failed, run.errors
        );
        let title_c = title.clone();
        let body_c = body.clone();
        std::thread::spawn(move || {
            notify_desktop(&title_c, &body_c);
        });
    }
    let url = monitor.webhook_url.trim().to_string();
    if !url.is_empty() {
        let p = payload.clone();
        std::thread::spawn(move || {
            let _ = send_webhook(&url, &p, 8);
        });
    }
    Some(payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn run(at: i64, total: usize, passed: usize, errors: usize, dur: u64) -> MonitorRun {
        MonitorRun {
            at,
            total,
            passed,
            failed: total.saturating_sub(passed),
            errors,
            duration_ms: dur,
        }
    }

    #[test]
    fn stats_uptime_latency_streak_and_sla() {
        let runs = vec![
            run(4000, 2, 0, 1, 900), // newest: failing
            run(3000, 2, 2, 0, 500),
            run(2000, 2, 2, 0, 300),
            run(1000, 2, 1, 0, 100),
        ];
        let st = stats(&runs);
        assert_eq!(st.runs, 4);
        assert_eq!(st.total_requests, 8);
        assert_eq!(st.passed_requests, 5);
        assert_eq!(st.failed_requests, 3);
        assert!((st.uptime_pct - 62.5).abs() < 0.01);
        assert!((st.avg_latency_ms - 450.0).abs() < 0.01);
        assert_eq!(st.p95_latency_ms, 900);
        assert_eq!(st.last_duration_ms, 900);
        assert_eq!(st.consecutive_failures, 1);
        // Order of input doesn't change math.
        let mut rev = runs.clone();
        rev.reverse();
        assert!((stats(&rev).uptime_pct - 62.5).abs() < 0.01);
        let empty = stats(&[]);
        assert_eq!(empty.runs, 0);
        assert_eq!(empty.uptime_pct, 0.0);

        let mut m = Monitor::new("Prod API", "col_1", None, 60);
        m.runs = runs;
        let text = sla_text(&m, 10_000);
        assert!(text.contains("SLA REPORT — Prod API"), "{text}");
        assert!(text.contains("62.50%"), "{text}");
        assert!(text.contains("SLO: BELOW 99.0%"), "{text}");
        assert!(text.contains("consecutive failing runs: 1"), "{text}");

        let mut ok = Monitor::new("Good", "c", None, 60);
        ok.runs = vec![run(1000, 10, 10, 0, 20), run(2000, 10, 10, 0, 30)];
        assert!(sla_text(&ok, 3000).contains("SLO: meeting 99.9%"));
        assert_eq!(stats(&ok.runs).consecutive_failures, 0);
    }

    #[test]
    fn should_alert_and_payload_shape() {
        assert!(should_alert(&run(1, 2, 1, 0, 10)));
        assert!(should_alert(&run(1, 2, 2, 1, 10)));
        assert!(should_alert(&run(1, 0, 0, 0, 10)));
        assert!(!should_alert(&run(1, 2, 2, 0, 10)));

        let mut m = Monitor::new("Prod", "col_1", None, 30);
        m.runs = vec![run(1000, 4, 2, 0, 250)];
        let p = webhook_payload(&m, &m.runs[0]);
        assert_eq!(p["event"], "monitor.failed");
        assert_eq!(p["monitor"]["name"], "Prod");
        assert_eq!(p["run"]["failed"], 2);
        assert!(p["uptime_pct"].as_f64().unwrap() > 49.0);
        assert_eq!(dispatch_alert(&m, &run(2, 4, 4, 0, 5), false), None);
    }

    #[test]
    fn webhook_delivery_posts_json_and_reports_errors() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 1024];
            sock.set_read_timeout(Some(std::time::Duration::from_secs(2)))
                .ok();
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
            let resp = "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = sock.write_all(resp.as_bytes());
            String::from_utf8_lossy(&buf).to_string()
        });
        let payload = serde_json::json!({"event":"monitor.failed","run":{"failed":1}});
        let status = send_webhook(&format!("http://{addr}/hook"), &payload, 5).unwrap();
        assert_eq!(status, 204);
        let req = srv.join().unwrap();
        assert!(req.starts_with("POST /hook HTTP/1.1"), "{req}");
        assert!(
            req.to_ascii_lowercase()
                .contains("content-type: application/json"),
            "{req}"
        );
        assert!(req.contains("\"event\":\"monitor.failed\""), "{req}");

        let err = send_webhook("http://127.0.0.1:1/nope", &payload, 1).unwrap_err();
        assert!(err.contains("webhook"), "{err}");
    }
}
