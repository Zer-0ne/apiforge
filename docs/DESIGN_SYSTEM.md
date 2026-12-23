# ApiForge design system

How the interface is built, so a new screen looks like the rest instead of like a
different app. Code lives in `src/theme.rs`, `src/widgets.rs` and the component layer
`shadcn-egui` (MIT, egui 0.38).

## Principles

1. One accent, one meaning. Orange marks the primary action and the active state.
   Everything else is neutral ink on layered surfaces.
2. Depth by surface, not by outline. Background, card and input are three distinct
   values. Borders are hairlines, not boxes on every element.
3. Data is monospace. URLs, keys, values, headers and response bodies use JetBrains Mono.
   Interface text uses Inter.
4. Local-first copy. No "cloud", "sync required" or vendor names in the UI.

## Colour tokens

Semantic functions in `theme.rs` (`crate::theme::text()`, `accent()`, ...), backed by a
runtime `Palette`. Presets: `ember` (default), `midnight`, `forest`, `rose`, `light`.
Users can override accent and background hex, font scale and density in Settings.

| Token | Role | ember (dark) | light |
|---|---|---|---|
| `bg` | App canvas | `#0A0C10` | `#F7F8FA` |
| `bg_topbar` | Chrome above content | `#080A0D` | `#E9EDF2` |
| `bg_sidebar` | Sidebar rail | `#0E1116` | `#EEF1F5` |
| `bg_card` | Panels, cards, menus | `#12161C` | `#FFFFFF` |
| `bg_input` | Inputs, wells | `#0B0E13` | `#FFFFFF` |
| `bg_hover` | Hover and selected rows | `#191F28` | `#E2E8F0` |
| `border` | Hairlines | `#1B212A` | `#D3DAE3` |
| `border_strong` | Focused or raised edges | `#282F39` | `#B5C0CE` |
| `text` | Primary ink | `#ECF0F5` | `#1B222C` |
| `text_dim` | Secondary ink | `#9BA6B4` | `#4A5563` |
| `text_faint` | Captions, hints | `#7B8694` | `#6B7785` |
| `accent` | Primary action, active | `#FF7A18` | `#E0630A` |
| `ok` | Success | `#3DD68C` | `#1A9B57` |
| `warn` | Caution | `#F5A524` | `#B87A12` |
| `err` | Failure, destructive | `#F0596B` | `#D03648` |
| `info` | Links, GET | `#58A6FF` | `#2C70D9` |
| `purple` | PATCH | `#A78BFA` | `#7C5FE0` |
| `cyan` | OPTIONS, 3xx | `#38BDF8` | `#0E94C4` |

Method colours come from `theme::method_color`: GET info, POST ok, PUT warn, PATCH
purple, DELETE err, HEAD dim, OPTIONS cyan. Status colours: 2xx ok, 3xx cyan, 4xx warn,
5xx err.

Contrast: primary text is near-white on near-black (above 12:1). `text_dim` is for
secondary labels, never for body copy. On the orange accent, use dark ink
(`#160F09`), not white, because white on `#FF7A18` is about 2.8:1 and fails WCAG AA.

## Typography

Inter (Regular, Medium, SemiBold, Bold) for UI. JetBrains Mono for data.
Base scale in `apply_prefs`, multiplied by the user's font scale (0.75 to 1.6):

| Role | Size | Weight |
|---|---|---|
| Body | 14.0 | Regular |
| Button | 13.5 | Medium |
| Small | 11.5 | Medium |
| Heading | 20.0 | SemiBold |
| Monospace | 12.5 | Regular |

Rules: sentence case for section labels, uppercase only in short table headers
(`KEY`, `VALUE`) and never tracked-out at every level. Numbers in tables use the
monospace family.

## Spacing and shape

- Spacing scale: 2, 4, 6, 8, 10, 12, 16, 20, 24, 32. `item_spacing` is 8x6 by default,
  6x4 in compact density.
- Radii: controls 8 to 10, cards 12, menus and dialogs 10 to 12, chips 6 to 7,
  method badges 5.
- Control height: 30 px default, 25 px compact.
- Layout: topbar 54, tab strip 38, status bar 20, sidebar 280 (236 under 980 px width),
  request/response split 62% by default and draggable.

## Responsive behaviour

| Width | Behavior |
|---|---|
| >= 1120 | Full topbar, sidebar open, all labels |
| 1000 to 1120 | Compact topbar, shorter selectors |
| 780 to 1000 | Sidebar auto-collapses (unless pinned open), search pill shortens |
| 720 to 780 | Import folds into the Tools menu, request actions shorten |
| < 720 | Smallest layout, tab counts hidden, request Save/SSE in an overflow menu |

Windows are usable down to 640x480. The user can reopen the sidebar by hand, which
disables auto-collapse for the session.

## Components

Built on `shadcn-egui` where it fits (`theme::apply_shadcn` maps the palette, fonts and
radius):

- `Button`: primary (`brand_button`), outline (`secondary_button`), ghost
  (`ghost_button`). Every button is enabled or disabled explicitly.
- `Input`: single-line and password (`text_input`, `text_input_password`), monospace
  variant for URLs and keys.
- `Tabs`: request tabs, response tabs, sidebar sections (`segmented`).
- `Card`: request and response workspace surfaces (`panel_card` in `app.rs`).
- `Kbd`: shortcut hints.
- Local widgets: checkbox (the crate's checkbox rendered poorly on dark), key/value
  table, method badge, status pill, chips, toggle chips, modal window and the auth
  editor.

Every interactive element has hover, active, focus and disabled states. Empty states
say what will appear and how to start (`No response yet. Click Send or press Ctrl+Enter`).

## Accessibility

- Keyboard: shortcuts are rebindable in Settings, Esc closes modals, Enter activates
  the focused action in palettes.
- Focus is visible through the accent underline or ring.
- Status is never colour-only: pills carry text (`200 OK`), methods carry their name.
- Minimum target 24 px; most controls are 28 to 34 px tall.
- Light theme is a first-class mapping, not an inverted filter.

## Adding a screen

1. Use `panel_card` for a work surface, `tab_button`/`Tabs` for navigation, and the
   shared helpers in `widgets.rs` instead of raw egui widgets.
2. Take widths from `ui.available_width()`, heights from `content_rect()`, never hardcode
   1400x900.
3. Test at 1400x900, 900x600 and 640x480 before committing.
4. Verify with a screenshot (`docs/MEDIA.md` explains the capture flow).
