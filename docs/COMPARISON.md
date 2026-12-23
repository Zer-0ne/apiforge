# ApiForge vs other API clients

Last checked: 2026-12-22, from each product's public site or documentation. ApiForge is
v0.1.0, so read the last row as "what exists today", not as a promise.

| | ApiForge | Postman | Insomnia | Bruno | Hoppscotch | Thunder Client |
|---|---|---|---|---|---|---|
| Model | Native Rust desktop + CLI | Electron desktop + web + SaaS | Electron desktop | Electron desktop | Web app + desktop | VS Code extension |
| Account needed | No | Yes for sync and most teams | Optional, cloud sync paid | No | Optional | No |
| Local-first by default | Yes, plain JSON files | Partial (cloud-first) | Partial | Yes, git-friendly files | Partial | Yes, inside VS Code |
| Open source core | MIT | No (proprietary) | Partly (AGPL core) | Yes (MIT) | Yes (AGPL/MIT mix) | No |
| Free tier | Everything in the build | Limited cloud and runner quota | Limited | Everything | Limited | Limited |
| Paid plans | None | Team and enterprise | Pro and team | Paid team/cloud add-ons | Pro and enterprise | Pro subscription |
| Headless CLI runner | Yes (`apiforge run`) | Newman | inso | bru | CLI | No |
| Protocols | HTTP, GraphQL, gRPC, WebSocket, Socket.IO, MQTT, SSE, SOAP | HTTP, GraphQL, gRPC, WebSocket | HTTP, GraphQL, gRPC, WebSocket | HTTP | HTTP, GraphQL, WebSocket, MQTT, SSE | HTTP, GraphQL |
| Load testing | Built in | Cloud add-on | No | No | No | No |
| Local mock server | Built in, spec-driven, fault injection | Cloud mock servers | No | No | No | No |
| Scripts | Boa JS with `pm.*` subset | Sandbox JS, full | JS plugins | JS | JS | JS |
| Team collaboration | Bundles + Nostr sharing, no accounts | Strong (workspaces, roles) | Paid | Via git | Workspaces | No |
| Plugin ecosystem | Plugin scripts, no marketplace yet | Large | Plugin hub | Small | Small | No |
| Platforms | Linux tested, macOS/Windows in CI | All | All | All | Web, all desktops | VS Code |

## Where ApiForge is ahead

- No account, no seat limits, no feature paywall, and a single native binary.
- Built-in load testing, spec-driven mock server with fault injection, contract
  validation, security toolkit, encrypted vault and golden response diffs.
- Protocols in one app: gRPC, MQTT (QoS 0/1/2 with will and retained), Socket.IO,
  SSE, SOAP with WS-Security and MTOM.
- Sharing without a vendor cloud via portable bundles or Nostr relays.

## Where others are ahead

- Postman's collaboration, published API network, governance and integrations.
- Insomnia's plugin hub and cloud sync.
- Bruno's git-native test suite and mature collection format.
- Hoppscotch's browser access with nothing to install.
- All of them have longer platform support and larger communities.

## Our position

A privacy-respecting power tool for one developer or a small team that wants Postman's
reach without the account, the cloud or the paywall. The honest differentiator is local
execution plus breadth of protocols, not collaboration.

## Caveats

- Feature lists change fast. Verify on each product's pricing page before comparing.
- "Free tier" means different things per product. The table only records whether a paid
  plan exists and what the free build limits, not exact quotas.
- These are public claims, not a hands-on benchmark. Performance numbers are in
  [BENCHMARKS.md](BENCHMARKS.md) and only cover the Newman CLI comparison.
