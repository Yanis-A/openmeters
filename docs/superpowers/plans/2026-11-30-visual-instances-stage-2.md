# Visual instances, stage 2: arranging the row — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let the user add, duplicate, remove, move and resize visuals comfortably in a layout mode that is off by default, with widths that respect each visual's useful size.

**Architecture:** Row edits are pure operations on `VisualRow` in `src/persistence/visuals.rs`, unit-tested without UI. The pane-grid widget (`src/ui/widgets/pane_grid.rs`) gains maximum widths and centred content, and, in layout mode only, a title strip, a drag with ghost and insertion bar committed on drop, and snapping dividers. `UiApp` holds `layout_mode` and an in-memory undo history; the right-click menu and the settings window expose the actions.

**Tech Stack:** Rust 2024, iced 0.14 (custom widget), serde_json lossy settings.

**Spec:** `docs/superpowers/specs/2026-11-29-visual-instances-and-layouts-design.md` — sections "2. Instances in the interface", "Layout mode", "How blocks share the width".

## Global Constraints

- Code, comments and commit messages in English; no AI attribution in commits; LF line endings (Python edits: `newline=""`).
- Outside layout mode the row can be neither moved nor resized: no divider, no drag.
- Layout mode: **Ctrl+L** or "Edit layout" in the right-click menu toggles it; **Done**, Escape (when no gesture is running) or Ctrl+L leave it. Same in bar and window.
- A move or a resize writes settings **once**, when the gesture ends; Escape or the pointer leaving the window cancels and restores the row as it was.
- Snapping targets: 1/2, 1/3, 2/3, 1/4, 3/4 of the two neighbours' combined width, and equal widths of all shown blocks; **Shift** held drags freely; double click on a divider makes its two neighbours equal.
- Caps: at most `MAX_SHOWN_INSTANCES` (8) shown and `MAX_ROW_INSTANCES` (16) per row; the row always keeps at least one instance. Refusals show a toast; nothing fails silently.
- Largest useful width: stereometer `1.5 × block height`; loudness a fixed width the builder derives from `src/visuals/loudness/render.rs` (labels + bars, about what its default basis of 140 px shows comfortably for the bars on screen); the four stretchy kinds have none.
- Removed or replaced instances are remembered in `visuals.last_settings[kind]`; a new instance of a kind starts from, in order: the first shown instance of that kind in the row, else the first hidden one, else `last_settings[kind]`, else the defaults.
- Theme palettes stay keyed by `VisualKind`; no DSP change. Drawing changes are limited to the pane grid (centring, strip, ghost, insertion bar, divider handles).
- Keyboard shortcuts must not fire while a text field or a visual's own gesture has the event (`event::Status::Captured`), like `p` and `q` today.
- `cargo fmt`, `cargo clippy --all-targets` clean; full `cargo test` green (known flaky upstream test `visible_bars_use_configured_modes_and_channel_aggregation`: rerun once).

## Review Focus

- A drag cancelled by the pointer leaving the window mid-move must leave the row exactly as it was and write nothing (Task 4 test).
- Resizing next to a capped visual (a stereometer beside a spectrogram) must stop at the cap and never give the capped block more than its useful width while a stretchy neighbour exists (Task 2 and Task 5 tests).
- A very low bar (24 px) in layout mode must still let every block be grabbed, duplicated and removed (Task 4 test on the compact strip hit areas).
- Duplicate on a visual whose kind is at the cap of 8 shown must refuse with a toast and leave the row unchanged (Task 1 and Task 6 tests).
- Ctrl+Z after leaving and re-entering layout mode, and after a settings reload, must not resurrect a stale row (Task 8 test).

---

### Task 1: Row operations

**Files:**
- Modify: `src/persistence/visuals.rs`
- Test: `src/persistence/visuals.rs` (tests module)

**Interfaces:**
- Produces, on `VisualSettings` (they need `new_id` and `last_settings`), all acting on `row_mut(mode)`:
  - `fn duplicate(&mut self, mode: RowMode, id: InstanceId) -> Result<InstanceId, RowRefusal>` — copy right after `id`, same kind, config and width, docked pop-out, shown.
  - `fn remove(&mut self, mode: RowMode, id: InstanceId) -> Result<(), RowRefusal>` — remembers the removed config in `last_settings[kind]`; refuses the last instance.
  - `fn add(&mut self, mode: RowMode, kind: VisualKind, at: Option<usize>) -> Result<InstanceId, RowRefusal>` — `at` is a position among **shown** instances (`None` = end); config from `base_config`.
  - `fn base_config(&self, mode: RowMode, kind: VisualKind) -> VisualConfig` — the order in Global Constraints.
- On `VisualRow`: `fn move_shown(&mut self, id: InstanceId, to: usize)` — `to` is a position among shown instances; hidden instances keep their slots relative to their neighbours.
- `pub enum RowRefusal { TooManyShown, RowFull, LastInstance, UnknownInstance }`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn duplicate_puts_a_shown_copy_right_after_the_original() { /* same kind, config, width; new id unique; docked */ }
#[test] fn duplicate_refuses_past_eight_shown() { /* 8 shown -> Err(TooManyShown), row unchanged */ }
#[test] fn duplicate_refuses_a_full_row() { /* 16 instances (some hidden) -> Err(RowFull) */ }
#[test] fn remove_remembers_the_config_and_keeps_one_instance() { /* last_settings[kind] == removed config; removing the last -> Err(LastInstance) */ }
#[test] fn add_starts_from_the_best_known_config() { /* shown > hidden > last_settings > default, one case each */ }
#[test] fn add_inserts_among_shown_instances() { /* at = Some(1) with a hidden instance in between lands before the 2nd shown */ }
#[test] fn move_shown_keeps_hidden_instances_in_place() { /* ... */ }
```

- [ ] **Step 2: Run them to see them fail** — `cargo test row_ops` (put them in a `row_ops` test module) → compile errors.
- [ ] **Step 3: Implement** the methods above.
- [ ] **Step 4: Run** — `cargo test row_ops` → PASS; full suite once.
- [ ] **Step 5: Commit** — `git commit -m "Add, duplicate, remove and move instances in a row"`

### Task 2: Largest useful widths and centred visuals

**Files:**
- Modify: `src/ui/widgets/pane_grid.rs` (`Content`, `layout`, `solve_widths`), `src/ui/visuals.rs` (pass each kind's maximum)
- Test: `src/ui/widgets/pane_grid.rs` (tests module)

**Interfaces:**
- `Content::max_width(self, max: Option<f32>) -> Self` (logical px, already resolved for the block's height).
- `fn useful_width(kind: VisualKind, height: f32) -> Option<f32>` in `src/ui/visuals.rs`.
- `solve_widths(specs: impl IntoIterator<Item = (f32, f32, Option<f32>)>, available: f32) -> Vec<f32>` — `(min, basis, max)`; slot widths still sum to `available`. Layout gives a capped block its full slot but lays its body out at `min(slot, max)`, centred horizontally.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn capped_blocks_give_their_extra_width_to_stretchy_ones() { /* specs [(150,100,Some(150)), (320,300,None)] in 1000 -> [150, 850] */ }
#[test] fn a_row_of_only_capped_blocks_still_fills_the_width() { /* [(150,100,Some(150))] in 1000 -> [1000]; body laid out 150 wide at x = 425 */ }
#[test] fn maximums_never_drop_below_minimums() { /* max < min is treated as min */ }
#[test] fn useful_widths_match_the_spec() { /* stereometer at h=100 -> Some(150.0); spectrogram -> None */ }
```

- [ ] **Step 2: Run** — `cargo test pane_grid` → FAIL.
- [ ] **Step 3: Implement**; the existing `solve_widths` tests must keep passing with `None` maximums.
- [ ] **Step 4: Run** — `cargo test pane_grid` → PASS; full suite.
- [ ] **Step 5: Commit** — `git commit -m "Stop shaped visuals at their useful width and centre them"`

### Task 3: Layout mode, locked by default

**Files:**
- Modify: `src/ui/app.rs` (`layout_mode: bool`, toast), `src/ui/app/message.rs` (`Message::ToggleLayoutMode`, Ctrl+L, Escape handling), `src/ui/app/context_menu.rs` (`MenuChoice::EditLayout`, label "Edit layout" / "Done editing layout", shortcut "Ctrl+L"), `src/ui/app/windowing.rs` (`on_menu_choice`), `src/ui/visuals.rs` (`view(&self, layout_mode: bool)`), `src/ui/widgets/pane_grid.rs` (`on_resize` becomes `Option`)
- Test: `src/ui/app/message.rs`

**Interfaces:**
- `VisualsPage::view(&self, layout_mode: bool)`: when false the grid gets neither `on_drag` nor `on_resize` (no dividers, no grab cursor); the settings window being open no longer enables dragging.
- Toast while in layout mode: `"layout mode: drag to arrange | ctrl+L or Esc to finish"` (replaces today's "drag visuals to rearrange" toast).
- A "Done" chip at the right end of the row in layout mode leaves it (Task 6 puts "+ Add" next to it).
- Settings → General shortcuts list gains "Edit the layout" — `Ctrl+L`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn the_row_is_locked_outside_layout_mode() { /* no PaneResized / PaneMoved can be produced: the grid has no handlers (assert via VisualsPage view flags or a test accessor) */ }
#[test] fn ctrl_l_and_the_menu_toggle_layout_mode() { /* ... */ }
#[test] fn escape_leaves_layout_mode_when_no_gesture_runs() { /* ... */ }
#[test] fn ctrl_l_is_ignored_while_a_text_field_has_focus() { /* Status::Captured */ }
```

- [ ] **Step 2–4:** run (FAIL), implement, run (`cargo test ui`, full suite).
- [ ] **Step 5: Commit** — `git commit -m "Lock the row unless layout mode is on"`

### Task 4: The title strip and moving blocks

**Files:**
- Modify: `src/ui/widgets/pane_grid.rs` (gesture, drawing), `src/ui/visuals.rs` (messages), `src/ui/app/message.rs`
- Test: `src/ui/widgets/pane_grid.rs`, `src/ui/app/message.rs`

**Interfaces:**
- Strip per block in layout mode: grip, name (from `instance_names`), buttons Duplicate, Settings, Remove. Height 20 logical px; when the grid is lower than 48 px the strip becomes a compact row of the same four controls laid over the block's top-left corner (`COMPACT_BELOW: f32 = 48.0`).
- `VisualsMessage::{PaneDropped(InstanceId, usize), DuplicateRequested(InstanceId), RemoveRequested(InstanceId)}`; `SettingsRequested` is reused for the strip's Settings button. `PaneMoved` is removed.
- Drag starts only on the grip; a translucent copy of the block follows the pointer; an insertion bar 4 px wide is drawn at the drop position; nothing is published until the release, which publishes one `PaneDropped(id, shown_index)` (no message when the index is unchanged). Escape or `CursorLeft` cancels: gesture back to idle, nothing published.
- `fn insertion_index(cursor_x: f32, bounds: &[Rectangle], dragged: usize) -> usize` (pure, unit-tested).

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn insertion_index_follows_the_nearest_gap() { /* four blocks; cursor over the right half of block 1 while dragging block 3 -> 2 */ }
#[test] fn a_cancelled_drag_publishes_nothing() { /* press grip, move, CursorLeft -> no message; row unchanged */ }
#[test] fn a_drop_writes_the_row_once() { /* count settings edits during a 3-neighbour drag == 1 (add a #[cfg(test)] edit counter to SettingsHandle if none exists) */ }
#[test] fn the_compact_strip_keeps_every_control_reachable() { /* 24 px high grid: grip, duplicate, settings, remove hit rects inside the block and not overlapping */ }
```

- [ ] **Step 2–4:** run (FAIL), implement, run.
- [ ] **Step 5: Commit** — `git commit -m "Move blocks by their grip, committed on drop"`

### Task 5: Resizing that snaps

**Files:**
- Modify: `src/ui/widgets/pane_grid.rs`
- Test: `src/ui/widgets/pane_grid.rs`

**Interfaces:**
- Dividers drawn in layout mode with a handle; the hit width stays `DIVIDER_HIT_WIDTH` (8 px).
- `fn snap_split(left: f32, right: f32, proposed_left: f32, all: &[f32], free: bool) -> f32` — snaps `proposed_left` to the targets in Global Constraints when within `SNAP_DISTANCE: f32 = 8.0` px; `free` (Shift) disables snapping; result clamped by both blocks' min and max.
- While dragging, a label shows both neighbours' shares as whole percentages of the row, e.g. "50 % · 50 %".
- Double click (two presses within 400 ms on the same divider) equalizes its two neighbours and publishes `PaneResized` once. Escape cancels a resize.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn splits_snap_to_halves_thirds_and_quarters() { /* left+right = 600: proposed 297 -> 300; 203 -> 200; 152 -> 150 */ }
#[test] fn shift_drags_freely() { /* free = true -> 297 */ }
#[test] fn snapping_respects_minimums_and_useful_widths() { /* stereometer max 150 next to spectrogram: proposed 300 -> 150 */ }
#[test] fn a_double_click_equalizes_the_two_neighbours() { /* ... */ }
#[test] fn escape_cancels_a_resize() { /* ... */ }
```

- [ ] **Step 2–4:** run (FAIL), implement, run.
- [ ] **Step 5: Commit** — `git commit -m "Snap dividers to clean splits, equalize on double click"`

### Task 6: Add, duplicate and remove from the menu and the row

**Files:**
- Modify: `src/ui/app/context_menu.rs` (`MenuChoice::{Duplicate, Remove, AddVisual(VisualKind)}`; "Add a visual" lists the six kinds), `src/ui/app/windowing.rs`, `src/ui/visuals.rs` ("+ Add" chip at the row's end in layout mode, its kind list; dragging a kind chip onto the row uses Task 4's insertion bar and publishes `VisualsMessage::AddRequested(VisualKind, Option<usize>)`), `src/ui/app/message.rs`
- Test: `src/ui/app/message.rs`

**Interfaces:**
- Consumes Task 1's `duplicate`, `remove`, `add`, `RowRefusal`.
- Duplicate opens the copy's settings page (`ConfigTab::Visual(new_id)`).
- Refusal toasts: TooManyShown → `"at most 8 visuals at once"`; RowFull → `"this row is full (16)"`; LastInstance → `"keep at least one visual"`.
- Menu labels and pop-out titles use `instance_names` ("Spectrum 2 settings…", "Spectrum 2 - Sightline Meters").

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn duplicate_from_the_menu_opens_the_copy_settings() { /* ... */ }
#[test] fn remove_from_the_strip_remembers_the_settings() { /* last_settings updated; a later Add of that kind starts from them */ }
#[test] fn refusals_show_a_toast_and_change_nothing() { /* 8 shown + Duplicate; single instance + Remove */ }
#[test] fn dropping_a_kind_chip_adds_it_where_dropped() { /* AddRequested(Stereometer, Some(1)) */ }
#[test] fn repeated_kinds_are_numbered_in_menus_and_popout_titles() { /* ... */ }
```

- [ ] **Step 2–4:** run (FAIL), implement, run.
- [ ] **Step 5: Commit** — `git commit -m "Add, duplicate and remove visuals from the menu and the row"`

### Task 7: The settings window lists the instances

**Files:**
- Modify: `src/ui/config.rs` (sidebar, General's visuals list), `src/ui/app/windowing.rs`, `src/ui/settings.rs`
- Test: `src/ui/app/message.rs`

**Interfaces:**
- Above the sidebar's VISUALS list, a Bar / Window switch (`ConfigMessage::EditRow(RowMode)`), shown only where bar mode exists; it chooses which row the sidebar, General's list and the visual pages edit; it starts on the mode in use. Visual pages edit `row_mut(edited_mode)`.
- Under the list, "+ Add a visual" (a kind picker) using Task 1's `add` at the end.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn the_switch_edits_the_other_row_without_switching_mode() { /* in window mode, switch to Bar, toggle a visual off -> bar row changed, window row and the screen unchanged */ }
#[test] fn add_from_the_settings_appends_to_the_edited_row() { /* ... */ }
```

- [ ] **Step 2–4:** run (FAIL), implement, run.
- [ ] **Step 5: Commit** — `git commit -m "Edit either row from the settings window"`

### Task 8: Undo in layout mode

**Files:**
- Modify: `src/ui/app.rs` (`layout_history: Vec<(RowMode, VisualRow)>`, cap 20), `src/ui/app/message.rs` (Ctrl+Z while in layout mode)
- Test: `src/ui/app/message.rs`

**Interfaces:**
- Every layout-mode change (drop, resize, add, duplicate, remove) pushes the row as it was before; Ctrl+Z restores the latest entry for the mode in use. The history clears on leaving layout mode and on a settings reload from disk.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn ctrl_z_undoes_the_last_layout_change() { /* drop then Ctrl+Z -> previous order */ }
#[test] fn the_history_clears_when_leaving_layout_mode_or_reloading() { /* ... */ }
```

- [ ] **Step 2–4:** run (FAIL), implement, run.
- [ ] **Step 5: Commit** — `git commit -m "Undo layout changes with Ctrl+Z"`

### Task 9: Check on the real thing

**Files:** none (verification); report only.

- [ ] **Step 1:** `cargo test` twice and `cargo clippy --all-targets`: green and clean.
- [ ] **Step 2: Ask the user before opening any window** (they may be playing). With their go, start the debug build with scratch settings and capture: layout mode in a window (strip, insertion bar during a drag, divider label) and in a 24 px and a 100 px bar; a stereometer alone (centred) and next to a spectrogram (capped).
- [ ] **Step 3:** Release build; close checks with `test_exit_hang.ps1` (3 runs) — again only with the user's go, since it opens windows.
