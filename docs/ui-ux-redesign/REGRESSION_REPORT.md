# Regression report

Date: 2026-12-22. Build: debug binary `target/debug/apiforge`.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --all-targets --offline -- -D warnings` | pass |
| `cargo test --offline` | pass: 238 passed, 1 ignored (live Nostr) |
| GUI smoke (`scripts/gui-smoke.sh target/debug/apiforge`) | pass: window mapped, alive after 1s |
| Rendered screenshot review before/after | pass for topbar, request row, empty response pane |
| Manual testing by the owner | not run yet |

New end-to-end coverage: `tests/cli_live.rs::cli_flow_and_load_subcommands` exercises `apiforge flow` (pass, fail, invalid JSON, unknown name) and `apiforge load` (passing collection, failing collection, validation errors) against a local TCP server.

Feature audit coverage already in the suite:
- flow, load, contract, security, plugins, envfile, httpfile, gitstore, monitor_report, search, keys: unit tests in `src/lib.rs` modules (209 total).
- mock fault injection and spec-driven routes: `mock::tests`.
- pipeline plugin hook and `pm.crypto`: `scripts::tests::pm_crypto_helpers_work` plus pipeline tests.
- CLI run and vault integration: `tests/cli_live.rs`.

## Follow-up (Settings dialog + Tools)
- Settings modal rebuilt with left category nav (General, Appearance, Shortcuts, Plugins, Vault & security), per-tab scrollable content (max 430 px), and footer actions. Verified with rendered screenshot: dialog fits 1400x900, no clipping, Done and Reset to defaults visible.
- Tools menu verified opening with TESTING and PROTOCOLS groups; button text set to the primary text colour.
- eframe glow vsync disabled so frame presentation is not capped at 60 Hz on X11; hardware GL is still preferred.


## Follow-up (screen-by-screen unslop + responsive pass)
- Fixed Settings tabs clipping off-screen at small windows: ScrollArea inside horizontal_top inherited a horizontal layout, stacking tab content in one row. Content now uses top-down layout; pane width follows available width.
- Bounded code_editor height (Flows modal no longer grows to full window height); shortened flow help copy.
- Fixed Collection runner hiding Run/Close below the fold; dynamic scroll and results heights.
- Resized Load test inputs and modal width; cleaned Mock fault-injection grid; removed duplicate Close in Cookies; wrapped plugin instructions cleanly.
- Response header split into tabs/chips row plus action row; added Wrap toggle (default on) so long JSON lines wrap instead of clipping; content-type chip hides under 760 px.
- Sidebar Vars editor stacks key/value under 380 px; blank rows show unchecked and auto-enable on typing.
- Tools menu is scrollable on short windows; sidebar default width drops to 236 px under 980 px window width.
- Settings appearance presets switched live (light theme verified across topbar, sidebar, request and response panes).
- Re-verified at 1400x900, 900x600, 800x600: fmt/clippy clean, 238 passed, 1 ignored. Screenshots: scratch h-/i-/k-/n-*.png.
