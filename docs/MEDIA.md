# Media kit

Assets for the README, the GitHub social preview and release notes. Screenshots are
real captures of the running app (Xvfb, 1400x900 unless noted), taken 2026-12-22 from
commit `e00aeed` on branch `fix/gui-qa-clickthrough`.

## Screenshots

All files are in [`docs/screenshots/`](screenshots/).

| File | Shows |
|---|---|
| `01-request-workspace.png` | Three-pane workspace: collections sidebar, request editor, response pane |
| `02-response-viewer.png` | Successful GET with pretty JSON, status, timing and size |
| `03-command-palette.png` | Command palette (`Ctrl+K`) |
| `04-global-search.png` | Global search across requests, collections, environments, history |
| `05-tools-menu.png` | Tools menu with testing tools and protocol clients |
| `06-vars-sidebar.png` | Vars tab: environment, collection and global variables |
| `07-settings.png` | Settings dialog, General tab |
| `07b-settings-storage.png` | Settings, data and storage section |
| `08-compact-640x480.png` | Small-window responsive layout at 640x480 |
| `09-light-theme.png` | Light theme preset |

Use PNG for GitHub README and social preview. Crop to the window, never include the
user's desktop or private data. The captures here use an isolated demo profile.

## Social preview

GitHub social preview is 1280x640 (2:1). Recommended: `01-request-workspace.png`
cropped to the request/response area, with the ApiForge wordmark on a `#0A0C10`
background and the orange accent `#FF7A18`.

## Demo video

Not recorded yet. When recording:

1. Start from a fresh profile (`APIFORGE_HOME` in a temp dir) so no private collections show.
2. Script: open collection, send a GET, show JSON, switch to Headers, save an example,
   open command palette, run a flow, open Settings appearance.
3. 45 to 90 seconds, 1080p or higher, no audio or a quiet background track.
4. Keep the cursor visible and move slowly. Do not cut mid-action.
5. Upload to YouTube unlisted or as a GitHub release asset, then link it from the README.

## Logo and icon

The app icon is drawn procedurally in `src/main.rs` (`app_icon`): an ember rounded tile
with the lightning bolt. There is no static PNG in `assets/` yet, so export one before
publishing to stores that need it. Brand name: **ApiForge**, one word, capital A and F.
Tagline: "A fast, native API client. Free, local-first, no account."
