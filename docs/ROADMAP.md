# ApiForge roadmap

Status: local-first API client, v0.1.0 pre-release. This file is the single home for
planned work. Shipped work lives in the [CHANGELOG](../CHANGELOG.md); known limitations
live in the README's "Not implemented (honest scope)" section.

Legend: `[ ]` open, `[~]` in progress, `[x]` done (kept briefly, then removed).

## Near term (v0.2)

- [ ] Tabbed request history with filters (method, status, collection, date).
- [ ] Response-body search with match highlighting and next/previous match.
- [ ] Request and response panel presets (saved split layouts per workspace).
- [ ] Variable autocomplete inside the URL, headers and body fields.
- [ ] Windows and macOS smoke-tested release builds with signed installers.
- [ ] CI: separate the flaky loopback-server tests from the deterministic suites so a
      socket race on a hosted runner is diagnosed, not retried blindly.

## Collections and editor

- [ ] Drag-and-drop reordering in the collection tree.
- [ ] Multi-select requests for bulk move, duplicate and delete.
- [ ] Request tags and a tag filter.
- [ ] Folder-level variables and folder-level settings inheritance UI.
- [ ] Inline rename in the sidebar (currently a modal).
- [ ] Multi-cursor and block editing in the code editor.

## Protocols

- [ ] MCP client support: connect to stdio and HTTP MCP servers, list tools, call them
      from a request or a script.
- [ ] NTLM proxy authentication (server keep-alive requirement is a documented limit).
- [ ] HTTP/3 proxy support through MASQUE or an explicit unsupported warning in the UI.
- [ ] HTTP/3 multipart bodies.
- [ ] Full HTTPS absolute-form proxying (today only CONNECT is supported).
- [ ] Async (non-blocking) HTTP engine so a slow request never freezes the UI.

## Data, sharing and sync

- [ ] Optional end-to-end encrypted device sync (user-held key, no account server).
- [ ] Portable encrypted backup of a whole workspace.
- [ ] OS keychain integration for the vault passphrase.
- [ ] Import: SoapUI projects, Thunder Client, REST Client `.http` response files.
- [ ] Export: Insomnia, HAR from history.

## Testing and quality

- [ ] Assertions library in scripts (`pm.expect` coverage parity with Postman).
- [ ] Response schema validation from JSON Schema files, not only OpenAPI documents.
- [ ] Load test: per-request breakdown, error grouping, and a saved report.
- [ ] Flow editor as a visual canvas in addition to JSON.
- [ ] Golden diff: include headers and allow per-field ignore rules.

## Platform and distribution

- [ ] Homebrew tap and Scoop/winget manifests.
- [ ] Flatpak and AppImage for Linux.
- [ ] Auto-update check (opt-in, offline safe).
- [ ] Plugin marketplace index and a plugin permission model.
- [ ] Localisation framework with English first, then Hindi.

## Deliberate non-goals

These are decisions, not gaps to "fix" later:

- No account system, seat limits or vendor cloud. Sharing is portable bundles or
  user-chosen Nostr relays.
- No telemetry, analytics or background network activity.
- No paid tier inside the open-source build.

## Decisions log

Short, dated decisions that shape the product. Newest first.

- 2026-12-22: keep the desktop app MIT and local-first; monetisation, if any, must be
  a separate hosted service, never a paywalled core feature.
- 2026-12-22: UI component layer is `shadcn-egui`, mapped onto the ApiForge palette and
  fonts, rather than a bespoke widget kit.
- 2026-12-22: responsive layout targets down to 640x480 with an auto-collapsing sidebar
  and a draggable request/response split.
