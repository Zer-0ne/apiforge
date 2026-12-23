# Testing and QA

How ApiForge is tested, what each gate proves, and what it does not. Reproduce every
command from the repo root.

## Quick loop

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

All three must be clean before a commit. CI (`.github/workflows/ci.yml`) runs the same
three commands on Ubuntu, macOS and Windows for every push to `main` and every pull request.

## Test layers

| Layer | Where | Proves |
|---|---|---|
| Unit tests | `src/**` `#[cfg(test)]` modules | Parsers, signing vectors, model migrations, flow/load math, export roundtrips |
| Library integration | `tests/*_live.rs` | Real sockets and TLS, no external services |
| GUI smoke | `scripts/gui-smoke.sh` | The window maps and the process stays alive under Xvfb |
| GUI click-through | `scripts/gui-clickthrough.py` | X11 clicks plus Tesseract OCR assertions on real screenshots |
| Benchmarks | `examples/bench.rs`, `examples/runner_bench.rs` | Throughput and latency, results in `docs/BENCHMARKS.md` |

Current suite, 2026-12-22: 209 lib tests, 10 bin tests, 19 integration tests across
`body_stream_live`, `cli_live`, `http3_live`, `mtls_live`, `ntlm_live`, `sse_live`,
plus `nostr_live` which is ignored by default and hits public relays.

## Integration suites

| File | Starts | Checks |
|---|---|---|
| `body_stream_live.rs` | Local TCP server | Large body spilled to disk keeps a 1 MiB memory prefix |
| `cli_live.rs` | Local TCP server + temp `APIFORGE_HOME` | `run`, vault unlock, iterations, flow/load subcommands and exit codes |
| `http3_live.rs` | Local QUIC/h3 server | HTTP/3 request, response and headers |
| `mtls_live.rs` | Local rustls server requiring a client cert | mTLS success, failure without cert, wrong CA, untrusted client |
| `ntlm_live.rs` | Local server with a 401 challenge | NTLMv2 Type 1 to Type 3 handshake |
| `sse_live.rs` | Local event-stream server | SSE parsing and event delivery |
| `nostr_live.rs` | Public relays (ignored) | Publish and fetch a workspace event |

```bash
cargo test --test nostr_live -- --ignored --nocapture   # opt in to the live relay test
```

## Headless GUI QA

Needs Xvfb, XTest (`libXtst`), `xwininfo`, Tesseract with English data and Pillow.

```bash
cargo build --release
scripts/gui-smoke.sh target/release/apiforge
python3 scripts/gui-clickthrough.py --skip-build --bin target/release/apiforge
```

Always launch under Xvfb with `LIBGL_ALWAYS_SOFTWARE=1` and `WAYLAND_DISPLAY` unset.
Artifacts (screenshots, OCR, `report.txt`) go to `~/.hermes/cache/qa-artifacts/` unless
`--artifacts-dir` is passed. The manual **GUI QA** workflow uploads them, including on failure.

Click-through limits: it reads text by OCR, so a clipped or low-contrast label can read as
missing. Check the screenshot before filing a UI bug.

## Responsive checks

Run the app at 1400x900, 900x600 and 640x480 and look at each one. The window minimum is
640x480. Below 780 px width the sidebar auto-collapses, and the request/response split is
draggable. No automated pixel-diff for layout exists yet, so this is manual evidence.

## Known gaps

- Windows and macOS are built and tested in CI, but only Linux is heavily exercised locally.
- The loopback test servers are a known source of flaky failures on hosted runners. Treat a
  one-off socket abort as environment noise, a repeat as a bug.
- No visual regression baseline. Screenshots are reviewed by eye.
- No fuzzing harness yet, though the parsers (JSON, MQTT, protobuf, NIP-44) are the obvious targets.
- Postman GUI head-to-head benchmarks are not measured.

## Adding a test

1. Pure logic goes in a `#[cfg(test)] mod tests` next to the code.
2. Anything needing a socket uses `std::net::TcpListener` on port 0, never a fixed port.
3. Threaded servers must accept concurrently and serve keep-alive, otherwise Windows runners
   abort connections under load.
4. A UI change needs a screenshot at three sizes, not only a passing build.
