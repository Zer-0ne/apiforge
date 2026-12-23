# Getting started

Five minutes from download to your first response.

## 1. Install

Pick one:

- Prebuilt: download the archive for your OS from the
  [releases page](https://github.com/Zer-0ne/apiforge/releases) (Linux `.tar.gz`, macOS
  `.tar.gz`, Windows `.zip`), unpack and run `apiforge`.
- From source (Rust stable):

  ```bash
  git clone https://github.com/Zer-0ne/apiforge
  cd apiforge
  cargo build --release
  ./target/release/apiforge
  ```

- Optional launcher on Linux: `install -m 755 target/release/apiforge ~/.local/bin/apiforge`.

No account, sign-up or key is needed.

## 2. First request

1. The app opens with a seeded "Getting started" collection and a request tab.
2. Type a URL in the bar, for example `https://jsonplaceholder.typicode.com/posts/1`.
3. Press Enter or click Send, or hit `Ctrl+Enter`.
4. The response appears below with status, time and size. Switch Body, Headers and Raw.

The request and response panes are separate cards. Drag the handle between them to
resize.

## 3. Save a request

- Click Save, or `Ctrl+S`, to store it in a collection.
- `+ New` opens another tab. `Ctrl+N` does the same.
- The sidebar tree groups requests in collections and folders. Right-click for rename,
  duplicate, pin and delete.

## 4. Variables

- Open Vars in the sidebar, or the environment dropdown in the top bar.
- Add `base_url = https://jsonplaceholder.typicode.com`.
- Use it in a URL: `{{base_url}}/posts/1`.
- Precedence: local run data, environment, collection, globals.

## 5. Send something more interesting

- Headers tab for a token, Auth tab for Bearer or Basic.
- Body tab for JSON, form data or files.
- Scripts tab for JavaScript with `pm.*`, for example:

  ```js
  pm.test("status is 200", () => pm.expect(pm.response.status).to.equal(200));
  pm.environment.set("post_id", JSON.parse(pm.response.text()).id);
  ```

## 6. Use the rest of the toolbox

The Tools menu in the top bar contains:

- Collection runner: run a whole collection, with iterations and data rows.
- Mock server: serve a collection or OpenAPI document locally.
- Proxy capture: record traffic from other apps.
- Monitors: scheduled runs with uptime stats and alerts.
- Flows: chain requests and pass values between them.
- Load test: many virtual users for a fixed duration.
- Secret vault: encrypted secrets, used as `{{vault:NAME}}`.
- Cookies and Import.
- Protocol clients: WebSocket, GraphQL subscription, gRPC, SOAP/WSDL, MQTT, Socket.IO.

## 7. Command line

```bash
apiforge run "Getting started" --env Local --report json
apiforge collections
apiforge --help
```

Exit codes: 0 ok, 1 failure, 2 usage/config. See [CLI.md](CLI.md).

## 8. Where your data lives

`~/.apiforge/` by default, plain JSON, overridable with `APIFORGE_HOME`. Back it up or
export a workspace bundle. See [DATA_MODEL.md](DATA_MODEL.md).

## Next

- [DESIGN_SYSTEM.md](DESIGN_SYSTEM.md) if you want the UI to look consistent.
- [ARCHITECTURE.md](ARCHITECTURE.md) if you want to build on it.
- [ROADMAP.md](ROADMAP.md) for what is planned.
