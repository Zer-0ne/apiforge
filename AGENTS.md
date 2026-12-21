# AGENTS.md — guide for AI contributors

This file is for AI coding agents working in this repository. Human contributors should also
read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [CONTRIBUTING.md](CONTRIBUTING.md).

## What this project is

ApiForge is a local-first, free desktop API client written in Rust (`eframe`/`egui` 0.38). It is
a single crate: a library (`src/lib.rs`) with reusable protocol/auth/import logic and a binary
(`src/main.rs`) with the desktop UI. Data lives under `~/.apiforge/` (or `APIFORGE_HOME`).

## Ground rules

- **Never add** telemetry, accounts, paywalls, background network calls, or auto-updaters.
- Keep persisted JSON backwards compatible: every new field needs `#[serde(default)]` or a
  migration. Existing user stores must keep loading.
- Update `README.md` (feature list + "Not implemented" scope) and `CHANGELOG.md` in the same
  change as user-visible features. Be honest about limitations and unverified edges.
- Do not claim tests/commands passed unless you ran them and saw the output.

## Verification loop (run before every commit)

```bash
cargo fmt --all
cargo test                               # lib + bin + integration tests
cargo clippy --all-targets -- -D warnings
cargo build --release                    # release profile strips symbols
# optional headless UI smoke:
scripts/gui-smoke.sh target/release/apiforge
```

- `tests/nostr_live.rs` is `#[ignore]` by default (it publishes to public relays). Only run it
  deliberately with `cargo test --test nostr_live -- --ignored`.
- GUI smoke needs Xvfb, xwininfo, GL software rendering. Make sure `WAYLAND_DISPLAY` is unset
  when running it so the window is created on the Xvfb display.
- Commit only verified, compiling, green states. Use Conventional Commits
  (`feat:`, `fix:`, `docs:`, `test:`, `refactor:`).

## Where to look first

| Task | Start here |
|---|---|
| Request/response execution, redirects, proxies, mTLS, streaming | `src/http.rs` |
| Auth methods and crypto | `src/model.rs` (`Auth`), `src/auth.rs`, `src/http.rs`, `src/widgets.rs` |
| Variables, scripts, OAuth2 refresh | `src/pipeline.rs`, `src/scripts.rs` |
| Runner, reports, monitors | `src/runner.rs`, `src/modals.rs` |
| Import/export formats | `src/import_export.rs`, `src/modals.rs` (Export/Import modals) |
| gRPC / MQTT / Socket.IO / SSE / GraphQL / SOAP | corresponding `src/<protocol>.rs` + modal in `src/modals.rs` |
| Workspaces, share bundles, Nostr | `src/ws_workspaces.rs`, `src/nostr.rs` |
| Local proxy interceptor | `src/proxy.rs`, `Proxy` modal in `src/modals.rs` |
| UI theme/widgets/modals | `src/theme.rs`, `src/widgets.rs`, `src/modals.rs`, `src/app.rs` |

Detailed module map and request lifecycle: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Conventions and pitfalls

- **Auth dropdown**: add new auth kinds to *both* `kinds` vectors in `widgets.rs` (with/without
  "inherit"), or the type is only reachable from imported data.
- **Signing at send time**: `auth::apply` builds an `AuthPlan`; the actual header is added in
  `http::prepare` using the final method, URL, body bytes (`PreparedBody::Bytes`) and the
  `Content-Type` header. Request bodies that are multipart cannot be signed as raw bytes.
- **Modals**: `Modal::X` in `src/app.rs`; rendered by `show_modal` in `src/modals.rs`; the fields
  are restored into the `Modal` variant afterwards. Destructure with `mut` for fields edited in
  the closure. The dim backdrop must stay in `Order::Middle` while the dialog uses
  `Order::Foreground` (`modal_window`), so the dialog is not dimmed by its own backdrop.
- **HttpResponse** is constructed in multiple tests; adding a field requires updating those
  literals or using `Default`.
- **egui 0.38**: `ComboBox::from_id_salt`, `CornerRadius`, `Margin`, `Stroke`, `Frame::new()`.
  Prefer existing helpers in `widgets.rs`/`theme.rs` over raw egui controls.
- **RustCrypto**: this tree uses `hmac 0.13` + `sha2 0.11`; do not pull digest-0.10 crates
  (`sha1`, `md-5`, `md4`) into it. Small pure-Rust primitives with published test vectors live in
  `auth.rs` (SHA-1, MD4) or `nostr.rs` (bech32, NIP-44).
- **Live tests**: build local `TcpListener` test servers inside the test (see `tests/sse_live.rs`,
  `tests/ntlm_live.rs`, `tests/body_stream_live.rs`). For TLS tests close cleanly (send
  `close_notify`, drain the peer) and retry transient close-race EOFs.
- **Windows/macOS CI**: avoid Unix-only APIs in library code; gate platform-specific test code or
  use `std` equivalents.
- **Security**: never commit real credentials/tokens; test fixtures must be throwaway keys.
- **File pickers**: the app intentionally uses text paths in Settings rather than native file
  dialogs; downloads are written under `<data dir>/downloads/`.

## Parallel work

Multiple agents may work at once. Create a separate git worktree outside the primary checkout
per task (`git worktree add ../apiforge-wt/<unit> -b feat/<unit>`), commit on that branch, then
merge serially and re-run the full verification on the merged tree. Shared files (`model.rs`,
`http.rs`, `widgets.rs`, `modals.rs`, `app.rs`) are conflict-prone; keep edits small and
localized, and never rewrite another branch's unrelated code.

## Release / repo hygiene

- `main` is protected against force pushes and deletion; land changes as normal commits/PRs.
- Do not rewrite published history and do not delete branches/tags on the remote without an
  explicit request.
- Never commit `target/`, scratch scripts, or QA artifacts; keep evidence under
  `~/.hermes/cache/qa-artifacts/` or outside the repo.
