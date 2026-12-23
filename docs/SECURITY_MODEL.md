# ApiForge security model

What ApiForge protects, what it does not, and how. Source of truth for behaviour:
`src/vault.rs`, `src/http.rs`, `src/nostr.rs`, `src/proxy.rs`. Related: [DATA_MODEL.md](DATA_MODEL.md).

Supported versions: only the latest release. Report vulnerabilities privately, see
[SECURITY.md](../SECURITY.md).

## Threat model

| Threat | In scope | Mitigation |
|---|---|---|
| Network eavesdropper on requests | Yes | TLS verification on by default (rustls, webpki roots) |
| Malicious or self-signed server | Yes | Certificate verification; `insecure_tls` is explicit, off by default |
| Stolen laptop disk | Partly | Vault is encrypted (0600). Store, history and cookies are plain JSON |
| Someone with your OS account | No | OS account is the boundary. Files are 0644 except secrets |
| Malicious collection/workspace bundle | Yes | Bundle schema validation; scripts only run when you send or run |
| Malicious plugin JS | Partly | Plugins run in the app's JS engine with the `pm.*` API. Install only code you trust |
| Response body leaking secrets into exports | Partly | Bundle export redacts vault literals; arbitrary copied text is not redacted |
| Supply chain in dependencies | Partly | `Cargo.lock` committed, CI builds locked, MIT/other licences per crate |

## Trust boundaries

```text
OS user ── app process ── HTTP requests ── remote server
                │
                ├─ store.json / history / cookies (plain JSON)
                ├─ vault.json (encrypted, key only in memory)
                ├─ nostr_identity.json (0600)
                └─ plugins/*.js (runs with pm.* API)
```

- Anything that reads your data directory can read your collections and cookies.
- Anything that can run as your user can read the vault while it is unlocked.
- Remote servers see the requests you send, including headers and cookies.
- Public Nostr relays see anything you publish unencrypted. Use NIP-44 encryption for
  private bundles.

## Transport security

- Default client is reqwest with `rustls-tls`, certificate verification on. Custom CA
  bundle, mTLS client cert/key, proxy and HTTP/3 (QUIC) are configurable.
- `insecure_tls` disables verification and is off by default. The UI makes it an
  explicit setting, never automatic.
- Redirects are limited to 10. Proxy CONNECT tunnels are raw relays and are not
  inspected, by design.

## Secrets

- The encrypted vault holds long-lived secrets. PBKDF2-HMAC-SHA256 (60,000 iterations,
  16-byte salt) derives a key, ChaCha20 encrypts, HMAC-SHA256 authenticates
  (encrypt-then-MAC, constant-time compare). File mode 0600.
- Unlocked values live in memory only, resolve as `{{vault:NAME}}`, and are
  serde-skipped from `store.json`.
- Workspace bundle export replaces literal vault values with `{{vault:NAME}}`.
- The Nostr identity secret is stored 0600 and never exported in bundles.

## Passwords and tokens in transit

Passwords entered into the vault passphrase field are masked. Auth credentials (Bearer
tokens, API keys, Basic credentials) are stored in `store.json` as part of the collection
unless you use `{{vault:NAME}}` or environment variables. That is a deliberate
local-first tradeoff: the file is yours, on your disk. Use the vault or environment
variables for anything you would not paste into a text file.

## Scripts and plugins

- Scripts run in Boa, a JavaScript engine written in Rust, with a `pm.*` API. They can
  read the request and response and mutate variables, not the filesystem.
- Plugins are JS files in the plugins folder. Enabling one is an explicit action in
  Settings. Treat a plugin like any code you run.
- `pm.sendRequest` can make network calls the collection author wrote. Review imported
  collections before running them.

## Sharing

- Workspace bundles are plain JSON or a `apiforge://share/workspace/<base64>` link.
  Treat a bundle as potentially containing credentials.
- Nostr publish signs a kind 30078 event with your local identity. Relay visibility is
  public unless you set a recipient and enable NIP-44 encryption. Optional NIP-40
  expiration removes it after a date, but relays may keep copies.
- Never publish a bundle with secrets. The UI warns; the vault is redacted; environment
  values and auth fields are not.

## Local exposure

- No listening server by default. The mock server and proxy listen on `127.0.0.1` only,
  and only while you start them.
- The proxy can capture requests from other local apps while running. Stop it when done.
- Mock server ports are local. Do not bind them to a public interface.

## What ApiForge does not do

- No telemetry, analytics or crash reporting.
- No background network activity. Update checks are not implemented yet; when they are,
  they will be opt-in.
- No account system, so there is no server-side copy of your data to breach.
- No sandbox around plugins beyond the JS engine's API surface. OS-level sandboxing is
  not implemented.

## Pre-release checklist

- [ ] No secrets in the diff, examples, fixtures or screenshots.
- [ ] `cargo test` and `cargo clippy --all-targets -- -D warnings` clean.
- [ ] New network calls are user-triggered, documented and respect `insecure_tls`.
- [ ] New persisted fields are `#[serde(default)]` and never contain vault values.
- [ ] Error messages do not print credentials.
