# Changelog

All notable changes to ApiForge are documented here. Format loosely follows
[Keep a Changelog](https://keepachangelog.com/); versions follow [SemVer](https://semver.org/).

## [Unreleased]

### Added (i18n)
- The interface languages are listed in `locales/i18n-config.json`; the settings drop-down is built from it.
- The window size and maximized state are remembered between launches.
- Interface translations (English / Français / Deutsch) for the main window, sidebar, request and response panes (`src/i18n.rs`, `locales/*.json`, English source text as the lookup key with fallback). Language switcher in `Settings → General`; the choice is stored in the data directory and restored on start. Contributed in #29.
- Italian and Spanish interface; dialogs, tools and settings are now translated; the language picker is a drop-down. Translations were made with Claude and ChatGPT.
- Translated the remaining formatted messages, API key labels, sample data names, search, import and confirmation dialogs.
- Translated the command palette and remaining labels; searches ignore accents and the palette matches translated names.

## [0.1.0] — 2026-12-28 (initial open-source release)

### Added (settings, workspace, responsive pass)
- Settings: retry count/delay, history retention days, resolved-URL tooltip, data folder usage with clear downloads/history, About tab with project/release links.
- Shortcuts: reopen closed tab and quick open added, 10 rebindable actions in total.
- Request tabs: reopen closed tab, middle-click close, closed-tab stack, palette action.
- Topbar: recent response status dots moved to the status bar; sidebar auto-collapses below 780 px width or 430 px content height unless reopened by hand.
- Responsive fixes for 640x480: compact topbar (Import in the overflow), request actions collapse to a menu, tab counts hide, response empty state shrinks, Settings nav narrows.

### Changed (UI) — shadcn-egui component layer
- Adopted `shadcn-egui` (MIT, egui 0.38) for buttons, text inputs, checkboxes, tabs, card surfaces and keyboard chips, mapped onto the ApiForge palette, fonts and radius.
- Request and response panels are shadcn cards; request/response/sidebar tabs use the shadcn Tabs component.

### Fixed (UI pass) — responsive layout, modals, wrapping
- Settings tabs no longer expand past the window (vertical layout inside the tab scroll area, pane width follows available width; small-window scaling).
- Bounded multiline code editors; Collection runner buttons stay visible; Load test, Mock fault grid, Cookies and Flows modal spacing cleaned up.
- Response pane: tabs and chips on one row, actions on their own row, optional Wrap toggle for long JSON lines, narrower header chips under 760 px.
- Narrow sidebar variable editor stacks key and value; blank rows start unchecked and auto-enable on typing. Sidebar defaults narrower under 980 px; Tools menu scrolls on short screens.

### Added (post-0.1.0 batch 10) — local power tools + editor customisation
- Request flows (`src/flow.rs`): multi-step chains, JSONPath/header/body/status extraction into
  `{{vars}}`, `run_if` conditions, `expect_status`, retries + delays, stop-on-failure; Flows modal
  (run + save to workspace) and CLI `apiforge flow <name|file.json> [--json]`.
- Load testing (`src/load.rs`): workers/VUs, duration, optional rate cap; throughput, latency
  percentiles + histogram + errors; Load modal and CLI `apiforge load <collection> [--vus N]
  [--duration S] [--rate N] [--json]`.
- OpenAPI/Swagger contract validation (`src/contract.rs`): status + JSON-schema subset validation
  ($ref, allOf/oneOf/anyOf, nullable, required, enum, additionalProperties), spec-driven mock data.
- Security toolkit (`src/security.rs`): JWT decode/forge/verify + warnings, header security audit,
  secret scanner + redactor, TLS certificate/expiry probe (DER/X.509 parsing, SANs).
- Monitors: uptime/latency analytics (`src/monitor_report.rs`) with SLO summary, plus failure
  webhook POST + desktop notification; webhook/notify per-monitor in the Monitors modal.
- Mock server: spec-operation routes from `Collection.openapi_spec` and fault injection
  (method/path match, forced status, delay, dropped connections) with UI controls.
- Plugins (`src/plugins.rs`): JS files in `<data dir>/plugins/` with `@name/@stage/@description`,
  enabled per Settings, appended to pre-request/post-response script pipelines.
- `pm.crypto` script API: sha256, md5, hmacSha256, hmacSha1, base64Encode/base64Decode.
- Imports: `.http`/`.rest` documents, Bruno `.bru` requests, `.env` files; `.http` export.
- Git-friendly workspace directory export/import (`src/gitstore.rs`): readable per-request files.
- Editor power: customisable keyboard shortcuts (`Settings.shortcuts`, parsed by `src/keys.rs`),
  command palette (`Ctrl+K`), global search across requests/folders/collections/environments/history
  (`Ctrl+Shift+F`), pinned tabs; plus dynamic themes in Settings (presets ember/midnight/forest/rose/
  light, custom accent/background hex, font scale, compact density) applied live.
- Settings dialog rebuilt as a two-column tabbed dialog (General, Appearance, Shortcuts, Plugins, Vault & security) with a scrollable content pane and working footer (Done, Reset to defaults), fixing the vertical overflow. Tools menu button text brightened; rendering now presents immediately without a 60 Hz GLX vsync cap on X11 (`glow_options.vsync = false`).
- UI polish: Postman-like topbar (brand, workspace, environment, search pill, Import/Tools/Settings), Tools menu groups testing and protocol tools, dark-ink Send button for contrast, centered response empty state with shortcut hint, removed redundant REQUEST URL card, copy pass removing em dashes and internal jargon. Audit notes in `docs/ui-ux-redesign/`.
- Tests: 209 lib unit + 10 bin unit + 19 integration (238 passed, 1 ignored live Nostr).

### Added (post-0.1.0 batch 9) — differentiators no competitor ships locally
- Golden response snapshots / contract diffs (`src/golden.rs`): save a golden per request and
  diff every later response — JSON structural diff with paths (`$.user.name: "old" → "new"`),
  line diff for text bodies, status comparison; badge chip in the response bar + modal diff view.
- Proxy capture → saved collection + background replay (`proxy::capture_to_collection`,
  `proxy::replay_entries`): captured requests keep query params, filtered headers and request
  bodies; CONNECT tunnels skipped; Proxy modal gets `Import to collection`, `Replay`, and a
  last-replay summary.
- Encrypted secret vault (`src/vault.rs`): PBKDF2-HMAC-SHA256 → ChaCha20 → HMAC-SHA256
  (encrypt-then-MAC, 0600 file), `{{vault:NAME}}` resolution in every variable scope, Vault modal
  (create/unlock/edit/save/lock), secrets never serialised to store/history/exports, workspace
  bundle literal redaction, `APIFORGE_VAULT_PASSPHRASE` for CLI.
- Headless CLI runner (`src/cli.rs`, `apiforge run|collections|--version|--help`): env
  selection, iterations, data files, delays, JSON/CSV reports, `--output`, exit codes 0/1/2,
  HTTP ≥ 400 counts as failure in CLI reports; end-to-end tests in `tests/cli_live.rs`.
- README/CHANGELOG refreshed; tests now 203 passed (1 ignored live Nostr).

### Added (post-0.1.0 batch 8)
- HTTP/3 (QUIC): `Settings.http3` toggle sends `https://` requests over HTTP/3 using quinn +
  h3 (`src/http3.rs`), with custom CA bundle, mTLS client cert/key, `insecure_tls`, timeout and
  redirect following; large bodies reuse the disk-spill path. Live test `tests/http3_live.rs`
  spins a local quinn/h3 server (test fixtures) covering GET/POST/redirect/custom-CA/insecure.
- OAuth 1.0 RSA-SHA1: pure-Rust RSASSA-PKCS1-v1_5 SHA-1 signing (DER key parse + BigUint
  modexp; PKCS#8/PKCS#1 PEM), `RSA-SHA1` option + private key field in the auth editor;
  verified against OpenSSL in tests.
- OAuth2 browser auth-code flow now stores the full token response (`access_token`,
  `refresh_token`, `expires_in`) so auto-refresh works after a browser login.
- Proxy interceptor: `CONNECT` is tunneled as a raw TCP relay (HTTPS end-to-end; capture entry
  records target + byte counts) and chunked request bodies are decoded before forwarding.
- Spilled responses keep the first 1 MiB in memory (`SPILL_HEAD_BYTES`) so post-response
  scripts and saved examples see a body prefix instead of an empty string.
- gRPC `.proto` imports resolve from include directories (`IMPORTS` field in the gRPC modal;
  colon/semicolon-separated paths).
- Nostr sharing: optional NIP-40 `expiration` tag from the Share modal (`EXPIRES`, Unix seconds
  in the future).
- Settings: built-in PEM file picker (`Browse…`) for mTLS client cert/key and custom CA paths
  (`src/files.rs`, directory browser modal).
- README: documented Postman Collection v1 import and Swagger 2.0 export (already shipped) and
  refreshed the honest-scope list.

### Added (post-0.1.0 batch 7)
- Nostr sharing: NIP-19 bech32 encoders/decoders (`nevent`, `naddr`, `npub`, `nsec`, TLV
  relay/author/kind hints); share links now use `apiforge://nostr/nevent...` and the importer
  still accepts legacy 64-hex event ids; NIP-09 deletion requests (kind 5 with `e`/`a`/`k` tags)
  publishing from the Share modal.
- Imports/exports: Postman Collection v1 JSON importer (folders/order, raw/urlencoded bodies,
  basic/bearer auth) and Swagger 2.0 export with an export-modal toggle (OpenAPI 3 / Swagger 2.0).
- SOAP: WSDL 2.0 parsing (`description`/`interface`/`binding`/`service`), WS-Security
  UsernameToken (PasswordText + PasswordDigest with nonce/created), outgoing MTOM/XOP
  multipart/related requests and incoming MTOM/XOP attachment parsing shown in the SOAP modal.
- Live integration tests: `tests/mtls_live.rs` (rustls server requiring a client cert signed by
  a test CA; custom CA + client cert success and failure cases) and `tests/ntlm_live.rs`
  (persistent-connection NTLMv2 server validating Type 1 → Type 3 against known credentials,
  wrong-password rejection).
- Benchmark: ApiForge's collection runner vs Newman 6.2.3 (Postman's official CLI collection
  runner) on 300 sequential localhost GETs — median ~728 req/s vs ~97 req/s; full methodology and
  caveats in `docs/BENCHMARKS.md` (`examples/runner_bench.rs`).
- QA: the Xvfb click-through harness waits for stable frames, retries OCR on difficult text,
  and uses a local HTTP fixture for the runner and SOAP checks. The manual GUI QA workflow
  uploads screenshots and reports.

### Added (post-0.1.0 batch 6)
- Akamai EdgeGrid auth (`EG1-HMAC-SHA256`): client token/secret, access token, UTC timestamp,
  UUID nonce, signing key `base64(HMAC-SHA256(secret, timestamp))`, content hash for
  POST/PUT/PATCH, canonical headers, Authorization header built at send time; official Akamai
  test vectors covered. UI editor + dropdown entry; exports as `noauth`.
- Atlassian ASAP auth: RS256 JWT signed with `ring` from a PKCS#8 PEM private key, header
  `alg/kid/typ`, claims `iss/sub/aud/iat/exp/jti/qsh` (qsh = base64url(SHA-256 of canonical query)),
  `Authorization: Bearer <jwt>`; independent public-key verification test + test key fixtures.
- Large responses stream to disk: `Settings.stream_threshold_bytes` (default 10 MiB, 0 = never),
  64 KiB chunk spilling to `<data dir>/downloads/response-*.bin` when Content-Length or accumulated
  bytes exceed the threshold; `HttpResponse.body_file`; response card with size + Copy path.
- Binary save-to-file: response viewer "Save to file" writes bytes to `<data dir>/downloads/` and
  shows a toast + Copy path; live TCP integration tests (`tests/body_stream_live.rs`).
- Local recording proxy interceptor: `src/proxy.rs` forward proxy (`ProxyHandle`/`ProxyEntry`,
  capture capped at 500 entries, hop-by-hop header stripping, no_proxy forwarding, CONNECT/chunked
  request bodies → 501, 502 on unreachable origin) + topbar Proxy modal (start/stop, captured list,
  headers + preview detail, Clear, Copy URL); `tests` cover GET/POST forwarding, capture and stop.
- Auth dropdown exposes EdgeGrid and ASAP alongside jwt/hawk/ntlm/oauth1.

### Added (post-0.1.0 batch 5)
- OAuth 1.0 auth (RFC 5849): `Auth::OAuth1` consumer key/secret, token/secret,
  signature method (HMAC-SHA1 or PLAINTEXT), realm; pure-Rust SHA-1 + HMAC-SHA1
  (verified against FIPS/RFC 2202 vectors), RFC 3986 percent-encoding, normalized
  parameter string and signature base string (verified against RFC 5849 §3.4.1.1),
  query + form-urlencoded body params included, `Authorization: OAuth ...` built at
  send time in `http::prepare`.
- Auth type dropdown now exposes jwt/hawk/ntlm/oauth1 (previously only reachable via
  imported/stored data).
- Tests: SHA-1/HMAC-SHA1 standard vectors, percent-encoding/base string, URL parts,
  deterministic authorization header, PLAINTEXT method, body-param sensitivity, apply plan.

### Added (post-0.1.0 batch 4)
- NIP-44 v2 encryption for Nostr workspace shares: pure-Rust ECDH (k256) → HKDF-SHA256 →
  ChaCha20 → HMAC-SHA256 (chacha20 crate), padded format (2-byte length prefix, power-of-two
  padding), constant-time MAC check; Share modal gains *ENCRYPT TO* recipient pubkey field;
  encrypted events carry `encrypted=nip44` + `p` tags; import decrypts with the local identity.
- `scripts/gui-smoke.sh`: headless Xvfb GUI smoke test (window mapping + liveness + optional PNG).

### Added (post-0.1.0 batch 3)
- OAuth2 auto-refresh: Auth::OAuth2 gains `refresh_token`, `expires_at`, `auto_refresh`;
  token endpoint response parser captures `refresh_token`/`expires_in` (JSON or form-encoded);
  `auto_refresh_oauth2` refreshes via `grant_type=refresh_token` within 30 s of expiry, before
  request preparation (pipeline) and in the send path with persistence back to request/folder/
  collection auth; UI shows refresh token field, expiry countdown and the auto-refresh toggle.
- Collection runner reports: `runner::results_csv` (RFC-4180 escaping, header + per-request rows)
  and `runner::results_json` (summary + per-request tests/logs/error), with Copy CSV report /
  Copy JSON report buttons in the runner results bar.

### Added (post-0.1.0 batch 2)
- Binary response viewer: BINARY badge + magic-byte kind detection, inline image previews
  (PNG/JPEG/GIF/WebP/BMP, cached texture per tab), 16-byte hex dump (first 64 KB, offset + ASCII),
  Copy Base64; Copy button copies base64 for binary bodies automatically.
- Code snippets for Java (HttpClient), C# (HttpClient), Ruby (Net::HTTP), Swift (URLSession) and
  Kotlin (HttpClient); 11 languages total.

### Added (post-0.1.0 batch)
- OpenAPI 3.0.3 collection export (paths, parameters, request bodies, example responses) with a
  Postman/OpenAPI format switch in the Export modal.
- Insomnia import (JSON v3/v4 and YAML v5 exports): nested folders, requests, headers, query
  parameters, JSON/XML/form/multipart bodies, bearer/basic/API-key auth, sub-environments.
- mTLS client certificates (cert + key PEM paths), custom CA bundle, error reporting in Settings.
- CI (fmt + clippy + tests matrix) and tag-driven release workflow, MIT LICENSE, CONTRIBUTING,
  CODE_OF_CONDUCT, SECURITY, CHANGELOG; clippy `-D warnings` clean; release binary stripped.

### Added (v0.1.0)
- Native Rust + egui desktop API client (single binary, dark "ember" theme, Inter / JetBrains Mono).
- HTTP requests: methods, headers, query params, raw/JSON/form/multipart bodies, cookies jar, redirects, TLS/proxy settings, pretty JSON highlighting.
- Auth: Inherit, None, Bearer, Basic, API key (header/query), JWT bearer (live payload decode), OAuth 2.0 (PKCE + browser auth-code flow), AWS SigV4, Digest, Hawk (HMAC-SHA256 header signing), NTLMv2 (Type 1 → 401 Type 2 → Type 3).
- Scripting: Boa JS engine with `pm.*` runtime, pre-request/post-response scripts and tests.
- Collections, folders, environments, scoped variables, history, unlimited local workspaces.
- Collection runner (iterations, data rows, delays, per-request test results) and local mock server.
- Monitors (scheduled collection runs), code snippets (curl/JS/Python/Go/Rust/PHP).
- Imports: Postman Collection v2.1, Swagger 2.0, OpenAPI 3, HAR, cURL, Postman environment; exports/docs.
- gRPC: server reflection (v1 → v1alpha) and local `.proto` compilation (protox), unary + streaming, metadata headers.
- GraphQL: introspection with schema browsing + query/mutation insertion, and `graphql-transport-ws` subscriptions.
- WebSocket client, Socket.IO v4 (WebSocket + HTTP long-polling, binary events), MQTT 3.1.1 (TCP/TLS/WebSocket, QoS 0/1/2, username/password, will, retain), SSE live streaming, SOAP/WSDL (envelope builder, SOAPAction, Fault parsing).
- Workspace sharing: portable bundle JSON / share link and Nostr relay sharing (kind 30078, BIP-340 Schnorr signatures, fetch + verify + import).
- Desktop packaging assets (icon, `.desktop` launcher) and CI / release workflows.
