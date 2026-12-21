# ApiForge benchmarks

Numbers below were measured on the development machine (Linux 7.2.15-kali-amd64,
Intel Core i7-13700HX, 24 threads, 15.7 GB RAM, release profile, rustc stable).
Re-run on your own hardware before quoting them.

## Reproduce

```bash
cargo build --release --example bench
./target/release/examples/bench            # library micro-benchmarks + local HTTP throughput vs curl
scripts/measure-desktop.sh target/release/apiforge   # startup-to-window + idle RSS under Xvfb
ls -l target/release/apiforge              # binary size (stripped)
```

## Library micro-benchmarks (`examples/bench.rs`)

| Benchmark | Workload | Result |
|---|---|---|
| JSON pretty-print | 4.29 MB synthetic JSON (40,000 objects) | ~21 ms · ~204 MB/s |
| Request preparation | URL/params/path/header/JSON body pipeline | ~2.9 ms for 2,000 ops · ~693 k ops/s |
| OpenAPI 3 export | 300-request collection | ~1.2 ms per export |
| Hawk header signing | HMAC-SHA256 + SHA-256 payload hash | ~849 k ops/s |
| MD4 (NTLM NT hash) | 16-byte input | ~4.8 M ops/s |
| NTLMv2 Type 3 build | full LMv2/NTLMv2 response | ~388 k ops/s |
| Nostr sign (BIP-340) | secp256k1 Schnorr | ~4,340 ops/s |
| Nostr verify | secp256k1 Schnorr | ~10,900 ops/s |
| MQTT packet parse | 3,000 QoS-0 PUBLISH packets | ~0.5 ms · ~6.0 M pkts/s |
| WSDL parse | 2-operation WSDL | ~4.0 ms for 500 parses · ~125 k ops/s |

## Local HTTP throughput (`examples/bench.rs`)

250 sequential GETs against a localhost HTTP/1.1 server returning a small JSON body,
in-process (fresh `reqwest` client per request, same as the app per send), versus the
`curl` CLI spawning a new process per request:

| Client path | Result |
|---|---|
| ApiForge HTTP (in-process, fresh client/req) | 250 reqs in ~291 ms · **~860 req/s** · avg 1.16 ms · p50 1.14 ms · p95 1.39 ms |
| `curl` CLI (new process per request) | avg ~6.9 ms per request |

The in-process client removes process-spawn overhead per request. This is not a
full Postman comparison — run both apps against the same endpoint on the same
machine if you need published head-to-head numbers. A head-to-head against
Postman's official CLI collection runner (Newman) is in the next section; the
Postman desktop GUI is not measured (not installed on this machine).

## Collection runner vs Newman (Postman's official CLI collection runner)

Measured 2026-12-21 on the same dev machine (Linux 7.2.15-kali-amd64, Intel Core
i7-13700HX, 24 threads, 15.7 GB RAM), release build (`cargo build --release
--example runner_bench`, ApiForge 0.1.0, rustc 1.100.1), Node v24.22.2,
npm 12.2.2, **Newman 6.2.3** (`npm install newman@latest` in a scratch dir
outside the repo). **Postman desktop GUI was not measured** — it is not installed
on this machine; Newman is Postman's official CLI collection runner, not the GUI.

Workload: one collection with 300 identical `GET http://127.0.0.1:18080/bench`
requests (single iteration, zero delay, `Accept: application/json`), run
sequentially against a local Python HTTP/1.1 server returning a fixed 55-byte JSON
body (`{"ok":true,"items":[1,2,3],"message":"hello benchmark"}`) with
`Connection: close` so neither tool reuses connections. ApiForge runs the same
`runner::run_collection` path the desktop runner uses (pipeline per request,
fresh reqwest client per request); Newman runs the Postman Collection v2.1 JSON
exported by `export_postman_collection` from the identical collection. 5 measured
runs per tool, interleaved A/B pairs, after one discarded warm-up run each.

Shared-host note: other cargo builds were active on this machine, so the server
and both benchmark clients were run under
`systemd-run --user --scope -p CPUWeight=10000` (identical treatment) during the
measured window; load average (1-min) was ~10–12 and 1–3 tasks were runnable at
run time. Unpinned measurements taken earlier under heavy sibling-build load
(load average 50–95) were far slower and noisier for both tools (ApiForge
73–319 req/s, Newman process wall 9–57 s) and are **not** used in the table.

| Metric (300 sequential GETs) | ApiForge built-in collection runner | Newman 6.2.3 CLI |
|---|---|---|
| Runner wall time (ms) | median **412.1** · mean 412.5 · min 398.2 · max 429.4 | median **3100** · mean 3080 · min 3000 · max 3100 |
| Throughput (req/s) | median **728.0** · mean 727.8 · min 698.6 · max 753.5 | median **96.8** · mean 97.4 · min 96.8 · max 100.0 |
| Process wall incl. startup (ms) | median **441.5** · mean 446.8 · min 427.5 · max 465.3 | median **3921.9** · mean 3882.7 · min 3671.3 · max 4056.7 |
| Throughput incl. startup (req/s) | median **679.5** · mean 672.1 · min 644.7 · max 701.7 | median **76.5** · mean 77.4 · min 74.0 · max 81.7 |
| Per-request latency | avg 1.37 ms · p50 1.35 ms · p95 1.82 ms · min 0.76 ms · max 2.99 ms (medians of per-run values) | Newman summary: avg response 2 ms, min 1 ms, max 19–31 ms, s.d. 1 ms; CLI per-request times summed to 648–714 ms per run (~2.2–2.4 ms avg) |
| Cold start | process wall above includes ~30 ms of example startup, collection export and store build | `newman --version`: ~0.37–0.55 s wall; 1-request run: ~0.56–0.65 s process wall (internal run duration 35–39 ms, avg response 20–27 ms) |

Caveats:
- Runner wall time excludes CLI process startup. ApiForge's example process wall
  adds collection build + Postman JSON export + store setup (~29 ms); Newman's
  process wall adds Node/Newman boot (and ~7–27 ms of `systemd-run` scope
  overhead, present for both tools' process-wall rows).
- Newman's "average response time" (~2 ms) measures only the HTTP request; its
  total run duration is ~10.3 ms per request. The ~8 ms/request gap is
  Node/Newman runner overhead, not server time. ApiForge's 1.37 ms avg is
  end-to-end per request through the runner loop (callback-to-callback).
- Newman's CLI prints integer-millisecond summaries, hence the 100 ms resolution
  on the 3000–3100 ms run durations.
- Localhost, tiny fixed JSON body, no scripts/auth/tests/assertions, no delay,
  single-threaded sequential. Real remote-API runs are network dominated.

Reproduce:

```bash
# 1. Build the runner benchmark example (release)
cargo build --release --example runner_bench

# 2. Install Newman in a scratch dir outside the repo
mkdir -p /tmp/newman-bench && cd /tmp/newman-bench
npm init -y && npm install newman@latest
./node_modules/.bin/newman --version      # 6.2.3 at measurement time

# 3. Start the fixed-payload server on 127.0.0.1:18080 (save as server.py)
python3 - <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
BODY = b'{"ok":true,"items":[1,2,3],"message":"hello benchmark"}'
class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(BODY)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(BODY)
    def log_message(self, *a): pass
ThreadingHTTPServer(("127.0.0.1", 18080), H).serve_forever()
PY

# 4. ApiForge runner (300 requests, 1 iteration) + Postman Collection v2.1 export
./target/release/examples/runner_bench http://127.0.0.1:18080/bench 300 \
  /tmp/apiforge-newman-bench.postman_collection.json

# 5. Newman on the exported collection
cd /tmp/newman-bench
./node_modules/.bin/newman run /tmp/apiforge-newman-bench.postman_collection.json
```

Repeat steps 4–5 at least 5 times (interleaved) and take medians. If the host is
busy, prefix the server and both client commands with
`systemd-run --user --scope -p CPUWeight=10000 --` as done above.

## Desktop footprint (Linux, Xvfb software GL)

| Metric | Result |
|---|---|
| Startup to first window | ~95–111 ms (release build, fresh profile, Xvfb + software GL) |
| Idle RSS after 1.5 s | ~120–124 MB |
| Release binary size (stripped, LTO thin) | 36.6 MB |

Notes: Xvfb software rendering is the slowest GL path; with a GPU the window
appears at least as fast. RSS includes the GL/software driver buffers under Xvfb.

## What is not measured yet

- Side-by-side Postman desktop GUI / Bruno / Insomnia startup, RAM and request-latency numbers on the same machine (Newman CLI collection runner is covered above).
- Large-response rendering (e.g. 50 MB JSON) and streaming-to-disk behaviour.
- Collection runner throughput against a realistic remote API (network dominated).
