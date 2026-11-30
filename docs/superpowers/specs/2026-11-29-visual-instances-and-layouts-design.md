# Visual instances and layout presets

Status: approach A (instances) and one row per mode picked by the user,
2026-11-29. Calls marked
*(my call)* are the designer's, open to correction.

## Intent

Today the app has one fixed face: six visuals, each at most once, in one
row. The user wants it to stop looking the same for everyone: many
ready-made layouts, sorted by purpose (some for looking good, some for
checking something technical, e.g. "see the spectrogram full width",
"check the stereo image"), a dice button for a random one, and the
freedom to arrange and save their own. Since one visual type has several
modes (the stereometer's Lissajous diamond and dot cloud, the spectrum's
mid and side…), a layout must be able to show the **same type more than
once**, each copy set differently. The user sees this as both an aesthetic
and a technical need, and as the fork's way to stand apart.

**Refined with the user, 2026-11-30.** Copies are for showing *several
aspects of one thing*, not for decoration: the stereometer as a Lissajous
diamond next to its band dot cloud, a mid spectrum next to a side
spectrum, left and right on separate scopes, momentary, short-term and
true-peak loudness together, a fast spectrum next to a peak-hold one. The
natural gesture is "duplicate, then change what makes the copy
different". Layouts are **working tools for a technical need** (focus on
true peak, on the stereo image, on mid/side, on the spectrum, on
transients…), many of them, each one sensible; one visual alone across the
whole row is a layout too. Decorative repeats ("eight goniometers") are
the user's own business, never part of the catalogue; a small *Listening*
category may hold a few sober layouts for music in the background.

## Goals

- Any number of visuals in the row, of any types, a type possibly
  repeated, each copy with its own settings, width and place.
- A catalogue of ready-made layouts (about thirty), sorted into
  categories by purpose, each meant for the bar, the window, or both.
- Apply a layout in one click from the settings and from the right-click
  menu; a dice button picks one at random; the layout just replaced can
  be brought back.
- Save the current arrangement as a layout of one's own; rename and delete
  one's own layouts.
- Existing settings convert without losing anything.

## Non-goals (for now)

- A second row or a grid: the row stays one row (bar and window alike).
- Per-copy colours: copies of a type share that type's palette from the
  theme.
- Sharing one analysis between copies with identical analysis settings
  (a later optimisation; the design must not prevent it).
- Random *compositions*: the dice picks among existing layouts.
- Linux: the code stays buildable where practical for upstream merges, but
  is not tested.

## Anti-goals

- Losing or scrambling the user's current settings on upgrade.
- A CPU blow-up: copies each run their own analysis, so their number is
  capped and the cost is visible.
- Touching the meters' DSP and drawing: OpenMeters' visuals stay as they
  are; only how many and how they are arranged changes.

## Approaches

- **A. Instances (picked).** Each visual shown is an instance with an id,
  a type, its own settings, width, place and pop-out state. A layout is a
  list of instances. Most work (the visual type is the key in ~140 places
  across 18 files), widest result, and further from upstream.
- B. Types stay unique; layouts choose which, in what order, how wide,
  and set their modes. Quick and light, but no "two stereometers side by
  side", so far fewer genuinely different layouts. Rejected: the user
  wants copies, for looks and for checks.
- C. B now, A later. Rejected: the user does not want to wait for copies;
  building the layout format twice is waste.

## Design

### 1. The instance engine

- `VisualManager` holds a list of instances instead of one entry per
  type. An instance: a stable id, its `VisualKind`, its processor and
  state, `enabled`, `width_basis`, `min_width`.
- Settings store `visuals.instances`: an ordered list of
  `{ id, kind, enabled, width, config, popout }`, plus the next free id.
  The list's order is the row's order. The current per-type maps
  (`modules`, `order`, `width_basis`, `popouts`) are read once and
  converted: each type becomes one instance with the same id-free
  content, in the saved order, keeping enabled, width, config and pop-out
  size. *(my call: keep reading the old keys forever, write only the new
  ones.)*
- **Two rows, one per mode** (the user's choice): the bar and the window
  each have their own list of instances, remembered apart. Switching
  between bar and window shows that mode's row. The conversion copies the
  old row into both. Last known settings per type are shared by the two
  rows *(my call)*; pop-outs belong to the row they came from *(my call)*.
- `enabled` stays: a hidden instance keeps its settings (that is how old
  disabled visuals convert). "Remove" deletes an instance.
- A cap of **8 shown instances** in the row *(my call)*: hidden ones cost
  nothing and do not count, but the list holds at most 16 in all. Adding
  or showing past the cap is refused with a note; a file or layout
  showing more reads the extra ones as hidden, with a warning in the log. Settings → General
  shows how many are on.
- The row always keeps **at least one instance** *(my call)*: removing the
  last one is refused with a note, so the right-click menu always has a
  visual to open on.
- **Last known settings per type** *(my call)*: when an instance is removed
  or replaced by a layout, its type's settings are remembered on disk
  (`visuals.last_settings`, one per type). They are the base a later
  instance of that type starts from, so no tuning is lost.
- Everything keyed by type today becomes keyed by instance id where it
  is about a visual on screen: the settings window's visual pages, the
  right-click menu, drag to reorder, resize, pop-out windows, "reset
  layout". Theme palettes stay keyed by type.
- Processing: each instance ingests the audio on its own (as each type
  does today). Disabled instances hold no audio (as today).

### 2. Instances in the interface

- Right-click menu on a visual (acts on that instance): its settings,
  **Duplicate** (a copy just right of it, same settings, whose settings page
  opens at once on what tells copies apart: the stereometer's mode, the
  spectrum's source, the speed…), **Remove**, **Add a visual…** (a type
  list), plus today's entries.
- Adding a visual can also be done by dragging a type from the list onto
  the row, where it should go *(user's idea, 2026-11-30)*.
- The settings edit the row of the mode in use; a Bar / Window switch
  above the visuals list edits the other one *(my call)*.
- Settings sidebar: the instances in row order, named by type, numbered
  when a type repeats ("Stereometer", "Stereometer 2"); each opens its
  own page. An "Add a visual" button under the list.
- Pop-outs, drag to reorder and resize work per instance.

#### Layout mode (decided with the user, 2026-11-30)

Moving and resizing blocks is where apps feel buggy; the user wants it
comfortable and never accidental.

- **Locked by default.** Outside layout mode the row cannot be moved or
  resized at all (today's always-active dividers go), so a click on a
  visual is only ever the visual's own (spectrogram crosshair, loudness
  double click…).
- **Layout mode** is toggled with **Ctrl+L** *(my call: Alt is taken by
  Alt + drag for borderless windows)* or "Edit layout" in the right-click
  menu; **Done**, Escape or Ctrl+L again leave it. It works the same in the
  bar and the window.
- In layout mode each block shows a title strip: a grip, its name
  ("Spectrum 2"), and Duplicate, Settings and Remove buttons. In a very low
  bar the strip shrinks to a row of icons laid over the block, so it fits
  down to the 24 px minimum bar height.
- **Moving**: press the grip and drag; a translucent copy follows the
  pointer and a bright insertion bar shows exactly where the block will
  land. Nothing moves until the drop, and settings are written once, at the
  drop. Escape, or the pointer leaving the window, cancels and puts
  everything back.
- **Adding**: an "+ Add" button opens the visual types; drag one to its
  place (same insertion bar), or click to add it at the end. Duplicate puts
  the copy right of the original and opens its settings at what tells
  copies apart.
- **Resizing**: dividers are drawn with a handle; while dragging, the
  shares show as percentages and the divider snaps to clean splits (half,
  third, quarter, equal widths), with **Shift** held to drag freely
  *(my call)*. A double click on a divider makes its two neighbours equal.
  Escape cancels the drag.
- **Ctrl+Z** undoes the last layout change made in layout mode *(my call:
  a short undo history of the row, in memory)*.

#### How blocks share the width (decided with the user, 2026-11-30)

The convention of pro metering apps: the row always fills 100 % of its
width, and each visual decides how it uses its space.

- Stretchy visuals (spectrogram, spectrum, waveform, oscilloscope) use all
  the width they get.
- Visuals with a shape of their own have a **largest useful width**: the
  stereometer about 1.5 × its height, so the diamond and its correlation
  meter stay together; loudness a fixed width that depends on how many
  bars it shows *(exact values: builder's call, from the drawing code)*.
- Width a visual cannot use goes to its stretchy neighbours. When no
  neighbour can take it (a stereometer alone), the block still fills the
  row but its visual is drawn at its useful width, centred, with the
  background extending around it.
- Resizing stops at a visual's largest useful width, like a column with a
  maximum width.
- The same rules apply to the bar and the window; widths are shares, not
  pixels, so each row adapts to its space.
- "Empty" spacer blocks were considered and set aside: the rules above
  cover centring a lone visual without them.

### 3. Layout presets

- A layout: name, category, `fits` (bar, window or both), and a list of
  `{ kind, width, enabled, settings }` where `settings` overrides only the
  fields it names *(my call)*. The rest comes, in this order, from the
  first shown instance of that type in the current row, else the first
  hidden one, else the type's last known settings, else its defaults; so
  the user's tuning survives.
- **A layout the user saves** holds every field of every instance's
  settings, shown and hidden, with widths and order *(my call)*, so
  applying it reproduces the row exactly whatever the current row is.
  Pop-out windows are not part of a layout: applying one docks everything.
- Built-in layouts ship inside the program, read-only. The user's own
  live as JSON files in `%APPDATA%\Sightline Meters\layouts`, reloaded
  live like themes, shareable as files.
- A **Layouts** page in the settings: categories, each layout shown with
  its name, a small schematic of its row (blocks sized by width, labelled
  by type), and a bar/window mark; layouts fitting the current mode come
  first. Buttons: Apply, Dice, Save current as…, Rename and Delete (own
  layouts only), Restore previous.
- Right-click menu: a **Layouts** submenu with the categories, **Random
  layout** (dice) and **Restore previous layout**.
- A layout applies to the row of the mode in use; the dice picks among
  layouts that fit that mode.
- Applying replaces the row's instances; the replaced row is kept as
  "previous layout" for one undo *(my call: one level, not saved to
  disk; the last known settings per type make up for a restart)*.
- **Reset layout** becomes "apply the default layout" (the six visuals
  once each, default order and widths) *(my call)*: copies go, but it can
  be undone with Restore previous like any layout.
- Catalogue: about thirty layouts sorted by technical need, in categories
  such as *Levels and loudness* (true-peak focus, mastering LUFS, full
  loudness), *Stereo* (imaging, mid/side, phase and correlation),
  *Frequencies* (spectrum or spectrogram full width, left/right),
  *Dynamics and transients* (waveform full width, stable scope),
  *Overviews* (full, mix, mastering) and a small *Listening* category,
  each with bar and window variants where they differ. Copies appear only
  where they add information. Before drawing it up, the designer lists
  every mode, source, speed and weighting each visual offers, so every
  layout is technically right; the user sees screenshots before release.

## Delivery

Three stages, each released and tested on its own:

1. Instance engine and conversion; the app looks and behaves as today.
2. Instances in the interface: duplicate, remove, add, per-instance pages.
3. Layouts: format, Layouts page, menu entries, dice, own layouts,
   catalogue.

## Testing

- Conversion: old settings files (from windows.6, with hidden visuals,
  custom order, widths and pop-outs) load into the same row; a copy of the
  user's real settings is checked before release.
- Two instances of one type keep independent settings and processing.
- The cap, removing the last instance, ids staying unique after deletes.
- Applying a layout keeps the user's tuning outside the fields it sets;
  restore previous brings the row back exactly.
- CPU measured with a heavy layout (eight instances) at 60 FPS.

## Left to the builder

The id type, the exact settings shape and file layout, how panes are
keyed in the row widget, the schematic's drawing, and the catalogue's
contents within the categories above.
