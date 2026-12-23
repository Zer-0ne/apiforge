# CLI reference

ApiForge runs as a desktop app with no arguments, and as a headless client for scripts
and CI. Source: `src/cli.rs`. Run `apiforge --help` for the same text.

## Commands

```text
apiforge                                      launch the desktop app
apiforge run <collection>[, ...] [OPTIONS]    run a saved collection headlessly
apiforge flow <flow-name-or-file.json> [--env NAME] [--json]
                                              run a multi-step flow
apiforge load <collection> [--vus N] [--duration SECS] [--rate RPS] [--env NAME] [--json]
                                              run a local load test
apiforge collections                          list collections and environments
apiforge --version | --help | help
```

## `run` options

| Option | Meaning |
|---|---|
| `--env <NAME>` | Activate this environment for the run |
| `--iterations <N>` | Repeat the collection N times (default 1) |
| `--data <FILE>` | CSV or JSON array of data rows for the runner |
| `--delay-ms <N>` | Delay between requests |
| `--report <json\|csv\|none>` | Report format printed to stdout (default json) |
| `--output <PATH>` | Write the report to a file instead of stdout |
| `--no-fail` | Always exit 0 even when tests or requests fail |
| `--verbose` | Print per-request progress lines to stderr |

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Everything passed |
| 1 | At least one request failed (error, failing script test, or HTTP status >= 400) |
| 2 | Usage or configuration error (bad flag, unknown collection, unreadable file) |

The load command follows the same idea: a collection that cannot be prepared exits 2,
and a run with failed requests exits 1.

## Environment

| Variable | Effect |
|---|---|
| `APIFORGE_HOME` | Data directory (default `~/.apiforge`) |
| `APIFORGE_VAULT_PASSPHRASE` | Unlock the encrypted vault so `{{vault:NAME}}` resolves |
| `RUST_LOG` | Optional tracing filter for crate logs |

## Examples

```bash
# CI: run one collection with an environment, write a JSON report
apiforge run "Payments API" --env staging --report json --output report.json

# Data-driven run from CSV
apiforge run "Smoke" --data rows.csv --iterations 3 --verbose

# Flow and load commands
apiforge flow login-flow.json --json
apiforge load "Search API" --vus 16 --duration 30 --rate 200 --json

# Never fail the build, useful for exploratory runs
apiforge run "Draft API" --no-fail
```

## Notes

- The CLI reads the same `store.json` as the desktop app, so collections saved in the app
  are available to it, and `APIFORGE_HOME` selects a different workspace.
- Exit code 1 is deliberate: a 4xx/5xx response is a failed request even when the
  transport succeeded. Use `--no-fail` when you only want the report.
- Reports include per-request status, duration, test results and the error text.
