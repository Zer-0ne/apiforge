# ApiForge UI/UX audit and polish

Scope: native egui desktop app. One screen was inspected because the app uses a single workspace shell (topbar, tab strip, sidebar, request editor, response pane). Evidence is from rendered screenshots taken under Xvfb (1400x900, software GL), not from DOM inspection.

## Baseline issues (see screenshots/01-before.png)
- Topbar overflow: 20+ text buttons collided (`Searcookies`, `Flowmport`, `load Runner`), making navigation unreadable at 1400 px.
- Primary Send button used white text on the orange accent, below AA contrast.
- Response empty state was left-biased in its pane and gave a generic instruction that did not match the filled request state.
- Request Params tab carried a redundant read-only REQUEST URL card that duplicated the URL bar.
- Several helper strings used long em dash clauses and internal detail (for example "k6-style", "Boa") in the interface.

## Changes made
- Topbar split into Postman-like IA: brand, workspace selector, environment selector, search pill, and three equal secondary buttons (Import, Tools, Settings). Testing tools and protocols moved into the Tools menu grouped as TESTING and PROTOCOLS.
- Send button now uses dark ink on the accent fill (about 7:1 contrast).
- SSE and Save use the same secondary button style; toolbar hints read from the user's custom shortcuts.
- Removed the REQUEST URL preview card from Params.
- Empty response pane is centered and its text now says "Click Send or press <shortcut> to send this request." using the configured shortcut.
- Sidebar filter placeholder renamed to "Filter collections" to separate it from global search.
- Copy pass across app.rs, modals.rs, sidebar.rs, request.rs, response.rs, widgets.rs: removed em dash clauses, tool-name jargon and overlong explanations in visible strings.

## Result (see screenshots/02-after.png)
- Topbar has no overlap or clipping at 1400x900.
- Topbar buttons, request row buttons, and response empty state verified in the after screenshot.
- Not visually inspected in this pass: every modal under every theme preset; those remain covered by compile/unit tests only.
