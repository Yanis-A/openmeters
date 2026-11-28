# Easier access and themes

Status: the user handed over the how ("fais ce que tu proposes"), 2026-11-27.
Calls marked *(my call)* are mine, not theirs.

## Intent

The meter sits as a bar above FL Studio while composing. Two things make it
hard to live with on Windows:

1. **Access.** Everything hides behind keyboard shortcuts that need focus
   (`ctrl+shift+h`, `q` twice). Right click goes straight to one visual's
   settings, so there is no visible way to reach the configuration or to
   quit, and the bar has no taskbar button.
2. **Colours.** A theme is a background plus a full palette per visual, edited
   visual by visual in hex. Nobody will restyle six visuals that way, and the
   same colour never comes out the same in two places.

Producers want the meter to match their FL Studio theme or their own brand
colour (one producer's light blue everywhere; another's white with pink), so
that it reads as part of their DAW, and still read audio correctly.

## Goals

- Reach every action with the mouse, quitting included.
- A theme from a few colours, applied to every visual at once.
- Ready-made themes, dark and light.
- Import an FL Studio theme: the active one, or any installed one.
- Fine per-visual control stays available.

## Non-goals (for now)

- Ableton and other DAW themes (Live's `.ask` files are XML; later).
- Vertical bars (left / right edges).
- Rewriting visuals or their renderers.

## Anti-goals

- A theme that looks right but misleads: quiet and loud, or the three bands,
  must stay tell-apart in every theme.

## Part 1: access

- **Right click opens a menu** *(my call: a native Windows popup menu, so it
  can grow past a 100 px bar)*: `<Visual> settings…`, `Configuration…`,
  `Bar mode` (check), `Always on top` (check), `Reset layout`, `Quit`.
  Linux keeps today's behaviour.
- **Reset layout** restores the default order and widths of the visuals.
- **Quit** also gets a button in the configuration window.

## Part 2: themes

### The model

A theme gains a short **recipe**:

- `background`, `accent`, optional `accent2`;
- `style`: `audio` or `design`;
- `exceptions`: visuals that keep the other style.

The recipe generates the per-visual palettes the visuals already use, so the
renderers do not change. Palettes saved in the theme file override the
generated ones for that visual: that is the advanced, per-visual level.

Colours sort by role:

| Role | Where | `audio` style | `design` style |
|---|---|---|---|
| Intensity ramp | spectrogram, spectrum | conventional heat ramp | background → accent → white, lightness rising |
| Bands | waveform, stereometer (low/mid/high) | red / green / blue family | the theme's own colours: accent, second accent, far end |
| Signals | loudness danger, correlation ± | conventional | kept distinct from the accent |
| Decor | background, traces, grids, text | from the recipe | from the recipe |

### Ready-made themes

Built in, read-only *(my call, a handful)*: `Default` (today's look),
`Light`, `Midnight blue`, `Mono`. Users save their own as today.

### FL Studio import

- Format: `.flstheme`, a text file of `key=value` lines. Colours are 32-bit
  integers read as `0xAARRGGBB` (checked: "Dark orange" decodes to orange,
  "Light cherry" to pink, "Light pear" to green).
- Mapping: `Selected` → accent, `Highlight` → accent2, `WaveClr0..5` with
  `WaveSpc0..5` → intensity ramp when present (else `Meter0..5`),
  `Lightness` > 0 → light background, else dark *(my call: the file holds
  hue shifts of FL's skin, not its panel colour; the background stays
  editable after import)*.
- Where themes live: the newest `HKCU\Software\Image-Line\FL Studio <n>`
  with a `General\Theme\ThemeFilename`, resolved in
  `<Shared data>\FL Studio\Settings\Themes` (`Shared data` from
  `HKCU\Software\Image-Line\Shared\Paths`); installed ones in
  `<Install path>\Artwork\Themes`; downloads in `<Shared data>\Downloads\Themes`.
- **Follow FL Studio** *(my call)*: an option that re-imports the active
  theme when it changes.

### Themed menu

The right-click menu moves from the native Windows menu to one drawn by the
app (decided 2026-11-27, after the native menu shipped): a borderless,
topmost window at the pointer, in the theme's colours and the tool's own
font and controls, kept on screen, closed by a pick, Escape or a click
elsewhere. Done after the theme model, so it is styled once.

## Order

1. Part 1 (access): small, and it fixes "how do I quit". Done.
2. Part 2 model and ready-made themes.
3. FL Studio import, then Follow FL Studio.
4. Themed right-click menu. Done (2026-11-28), in the settings window's
   neutral look rather than the theme's, as the user asked.

Each step is committed on its own.
