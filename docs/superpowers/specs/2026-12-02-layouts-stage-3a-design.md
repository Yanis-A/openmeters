# Layouts, stage 3a: saved layouts and launching with one

Status: approved in conversation with the user, 2026-12-02 (approach B: stage 3 in two
halves, this one first). Calls marked *(my call)* are the designer's, open to
correction. Parent design: `2026-11-29-visual-instances-and-layouts-design.md`
(section 3, "Layout presets"). Stages 1 and 2 (instances, arranging the row, Ctrl+Z
in layout mode) are merged in `windows-port`.

## Intent

The user records vertical videos with VertiRec, their own session launcher
(`../vertirec`). Each VertiRec format opens and closes Sightline Meters by itself.
The "Reel EDM" OBS scene shows Sightline's top bar cut in two at x = 960 px, the left
and right halves stacked on two lines. The user set one block's width so that the cut
falls exactly on a block's edge. If the bar changes (other visuals, other widths,
another height or monitor), the cut slices a meter in half and the video is wrong.

So each VertiRec format must be able to open Sightline **with its own layout**,
exactly as saved, whatever the user did by hand in between. The user arranges the bar
once, saves it under a name ("Reel EDM"), and VertiRec asks for that name on launch.

The rest of stage 3 (about thirty ready-made layouts, schematics, dice, right-click
Layouts submenu, "Restore previous") is **stage 3b**. 3a lays the format and the
plumbing that 3b builds on.

## Goals

1. **Save the current arrangement** under a name: "Save current layout as…", in the
   settings' new Layouts page and in the right-click menu.
2. **Apply** a saved layout from the Layouts page. **Delete** one of one's own layouts.
3. **Launch with a layout**: `sightline-meters.exe --layout "<name>"` applies a
   layout (built-in or one's own) at start-up.
4. **One instance only**: if Sightline already runs, a launch with `--layout` hands
   the layout to the running instance and exits. Never two bars.
5. **Clear exit codes**, documented for VertiRec:

   | Code | Meaning |
   |------|---------|
   | 0 | the layout was applied (or handed over and applied) |
   | 1 | bad command line (e.g. `--layout` with no name) *(my call)* |
   | 2 | unknown layout name; message `unknown layout: "<name>"` on stderr |
   | 3 | the running instance did not answer within the timeout |
   | 4 | the layout's saved monitor is not connected; applied on the settings' monitor |

6. **Exactness**: applying a layout saved from the bar on the same screen reproduces
   the bar exactly: same height, same monitor and edge, same block widths to the pixel.
   For the user's case, the boundary at x = 960 on a 1920 px wide screen at 100 px
   height stays at 960.

## Non-goals (3a)

- The ready-made catalogue, schematics, dice, right-click Layouts submenu, "Restore
  previous" (all 3b). 3a ships one built-in layout only: **Default** (each visual
  type once, default order and widths), which is what "Reset layout" applies.
- Renaming a layout *(my call: 3b; delete and save again does it meanwhile)*.
- Hot-swapping layouts from VertiRec between takes without a launch call: VertiRec
  relaunches or calls `--layout` again.
- Pop-out windows in layouts: applying a layout docks everything (parent design).

## Anti-goals

- **A named layout changed behind the user's back.** Changing the bar by hand during
  a session never rewrites a saved layout. A layout file is written only by "Save
  current layout as…" (and removed only by Delete).
- Two bars, or a second launch that hangs VertiRec.
- Losing the user's current row: applying replaces the row, but the replaced row is
  recorded in the undo history like any layout edit (see Undo).

## Approaches (decided)

- **A. Everything of stage 3 at once.** One delivery, but VertiRec waits for the
  catalogue, the longest part (a review of every visual's modes, then the user's
  review of the list and screenshots).
- **B. Two halves, saved layouts and `--layout` first (picked).** The user's VertiRec
  need is precise and blocking; the catalogue needs their review anyway.
- **C. Catalogue first, VertiRec after.** The parent design's order; set aside because
  VertiRec is the concrete, immediate need.

## Design

### What a layout holds

- `name` (shown and matched case-insensitively, trimmed), `fits`: `bar`, `window` or
  `both`.
- `instances`: the full row of the mode it was saved from, in order, shown and hidden:
  for each, `kind`, `enabled`, `width` (the same width basis the row stores) and the
  **complete** settings of that instance (every field). Applying reproduces the row
  exactly whatever the current row is.
- A layout saved from the bar also holds the bar's **placement**: `height`, `alignment`
  (edge), `monitor` (the same monitor identifier `bar.monitor` uses today).
- A layout saved from the window holds no placement *(my call: the window's size is
  the user's business and VertiRec only uses the bar)*.
- Built-in layouts (only Default in 3a) live in the program. They may name only some
  fields of a visual's settings; the rest comes from the parent design's order (first
  shown instance of that type in the current row, else first hidden, else
  `last_settings`, else defaults). Default fits both and has no placement.

### Where layouts live

- The user's layouts are JSON files in `%APPDATA%\Sightline Meters\layouts\`, one per
  layout, file name derived from the layout name (made safe for the file system). The
  `name` inside the file is the authority.
- Read when needed (the Layouts page opens or refreshes, a `--layout` lookup, a save)
  *(my call: no file watcher; the page has the current list whenever it opens)*.
- A file that does not parse is skipped with a warning in the log, never fatal, and is
  never rewritten.
- Built-in names are reserved: saving under "Default" (any case) is refused with a
  note. Two files carrying the same name: the most recently modified wins, with a
  warning *(my call)*.

### Saving

- "Save current layout as…" asks for a name (a text field on the Layouts page; the
  right-click entry opens the settings on the Layouts page with that field focused
  *(my call: one place for the name field)*).
- It saves the row of the **mode in use**, `fits` = that mode, plus the bar placement
  when the mode is the bar.
- If one of the user's layouts already has that name, Sightline asks before replacing
  it. A reserved name is refused.
- Saving is the only way a layout file changes.

### Applying

- From the Layouts page: applies to the row of the mode in use, through the single
  row-edit path (`edit_row`), as one settings write. The layout's instances get fresh
  ids; every pop-out closes.
  - A layout saved from the bar, applied from the page while in the bar, also
    restores the bar's height, edge and monitor.
  - Applied from the page while in the window, only the row applies (to the window
    row) *(my call: the page acts on the mode you are looking at)*.
- With `--layout`:
  - a layout that fits only the bar switches Sightline to bar mode if it is in window
    mode, then applies row and placement;
  - a layout that fits only the window switches to window mode *(my call, symmetric)*;
  - a layout that fits both applies to the mode in use.
- **Monitor absent**: if the layout's saved monitor is not connected, the bar is placed
  on the monitor from the settings (the current `bar.monitor`, or the default when
  none), the rest applies as saved, and the result is code 4. The settings' `bar.monitor`
  is not overwritten by the absent one *(my call)*.
- Applying a layout never writes any layout file.

### Undo

- Applying a layout is a row edit like the others: in layout mode it is recorded in the
  Ctrl+Z history (stage 2's rules), so Ctrl+Z brings the previous row back. Outside
  layout mode it is not undoable in 3a; 3b adds "Restore previous" for that.
- "Reset layout" (settings and menu) becomes "apply the Default layout", same path.
  (It already goes through `edit_row`; only its source changes.)

### Launching with `--layout`

- Command line: `--layout <name>` (also `--layout=<name>`). Any other argument is
  ignored as today *(my call)*.
- **First launch** (no instance running):
  - the name is looked up before any window opens; unknown → stderr message, exit 2,
    nothing opens;
  - known → the app starts with the layout applied before its first frame, so the bar
    appears directly in its final shape (no visible switch);
  - monitor absent → the app starts on the settings' monitor and shows a toast "saved
    monitor not connected; using <monitor>". **It cannot return code 4: it is the
    running app.** *(my call; see "For VertiRec" below.)*
- **A running instance exists** (the single-instance mutex is taken):
  1. the launch looks the name up itself, in the same files; unknown → exit 2 without
     contacting the instance;
  2. it finds the instance's main window and sends it the name with a Windows message
     that carries data (`WM_COPYDATA`), waiting at most 2.5 s (`SendMessageTimeout`,
     abort if hung);
  3. the instance's message hook checks the name (2 if the file vanished in between)
     and the monitor (4 if absent) on the spot, then hands the layout to the app. The
     hook's immediate reply is tagged `0x534C_0000 | code`, so that another window with
     the same title, such as the context menu, cannot pass for the instance;
  4. **code 0 means "on screen"**, not merely "accepted" (the user's definition: 0 =
     applied). The hook runs on the UI thread and cannot wait for the app to apply the
     row, so the reply is deferred: the launch waits, within the same 2.5 s, for the
     instance to report that the bar or window has been laid out in its final shape
     (row applied, strip reserved, mode switched if needed). The mechanism (a named
     event, a second message back) is the builder's. Code 4 is reported the same way,
     once applied on the settings' monitor;
  5. the launch then exits with that code. It never takes the focus, in window or bar
     mode *(the user's decision)*: a minimized window is restored without being
     activated, so it can draw and report the layout on screen, and nothing brings the
     instance to the front. Only a plain second launch (no `--layout`) does that;
  6. no answer within 2.5 s → exit 3. Note: when the mutex is taken but no window
     exists yet (an instance closing), the existing single-instance code waits up to
     5 s first (`EXIT_WAIT_MS`); so a caller should allow up to about 8 s before it
     concludes. If no window appears after that wait → exit 3.
- **A `--layout` that arrives mid-use: VertiRec wins** *(my call, from the anti-goal: the
  cut must never fall wrong)*. Layout mode is left first (any gesture cancelled, the
  kind list closed, the undo history cleared as leaving layout mode always does), an
  open "replace?" confirm is dismissed as "no", and the layout applies to the full-width
  row. Text typed in the Layouts page's name field stays.
- The handover works in both bar and window mode (the window needs a message hook in
  both modes, not only the bar's AppBar hook).

### For VertiRec (to be documented in the README)

- Codes 0/2/3/4 and their meaning, as in Goals.
- **VertiRec must change one rule.** Its current design (`../vertirec`, spec
  2026-12-01 "presets de format") never relaunches a running visualiser: it adopts it
  and waits for its window. To switch layouts on a running Sightline it must instead
  call `sightline-meters.exe --layout "<name>"`, which is safe (one instance, the call
  exits). That change belongs to VertiRec, not to this stage.
- Reliable recipe: if Sightline is not running, launch it with `--layout "<name>"`
  (code 2 arrives immediately if the name is wrong); a later call with the same
  arguments while it runs returns 0/2/3/4. For code 4 on a first launch, VertiRec can
  call `--layout` once more after the window appears *(my call; the user may prefer
  otherwise)*.

### Exactness

- **Pixels are physical pixels**, the ones OBS cuts *(my call)*. The bar's height is a
  logical size scaled by the monitor's DPI, and `solve_widths` works in logical pixels;
  at 100 % scaling (the user's Samsung screen, 1920 × 1080) they coincide. At other
  scalings an edge lands within one physical pixel of where it was; a test covers
  125 %.
- Widths are stored as width bases and solved by `solve_widths`; for the same row,
  height and screen width, the result is deterministic. A test pins it: a bar row saved
  at 1920 × 100 with a boundary at 960 reapplies with that boundary at 960, to the
  pixel.
- **Precision while arranging** *(my call, flagged)*: in layout mode a bar leaves
  ~99 px at its right end for the "+ Add" / "Done" chips (stage 2), so the row being
  arranged is narrower than the real one. To make "put this edge at 960" possible, the
  divider label in a bar also shows where the edge will be once layout mode ends, in
  physical screen pixels from the bar's left: `"42 % · 58 % · x 960"`.

### The Layouts page (3a)

- A new settings page "Layouts", in the sidebar after Appearance *(my call)*.
- Content: the list of layouts (Default first, then the user's, alphabetical), each with
  its name and a Bar / Window / Both mark; layouts that fit the mode in use first.
  Per layout: **Apply**; **Delete** for the user's own (with a confirm). Below: the
  name field and **Save current layout as…**.
- No schematic in 3a (3b).

### Right-click menu (3a)

- One entry: "Save current layout as…" (opens the Layouts page as above). The Layouts
  submenu, dice and "Restore previous" come with 3b.

## Constraints

- Code, comments and commit messages in English; no AI attribution in commits.
- Settings are written once per edit; applying a layout is one write.
- The single-instance behaviour from `src/single_instance.rs` stays: a plain second
  launch (no `--layout`) still brings the instance to the front and exits 0.
- `WM_CLOSE` still closes the app cleanly and releases the bar's strip (VertiRec relies
  on it).
- The bar's saved height still never changes except by the user's gesture **or by
  applying a layout that holds a placement** (a deliberate act).
- Windows only for the handover; the code stays buildable elsewhere where practical.
- `cargo fmt`, `cargo clippy --all-targets` clean; full `cargo test` green.

## Testing

- Format: save → file → load round-trip keeps every field of every instance, shown and
  hidden, order, widths, placement.
- A broken file is skipped and never rewritten; a reserved name is refused; replacing
  asks first.
- Applying reproduces the row; fresh ids; pop-outs closed; one settings write; recorded
  in the history in layout mode.
- Exactness: 1920 × 100 bar, boundary at 960 before saving → 960 after applying.
- Command line: parsing (`--layout X`, `--layout=X`, missing value → 1); unknown name →
  2 before any window; bar-only layout switches to bar mode.
- Handover: the message payload round-trips; the instance's answer maps to the exit
  code; a timeout maps to 3 (tested with a fake window procedure or a pure function
  around `SendMessageTimeout`'s result).
- On screen, with the user's go: save "Reel EDM", close, launch with `--layout`, check
  the bar; launch again while running (code 0, still one bar); a wrong name (code 2).

## Left to the builder

The JSON field names and file-name scheme, the module layout, how the page's text field
and confirm look (following the settings window's style), how the message hook is
installed in window mode, and how the start-up path applies the layout before the
first frame.
