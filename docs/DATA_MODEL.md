# ApiForge data model and storage

Everything ApiForge knows is a plain JSON file under the data directory. There is no
database and no server. Source: `src/model.rs`, `src/ws_workspaces.rs`, `src/vault.rs`,
`src/plugins.rs`.

## Data directory

Default `~/.apiforge/`, overridden by `APIFORGE_HOME`.

| Path | Contents | Mode |
|---|---|---|
| `store.json` | Default workspace: collections, environments, history, cookies, monitors, settings, goldens, flows | 0644 |
| `workspaces.json` | Workspace index (id, name, config path) | 0644 |
| `workspaces/<id>.json` | One workspace per file, same shape as `store.json` | 0644 |
| `vault.json` | Encrypted secrets (only when a vault exists) | 0600 |
| `nostr_identity.json` | secp256k1 signing secret and x-only public key | 0600 |
| `plugins/*.js` | User plugin scripts | 0644 |
| `downloads/response-*.bin` | Response bodies streamed to disk | 0644 |

Files are not encrypted at rest except the vault and they rely on the OS account
permissions. Back up the folder or export a workspace bundle.

## Store

`Store` (`STORE_VERSION = 3`) is the persisted workspace:

```text
Store
├─ version: u32                  schema version; v1 files migrate on load
├─ collections: [Collection]     folder tree of saved requests
├─ environments: [Environment]   named variable sets
├─ globals: [Kv]                 global variables
├─ active_env: Option<String>    selected environment name
├─ history: [HistoryItem]        capped by history_limit and keep_history_days
├─ cookies: [Cookie]             jar sent based on domain, path, secure, expiry
├─ monitors: [Monitor]           scheduled runs, alerts, interval
├─ settings: Settings           all user preferences
├─ goldens: {key: GoldenResponse} contract snapshots per request id or tab
├─ vault: {name: value}          in memory only, serde-skipped
└─ flows: [Flow]                 multi-step request chains
```

Versioning rule: every new field needs `#[serde(default)]` (or a migration). Old files
must load, and `load_or_seed` migrates v1 collections into the v3 tree.

## Collection tree

```text
Collection
├─ id, name, description
├─ openapi_spec: Option<String>   pasted OpenAPI/Swagger document
├─ auth, headers, scripts         collection defaults inherited by requests
└─ items: [Node]
    ├─ Node::Request(SavedRequest)
    │   ├─ id
    │   ├─ spec: RequestSpec      flattened: name, method, url, params,
    │   │                         path_vars, headers, body, auth, scripts, description
    │   ├─ examples: [Example]    saved request/response pairs
    │   └─ pinned: bool          sorts first in the tree
    └─ Node::Folder(Folder)
        ├─ id, name, description
        ├─ auth, headers, scripts folder-level defaults
        └─ items: [Node]          recursive
```

`RequestSpec` fields are flattened into the saved request JSON, so existing exports
keep working. Inheritance order for auth and scripts is request, folder chain,
collection, then global.

## Environment

```text
Environment { id, name, vars: [Kv] }
Kv { enabled, key, value }
```

`VarBag` resolves `{{name}}` with precedence: local run data, environment, collection,
globals, then built-ins `{{$timestamp}}`, `{{$randomInt}}`, `{{$guid}}`,
`{{$isoTimestamp}}`. Vault values resolve as `{{vault:NAME}}` only while unlocked.

## History

```text
HistoryItem { id, method, url, status: Option<u16>, duration_ms, size, at, ... }
```

Newest first, truncated to `settings.history_limit` (0 keeps everything) and to
`keep_history_days` when set. History can be cleared from Settings.

## Settings

All fields have serde defaults, so a missing block is a fresh default:

| Field | Default | Meaning |
|---|---|---|
| `timeout_secs` | 30 | Request timeout |
| `follow_redirects` | true | Follow up to 10 redirects |
| `insecure_tls` | false | Accept invalid certificates |
| `history_limit` | 100 | Max history entries (0 = unlimited) |
| `keep_history_days` | 0 | Drop history older than N days (0 = off) |
| `proxy` | empty | HTTP proxy URL |
| `max_display_bytes` | 2,000,000 | Body rendering cap |
| `stream_threshold_bytes` | 10 MiB | Spill response body to disk above this |
| `http3` | false | Use HTTP/3 for https URLs |
| `http2_prior_knowledge` | false | Force HTTP/2 |
| `vault_auto_lock_secs` | 0 | Lock the vault after inactivity |
| `client_cert_path`, `client_key_path`, `ca_cert_path` | empty | mTLS and extra roots |
| `retry_count`, `retry_delay_ms` | 0, 500 | Retry 502/503/504 and transport errors |
| `plugins` | empty | Enabled plugin names |
| `theme` | ember, 1.0 scale | Preset, accent, background, font scale, compact |
| `shortcuts` | ctrl+enter etc. | 10 rebindable actions |
| `show_url_tooltip` | true | Hover the URL bar to see the resolved URL |

## Vault

`vault.json` is the only encrypted file:

```json
{ "version": 1, "iterations": 60000, "salt": "<base64>", "nonce": "...", "ciphertext": "...", "mac": "..." }
```

Key derivation is PBKDF2-HMAC-SHA256 with 60,000 iterations and a 16-byte salt, then
ChaCha20 for confidentiality and HMAC-SHA256 for authenticity (encrypt-then-MAC,
constant-time compare). The passphrase is never stored. Unlocked values exist only in
memory and are never serialised to `store.json`, history, examples, bundles or exports.
`APIFORGE_VAULT_PASSPHRASE` unlocks it for CLI runs.

## Git-friendly directory format

`src/gitstore.rs` exports a workspace as readable files instead of one JSON blob:

```text
workspace.json
collections/<slug>/collection.json
collections/<slug>/requests/<slug>.json
environments/<slug>.json
flows.json
goldens.json
```

The export is lossless for supported fields and import reconstructs the same tree. Use it
when you want a workspace in version control with useful diffs.

## Plugins

`<data dir>/plugins/*.js`, each starting with comment headers:

```js
// @name: Header stamp
// @stage: request
// @description: Adds a client header
```

Enabled plugins run in the pre-request (stage request) or post-response (stage response)
pipeline with the same `pm.*` API as scripts.
