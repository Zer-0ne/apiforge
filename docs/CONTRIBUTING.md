# Contributing to ApiForge

Thanks for helping. ApiForge is a native Rust desktop API client, and the goal is to stay
fast, local-first and honest about what it can do.

## Before you start

- Read [README.md](../README.md) for the feature set and the explicit not-implemented scope.
- Read [docs/ARCHITECTURE.md](ARCHITECTURE.md) to find the module for your change.
- For UI work, read [docs/DESIGN_SYSTEM.md](DESIGN_SYSTEM.md).
- Check open issues and [docs/ROADMAP.md](ROADMAP.md) so two people do not build the same thing.
- Security issues go privately through [SECURITY.md](../SECURITY.md), never a public issue.

## Setup

```bash
git clone https://github.com/Zer-0ne/apiforge
cd apiforge
cargo build
cargo run
```

Linux build dependencies (Debian/Ubuntu): `pkg-config libxkbcommon-dev libx11-dev libxi-dev
libxcursor-dev libxrandr-dev libgl1-mesa-dev`. Rust stable is enough.

## Ground rules

- Keep it local-first. No telemetry, analytics, account system, background network calls or
  vendor cloud.
- Do not claim a feature that is not implemented. If you remove or add scope, update the
  README's honest-scope section in the same commit.
- Persisted JSON stays backward compatible: new fields get `#[serde(default)]`.
- Secrets never go to `store.json`, history, examples, bundles or exports.
- One change per pull request. No drive-by refactors.
- Never touch third-party/vendor license files or attribution.

## Verification loop

Run before every commit:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Optional for UI changes:

```bash
scripts/gui-smoke.sh target/release/apiforge
```

A UI change also needs screenshots at 1400x900, 900x600 and 640x480. A green build is not
a correct render. See [docs/TESTING.md](TESTING.md) for the full QA matrix.

## Pull requests

- Small, focused branch from `main`, e.g. `fix/ntlm-timeout`.
- Commit messages follow Conventional Commits: `feat:`, `fix:`, `docs:`, `test:`, `style:`,
  `refactor:`.
- The body explains the problem, the fix, and the commands you ran with their results.
- CI must pass on all three platforms. A macOS runner that never started is infrastructure,
  not your code. A failing test is yours.
- For UI changes attach before/after screenshots.
- Never force-push someone else's branch. Only amend your own commits.

## Adding a feature

1. Find the right module in the architecture map. New library code goes in `src/lib.rs`
   modules, not the binary only.
2. Write the parsing or model logic as pure functions with unit tests first.
3. Wire it into the UI through a `Modal` variant or the request/response editor.
4. Add integration coverage if it touches the network.
5. Update README, CHANGELOG and the relevant doc (`DATA_MODEL.md` for new persisted fields,
   `CLI.md` for commands, `DESIGN_SYSTEM.md` for new UI patterns).

## Reporting bugs

Include: version (`apiforge --version`), OS and desktop environment, steps to reproduce,
expected vs actual, and the error text or a screenshot. For crashes, the terminal output
around the panic. Check [docs/TROUBLESHOOTING.md](TROUBLESHOOTING.md) first.

## Code of conduct

By participating you agree to the [Code of Conduct](../CODE_OF_CONDUCT.md).

## Licence

Contributions are accepted under the MIT licence, same as the project.
