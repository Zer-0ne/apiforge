# Documentation index

Start here, then read only what your task needs. Every page links the code it describes.

| Document | Read it when | Owns |
|---|---|---|
| [../README.md](../README.md) | First look at the project | Feature list, install, honest scope |
| [QUICKSTART.md](QUICKSTART.md) | You want to use the app | First request, variables, tools tour |
| [ARCHITECTURE.md](ARCHITECTURE.md) | You are changing code | Module map, request lifecycle, UI conventions |
| [DESIGN_SYSTEM.md](DESIGN_SYSTEM.md) | You are changing UI | Tokens, typography, spacing, components, responsive rules |
| [DATA_MODEL.md](DATA_MODEL.md) | You touch persistence | Store schema, settings, vault format, file layout |
| [CLI.md](CLI.md) | You script or automate | Commands, flags, exit codes, environment |
| [SECURITY_MODEL.md](SECURITY_MODEL.md) | You handle secrets or review | Threat model, trust boundaries, crypto, limits |
| [TESTING.md](TESTING.md) | Before a commit or release | Test layers, live suites, GUI QA, gaps |
| [PERFORMANCE.md](PERFORMANCE.md) | You wonder how fast it is | Measured numbers, reproduce commands, binary size |
| [BENCHMARKS.md](BENCHMARKS.md) | You need methodology | Raw benchmark tables and the Newman comparison |
| [TROUBLESHOOTING.md](TROUBLESHOOTING.md) | Something fails | Symptom, cause, action |
| [COMPARISON.md](COMPARISON.md) | You compare with other clients | Competitor table and positioning |
| [MEDIA.md](MEDIA.md) | You publish or record | Screenshots, social preview, demo video plan |
| [ROADMAP.md](ROADMAP.md) | You plan work | Planned items, non-goals, decision log |
| [GLOSSARY.md](GLOSSARY.md) | A term is unclear | Product and code vocabulary |
| [CONTRIBUTING.md](CONTRIBUTING.md) | You send a change | Ground rules, verification, PR process |
| [ui-ux-redesign/](ui-ux-redesign/) | You want the design history | Audit and regression evidence |

## Reading paths

**New developer:** README, QUICKSTART, ARCHITECTURE, TESTING, CONTRIBUTING.

**Agent working in this repo:** ARCHITECTURE, DESIGN_SYSTEM, DATA_MODEL, TESTING, then the
skill-specific doc (CLI for automation, SECURITY_MODEL for auth).

**Release or on-call:** TESTING, PERFORMANCE, TROUBLESHOOTING, SECURITY_MODEL.

**Marketing or docs:** COMPARISON, MEDIA, ROADMAP, README.

## Maintenance rule

Each page owns its facts. If behaviour changes, edit the owning page in the same commit.
Do not restate another page's content; link it instead.
