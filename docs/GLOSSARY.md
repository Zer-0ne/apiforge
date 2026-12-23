# ApiForge glossary

One place for the words used in the app, the docs and the code.

## Product

- **Request**: one HTTP call: method, URL, params, headers, body, auth and scripts.
- **Collection**: a saved tree of requests and folders, with shared auth, headers and scripts.
- **Folder**: a group inside a collection. Folders inherit and can override collection settings.
- **Workspace**: a whole saved store (collections, environments, history, settings). One is active at a time.
- **Tab**: an open editor. A tab can be linked to a saved request or be a draft.
- **Environment**: a named set of variables, e.g. `Local`, `staging`. One can be active.
- **Globals**: variables available to everything, lowest precedence.
- **VarBag**: the resolver that turns `{{name}}` into a value using local data, environment, collection and globals.
- **Example**: a saved request/response pair attached to a request.
- **Golden**: a saved baseline response used for contract diffs on later sends.
- **Flow**: a multi-step request chain with extraction, conditions, retries and expectations.
- **Load test**: many virtual users sending a collection for a duration, reported as latency percentiles.
- **Monitor**: a scheduled collection run with history, uptime stats and optional alerts.
- **Mock server**: a local HTTP server that answers requests from a collection or OpenAPI document.
- **Proxy capture**: a local recording proxy that captures traffic and can import or replay it.
- **Runner**: executes a collection N times, with optional data rows and delay, and reports per-request results.
- **Plugin**: a user JS file in the data directory that runs in the request or response pipeline.
- **Vault**: the encrypted local secret store, unlocked by a passphrase, referenced as `{{vault:NAME}}`.

## Protocol and HTTP

- **Prepared request**: the final request after variables resolved, auth applied, body encoded and signing hooks run.
- **AuthPlan**: the planned auth application, produced from the `Auth` config before the final URL and body are known.
- **Spill / streaming to disk**: writing a large response body to a file instead of keeping it in memory.
- **SSE**: Server-Sent Events, a `text/event-stream` response the app can follow live.
- **CONNECT**: an HTTP proxy method that opens a raw tunnel, used for HTTPS through a proxy.
- **Prior knowledge**: skipping HTTP protocol negotiation and speaking HTTP/2 directly.
- **NIP-01 / NIP-44 / NIP-40**: Nostr event format, encrypted payloads, and expiration tags.
- **Designspace**: an XML file mapping variable-font axes and sources.
- **UFO**: Unified Font Object, a directory source format for fonts.

## Code and process

- **Modal**: a `Modal::X` enum variant in `app.rs`, rendered by `modals.rs`.
- **Panel card**: the shadcn card surface that wraps the request or response work area.
- **Accent**: the single orange brand colour, used for primary action and active state.
- **Gate**: a check that must pass before shipping, e.g. fmt, clippy, tests, a screenshot review.
- **UNVERIFIED**: a doc or claim that was not checked against the code or a running system.
