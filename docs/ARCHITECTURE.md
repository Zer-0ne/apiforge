# ApiForge Architecture

ApiForge is a native Rust desktop API client built with `eframe` / `egui` 0.38. It ships as a
single binary and is local-first: no accounts, no telemetry, no cloud service in the request
path. This document explains how the crate is organised so contributors (human or AI agent) can
find the right module and extend it without breaking conventions.

## High level

```
┌────────────────────────────── desktop binary (src/main.rs, app.rs, UI modules) ─┐
│  app.rs        top-level App state, topbar, tabs, modals dispatch, send flow    │
│  sidebar.rs    collections tree, history, variables, workspaces                  │
│  request.rs    method/URL/params/headers/body/scripts editor                     │
│  response.rs   response viewer (JSON, binary, image, spilled bodies, headers)    │
│  modals.rs     modal windows (settings, runner, import/export, SOAP, proxy, …)   │
│  widgets.rs    shared inputs, auth editor, settings fields                       │
│  theme.rs      colors, fonts, button/input helpers                               │
└───────────────────────────────────────┬──────────────────────────────────────────┘
                                        │ calls the library crate (`apiforge`)
┌───────────────────────────────────────▼──────────────────────────────────────────┐
│ lib.rs — pure logic (unit-testable without a window)                             │
│  model.rs        persisted data model (Collection, RequestSpec, Auth, Settings)   │
│  http.rs         request preparation, signing hooks, client build, send          │
│  auth.rs         AuthPlan + signers (Basic, Bearer, OAuth1/2, JWT, Hawk, NTLM,   │
│                  AWS SigV4, Digest, EdgeGrid, ASAP)                              │
│  pipeline.rs     variables, pre-request scripts, OAuth2 auto-refresh             │
│  scripts.rs      Boa JavaScript runtime with a `pm.*` subset                     │
│  runner.rs       collection runner (iterations, data rows, CSV/JSON reports)     │
│  mock.rs         local mock HTTP server                                          │
│  codegen.rs      request-to-code snippets (11 languages)                         │
│  jsonfmt.rs      JSON pretty printing / highlighting                             │
│  import_export.rs Postman v1/v2.1, OpenAPI 3, Swagger 2, Insomnia, HAR, cURL     │
│  graphql.rs      GraphQL introspection / query helpers                           │
│  grpc.rs         gRPC reflection + .proto compile (protox/prost-reflect), stream │
│  mqtt.rs         MQTT 3.1.1 over TCP/TLS/WebSocket, QoS 0/1/2                    │
│  socketio.rs     Socket.IO v4 (WebSocket + HTTP polling, binary events)          │
│  sse.rs          text/event-stream parser + live worker                          │
│  gqlws.rs        graphql-transport-ws subscriptions                              │
│  soap.rs         WSDL 1.1/2.0, SOAP 1.1/1.2, WS-Security, MTOM/XOP               │
│  ws_workspaces.rs local workspaces, share bundles, Nostr publish/fetch/delete    │
│  nostr.rs        NIP-01 signing/verification, NIP-19 bech32, NIP-09, NIP-44       │
│  proxy.rs        local recording HTTP forward proxy (plain HTTP)                 │
└──────────────────────────────────────────────────────────────────────────────────┘
```

Tests live in `src/**` unit tests, `tests/*_live.rs` integration suites, and `tests/fixtures/`.

## Request lifecycle

1. UI collects a `RequestSpec` (method, URL, headers, body, auth, scripts) plus the active
   environment/collection/auth inheritance.
2. `pipeline::run_pre_request` resolves `{{variables}}` and runs pre-request scripts.
   For OAuth2, `auth::auto_refresh_oauth2` refreshes the token shortly before expiry.
3. `http::prepare` applies auth (`auth::apply` → `AuthPlan`), formats the body, joins the URL,
   and then runs the **send-time signing hooks** for schemes that need the final URL/method/body
   (Hawk, OAuth1, SigV4, EdgeGrid, ASAP).
4. `http::send` builds the reqwest blocking client from `Settings` (proxy, headers, custom CA,
   client cert/key, timeouts), sends the request and returns `HttpResponse`.
   Large responses above `Settings::stream_threshold_bytes` are spilled to
   `<data dir>/downloads/response-*.bin`; `HttpResponse::body_file` holds the path.
5. Response goes through the optional post-response script, history/saved examples, and the
   response viewer.

Storage is plain JSON under `~/.apiforge/` (override with `APIFORGE_HOME`): `store.json` for the
default workspace, `workspaces.json` + `workspaces/<id>.json`, `nostr_identity.json`, downloads/.

## UI conventions

- Every modal is a `Modal::X { .. }` variant owned by `ApiForge::modal`. `app::show_modal` (in
  `src/modals.rs`) takes it, renders it via `modal_window`, and restores fields. Fields edited
  inside the render closure must be bound `mut` in the destructuring pattern.
- `modal_window` paints its dim backdrop in the `Order::Middle` layer and the dialog itself in
  `Order::Foreground`, so the dialog is never dimmed by its own backdrop.
- Reuse the helpers in `widgets.rs` / `theme.rs` (`text_input`, `text_input_password`,
  `brand_button`, `secondary_button`, `ghost_button`, `row_label`, `chip`, `checkbox`) instead of
  raw egui widgets, so spacing and theme stay consistent.
- Auth types are offered in the dropdown via the `kinds` vectors in `widgets.rs`; add new auth
  kinds to both vectors (inherit-allowed and not).
- Do not start network activity at startup. Requests only go where the user sends them, and to
  Nostr relays only when the user publishes.

## Adding things

### A new auth method
1. `model.rs`: add an `Auth` variant with `#[serde(default)]` fields, plus `type_key`,
   `type_label`, and `from_type_key` entries.
2. `auth.rs`: config struct, `AuthPlan` variant, `apply()` arm (no header here), and a pure
   signing function taking `(config, method, url, body, content_type)`.
3. `http.rs::prepare`: match the new `AuthPlan` beside the existing signing hooks; only
   `PreparedBody::Bytes` is available for signing; read `Content-Type` from final headers; call
   `set_header_pairs(&mut headers, "Authorization", …)`.
4. `widgets.rs`: editor arm + dropdown kind. `import_export.rs`: `auth_to_postman` arm.
5. Tests: crypto vectors for any new primitive, signature determinism, a live local server test
   where feasible, and legacy store JSON defaults.

### A new protocol client
Add `src/<protocol>.rs` in the library, export it from `lib.rs`, keep parsing/building logic in
pure functions with unit tests, and wire UI state through a `Modal` variant and the appropriate
toolbar button. Live tests belong in `tests/<protocol>_live.rs` using `std::net::TcpListener`
servers so they need no external service.

### A new import/export format
Implement in `import_export.rs`, expose from the existing Import modal / Export modal format
selector, and add a fixture roundtrip test.

## Testing & QA

- `cargo test` runs unit tests (lib + bin), `tests/{body_stream_live,mtls_live,ntlm_live,sse_live}.rs`,
  and the ignored-by-default `tests/nostr_live.rs` (hits public relays; run explicitly with
  `-- --ignored`).
- `cargo clippy --all-targets -- -D warnings` and `cargo fmt --all -- --check` must be clean.
- Headless UI: `scripts/gui-smoke.sh target/release/apiforge` (Xvfb window mapping + liveness) and
  `python3 scripts/gui-clickthrough.py --skip-build --bin target/release/apiforge` for X11 clicks
  and Tesseract OCR assertions with a fresh profile and local HTTP fixtures. See the README for
  dependencies. Pass `--artifacts-dir DIR` to choose where screenshots, OCR, and the report go.
  GitHub Actions runs this under the manual **GUI QA** workflow.
- Performance: `examples/bench.rs` (micro/throughput), `examples/runner_bench.rs` (collection
  runner vs Newman), `scripts/measure-desktop.sh`, results in `docs/BENCHMARKS.md`.

## Design constraints

- Local-first and free: no account system, paywall, telemetry, auto-update, or background
  network calls. Sharing uses portable bundles or user-chosen public Nostr relays.
- Do not claim capabilities that are not implemented; `README.md` has an explicit
  "Not implemented (honest scope)" section — keep it accurate when adding or removing features.
- Persisted JSON must stay backwards compatible: new fields need `#[serde(default)]` or a
  migration in `model.rs`.
- Keep the release binary lean: no heavy runtime dependencies, release profile strips symbols.
