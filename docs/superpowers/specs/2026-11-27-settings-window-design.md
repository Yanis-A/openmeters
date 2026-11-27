# One settings window

Status: approach A approved by the user, 2026-11-27. Details are my calls.

## Intent

Today the configuration and each visual's settings open in separate,
look-alike windows that differ only by title: newcomers get lost and do
not want to touch anything. One window should hold every setting, find
its way to the right place by itself, and keep the jargon out of the way.

## Approaches

- **A. One window with a sidebar (picked).** Pages: General, Audio, Bar,
  Appearance, then one per visual. Right click on a visual opens its page.
- B. One long page with anchors: simple, but the "ten metre" page.
- C. Keep separate windows, harmonised: least work, still lost.

## Design

- The configuration window grows a sidebar and becomes the only settings
  window (wider: 780 x 640). `ctrl+shift+h` and the menu's Configuration
  entry open it on its last page; a visual's "settings" entry, and right
  click on Linux, open it on that visual's page.
- **General**: frame rate, decorations, always on top, the visuals'
  on/off list, reset layout, quit.
  **Audio**: capture mode, devices, applications.
  **Bar**: bar mode (where bar mode exists).
  **Appearance**: themes, recipe, FL Studio.
- **A visual's page**: its name and an Enabled switch, then its plain
  cards ("Essential"), then an **Advanced** heading over its collapsible
  cards (analysis, details, phase correlation) and Colors, collapsed.
  A disabled visual keeps its page, so it can be switched back on there.
- Tool windows stay neutral black and white, as decided earlier.

## Non-goals

- Renaming or rewording each control (a later pass, with translation).
- Changing what any setting does.

## Steps (one commit each)

1. Sidebar and pages for the configuration's existing cards.
2. Visual pages inside the window; the separate settings window goes.
3. Essential / Advanced grouping on visual pages.
