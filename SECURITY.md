# Security Policy

## Supported versions
The latest released version receives security fixes.

## Reporting a vulnerability
Please do **not** open a public issue for security problems. Report privately to the maintainer
at **sahilkhan8294799@gmail.com** with:
- affected version / commit, OS and desktop session
- a description and reproduction steps or proof-of-concept (redact real secrets)

You should receive a reply within a few days. Please allow time for a fix and coordinated
disclosure before publishing details.

## Notes on local data
- Workspaces, environments, history and the local Nostr identity are stored as plain JSON files
  under the ApiForge data directory (`~/.apiforge/` by default; override with `APIFORGE_HOME`).
  They are not encrypted at rest — protect your OS user account accordingly.
- Publishing a workspace bundle to a **public Nostr relay** makes the bundle readable by anyone.
  Do not publish workspaces containing credentials or private data.
- ApiForge sends no telemetry. Network requests only go to endpoints you explicitly use (and to
  relays you choose when publishing/fetching Nostr bundles).
