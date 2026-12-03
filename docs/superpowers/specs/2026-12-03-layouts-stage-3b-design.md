# Layouts, stage 3b: the catalogue and its tools

Status: approach B picked by the user, 2026-12-03; builder check done the same day. Calls marked *(my call)* are the
designer's, open to correction. Builds on stage 3a
(`2026-12-02-layouts-stage-3a-design.md`) and the parent design
(`2026-11-29-visual-instances-and-layouts-design.md`), whose rules still hold unless this
document says otherwise.

## Intent

The user is not a sound engineer. Their own layouts cover their first need (recording
reels through VertiRec, e.g. "Reel EDM"). The catalogue is for the second: the bar over
FL Studio while they mix, masters, composes or hunts a problem, as a **reliable source
that saves opening an EQ or a plugin**: spot a resonating frequency, see which element is
too wide in stereo, find what hisses or which analog device makes noise, watch the
loudness.

What they asked for, in their words turned into rules:

- **Technical focuses**: stereo, loudness, spectrogram, waveform… Each layout answers one
  precise question ("what resonates?", "is my stereo healthy?", "am I at the right
  loudness?").
- **A focus keeps everything on screen**: the focused visuals take most of the width,
  the others stay visible, small. "Use everything at once and look at what you want."
- **A few solo layouts** (one visual across the row) for deep debugging, e.g. a fine
  spectrogram to hunt a whistle.
- **Arrangement variants of the full view**, e.g. "Default mirrored" (the default row in
  reverse order); not a mirror of every layout, only where it makes sense.
- **No fixed count.** Thirty was the parent design's estimate; the number follows the
  use cases (mix, mastering, composition, debugging). A question that does not need its
  own layout does not get one.
- **No abominations.** Some visuals stretch, others do not (in a 100 px bar the
  stereometer is useful up to about 150 px, the loudness meter about 140 px). A stereo
  focus in a bar is several stereo views side by side, not one stretched goniometer.
  Decorative repeats stay out of the catalogue (parent design).

## Approaches

- **A. Everything at once** (tools and catalogue). One delivery, but the code waits on
  the catalogue's review, and a catalogue mistake blocks the tools.
- **B. Tools first, catalogue second** *(picked)*. Part 1 ships the Layouts submenu,
  the dice, "Restore previous", renaming, schematics and the catalogue machinery with a
  few starter layouts. Part 2 draws up the full catalogue: list, the user's approval,
  the layouts built, screenshots, release. The two parts barely touch.
- **C. Catalogue first.** Without submenu or schematics the layouts are only usable once
  the tools land. Dropped.

## Part 1: the tools

### Built-in layouts

- Built-in layouts are written in the same JSON format as the user's own and embedded in
  the program (`include_str!` or equivalent) *(my call: one format, and a built-in can
  be made by arranging it in Sightline and saving it)*. They are read-only.
- Each built-in carries a **category** (new optional field, `category`); the user's own
  layouts have none and are listed under **My layouts**. Categories, in this order
  *(my call)*: Overview, Stereo, Loudness, Frequencies, Dynamics, Solo, Listening. An
  empty category is not shown.
- **A built-in may name only some fields of a visual's settings.** The rest comes, as in
  the parent design, from the first shown instance of that type in the current row, else
  the first hidden one, else `last_settings`, else the defaults. So applying "Stereo
  focus" keeps the user's own spectrum tuning except what the layout sets. When a layout
  has several copies of one type, **every copy starts from that same source** and gets its
  own named fields laid over it *(my call)*. The merge is done on the settings' JSON (the
  named fields over the source's), then read back leniently as today.
- **Default goes through the same path** *(my call)*: it becomes an embedded layout that
  names no field, one instance of each type in the default order, no widths. Applying it
  must give exactly what "Reset layout" gives today (the user's tuning kept, default
  widths, one of each type, pop-outs docked); `reset_row`'s special case in
  `apply_layout` goes once that holds, and its tests move to the generic path.
- **Widths** in a built-in are bases, as in saved layouts; the row solves them at its
  real width, so a built-in fits any bar or window width.
- **Built-ins never carry a bar placement** *(my call)*: a ready-made layout never moves
  or resizes the user's bar. `fits` says bar, window or both.
- All built-in names are reserved, as Default is in 3a: saving or renaming to one is
  refused, even for a user whose own file already has that name (it can still be applied,
  renamed to something else, or deleted).
  A user's own layout that already has a name a later release gives a built-in keeps
  priority: it is listed under My layouts and `--layout` finds it; the built-in of that
  name is hidden, with a warning in the log *(my call: VertiRec must never lose a
  layout it calls)*.
- Starter built-ins in part 1: **Default** and **Default mirrored**, both in Overview,
  fitting both modes.

### Right-click menu

- The layout entries become: Edit layout, **Layouts ›**, **Random layout**, **Restore
  previous layout**, Reset layout, Save current layout as… *(my call on order)*.
- **Layouts ›** opens a page of the same menu *(my call)*: a "‹ Back" line, then the
  categories as folding entries (one open at a time, like "Add a visual" today), each
  unfolding its layouts. Picking a layout applies it and closes the menu. Why a page
  rather than a fly-out: the menu is drawn by Sightline itself and already folds lists in
  place; thirty-odd layouts folded inside the main menu would outgrow a 1080 px screen,
  and a fly-out is a second popup to build and place. The page keeps every list short.
  The first folding entry is **My layouts** (the user's own), then the categories.
  Layouts that do not fit the mode in use are not listed in the menu *(my call)*.
- **Random layout** applies a built-in that fits the mode in use, never the one already
  shown *(my call: the dice skips the user's own layouts, which carry bar placements and
  are deliberate)*. "Already shown" is the layout applied last, remembered in memory by
  name and forgotten as soon as the row is edited any other way (or at restart); with
  nothing remembered, any fitting built-in may come. With a single fitting built-in the
  dice applies it.
- **Restore previous layout** is greyed out when there is nothing to restore.

### Restore previous

- Every apply (Layouts page, menu, dice, Reset layout, `--layout` handover) first keeps
  what it replaces: the mode it applied to, that mode's row, and in the bar the bar's
  height, edge and monitor.
- **Restore previous** puts that back: the row (every instance's settings, width, order
  and visibility; ids may be fresh, pop-outs stay docked, `last_settings` is not rolled
  back), and the placement when it was a bar.
  It does not switch mode *(my call)*: if a `--layout` switched to the bar, restoring
  rewrites the bar's row and placement, and the window row was never touched.
- One level, in memory only, as the parent design says. Restoring is itself an apply, so
  restoring twice goes back and forth between the two *(my call)*.
- Ctrl+Z in layout mode keeps its 3a behaviour (row only); Restore previous is the way
  back for a placement.

### Layouts page

- Layouts grouped by category (My layouts first *(my call)*, then the catalogue in
  category order); inside a category, layouts that fit the mode in use first, then by
  name.
- Each entry: its name, a **schematic**, a bar/window mark, Apply; for the user's own,
  Rename and Delete. Apply works on the mode in use, as in 3a (a bar-only layout applied
  while the window is in use fills the window's row); it never switches mode.
- **Schematic**: a small strip drawing the row as it would be laid out: blocks at their
  solved widths, every entry at the proportions of the mode in use *(my call)*: in the
  bar, the width of the bar's monitor (the settings' monitor, else the primary one, else
  1920 px) by the bar's height; in the window, the main window's size. Each block is
  labelled with its visual type's short name; hidden instances are left out.
- **Dice** and **Restore previous** buttons at the top of the page, doing what the menu
  entries do.
- **Rename** (own layouts only): the name field takes the current name; Enter or Save
  renames. A reserved name is refused; a name another own layout has is refused with a
  note *(my call: renaming never replaces)*. The file is rewritten under the new name and
  the old file removed; content unchanged.

## Part 2: the catalogue

- First, the designer lists every mode, source, speed and weighting each visual offers
  (parent design), so every layout is technically right.
- Then a **list for the user's approval**: for each layout, its name, the question it
  answers, its category, bar/window/both, its visuals in order with what each copy is set
  to and its width. Nothing is built before the user approves the list.
- Content guidelines from the conversation: technical focuses (stereo, loudness,
  frequencies with resonance and noise hunting, dynamics and transients), each keeping
  the other visuals small; a few solo layouts; arrangement variants of the full view; a
  small Listening category; bar and window variants only where they differ; copies only
  where they add information.
- Built-ins are made by arranging them in Sightline and saving them, or written by hand
  in the format; either way checked at the bar's 100 px and in the window.
- **Screenshots** of every layout, bar and window, are shown to the user before release.
  Taking them opens windows: the user is told first and gives their go each time.

## Non-goals

- Random compositions (the dice picks among existing layouts).
- More than one level of Restore previous, or keeping it across restarts.
- A second row, per-copy colours (parent design).
- Built-ins that move the bar.

## Testing

- Partial built-ins: applying one sets the named fields and keeps the user's tuning
  elsewhere, from each source in the inheritance order.
- Restore previous brings back exactly the row and placement, after an apply from each
  source (page, menu, dice, Reset, `--layout`); twice toggles; nothing to restore greys
  the entry.
- The dice never repeats the current layout and only picks fitting built-ins.
- Rename: file renamed, content unchanged, reserved and taken names refused.
- An own layout named like a built-in keeps priority in the list and for `--layout`.
- Every embedded built-in parses, has a known category, fits its declared modes, and its
  row lays out at the bar's 100 px with no visual below its minimum.
- The menu page: Back, one category open at a time, layouts that do not fit hidden.

## Left to the builder

How the embedded files are organised, the schematic's drawing details (colours, label
size, clipping of short names), how the previous layout is held in the app state, the
menu page's exact rows and keyboard behaviour, and the field-merge mechanics for partial
built-ins.
