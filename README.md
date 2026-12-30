# ApiForge

[![License: MIT](https://img.shields.io/badge/license-MIT-green.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2021-orange.svg)](https://www.rust-lang.org)
[![Latest release](https://img.shields.io/github/v/release/Zer-0ne/apiforge?sort=semver)](https://github.com/Zer-0ne/apiforge/releases/latest)
[![PRs welcome](https://img.shields.io/badge/PRs-welcome-brightgreen.svg)](CONTRIBUTING.md)

**A fast, native desktop API client — a free, local-first Postman alternative with no account.**
Built in Rust with [egui/eframe](https://github.com/emilk/egui) and
[shadcn-egui](https://crates.io/crates/shadcn-egui) components as a single binary: Postman-style
API work without Electron, login walls, telemetry or paid tiers.

> Status: **v0.1.0** (initial open-source release). Linux is the most-tested platform; macOS and
> Windows builds are wired into CI and need community smoke-testing.

![ApiForge request workspace](docs/screenshots/01-request-workspace.png)

_A native Rust workspace: collections, request editor and response viewer in one window. More
screenshots in [docs/MEDIA.md](docs/MEDIA.md)._

## Quick start

**Prebuilt builds** ([latest release](https://github.com/Zer-0ne/apiforge/releases/latest)):
`apiforge-linux-x86_64.tar.gz` and `apiforge-windows-x86_64.zip` — each archive contains the
binary, README and LICENSE. The same workflow builds `apiforge-macos-aarch64.tar.gz` on an
`aarch64-apple-darwin` runner; if it is not attached to the latest release yet, build from source
below.

Build from source (Rust stable, single binary, nothing else to install):

```bash
cargo build --release
./target/release/apiforge            # desktop GUI
./target/release/apiforge --help     # headless CLI runner (collections, runner, reports)
```

Linux build deps (Debian/Ubuntu, typical): `pkg-config libxkbcommon-dev libx11-dev libxi-dev
libxcursor-dev libxrandr-dev libgl1-mesa-dev` plus a working X11/Wayland GL session.

New here? Issues labelled
[`good first issue`](https://github.com/Zer-0ne/apiforge/labels/good%20first%20issue) are scoped
and newcomer-friendly; [CONTRIBUTING.md](CONTRIBUTING.md) explains the workflow.

## Why ApiForge
- **Native & light**: Rust + egui, GPU-friendly immediate UI, no bundled browser.
- **Local-first & private**: workspaces, history, environments and cookies are plain JSON files on
  your machine. No account, no cloud, no telemetry.
- **Free by design**: every feature is in the open-source build — unlimited workspaces, unlimited
  collections, unlimited runners, no seat limits, no "Pro" wall. Share via portable bundles or
  public **Nostr relays** instead of a vendor cloud.
- **Broad protocol coverage**: HTTP/REST, GraphQL (queries + subscriptions), gRPC (reflection and
  `.proto` files), WebSocket, Socket.IO v4, MQTT 3.1.1, SSE streaming, SOAP/WSDL.

## Features

### HTTP / REST
- Methods, URL bar with variables, query/header tables, raw / JSON / form-urlencoded / multipart
  bodies, file upload fields, cookie jar, redirects, timeout, proxy and TLS settings, **mTLS client
  certificate/key** and **custom CA bundle** (PEM paths in Settings).
- Pretty JSON responses with syntax highlighting, status/time/size chips, headers tab, copy/save.
- **Binary response viewer**: images/PDF/audio/video/archives/non-UTF-8 payloads render as a
  BINARY card with magic-byte type detection, size, inline image preview (PNG/JPEG/GIF/WebP/BMP),
  hex dump (first 64 KB), Copy Base64 and **Save to file** (writes to `<data dir>/downloads/`).
- **Large-response streaming**: responses above `Settings → Stream threshold (bytes)` (default
  10 MiB, `0` disables) are streamed in 64 KiB chunks to `<data dir>/downloads/response-*.bin`
  instead of buffered in RAM; the response card shows the path + Copy path. The first 1 MiB
  stays in memory so post-response scripts and saved examples can inspect the start of large
  payloads (the full body is on disk).
- **HTTP/3 (QUIC)**: enable `Settings → HTTP/3 (QUIC) for https:// requests` to send
  `https://` requests over HTTP/3 (quinn + h3) instead of HTTP/1.1 — honours custom CA
  bundle, mTLS client cert/key, `insecure_tls`, timeout and redirect following. QUIC cannot
  use an HTTP proxy and multipart bodies are not supported on this path (use HTTP/1.1).
- **Golden response diffs (contract snapshots)**: save any response as a golden baseline per
  request (`Save golden` in the response bar); every later send shows a `GOLDEN MATCH` /
  `GOLDEN DIFF` chip and `Golden diff` opens a path-level JSON diff (or line diff for text).
  Stored in `store.json` (`goldens`), updated from the response bar.
- **Proxy capture → collection + replay**: in the Proxy modal, `Import to collection` turns the
  captured requests into a saved collection (query params, filtered headers and captured bodies
  preserved; `CONNECT` tunnels are skipped), and `Replay` re-sends the captured requests in the
  background with a passed/failed summary.
- **Encrypted local secret vault**: topbar `Vault` stores secrets in `<data dir>/vault.json`
  encrypted with a passphrase (PBKDF2-HMAC-SHA256 → ChaCha20 → HMAC-SHA256, encrypt-then-MAC).
  Unlocked values are referenced as `{{vault:NAME}}` and live only in memory — never written to
  `store.json`, history, saved examples, workspace bundles or exports (bundle export redacts
  literal occurrences to `{{vault:NAME}}`). CLI/CI unlocks via `APIFORGE_VAULT_PASSPHRASE`.
- **Headless CLI runner**: `apiforge run <collection>[, …] [--env NAME] [--iterations N]
  [--data FILE] [--delay-ms N] [--report json|csv|none] [--output PATH] [--no-fail] [--verbose]`,
  plus `apiforge collections` and `--version`/`--help`. Exit codes: 0 ok, 1 failure (error,
  failing test or HTTP ≥ 400), 2 usage/config. No args = desktop GUI.
- **Local proxy interceptor** (topbar `Proxy`): starts a recording HTTP forward proxy on
  `127.0.0.1:<port>` (default 8888) — point `Settings → Proxy URL` at it. Plain `http://`
  requests are forwarded and captured (method/status/URL/duration/size/headers + response
  preview); `CONNECT host:port` is tunneled as a raw TCP relay for HTTPS (captured as a
  CONNECT entry with byte counts, since traffic is encrypted); chunked request bodies are
  decoded before forwarding.
- History, saved examples, environment/global/collection variables, folder-level auth + scripts.
- Settings includes a built-in PEM file picker (**Browse…**) for the mTLS client certificate,
  client key and custom CA bundle paths.
- gRPC `.proto` source supports `import` statements resolved from include directories
  (colon-separated paths in the gRPC modal's `IMPORTS` field).

### Settings, workspace and editor parity
- Settings is a tabbed dialog: General (timeouts, history limit + retention days, body/stream caps, retries with delay, redirects, URL tooltip, interface language — English / Français / Deutsch / Italiano / Español), Appearance (5 presets, custom accent/background, font scale, compact density), Shortcuts (10 rebindable actions), Plugins, Vault & security (auto-lock, HTTP/3, HTTP/2 prior knowledge, insecure TLS, proxy, mTLS certs, CA bundle) and About.
- Responsive layout down to 640x480: the sidebar auto-collapses on small windows (and can be reopened by hand), the request/response split is draggable, response headers and action rows reflow, and tabs/URL bar shed secondary labels instead of overlapping.
- Workspace and request management: saved requests with folders, examples, pinning, duplicate/rename/delete, collection docs, Postman/OpenAPI/cURL import and export, git-friendly directory storage.
- Editor conveniences: command palette, global search, quick open, reopen closed tab, pinned tabs, middle-click close, per-tab dirty state and a status bar with recent response dots.

### Authentication
Inherit, None, Bearer, Basic, API key (header or query), JWT bearer (live payload decode),
OAuth 2.0 (PKCE, browser authorization-code flow with localhost callback — exchanges the code
and stores the access token, **refresh token and `expires_in`** from the token response, with
**refresh-token auto-refresh** 30 s before expiry), OAuth 1.0 (RFC 5849 HMAC-SHA1 / **RSA-SHA1**
with a PKCS#8 or PKCS#1 RSA private key PEM / PLAINTEXT), AWS SigV4, Digest,
Hawk (HMAC-SHA256 request signing, optional payload hash), **NTLMv2** (Type 1 → 401 Type 2
challenge → Type 3 LMv2/NTLMv2 responses), **Akamai EdgeGrid** (EG1-HMAC-SHA256,
signed with client token/secret, access token, timestamp/nonce and optional body hash) and
**Atlassian ASAP** (RS256 JWT with `kid`, `iss`/`sub`/`aud`/`iat`/`exp`/`jti` and `qsh`
SHA-256 of the canonical query string, PKCS#8 PEM private key).

### Scripting, tests, runner, mocks, monitors
- Boa JavaScript engine with a `pm.*` runtime: pre-request / post-response scripts, tests,
  variables (`pm.environment`, `pm.variables`), request inspection and header edits.
- Collection runner (iterations, data rows/CSV, delay, per-request test results) with **CSV / JSON
  report export** (Copy CSV report / Copy JSON report in the results bar) and local mock server
  (method + path matching, status/headers/body, examples).
- Monitors for scheduled collection runs (local timers) with **uptime/latency analytics** (uptime %,
  avg/p95 latency, failing streak, SLO summary) and **failure alerts**: optional JSON webhook POST
  plus a desktop notification on every failing run.
- Local mock server now serves **spec-driven mock data** from a collection's OpenAPI/Swagger
  document (`collections[].openapi_spec`) and supports **fault injection**: method/path matching,
  forced status codes, artificial latency, and dropped connections.
- **Request flows** (`src/flow.rs`): multi-step request chains from local JSON — JSONPath/header/
  body/status extraction into `{{vars}}`, per-step conditions (`run_if`), `expect_status`,
  retries with delay, and stop-on-failure; run from the Flows modal or CLI.
- **Local load testing** (`src/load.rs`): virtual users, duration and optional rate cap; reports
  throughput, min/avg/p50/p90/p95/p99/max latency, histogram buckets and errors; CLI + modal.
- **OpenAPI contract validation** (`src/contract.rs`): paste or store an OpenAPI 3 / Swagger 2
  document and validate a response's status + JSON body against the operation schema
  (types, required, enum, additionalProperties, nullable, $refs, allOf/oneOf/anyOf, YAML or JSON).
- **Security toolkit** (`src/security.rs`): JWT inspect/forge/verify (HS256 + alg=none testing,
  expiry/claim warnings), response-header audit (HSTS/CSP/nosniff/frame/referrer/permissions, CORS,
  cookies, server disclosure), secret-leak scanner + redactor (bearer tokens, JWTs, private keys,
  provider keys, URL credentials), and live TLS certificate inspection (CN, SAN, expiry, protocol).
- **Plugins** (`src/plugins.rs`): drop JS files into `<data dir>/plugins/` with `// @name:`,
  `// @stage: request|response`, `// @description:` headers and enable them in Settings; enabled
  scripts run in the request/response script pipeline.
- **`pm.crypto`** script helpers: `sha256`, `md5`, `hmacSha256`, `hmacSha1`, `base64Encode`,
  `base64Decode` (plus existing native auth helpers).
- **Editor power**: command palette (`Ctrl+K`), global search (`Ctrl+Shift+F`) across requests,
  folders, collections, environments and history, pinned tabs, plus **customisable keyboard
  shortcuts** and **dynamic themes** (ember/midnight/forest/rose/light presets, custom accent and
  background hex, font scale 0.75–1.6, compact density) — all editable in Settings and applied live.
- **Git-friendly workspace directory storage** (`src/gitstore.rs`): export/import a workspace as
  readable per-request JSON files (`workspace.json`, `collections/*/requests/*.json`,
  `environments/`, `flows.json`, `goldens.json`) suitable for committing to git.
- Code snippets: curl, JavaScript, Python, Go, Rust, PHP, Java, C#, Ruby, Swift, Kotlin.

### Protocols beyond HTTP
- **gRPC**: server reflection (v1 with v1alpha fallback) or paste `.proto` source for local
  compilation (protox); unary + all streaming modes; metadata headers.
- **GraphQL**: introspection (types/operations browse, query/mutation skeletons) and
  `graphql-transport-ws` subscriptions with JSON variables.
- **WebSocket**: connect, send text frames, live log.
- **Socket.IO v4**: WebSocket or HTTP long-polling transport; binary events both ways
  (`{"$binary":"<base64>"}` in emit payload).
- **MQTT 3.1.1**: TCP, TLS or MQTT-over-WebSocket (`/mqtt`); QoS 0/1/**2**; username/password,
  Last Will, retained publishes; live event log.
- **SSE**: live `text/event-stream` modal using the active request (event/data/id parsing).
- **SOAP/WSDL**: load WSDL 1.1 or WSDL 2.0 (endpoint, operations, SOAPAction, SOAP 1.2 binding
  detection), build envelopes from JSON or XML params with optional WS-Security UsernameToken
  (PasswordText / PasswordDigest), send with proper headers (including outgoing MTOM/XOP
  multipart/related), parse responses + Faults and MTOM/XOP attachments.

### Imports / exports
- Import: Postman Collection v2.1, Swagger 2.0, OpenAPI 3 (JSON/YAML), HAR 1.2, cURL, Postman
  environments, **Insomnia** exports (JSON v3/v4 and YAML v5: folders, requests, headers, params,
  bodies, auth, sub-environments), **`.http`/`.rest`** documents (VS Code REST Client / JetBrains),
  **Bruno `.bru`** requests, and **`.env`** files (parsed/exported via `src/envfile.rs`).
- Export: Postman Collection v2.1, Swagger 2.0 (export-modal toggle), **OpenAPI 3.0.3** (JSON:
  paths, parameters, request bodies, example responses), Markdown docs.
- **Postman Collection v1 JSON** importer (legacy flat `requests`/`folders` arrays with `order`).
- Workspace **share/import bundle**: whole-workspace pretty JSON or
  `apiforge://share/workspace/<base64>` link. Import always creates a new workspace and validates
  the bundle schema.
- **Nostr sharing** (no server needed): publish the workspace bundle as a signed kind **30078**
  event (BIP-340 Schnorr via k256) to public relays (`wss://relay.damus.io`, `wss://nos.lol`,
  `wss://relay.primal.net` by default, editable). Share link:
  `apiforge://nostr/<event-id>?relays=…`. Import fetches the event, verifies id + signature + kind,
  then imports as a new workspace.
  **NIP-44 v2 encryption**: give a recipient x-only pubkey in the *ENCRYPT TO* field to encrypt
  the bundle before signing (ECDH secp256k1 → HKDF-SHA256 → ChaCha20 → HMAC-SHA256; event gets
  `["encrypted","nip44"]` + `["p",<recipient>]` tags). The recipient imports the link with their
  own local identity key, which decrypts the event. Empty field = public plaintext bundle.
  **NIP-40 expiration**: optional `EXPIRES` field adds an `["expiration", <unix seconds>]` tag.
  ⚠️ Without encryption, public relays are **public**: never publish bundles containing credentials
  or private data. A local secp256k1 signing identity is kept at `<data dir>/nostr_identity.json`
  (mode 0600).

## Install & Run

See [Quick start](#quick-start) for the build-from-source path. Optional desktop launcher (Linux):
```bash
install -m 755 target/release/apiforge ~/.local/bin/apiforge
install -Dm 644 assets/icon.png ~/.local/share/icons/apiforge.png   # if present
# create ~/.local/share/applications/apiforge.desktop pointing at the binary + icon
```

### Data & privacy
- Default data dir: `~/.apiforge/` (override with `APIFORGE_HOME`). `store.json` for the default
  workspace, `workspaces.json` + `workspaces/<id>.json` for others, `nostr_identity.json` for the
  Nostr key. Files are plain JSON (not encrypted at rest); protect your OS account.
- No telemetry, no auto-updates, no background network activity — requests go only where you send
  them (and to relays you choose when sharing via Nostr).

## Performance & benchmarks
Measured on the dev machine (Linux, i7-13700HX), release build — see
[`docs/BENCHMARKS.md`](docs/BENCHMARKS.md) for methodology and caveats:

- Startup to first window: **~95–111 ms** (Xvfb + software GL, fresh profile)
- Idle RSS: **~120–124 MB** · stripped release binary: **36.6 MB**
- In-process HTTP against localhost: **~860 req/s** sequentially (avg 1.16 ms, p95 1.39 ms)
- Collection runner (300 sequential localhost GETs, 1 iteration): **~728 req/s** built-in runner vs **~97 req/s** with **Newman 6.2.3** (Postman's official CLI collection runner; median of 5 runs, desktop Postman GUI not measured — not installed)
- JSON pretty-print: **~204 MB/s** · MQTT packet parse: **~6 M pkts/s**
- Reproduce: `cargo run --release --example bench`, `cargo run --release --example runner_bench` and `scripts/measure-desktop.sh`

## Not implemented (honest scope)
- Hosted cloud sync / accounts / team admin / public API network — replaced locally by unlimited
  workspaces + portable/Nostr bundles, plus Nostr sharing instead of a vendor cloud.
- HTTP/3 (QUIC) path: `Settings → proxy` is ignored (QUIC/UDP; no MASQUE), multipart bodies are
  rejected (send raw/form), and it requires an `https://` URL. HTTP/1.1 remains the default and
  handles everything else.
- HTTPS absolute-form proxy requests (without CONNECT) still return 501 — use CONNECT. The local
  interceptor cannot inspect encrypted tunnels, so CONNECT capture entries only record
  status/target/byte counts.
- Streaming to disk keeps only the first 1 MiB in memory: post-response scripts and saved
  examples see that prefix (not the whole body) for spilled responses; the file path is shown in
  the response card.
- NTLM needs the server to keep the connection alive (HTTP NTLM is connection-oriented).
- Cross-platform QA on macOS/Windows; performance benchmarks vs the Postman desktop GUI are not
  yet published (only a Newman CLI collection-runner comparison is in `docs/BENCHMARKS.md`).
- Golden diffs compare status + body (headers are not diffed), and goldens require the full body
  in memory (streamed-to-disk responses are skipped with a clear toast).
- Vault: passphrase is not stored, so it must be entered once per session (or provided via
  `APIFORGE_VAULT_PASSPHRASE` for CLI runs); no OS keychain/hardware-key integration yet.
  Vault redaction covers workspace bundles and store serialisation, not arbitrary text copied
  out of a response body.

## Documentation

Full index: [docs/INDEX.md](docs/INDEX.md).

- [Quickstart](docs/QUICKSTART.md): first request in five minutes.
- [Architecture](docs/ARCHITECTURE.md): modules and request lifecycle.
- [Design system](docs/DESIGN_SYSTEM.md): tokens, components, responsive rules.
- [Data model](docs/DATA_MODEL.md): store schema, settings, vault format.
- [CLI reference](docs/CLI.md): commands, flags, exit codes.
- [Security model](docs/SECURITY_MODEL.md): threat model and limits.
- [Testing](docs/TESTING.md), [Performance](docs/PERFORMANCE.md), [Benchmarks](docs/BENCHMARKS.md).
- [Comparison](docs/COMPARISON.md): ApiForge vs Postman, Insomnia, Bruno, Hoppscotch.
- [Roadmap](docs/ROADMAP.md), [Troubleshooting](docs/TROUBLESHOOTING.md), [Glossary](docs/GLOSSARY.md).
- [Media kit](docs/MEDIA.md): screenshots, social preview, demo video plan.

## Development
```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo test --test nostr_live -- --ignored --nocapture   # live public-relay publish/fetch
./target/release/apiforge run "My Collection" --report json   # headless CLI runner
./target/release/apiforge flow <flow-name-or-file.json> --json  # multi-step flows
./target/release/apiforge load "My Collection" --vus 8 --duration 5 --json  # load test
./target/release/apiforge --help                       # CLI help
scripts/gui-smoke.sh target/release/apiforge             # headless GUI smoke (Xvfb window + liveness)
scripts/measure-desktop.sh target/release/apiforge       # startup-to-window + idle RSS
```

On Linux with Xvfb, XTest (`libXtst`), `xwininfo`, Tesseract with English language data, and
Pillow installed, run the GUI click-through against a release build:

```bash
cargo build --release --locked
python3 scripts/gui-clickthrough.py --skip-build --bin target/release/apiforge
```

The modal readiness regression tests run without X11, Xvfb or Tesseract:

```bash
python3 -m unittest discover -s scripts -p 'test_gui_readiness.py'
```

The harness uses a temporary profile and a loopback server. Screenshots, OCR output, and
`report.txt` go to `~/.hermes/cache/qa-artifacts/` by default. The manual **GUI QA** workflow
in GitHub Actions uploads the same evidence, including on assertion failures.

Layout: `src/*.rs` — `http`, `http3`, `auth`, `files`, `golden`, `vault`, `cli`, `scripts`, `pipeline`, `runner`, `mock`, `codegen`,
`import_export`, `grpc`, `graphql`, `gqlws`, `soap`, `sse`, `mqtt`, `socketio`, `ws_workspaces`,
`nostr`, `flow`, `load`, `contract`, `security`, `plugins`, `envfile`, `httpfile`, `gitstore`,
`monitor_report`, `search`, `keys`, UI in `app`, `modals`, `request`, `response`, `sidebar`,
`widgets`, `theme`, `jsonfmt`.
`docs/` holds design notes; `tests/` holds integration tests. Contributions welcome — see
`CONTRIBUTING.md` and `CODE_OF_CONDUCT.md`. Security reports: `SECURITY.md`.

## License
MIT — see [LICENSE](LICENSE).
