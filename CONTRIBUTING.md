# Contributing to ApiForge

Thanks for considering a contribution! ApiForge is a native (Rust + egui) API client and stays
100% free, local-first and telemetry-free.

New here? Start with these two documents:
- **[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)** — how the crate is organised, the request
  lifecycle, UI conventions, and step-by-step recipes for adding auth methods, protocols, or
  import/export formats.
- **[AGENTS.md](AGENTS.md)** — concise working guide for AI coding agents (and useful for humans):
  verification loop, file map, common pitfalls, and parallel-work rules.

## Ground rules
- No accounts, paywalls, telemetry or cloud dependencies for core features.
- Keep everything local-first: new capabilities should work offline or against user-chosen endpoints.
- Match existing style: `cargo fmt`, `cargo clippy --all-targets -- -D warnings` must pass clean.
- Add unit/integration tests for new modules and keep `cargo test` green.

## Finding your way around
- Request execution, signing hooks, client build (proxy, mTLS, streaming): `src/http.rs`
- Auth model and signers: `src/model.rs`, `src/auth.rs`, `src/widgets.rs` (editor)
- UI shell and modals: `src/app.rs`, `src/modals.rs`, `src/widgets.rs`, `src/theme.rs`
- Protocols: `src/grpc.rs`, `src/mqtt.rs`, `src/socketio.rs`, `src/sse.rs`, `src/gqlws.rs`,
  `src/soap.rs`, `src/graphql.rs`
- Storage, workspaces, sharing: `src/model.rs`, `src/ws_workspaces.rs`, `src/nostr.rs`
- Tests: unit tests in `src/`, live local-server tests in `tests/*_live.rs`

## Development setup
```bash
git clone <repo-url> && cd apiforge
cargo build            # debug build
cargo test             # unit + integration tests
cargo clippy --all-targets -- -D warnings
cargo fmt --all -- --check
cargo run              # launch the desktop app
scripts/gui-smoke.sh target/release/apiforge   # headless window smoke (Xvfb)
```

Linux desktop runtime libs (typical): X11 or Wayland session, GL/EGL drivers. On Debian/Ubuntu
build dependencies for eframe: `libxkbcommon-dev libx11-dev libxi-dev libgl1-mesa-dev pkg-config`
(plus the Graphics/GL stack already present on a desktop).

## Pull requests
1. Fork, create a topic branch (`feat/...`, `fix/...`).
2. Keep commits focused; Conventional Commits style is preferred (`feat:`, `fix:`, `docs:` …).
3. Describe the verification you ran (`cargo test`, manual QA steps, screenshots for UI changes).
4. By contributing you agree your changes are licensed under the MIT License (see `LICENSE`).

## Reporting bugs
Please include OS/desktop session, ApiForge version, steps to reproduce, expected vs actual
behaviour, and any relevant request/response snippets **with secrets removed**.
Security issues: see `SECURITY.md` (do not open public issues for vulnerabilities).
