# Visual instances, stage 1: the instance engine — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace "one visual per type" with a list of visual instances, one row per mode (bar and window), converting existing settings, while the app looks and behaves as today.

**Architecture:** Settings store two rows (`bar`, `window`) of `VisualInstance { id, kind, enabled, width, config, popout }`; the old per-type keys are read once and converted. `VisualManager` holds one entry per instance (processor + state), built and dropped as the row changes. Everything about a visual on screen (panes, drag, resize, pop-outs, right-click menu, settings pages) is keyed by `InstanceId`; theme palettes stay keyed by `VisualKind`. Stage 2 (duplicate/remove/add in the UI) and stage 3 (layouts) get their own plans.

**Tech Stack:** Rust 2024, iced 0.14, serde_json with the project's `lossy` readers.

**Spec:** `docs/superpowers/specs/2026-11-29-visual-instances-and-layouts-design.md`

## Global Constraints

- Code, comments and commit messages in English; no AI attribution in commits.
- Windows only is built and tested; Linux code must not be deleted, keep it compiling where the change is mechanical.
- Old settings keys (`visuals.modules`, `order`, `width_basis`, `popouts`) are read forever, never written again.
- Shown-instance cap: 8; total instances per row: 16 (enforced in stage 2's UI; the reader cuts a longer row with a warning).
- Theme palettes stay keyed by `VisualKind`.
- No DSP or drawing change in any visual.
- `cargo fmt`, `cargo clippy --all-targets` clean; full `cargo test` green (one known flaky upstream test, `visible_bars_use_configured_modes_and_channel_aggregation`, passes on rerun).

## Review Focus

- A settings file from windows.6 with hidden visuals, a custom order, custom widths and a popped-out visual must come back identical in both rows (Task 2 test).
- A settings file mixing old and new keys (written by stage 1, then the user hand-edits an old key) — new keys win, old ones ignored (Task 2 test).
- Duplicate ids or an unknown kind in a hand-edited row: the bad instance is dropped with a warning, ids are renumbered past the highest valid one (Task 1 test).
- Switching bar ↔ window must not restart the other row's processing needlessly nor lose pop-out windows of the row being left: pop-outs of the hidden row close, and reopen when it comes back (Task 5 test).
- Applying settings where one instance's config changed must not restart other instances of the same kind (Task 3 test).

---

### Task 1: Instance types and the new settings shape

**Files:**
- Modify: `src/domain.rs` (inside the `visuals` module, next to `VisualKind`)
- Modify: `src/persistence/visuals.rs`
- Test: `src/persistence/visuals.rs` (tests module)

**Interfaces:**
- Produces:
  - `domain::visuals::InstanceId(pub u32)` — `Copy, Eq, Ord, Hash, Debug, Serialize, Deserialize`.
  - `domain::visuals::RowMode { Bar, Window }` — `Copy, Eq, Debug`.
  - `persistence::visuals::VisualInstance { pub id: InstanceId, pub kind: VisualKind, pub enabled: bool, pub width: Option<WidthBasis>, pub config: VisualConfig, pub popout: PopoutWindowSettings }` (`popout.popped_out` keeps its meaning).
  - `persistence::visuals::VisualRow { pub instances: Vec<VisualInstance> }` with `fn instance(&self, id) -> Option<&VisualInstance>`, `fn instance_mut(&mut self, id) -> Option<&mut VisualInstance>`, `fn shown(&self) -> impl Iterator<Item = &VisualInstance>` (enabled ones, in order), `fn default_row(ids: &mut impl FnMut() -> InstanceId) -> VisualRow` (the six types once each, default order and enabled flags as today's defaults).
  - `VisualSettings { pub bar: VisualRow, pub window: VisualRow, pub next_id: u32, pub last_settings: BTreeMap<VisualKind, VisualConfig> }` with `fn row(&self, mode: RowMode) -> &VisualRow`, `fn row_mut(&mut self, mode: RowMode) -> &mut VisualRow`, `fn new_id(&mut self) -> InstanceId`.
  - Serialized shape: `"visuals": { "bar": {"instances": [...]}, "window": {"instances": [...]}, "next_id": N, "last_settings": {...} }`; each instance `{ "id", "kind", "enabled", "width" (omitted when None), "config", "popout" (omitted when default) }`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn instance_rows_round_trip() {
    let mut visuals = VisualSettings::default();
    let id = visuals.new_id();
    visuals.window.instances.push(VisualInstance::new(id, VisualKind::Stereometer));
    let json = serde_json::to_value(&visuals).unwrap();
    let back = load_visuals(json);
    assert_eq!(back.window.instances.last().unwrap().id, id);
    assert_eq!(back.bar, visuals.bar);
    assert!(back.next_id > id.0);
}

#[test]
fn two_instances_of_one_kind_keep_their_own_config() {
    // two Stereometer instances, one Lissajous, one DotCloud: both survive a round trip
}

#[test]
fn bad_instances_are_dropped_and_ids_stay_unique() {
    // row with an unknown kind, and two instances sharing id 3:
    // the unknown one is dropped, the second id-3 one gets a fresh id > every valid id,
    // next_id > every id
}

#[test]
fn a_row_longer_than_sixteen_is_cut() {
    // 20 instances in the file -> 16 kept, in order
}
```

`VisualInstance::new(id, kind)` = enabled, no width, `VisualConfig::default_for(kind)`, default popout. `load_visuals(json)` is a test helper wrapping the lossy reader.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test --lib persistence::visuals`
Expected: compile errors (types not defined).

- [ ] **Step 3: Implement the types, `Default` (both rows = `default_row`, ids 1..=6 for window and 7..=12 for bar, `next_id` 13), serialization, and the lossy reader for the new keys**

Reading follows the file's existing `lossy` style (warn and drop, never fail). A missing `bar`/`window` falls back to the default row.

- [ ] **Step 4: Run the tests**

Run: `cargo test --lib persistence::visuals`
Expected: PASS (the old-shape tests elsewhere still fail to compile until Task 2; run only this module).

- [ ] **Step 5: Commit** — `git commit -m "Store visuals as instance rows, one per mode"`

### Task 2: Convert the old settings

**Files:**
- Modify: `src/persistence/visuals.rs` (reader), `src/persistence/schema.rs` (tests that used the old fields)
- Create: `src/persistence/fixtures/windows6-settings.json` (a full settings file as windows.6 writes it: Lissajous stereometer, loudness hidden, order spectrum-spectrogram-…, two custom widths, the spectrum popped out with a size)
- Test: `src/persistence/visuals.rs`, `src/persistence/schema.rs`

**Interfaces:**
- Consumes: Task 1 types.
- Produces: `VisualSettings` reads either shape; old keys are never written.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn windows6_settings_become_the_same_row_in_both_modes() {
    let settings = load_settings(include_str!("fixtures/windows6-settings.json"));
    for mode in [RowMode::Bar, RowMode::Window] {
        let row = settings.visuals.row(mode);
        let kinds: Vec<_> = row.instances.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, [/* the fixture's order, then the rest in default order */]);
        // loudness hidden, stereometer config Lissajous, the two widths, spectrum popped out with its size
    }
    // ids unique across both rows
}

#[test]
fn new_keys_win_over_old_ones() {
    // a file with both "window" and "modules": "window" is used, "modules" ignored
}

#[test]
fn converted_settings_are_saved_in_the_new_shape_only() {
    // serialize after loading the fixture: no "modules", "order", "width_basis", "popouts"
}
```

Port the existing old-shape tests in `schema.rs` (`visuals.order`, `width_basis`, `popouts`, `is_enabled`, `config(kind)`) to assert the same facts through `row(RowMode::Window)`.

- [ ] **Step 2: Run them to see them fail** — `cargo test --lib persistence` → FAIL on the conversion assertions.

- [ ] **Step 3: Implement the conversion**

When neither `bar` nor `window` is present but any old key is, build one row from them: types in `order`, then the rest in default order; `enabled` and `config` from `modules`; `width` from `width_basis`; `popout` from `popouts`. Give that row to `window`, and a copy with fresh ids to `bar`.

- [ ] **Step 4: Run** — `cargo test --lib persistence` → PASS.

- [ ] **Step 5: Commit** — `git commit -m "Convert per-type visual settings into instance rows"`

### Task 3: One manager entry per instance

**Files:**
- Modify: `src/visuals/registry.rs`, `src/meter.rs` (tests use `set_enabled(kind)`)
- Test: `src/visuals/registry.rs`

**Interfaces:**
- Consumes: `VisualRow`, `VisualInstance`, `InstanceId`.
- Produces:
  - `VisualSlot { pub id: InstanceId, pub enabled, pub width_basis, pub min_width, pub content }`, `VisualSlot::kind()` unchanged.
  - `VisualContent` gains `fn id(&self) -> InstanceId` only if needed by the UI; otherwise UI reads `VisualSlot::id`.
  - `VisualManager::apply_row(&mut self, row: &VisualRow, previous: Option<&VisualRow>)` replaces `apply_visual_settings`: creates entries for new ids, drops entries whose id left the row, applies a config only when it differs from the same id's previous config, sets enabled/width, orders entries as the row.
  - `VisualManager::apply_palettes` unchanged (palette by entry kind).
  - `VisualManager::order() -> Vec<InstanceId>`.
  - Test helpers `apply_config(id, config)` / `set_enabled(id, bool)` under `#[cfg(test)]`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn two_stereometers_process_and_restart_independently() {
    // row: stereometer A (Lissajous), stereometer B (DotCloud); ingest a block; both have audio;
    // re-apply with only B's config changed: A's state not reset (its history still holds the block), B's restarted
}

#[test]
fn instances_leaving_the_row_are_dropped_and_new_ones_built() { /* ... */ }

#[test]
fn entries_follow_the_row_order() { /* ... */ }
```

- [ ] **Step 2: Run** — `cargo test --lib visuals::registry` → FAIL.

- [ ] **Step 3: Implement**

Turn the macro's `entries()` into a per-kind constructor `fn entry(kind: VisualKind, id: InstanceId) -> Entry`; `VisualManager::default()` starts empty and is filled by the first `apply_row`. Fix `meter.rs` tests to apply a row holding one loudness instance.

- [ ] **Step 4: Run** — `cargo test --lib visuals meter` → PASS.

- [ ] **Step 5: Commit** — `git commit -m "Run one visual entry per instance"`

### Task 4: Key the interface by instance

**Files:**
- Modify: `src/ui/widgets/pane_grid.rs` (`pub type Pane = InstanceId`), `src/ui/visuals.rs`, `src/ui/app.rs`, `src/ui/app/sync.rs`, `src/ui/app/windowing.rs`, `src/ui/app/message.rs`, `src/ui/app/context_menu.rs`, `src/ui/config.rs`, `src/ui/settings.rs`
- Test: `src/ui/app/message.rs` (tests module)

**Interfaces:**
- Consumes: Task 1–3.
- Produces:
  - `UiSettings::row_mode(&self) -> RowMode` (`Bar` when `bar.enabled`, else `Window`) and `UiSettings::current_row(&self) -> &VisualRow`, `current_row_mut`.
  - `VisualsMessage::SettingsRequested(InstanceId)`; `PaneMoved(InstanceId, usize)` reorders `current_row_mut().instances` (hidden instances keep their slots, as today); `PaneResized` writes `width` on the shown instances.
  - `ConfigTab::Visual(InstanceId)`; `ActiveSettings::open(id, &SettingsHandle)` reads `current_row().instance(id)`; `ActiveSettings::id()`; edits write that instance's `config`.
  - `MenuState { id: InstanceId, kind: VisualKind, .. }`; `show_context_menu(id)`; menu actions act on that id (pop out sets `popout.popped_out` on it).
  - Pop-out windows: `popout_windows: HashMap<window::Id, (InstanceId, VisualContent)>`; one window per popped-out shown instance of the current row.
  - Settings sidebar and General's visuals list: one entry per instance of the current row, named `kind.label()`, plus " 2", " 3"… for later instances of a repeated kind (a free function `instance_names(row: &VisualRow) -> BTreeMap<InstanceId, String>` in `src/ui/config.rs`).
  - Reset layout: `*current_row_mut() = VisualRow::default_row(...)` keeping pop-out sizes of matching kinds.
  - The development hook `OPENMETERS_SETTINGS_PAGE` resolves a visual's name to the first instance of that kind.

- [ ] **Step 1: Port the existing UI tests** (`message.rs`: reorder, pop-out, spectrum enabled) to ids, and add:

```rust
#[test]
fn instance_names_number_repeated_kinds() {
    // row: Spectrum, Stereometer, Stereometer -> "Spectrum", "Stereometer", "Stereometer 2"
}

#[test]
fn right_click_opens_the_clicked_instance_page() {
    // two stereometers; SettingsRequested(second id) then the menu's settings choice -> ConfigTab::Visual(second id)
}
```

- [ ] **Step 2: Run** — `cargo test --lib ui` → FAIL / compile errors.

- [ ] **Step 3: Implement the re-keying across the listed files** (mechanical: replace `VisualKind` keys by `InstanceId` wherever the key names something on screen; keep `VisualKind` for labels, palettes and settings-pane types).

- [ ] **Step 4: Run** — `cargo test` → PASS; `cargo clippy --all-targets` clean.

- [ ] **Step 5: Commit** — `git commit -m "Key visuals on screen by instance"`

### Task 5: Switch rows with the mode

**Files:**
- Modify: `src/ui/app/sync.rs` (apply the current row; on a mode change, apply the other row with `previous = None` for ids not shared, close/open pop-outs), `src/ui/app.rs` (`visuals_active`)
- Test: `src/ui/app/message.rs`

**Interfaces:**
- Consumes: `row_mode`, `current_row`, `apply_row`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn each_mode_shows_its_own_row() {
    // window row: spectrum only; bar row: spectrogram + loudness.
    // window mode -> manager order == [spectrum id]; set bar.enabled -> [spectrogram id, loudness id]; back -> [spectrum id]
}

#[test]
fn popouts_follow_their_row() {
    // spectrum popped out in the window row: in bar mode its pop-out window is closed, back in window mode it reopens
}
```

- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement** in `apply_settings`: compare `was.row_mode()` and `now.row_mode()`; pass `now.current_row()` and, when the mode is unchanged, `was.current_row()` as previous.
- [ ] **Step 4: Run** — `cargo test` → PASS.
- [ ] **Step 5: Commit** — `git commit -m "Give the bar and the window their own row of visuals"`

### Task 6: Check on the real thing

**Files:** none (verification); notes in the final report.

- [ ] **Step 1:** `cargo test` twice and `cargo clippy --all-targets`: green and clean.
- [ ] **Step 2:** Start the debug build with a scratch `APPDATA` holding `fixtures/windows6-settings.json` in an `openmeters` folder: it starts, the row matches the fixture in both modes (screenshots of window and bar), and `Sightline Meters\settings.json` holds only the new keys.
- [ ] **Step 3:** Ask the user to copy their own `%APPDATA%\Sightline Meters\settings.json` into the scratchpad; load it the same way and compare the row with what they see today.
- [ ] **Step 4:** Hand-write a window row of 8 shown instances (two of each of spectrum, spectrogram, stereometer, waveform) and measure CPU with music at 60 FPS with `measure.ps1`; report the figure.
- [ ] **Step 5:** Release build, close-and-exit checks (`test_exit_hang.ps1` 3 runs), commit nothing new unless fixes were needed.
