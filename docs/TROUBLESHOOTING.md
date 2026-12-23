# Troubleshooting

Symptom first, then likely cause and what to do. If your case is missing, open an issue
with the exact error text and your OS.

## App and window

**App starts but no window appears (Linux)**
- If `WAYLAND_DISPLAY` is set but the compositor is not available, winit may pick Wayland and never map a window. Run with `env -u WAYLAND_DISPLAY DISPLAY=:0 ./target/release/apiforge`.
- On X11 check `DISPLAY` and `XAUTHORITY` are valid, and that `xwininfo -root -tree` shows a window after launch.
- Missing GL libraries: install `libgl1-mesa-dev` (Debian/Ubuntu) or the equivalent.

**Window appears but is black under Xvfb**
- Software GL is required: `LIBGL_ALWAYS_SOFTWARE=1`.
- Screenshot with ffmpeg x11grab. Some compositors return a black capture even though the app renders, so verify with `scripts/gui-smoke.sh` instead.

**Fonts look wrong or text is missing**
- The binary bundles Inter and JetBrains Mono. If custom fonts fail to load, the app falls back to egui defaults. Check the log for font errors.

**UI runs at 60 Hz on a high-refresh display**
- vsync is disabled in `main.rs` for X11. If a compositor still caps it, check the compositor's own refresh setting. The app is event-driven, so idle repaint cost is low either way.

## Requests

**`Connection failed` or `Request timed out`**
- Check the URL, network and proxy in Settings. A proxy applies to all requests.
- Increase the timeout in Settings, default is 30 s.
- With HTTP/3 enabled, try turning it off. QUIC cannot use an HTTP proxy and some networks block UDP.

**Certificate error for a self-signed server**
- Add the CA PEM in Settings, Vault and security, Custom CA bundle. Do not enable "Allow insecure TLS" on a real production endpoint.

**mTLS fails**
- Both client certificate and key PEM are required. The key must match the certificate.
- Check the server requires the same CA that signed your client cert.

**NTLM auth returns 401**
- NTLM is connection-oriented. Servers that close the connection after the 401 challenge cannot complete it. This is a documented limit, not a bug.

**Redirect loop**
- The client follows at most 10 redirects. Check the Location header chain.

**Header or query sent twice**
- An explicit `Authorization` header overrides the Auth tab. Remove one of them.

## Scripts and tests

**Script error: `pm is not defined`**
- Scripts run in the ApiForge JS engine with the `pm.*` API. Use `pm.test`, `pm.expect`, `pm.response`, `pm.request`, `pm.environment`.

**`pm.crypto` missing**
- Only the documented helpers exist: sha256, md5, hmacSha256, hmacSha1, base64Encode, base64Decode.

**Test passes locally, fails in CI**
- The runner treats HTTP status >= 400 as a failure unless `--no-fail`. Check the response in the report.
- Compare the report JSON from both environments, usually an environment variable or base URL differs.

## Vault

**`{{vault:NAME}}` stays literal**
- The vault is locked. Enter the passphrase in the Secret vault modal, or set `APIFORGE_VAULT_PASSPHRASE` for CLI runs.

**Wrong passphrase**
- There is no recovery. The passphrase is not stored anywhere. Restore a backup of `vault.json` and remember the passphrase.

## Data

**My collections disappeared**
- Check `APIFORGE_HOME` and whether you launched with a different value (a shell alias or desktop file can set it). The default is `~/.apiforge`.
- `store.json` is the default workspace. Other workspaces are in `workspaces/<id>.json` via `workspaces.json`.

**Store fails to load**
- A malformed JSON file falls back to a seed store. Keep a backup copy of the broken file and inspect it with `python3 -m json.tool store.json`.

## CLI

**Exit code 1 when the request "worked"**
- HTTP status >= 400 counts as a failure. Use `--no-fail` if you only want the report.

**Exit code 2**
- Usage or config error: unknown collection, bad flag, unreadable file. The message on stderr names it.

**Collection not found in CLI but visible in the app**
- The CLI uses `APIFORGE_HOME`, default `~/.apiforge`. The app may be using a different workspace or `APIFORGE_HOME`. `apiforge collections` lists what the CLI sees.

## CI

**Windows/macOS job fails on loopback server tests**
- These tests spin up local TCP servers and are sensitive to socket races on hosted runners. Re-run the job and check whether the same assertion fails. A one-off abort (os error 10053/10054) is a runner transport race. A repeat failure is a real bug, so open an issue with the log.

**macOS job fails with "runner was not acquired"**
- GitHub's macOS runner capacity, not your code. Re-run the workflow.

## Still stuck

Include in an issue: ApiForge version (`apiforge --version`), OS and version, the exact error text, whether it happens at 640x480 or full size, and a screenshot if it is visual.
