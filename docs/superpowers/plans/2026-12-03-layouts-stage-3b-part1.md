# Layouts Stage 3b, Part 1 (the tools) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship built-in layouts (Default and Default mirrored) through one generic apply path, a "Layouts ›" page in the right-click menu with Random layout and Restore previous layout, and a Layouts settings page grouped by category with a schematic per layout, Dice and Restore buttons, and Rename.

**Architecture:** Built-ins are JSON files in the user's layout format, embedded with `include_str!` and read once by `persistence::layouts`. A built-in names only some settings fields per instance; `VisualSettings::inherit_row` lays them over the settings each type already has, and `apply_layout` installs the result like any layout, so Default replaces `reset_row`. The app remembers, in memory, what the latest apply replaced (`PreviousLayout`) and which layout is on show (`ShownLayout`); both are recorded in `UiApp::edit_row`, the one path every apply takes. Pure helpers (grouping, dice, schematic widths) carry the logic; the menu and the page only draw them.

**Tech Stack:** Rust 2024, iced 0.14, winit 0.30, the `windows` crate 0.62, serde_json.

**Spec:** `docs/superpowers/specs/2026-12-03-layouts-stage-3b-design.md`, **Part 1 only** (Part 2, the catalogue's content, is out of scope). It builds on `docs/superpowers/specs/2026-12-02-layouts-stage-3a-design.md`, already implemented.

## Global Constraints

- Work on a new branch `layouts-3b`, cut from `windows-port`.
- Code, comments and commit messages are in English. Commits carry no AI attribution and no Co-Authored-By line. Line endings are LF.
- Never launch the app or anything that opens a window, and never drive the mouse or keyboard. Any on-screen check needs the user's explicit go first (Task 6).
- Before each commit: `cargo fmt --check`, `cargo clippy --all-targets` with no warnings, and the full `cargo test`, all green. The known flaky test `visible_bars_use_configured_modes_and_channel_aggregation` may be rerun once.
- Never put the user's name or personal information in the product (code, metadata, comments, docs).
- Windows-only code stays behind `#[cfg(windows)]`, as the codebase does (`context_menu`, `handover`, `monitors`).
- Categories, in this order: Overview, Stereo, Loudness, Frequencies, Dynamics, Solo, Listening. The user's own layouts are listed under **My layouts**, first. An empty group is not shown.
- Built-ins in part 1: **Default** and **Default mirrored**, both in Overview, both fitting bar and window, no placement, no widths, naming no settings field.
- Every built-in name is reserved for saving and renaming (case-insensitive, trimmed). A user's own layout that holds a built-in's name wins: it is listed under My layouts, `--layout` and Apply find it, the built-in is hidden with a warning in the log.
- Menu labels, verbatim: `Layouts ›`, `Random layout`, `Restore previous layout`, `‹ Back`, `My layouts`. Main-menu order: Edit layout, Layouts ›, Random layout, Restore previous layout, Reset layout, Save current layout as….
- Applying a layout never writes a layout file; only Save, Rename and Delete touch the layouts folder.

## Review Focus

1. **A user's own file already named like a built-in** ("Default mirrored", hand-made, or a name a later release takes). It is listed, applied, renamed and deleted as an own layout, `--layout` finds it, and once it is renamed or deleted the built-in comes back. "Reset layout" still applies the built-in Default, never an own "Default". Pinned in Tasks 1 and 2.
2. **Restore previous after a `--layout` switched the window to the bar, then the user went back to the window.** Restoring rewrites the bar's row and placement only, the mode stays the window, and the window's row is untouched. Pinned in Task 3.
3. **Reset on a row where a type's first instance is hidden, popped out, or a tuned copy.** Every type shows once in the default order at default widths, each with the settings and pop-out size of the first instance of its type, docked. Pinned in Task 2.
4. **Renaming a layout to its own name in another case** ("reel edm" to "Reel EDM"). It is allowed, not "taken": one file remains, holding the new spelling. Pinned in Task 5.
5. **The dice when the only fitting built-in is the one on show, or when none fits.** With one fitting built-in it applies that one; with none it changes nothing and says so in a note. Pinned in Task 3.

---

### Task 1: Embedded built-ins, categories and name collisions

**Files:**
- Create: `src/persistence/layouts/builtin.rs` (declared as `mod builtin;` in `layouts.rs`)
- Create: `src/persistence/layouts/builtin/default.json`, `src/persistence/layouts/builtin/default-mirrored.json`
- Modify: `src/persistence/layouts.rs`
- Modify (add the two new `Layout` fields to every struct literal): `src/ui/app.rs` (`current_layout`), `src/ui/app/handover.rs` tests, `src/ui/app/message.rs` (`two_kinds`), `src/ui/config.rs` tests (`entry`), `src/cli.rs` tests, `src/ui/widgets/pane_grid.rs` tests, and `src/ui/app.rs`'s `delete_layout`

**Interfaces:**
- Produces, in `persistence::layouts`:
  - `Category`, in a `mod category` of its own with `crate::macros::choice_enum!` (serialized snake_case, `ALL` in spec order, `label()` as the names in Global Constraints), with the same `#![allow(dead_code, reason = …)]` the `fits` module uses.
  - `pub struct NamedFields(pub Vec<serde_json::Map<String, Value>>)`, `#[derive(Debug, Clone, PartialEq, Default)]`: per instance of a built-in's row, the `config` fields it names.
  - `Layout` gains `#[serde(skip_serializing_if = "Option::is_none")] pub category: Option<Category>` and `#[serde(skip)] pub named: Option<NamedFields>`. `named` is `Some` exactly for built-ins. Own files are read with both set to `None`; a `category` in an own file is ignored.
  - `Fits::suits(self, mode: RowMode) -> bool`: `Both` always, `Bar` only for `RowMode::Bar`, `Window` only for `RowMode::Window`. It replaces `config.rs`'s `fits_mode`.
  - `pub fn is_reserved(name: &LayoutName) -> bool`: true when any built-in has that `key()`.
  - `pub fn default_layout() -> Layout`: the built-in Default, cloned. It `expect`s the embedded file (Step 1's tests guarantee it reads). `Layout::default_layout()` and `LayoutEntry::built_in()` go.
  - `LayoutError` keeps `Reserved`, `NotFound`, `Io`.
- In `builtin.rs`:
  - `pub(super) const FILES: &[(&str, &str)]`: `("default.json", include_str!("builtin/default.json"))`, then the mirrored one. Within a category, built-ins list in this order.
  - `pub(super) fn all() -> &'static [Layout]`, read once through a `LazyLock`. A file that does not read is skipped with `warn!("[layouts] built-in {file}: {reason}")`.
  - `Layout::built_in_from_json(raw: &str, scope: &str) -> Result<Layout, String>`:
    - it takes each `row.instances[i].config` object (an empty map when absent) as `named[i]`, then reads the rest with `from_json_lossy`;
    - it returns `Err` when there is no `category` or when the read row has fewer instances than the file;
    - it drops a `placement` with a warning (built-ins never move the bar).
- File shape (`default.json`; the mirrored one has `"name": "Default mirrored"` and the kinds reversed). No ids, widths or configs:
  ```json
  {"name": "Default", "category": "overview", "fits": "both", "row": {"instances": [
    {"kind": "spectrogram", "enabled": true}, {"kind": "spectrum", "enabled": true},
    {"kind": "waveform", "enabled": true}, {"kind": "oscilloscope", "enabled": true},
    {"kind": "stereometer", "enabled": true}, {"kind": "loudness", "enabled": true}]}}
  ```
- **How `LayoutStore` changes:**
  - `list()`: the built-ins in `FILES` order, except one whose key an own layout holds (logged as `warn!("[layouts] {path} holds \"{name}\"; hiding the built-in of that name")`), then the own layouts by key.
  - `find()`: an own layout first, else a built-in.
  - `save()`: still `Err(Reserved)` for any built-in name.
  - `delete()`: no longer refuses reserved names. It deletes the own files holding the key, and returns `NotFound` when none does, built-in name or not.
  - `read_own()`: no longer skips files with a reserved name.
- `apply_layout`'s Default special case (removed in Task 2) narrows meanwhile to `layout.named.is_some() && layout.name.key() == "default"`, so Default mirrored and an own "Default" install their rows.
- The app's `delete_layout`: it looks the name up with `find`. A `BuiltIn` result shows `"<name>" is a built-in layout`; an `Own` one asks the confirm; nothing found shows `layout "<name>" no longer exists`.

- [ ] **Step 1: Write the failing tests** in `layouts.rs`'s `tests`:
  - `every_built_in_reads_with_a_category_and_no_placement`: every `FILES` entry gives `Ok` from `built_in_from_json`, with `category.is_some()`, `placement == None`, and `named.0.len() == row.instances.len()`. `all().len() == FILES.len()`, and no two built-ins share a `key()`.
  - `the_starter_built_ins_are_default_and_default_mirrored`: `find("default")` has `LayoutSource::BuiltIn`, kinds `DEFAULT_ORDER`, every instance shown, `width == None`, every named map empty, `Fits::Both` and `Some(Category::Overview)`. `find(" DEFAULT MIRRORED ")` is the same with the kinds reversed.
  - `categories_are_in_the_spec_order`: the labels of `Category::ALL` are `["Overview", "Stereo", "Loudness", "Frequencies", "Dynamics", "Solo", "Listening"]`.
  - `a_built_in_without_a_category_or_with_a_bad_instance_is_refused`: the Default JSON without `category` gives `Err`; with one kind replaced by `"nope"`, it gives `Err`.
  - `every_built_in_name_is_reserved`: `save` of "default mirrored" gives `Err(Reserved)` and writes no file.
  - `an_own_layout_named_like_a_built_in_wins` (replaces `an_own_file_named_default_is_skipped_and_kept`):
    - write an own file named "Default mirrored" with `fits: "window"`;
    - `list()` holds one entry with that key, `Own`, after the `BuiltIn` Default, and `find("default mirrored")` returns the own one;
    - `delete` of that name is `Ok`, and `find` then returns the `BuiltIn` again.
  - Update:
    - `default_is_reserved_in_any_case`: compare the rows' kinds, not their ids;
    - `own_layouts_are_listed_after_default_by_name`: `["Default", "Default mirrored", "Alpha", "mid", "zebra"]`;
    - `a_broken_file_is_skipped_and_kept`: `list().len() == all().len()`;
    - `delete_removes_the_file`: deleting "Default" gives `Err(NotFound)`.
  - In `config.rs`, `layouts_that_fit_the_mode_come_first` calls `Fits::suits` through the existing ordering. Task 6 replaces that ordering.
- [ ] **Step 2: Run them to see them fail:** `cargo test layouts::` gives compile errors.
- [ ] **Step 3: Implement** the module, the files, the store changes and the struct-literal updates listed under Files.
- [ ] **Step 4: Run** `cargo test layouts::`, then the full gate.
- [ ] **Step 5: Commit:** "Embed built-in layouts with categories; an own layout of the same name wins".

### Task 2: Partial built-ins, and Default through the generic path

**Files:**
- Modify: `src/persistence/visuals.rs` (`inherit_row`, `VisualConfig::with_fields`; delete `reset_row` and its three tests)
- Modify: `src/persistence/layouts.rs` (`apply_layout`; the moved tests)
- Modify: `src/ui/app.rs` (remove `RowEdit::Reset`; add `reset_layout`), `src/ui/app/message.rs`, `src/ui/app/windowing.rs`

**Interfaces:**
- Consumes: `Layout.named`, `default_layout()` (Task 1).
- Produces:
  - `VisualConfig::with_fields(self, named: &Map<String, Value>, scope: &str) -> Self`, in the `visual_configs!` macro. It returns `self` untouched for an empty map. Otherwise it reads the named fields over `self` with `lossy::read(Value::Object(named.clone()), scope, settings, $settings::read_fields)`, so an unknown or invalid named field keeps the inherited value, with the usual warning.
  - `VisualSettings::inherit_row(&self, mode: RowMode, template: &VisualRow, named: &[Map<String, Value>]) -> VisualRow`. Each template instance keeps its kind, `enabled`, `width` and order. Its settings and pop-out size come from one source per kind, the same for every copy:
    1. `row(mode).first_of(kind)`: its `config` and its pop-out `width`/`height`;
    2. else `last_settings[kind]`, with the template's pop-out size;
    3. else `VisualConfig::default_for(kind)`.

    Then `config = source.with_fields(&named[i], &format!("layout.row.instances[{i}].config"))`, and `popped_out` is false.
  - `apply_layout`: no special case. The row it installs is `inherit_row(mode, &layout.row, &named.0)` when `layout.named` is `Some`, else `layout.row`. It is computed **before** `install_row` empties the row.
  - `UiApp::reset_layout(&mut self) -> Task<Message>` = `edit_row(mode in use, RowEdit::Apply(Box::new(default_layout()), ApplyTarget::InUse))`. `ConfigMessage::ResetLayout` and `MenuChoice::ResetLayout` call it. `RowEdit::Reset` and `VisualSettings::reset_row` are deleted, and the docs of `edit_row` and `RowEdit` are updated.
- What Reset now gives, which these tests pin: one of each type in `DEFAULT_ORDER`, **all shown**, `width: None`, docked, each with the settings and pop-out size of the first instance of its type, and fresh ids.

- [ ] **Step 1: Write the failing tests** in `layouts.rs`'s `apply` module. Move the three `reset_row` tests here, reworked to apply `default_layout()` with `ApplyTarget::InUse` in window mode:
  - `default_keeps_each_type_once_with_its_settings`, from `reset_row_keeps_each_type_once_with_its_settings`, same setup:
    - kinds are `DEFAULT_ORDER`, all shown, no widths;
    - the hidden spectrum comes back shown, with pop-out `(640, 360, false)`;
    - the stereometer has the tuned copy's config, since that copy came first;
    - the removed waveform comes back with the default config;
    - the bar row is unchanged, and every id is at least the old `next_id`.
  - `default_brings_a_removed_type_back_with_its_settings`, from `a_reset_after_a_removal_brings_the_type_back_with_its_settings`, plus the never-seen loudness starting from its defaults.
  - Replace `the_default_layout_applies_as_reset` with `default_mirrored_is_default_reversed`: apply Default to one copy of a tuned row and Default mirrored to another → the configs per kind are equal, and the kinds are reversed.
  - `a_partial_built_in_inherits_from_one_source_per_type`: a built-in-shaped `Layout` (`named: Some`) with two stereometers, `named = [{"mode": "dot_cloud"}, {}]`, and one spectrum `{"bar_count": 32}`. For each source in turn:
    1. the row's first shown stereometer has `flip: false`; a hidden one before it has `scale` changed;
    2. only the hidden one is left;
    3. none is left, and `last_settings[Stereometer]` has `flip: false`;
    4. nothing is known: the defaults.

    Check that both copies carry the source's other fields, that copy 0 has `mode: DotCloud`, that copy 1 has the source's `mode`, and that the spectrum has `bar_count: 32` with the row spectrum's other fields.
  - `an_invalid_named_field_keeps_the_inherited_value`: `{"bar_count": "lots"}` over a spectrum tuned to 48 → 48.
  - `every_named_field_of_a_built_in_takes_effect`: for every built-in, every `(key, value)` of `named[i]` applied over the defaults equals `serde_json::to_value(config)[key]`. It guards part 2's files.
- [ ] **Step 2: Write the failing app tests** in `message.rs`'s `instance_tests::layouts`:
  - Rewrite `applying_default_is_reset`: `ApplyLayout("Default")` and `ConfigMessage::ResetLayout` give equal `data`.
  - `reset_uses_the_built_in_even_when_shadowed`: save an own file named "Default" (written straight to the folder; `save` refuses the name) holding two kinds. `ResetLayout` gives six kinds in `DEFAULT_ORDER`, while `ApplyLayout("Default")` gives the own two.
  - Replace the two `app.edit_row(_, RowEdit::Reset)` calls with `app.reset_layout()`. `ctrl_z_undoes_a_reset_alone` and the message-level `a_reset_after_a_removal_brings_the_type_back_with_its_settings` must pass unchanged.
- [ ] **Step 3: Run them to see them fail:** `cargo test layouts::`.
- [ ] **Step 4: Implement.**
- [ ] **Step 5: Run** `cargo test layouts::` and `cargo test instance_tests`, then the full gate.
- [ ] **Step 6: Commit:** "Lay built-ins over the user's settings; Reset applies the built-in Default".

### Task 3: Restore previous, the layout on show, and the dice

**Files:**
- Modify: `src/persistence/layouts.rs` (`RowSnapshot`, `dice`)
- Modify: `src/ui/app.rs` (state, `edit_row`, `RowEdit::RestorePrevious`, methods), `src/ui/app/message.rs` (messages and tests)

**Interfaces:**
- Produces, in `persistence::layouts`:
  - `#[derive(Debug, Clone, PartialEq)] pub struct RowSnapshot { pub mode: RowMode, pub row: VisualRow, pub placement: Option<BarPlacement> }`.
    - `RowSnapshot::take(settings: &UiSettings, mode: RowMode) -> Self`: the placement is `Some` (bar height, alignment, monitor) only for `RowMode::Bar`.
    - `RowSnapshot::restore(&self, settings: &mut UiSettings, connected: &[String]) -> Applied`:
      - it calls `install_row(self.mode, &self.row)`, so ids are fresh, pop-outs docked, and `last_settings` is not rolled back;
      - for the bar it sets the placement, keeping an absent monitor exactly as `apply_layout` does, through one shared private helper;
      - it never touches `bar.enabled`.
  - `pub fn dice<'a>(entries: &'a [LayoutEntry], mode: RowMode, shown: Option<&LayoutName>, roll: u64) -> Option<&'a LayoutEntry>`:
    - candidates are the `BuiltIn` entries whose `fits.suits(mode)`, in list order, without the one whose key is `shown`'s;
    - when that leaves none, the fitting built-ins themselves;
    - it picks `candidates[roll % len]`, and returns `None` when nothing fits.
- Produces, in `ui::app`:
  - `struct PreviousLayout { snapshot: RowSnapshot, shown: Option<LayoutName> }` and `struct ShownLayout { name: LayoutName, mode: RowMode, row: VisualRow }`, both `Debug, Clone, PartialEq`.
  - `UiApp` fields `previous_layout: Option<PreviousLayout>` and `shown_layout: Option<ShownLayout>`, both `None` at start.
  - `fn shown_in(&self, mode: RowMode) -> Option<&LayoutName>`: the name only while `shown_layout.mode == mode` and that row in the settings still equals `shown_layout.row`. So any other edit forgets it: a row edit, a settings change, an undo, a pop-out. A restart forgets it too.
  - `fn can_restore_layout(&self) -> bool` = `previous_layout.is_some()`.
  - `RowEdit::RestorePrevious(Box<PreviousLayout>)`.
  - **Recording in `edit_row`:** for `Apply` and `RestorePrevious` only, inside the one `settings_handle.edit`:
    1. take `RowSnapshot::take(s, to)` of the row about to be replaced. For `Apply`, `to` comes from `apply_outcome`; for `RestorePrevious`, it is `snapshot.mode`;
    2. apply it, or `restore` it;
    3. after the edit:
       - `previous_layout = Some(PreviousLayout { snapshot, shown })`, where `shown` is the old `shown_layout`'s name when its mode and row equal the snapshot's;
       - `shown_layout` becomes `ShownLayout { name, mode: to, row: <row of to now> }`, where `name` is `layout.name` for `Apply` and the restored `shown` for `RestorePrevious` (with `None`, `shown_layout = None`);
    4. the `before`, `mode` and history logic is the snapshot's row and mode, so both edits count as layout changes for Ctrl+Z, which keeps its 3a behaviour.

    Every apply source goes through here: page, menu, dice, Reset and handover.
  - `fn restore_previous(&mut self) -> Task<Message>`: it takes `previous_layout` and calls `edit_row(snapshot.mode, RowEdit::RestorePrevious(..))`. With nothing to restore it does nothing.
  - `fn roll_dice(&mut self, roll: u64) -> Task<Message>`:
    - it calls `dice(&self.layouts.list(), mode in use, self.shown_in(mode in use), roll)` and applies the result with `ApplyTarget::InUse`;
    - with `None` it shows the note `no ready-made layout fits the bar` (or `the window`).
  - `fn dice_roll() -> u64`: `std::hash::RandomState::new().hash_one(Instant::now())`. No new dependency.
  - `Message::RandomLayout` → `roll_dice(dice_roll())`; `Message::RestorePreviousLayout` → `restore_previous()`.
- A first launch with `--layout` (`cli::prepare_launch`, before the app exists) records nothing.

- [ ] **Step 1: Write the failing pure tests** in `layouts.rs`:
  - `a_snapshot_restores_row_and_placement`: take a bar snapshot, apply a placed layout, then restore → the bar row's shape (ids zeroed, pop-outs docked) and `height`, `alignment` and `monitor` are equal to before, and `bar.enabled` is unchanged. With the monitor not connected → `MonitorAbsent`, and the monitor is kept.
  - `the_dice_picks_a_fitting_built_in_never_the_one_shown`: entries are built-ins A (Both), B (Bar) and C (Window), plus an own D (Both). In bar mode, with A shown, for `roll` in 0..10 the result is always B. With nothing shown, rolls 0 and 1 give A and B. D never comes.
  - `the_dice_with_one_fitting_built_in_applies_it`: only A fits and A is shown → A. Nothing fits → `None`.
- [ ] **Step 2: Write the failing app tests** in `instance_tests::layouts`. Start from bar mode with height 80, `Top`, monitor `None`, and a tuned four-block row:
  - `restore_previous_undoes_each_apply_source`: for each source, apply it, then send `Message::RestorePreviousLayout` → the row's shape and the bar's placement equal the start. The sources:
    - the page's `ApplyLayout("Default mirrored")`;
    - `Message::RandomLayout`;
    - `ConfigMessage::ResetLayout`;
    - an own bar layout with placement 120/`Bottom` through `ApplyLayout`;
    - on Windows, the `hand_over` helper.
  - `restoring_twice_toggles`: apply Default mirrored, restore, restore → the row is Default mirrored's again, and `shown_in(Bar)` is "Default mirrored".
  - `nothing_to_restore_changes_nothing`: a fresh app → `!can_restore_layout()`, and `RestorePreviousLayout` adds no write.
  - `restore_never_switches_mode`: window mode, then an `Apply(bar layout, Launch)` switches to the bar; set `bar.enabled = false` through `settings_handle.edit`; restore → still window mode, the bar row and placement are back as before the launch, and the window row is unchanged.
  - `the_shown_layout_is_forgotten_by_any_other_edit`: after `ResetLayout`, `shown_in(mode)` is "Default". After a `RemoveRequested`, it is `None`. Apply again, then change one instance's config through `settings_handle.edit` → `None`.
  - `the_dice_alternates_between_the_starter_built_ins`: after `ResetLayout`, `roll_dice(n)` for n in 0..6 alternates "Default mirrored", "Default", …. An own layout fitting the mode is never applied.
- [ ] **Step 3: Run them to see them fail:** `cargo test layouts::` and `cargo test instance_tests::layouts`.
- [ ] **Step 4: Implement.**
- [ ] **Step 5: Run them**, then the full gate.
- [ ] **Step 6: Commit:** "Remember what each layout replaced: Restore previous and the dice".

### Task 4: Grouping and the right-click menu's Layouts page

**Files:**
- Modify: `src/persistence/layouts.rs` (`LayoutGroup`, `grouped`)
- Modify: `src/ui/app/context_menu.rs`, `src/ui/app/windowing.rs`, `src/ui/app/message.rs`

**Interfaces:**
- Produces, in `persistence::layouts`:
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum LayoutGroup { Mine, Category(Category) }` with `label(self) -> &'static str` (`"My layouts"`, else the category's label).
  - `pub fn grouped(entries: &[LayoutEntry], mode: RowMode) -> Vec<(LayoutGroup, Vec<&LayoutEntry>)>`:
    - `Own` entries go in `Mine`;
    - a built-in goes in its category (one without a category goes in Overview, with a warning; Task 1's tests make that unreachable);
    - groups come `Mine` first, then `Category::ALL` order, and empty ones are left out;
    - inside a group, those that `suit(mode)` come first, then by `key()`.
- In `context_menu.rs`:
  - `MenuChoice` becomes `#[derive(Debug, Clone, PartialEq, Eq)]` (no longer `Copy`). It gains `LayoutsPage`, `Back`, `LayoutGroup(LayoutGroup)`, `ApplyLayout(String)`, `RandomLayout` and `RestorePrevious`.
  - `closes_menu(&self)` is false for `AddList`, `LayoutsPage`, `Back` and `LayoutGroup(_)`.
  - `pub(super) enum MenuPage { Main, Layouts }`.
  - `MenuState` gains `page: MenuPage`, `layouts: Vec<(LayoutGroup, Vec<String>)>`, `open_group: Option<LayoutGroup>` and `can_restore: bool`.
  - `pub(super) fn menu_layouts(entries: &[LayoutEntry], mode: RowMode) -> Vec<(LayoutGroup, Vec<String>)>`: `grouped` keeping only the layouts that suit `mode`, with groups left empty dropped.
  - `Line::Greyed(String)`: drawn like an item, with `theme::weak_text_style` and no `on_press`. The test helper `pub(super) fn greyed(state) -> Vec<String>` sits beside `entries`.
- **`lines(state)` on the main page:** the layout block becomes:
  - `EditLayout`;
  - `Item(LayoutsPage, "Layouts ›")`;
  - `Item(RandomLayout, "Random layout")`;
  - `Item(RestorePrevious, "Restore previous layout")`, or `Greyed("Restore previous layout")` when `!can_restore`;
  - `ResetLayout`;
  - `SaveLayout`.
- **`lines(state)` on the Layouts page:**
  - `Item(Back, "‹ Back")`, then a separator;
  - per group, `Item(LayoutGroup(g), g.label(), Mark::Fold(open_group == Some(g)))`;
  - under the open group only, `Item(ApplyLayout(name), name, Mark::Nested)`.

  Rows stay top-down in a flipped menu.
- In `windowing.rs`:
  - generalize `toggle_menu_add_list` into `fn change_menu(&mut self, change: impl FnOnce(&mut MenuState)) -> Task<Message>`, which mutates the state and then resizes and refits as today;
  - `show_context_menu` sets `page: Main`, `layouts: Vec::new()`, `open_group: None` and `can_restore: self.can_restore_layout()`.
- **What `on_menu_choice` does:**
  - `LayoutsPage` fills `layouts` from `menu_layouts(&self.layouts.list(), mode in use)`, then sets `page = Layouts`, `open_group = None` and `add_open = false`;
  - `Back` sets `page = Main`;
  - `LayoutGroup(g)` opens `g` and closes any other, or closes `g` if it was open;
  - `ApplyLayout(name)` calls `apply_named_layout(&name)`;
  - `RandomLayout` calls `roll_dice(dice_roll())`;
  - `RestorePrevious` calls `restore_previous()`.
- Fix the uses of `Copy` in tests: `.copied()` becomes `.cloned()`.

- [ ] **Step 1: Write the failing tests:**
  - In `layouts.rs`, `grouping_puts_mine_first_then_categories_fitting_first`:
    - own "zeta" (Window) and own "Alpha" (Both), plus the built-ins;
    - in bar mode → `[(Mine, ["Alpha", "zeta"]), (Category(Overview), ["Default", "Default mirrored"])]`;
    - with no own layouts → no `Mine` group.
  - In `context_menu.rs` tests:
    - `the_layout_entries_come_in_order`: on the main page with `can_restore`, the labels include, in this order, `Edit layout`, `Layouts ›`, `Random layout`, `Restore previous layout`, `Reset layout`, `Save current layout as…`. Without it, `Restore previous layout` is in `greyed` and not in `entries`, and the menu's height is the same.
    - `the_layouts_page_has_back_and_one_open_group`: groups Mine ["A"] and Overview ["Default", "Default mirrored"].
      - With Overview open, the choices are `Back`, `LayoutGroup(Mine)`, `LayoutGroup(Category(Overview))`, `ApplyLayout("Default")`, `ApplyLayout("Default mirrored")`.
      - With none open, two rows fewer.
    - `menu_layouts_lists_only_what_fits`: an own `Fits::Window` layout is absent in bar mode, and its group too when that leaves it empty.
    - Extend `only_the_add_list_toggle_keeps_the_menu_open` with the page choices.
  - In `message.rs` (Windows), using `open_menu` and `pick`:
    - `the_menu_page_applies_a_layout_and_closes`:
      - pick `LayoutsPage` → the menu stays open on `MenuPage::Layouts`;
      - pick `LayoutGroup(Category(Overview))`, then `LayoutGroup(Mine)` → `open_group == Some(Mine)`;
      - pick `ApplyLayout("Default mirrored")` → the menu is closed and the kinds are reversed;
      - pick `RestorePrevious` (after reopening) → the row is back.
    - `the_menu_rolls_the_dice`: pick `RandomLayout` → `shown_in(mode)` is a built-in's name.
- [ ] **Step 2: Run them to see them fail:** `cargo test context_menu::` and `cargo test layouts::grouping`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them**, then the full gate.
- [ ] **Step 5: Commit:** "Add the menu's Layouts page, Random layout and Restore previous layout".

### Task 5: Rename

**Files:**
- Modify: `src/persistence/layouts.rs` (`LayoutStore::rename`, `LayoutError::Taken`)
- Modify: `src/ui/app.rs` (`rename_layout`), `src/ui/app/message.rs`, `src/ui/config.rs` (rename state, messages, the field's button)

**Interfaces:**
- Produces:
  - `LayoutError::Taken`: another of the user's layouts has that name.
  - `LayoutStore::rename(&self, from: &LayoutName, to: &LayoutName) -> Result<(), LayoutError>`:
    1. `Reserved` if `is_reserved(to)`;
    2. `NotFound` if no own file holds `from`'s key;
    3. `Taken` if an own layout holds `to`'s key and that key differs from `from`'s;
    4. otherwise it writes the layout (the newest file holding `from`) with `name = to` to `free_path(to)`, atomically as `save` does, then removes every other file holding `from`'s key.

    The content is unchanged but for the name. It never replaces another layout.
  - `ConfigPage`:
    - gains `renaming: Option<String>`, the old name;
    - `start_rename(&mut self, name: &str)` puts `name` in the name field and sets `renaming`;
    - `finish_rename(&mut self)` empties the field and clears `renaming`;
    - `renaming(&self) -> Option<&str>`.
  - `ConfigMessage::RenameLayout(String)`: the page's button. The app calls `start_rename`, then returns `iced::widget::operation::focus(LAYOUT_NAME_INPUT)`.
  - `ConfigMessage::ConfirmRename(String)`: the field's submit or Save while renaming, handled by the app.
  - `ConfigMessage::CancelRename`: handled by the page, as `finish_rename`.
  - `UiApp::rename_layout(&mut self, to: &str)`. It takes `from` from `config_page.renaming()`, then calls `rename` and refreshes the list. Its notes:
    - `Ok`: `renamed "<from>" to "<to>"`, then `finish_rename`;
    - `Reserved`: `"<to>" is a built-in layout; pick another name`, and the rename stays open;
    - `Taken`: `a layout called "<to>" already exists`, and the rename stays open;
    - `NotFound`: `layout "<from>" no longer exists`, then `finish_rename`;
    - `Io`: `cannot rename layout "<from>"`.
  - **The page while renaming:**
    - the field's button reads **Save** and a **Cancel** button follows;
    - Save is disabled when the field is blank (`can_save_layout`);
    - outside a rename, the button reads `Save current layout as…` as today.

- [ ] **Step 1: Write the failing tests:**
  - In `layouts.rs`:
    - `rename_moves_the_file_and_keeps_the_content`: save "Reel EDM" (bar, placement, tuned row), then rename it to "Reel 2" → one file in the folder, `find("Reel 2").layout` equals the old layout with `name` changed, and `find("Reel EDM")` is `None`.
    - `rename_refuses_reserved_and_taken_names`:
      - to "default mirrored" → `Err(Reserved)`; to an existing own "B" → `Err(Taken)`; from "Nope" → `Err(NotFound)`;
      - every file stays byte-for-byte the same.
    - `renaming_to_another_case_is_allowed`: "reel edm" → "Reel EDM" gives `Ok`, one file, holding the new spelling.
    - `an_own_layout_with_a_built_in_name_can_be_renamed`: an own file "Default mirrored" renamed to "Mine" → `Ok`, and `find("default mirrored")` is the built-in again.
  - In `instance_tests::layouts`:
    - `rename_from_the_page`:
      - save "A", then send `RenameLayout("A")` → the name field holds "A";
      - type "B" (`LayoutNameInput`) and send `ConfirmRename("B")` → `find("B")` is own, `find("A")` is `None`, the field is empty, and the note is `renamed "A" to "B"`.
    - `a_taken_name_keeps_the_rename_open`: with "A" and "B" saved, `ConfirmRename("b")` while renaming "A" → both files unchanged, the note is `a layout called "b" already exists`, and `renaming()` is still `Some("A")`.
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them**, then the full gate.
- [ ] **Step 5: Commit:** "Rename a layout from the Layouts page".

### Task 6: The Layouts page: groups, schematics, Dice and Restore; README; the check

**Files:**
- Modify: `src/ui/visuals.rs` (`schematic_blocks`; `short_label` becomes `pub(in crate::ui)`)
- Modify: `src/visuals/registry.rs` (`pub(crate) fn min_width(kind)` from the macro's `$min_w`; `default_width_basis` becomes `pub(crate)`)
- Modify: `src/ui/widgets/pane_grid.rs` (`solve_widths` becomes `pub(crate)`)
- Modify: `src/ui/app/monitors.rs` (`pub(crate) fn widths() -> Vec<MonitorWidth>`)
- Modify: `src/ui/app.rs` (`connected_monitor_widths()`; `refresh_layouts`), `src/ui/config.rs`, `src/ui/app/message.rs` (`page` call and the new messages)
- Modify: `README.md`

**Interfaces:**
- Produces:
  - `pub(in crate::ui) fn schematic_blocks(row: &VisualRow, frame: iced::Size) -> Vec<(VisualKind, f32)>`, in `ui/visuals.rs`:
    - it takes the shown instances in order;
    - each spec is `(min_width(kind), instance.width or default_width_basis(kind), width_cap(kind) resolved at frame.height)`;
    - the widths are `solve_widths(specs, frame.width)`, in frame pixels.
  - `pub(in crate::ui) struct MonitorWidth { pub name: String, pub primary: bool, pub width: u32 }` in `config.rs`. `monitors::widths()` builds it from `scan()` (`rect.right - rect.left`, physical pixels). `app::connected_monitor_widths()` returns it on Windows and `Vec::new()` elsewhere.
  - `fn schematic_frame(data: &UiSettings, monitors: &[MonitorWidth]) -> iced::Size` in `config.rs`:
    - in bar mode, the width of the monitor named `bar.monitor`, else the primary's, else 1920, by `bar.height`;
    - in window mode, `main_window.width` by `main_window.height`.
  - `fn schematic_size(frame: Size) -> Size`: the frame scaled to fit `SCHEMATIC_MAX = Size::new(240.0, 72.0)`, keeping its proportions. Its height is floored at `SCHEMATIC_MIN_HEIGHT = 14.0`, so a label fits under a thin bar.
  - `fn layout_schematic<'a>(row: &VisualRow, frame: Size) -> Element<'a, ConfigMessage>`:
    - a row of fixed-width, clipped, bordered blocks, each `schematic_blocks` width times the scale;
    - each block labelled with `short_label(kind)` at `theme::SMALL_TEXT_SIZE`, `Wrapping::None`.

    Colours and the label's clipping are the builder's.
  - `ConfigPage::set_layouts(&mut self, layouts: Vec<LayoutEntry>, monitors: Vec<MonitorWidth>)`. The frame is computed at view time from the current settings, so a mode switch shows at once.
  - `ConfigPage::page` gains `can_restore: bool`.
  - `ConfigMessage::RandomLayout` and `RestorePreviousLayout` map to Task 3's messages.
- **`render_layouts_card`:**
  - at the top, `Random layout` and `Restore previous layout` buttons, the second disabled when `!can_restore`;
  - then, per `grouped(&self.layouts, mode)`, a heading with the group's label and the group's entries;
  - each entry shows the name, `layout_schematic`, the fits chip, Apply, and for `Own` entries Rename and Delete;
  - the existing delete and replace confirms stay where they are;
  - `layouts_in_order` and its test go, replaced by `grouped`'s test (Task 4).
- **README** (under "Usage", a `### Layouts` section before "Launching with a layout"; update the two right-click menu descriptions, lines about "reset layout", to name the layouts):
  - the menu's **Layouts ›** page: groups, one open at a time, only the layouts that fit the mode in use;
  - **Random layout**: a ready-made layout fitting the mode, never the one on show; your own layouts are never picked;
  - **Restore previous layout**:
    - it puts back the row, and in the bar its height, edge and monitor, that the last layout (page, menu, dice, Reset, `--layout`) replaced;
    - one level, back and forth, until Sightline closes;
    - it never switches between bar and window;
    - Ctrl+Z in layout mode still undoes row changes only;
  - **Settings → Layouts**:
    - My layouts first, then the categories;
    - a sketch of each layout at the mode's proportions;
    - Rename and Delete for your own;
  - ready-made layouts are read-only and their names are reserved. An own layout already holding such a name keeps priority, and `--layout` finds it;
  - Reset layout applies **Default**. It shows every visual once, in the default order, and keeps each one's settings;
  - change "**Default** is built in" to "**Default** and **Default mirrored** are built in".

- [ ] **Step 1: Write the failing tests:**
  - In `ui/visuals.rs`:
    - `schematic_blocks_leave_hidden_instances_out`: the default row with the oscilloscope hidden, at 1920×100 → five blocks in order, summing to 1920 within 0.01, with loudness at 140 and stereometer at 150.
    - `every_built_in_fits_a_100_px_bar_and_the_window`:
      - every built-in that suits the bar, at 1920×100, gets every block at least `min_width(kind) - 0.01`;
      - every built-in that suits the window, at 1200×520, likewise.
  - In `config.rs` tests:
    - `the_schematic_frame_follows_the_mode`: monitors A (primary, 2560) and B (1920).
      - With bar monitor "B" → 1920×height; unset → 2560; "Gone", with no primary in the list → 1920.
      - In window mode → `main_window` width × height.
    - `schematic_sizes_keep_proportions_within_bounds`: 1200×520 → height 72 and width ≈ 166.15; 1920×100 → width 240 and height 14 (floored).
  - In `instance_tests::layouts`, `the_page_buttons_roll_and_restore`:
    - `ConfigMessage::RandomLayout` applies a built-in, so `shown_in` is `Some`;
    - `ConfigMessage::RestorePreviousLayout` brings the row back.
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement the page and the README.**
- [ ] **Step 4: Run** the full gate.
- [ ] **Step 5: Commit:** "Group the Layouts page with sketches, dice and restore; document layouts".
- [ ] **Step 6: The on-screen check, only with the user's explicit go.** Ask first, and say it opens Sightline's windows and needs no mouse or keyboard control from you.
  1. With the go, run the debug build with `OPENMETERS_SETTINGS_PAGE=layouts`, then with `OPENMETERS_SETTINGS_PAGE=menu`.
  2. The user looks at both: the groups, the sketches in bar and window mode, the greyed `Restore previous layout`, and the menu's page as it unfolds.
  3. The user clicks through Random layout, Restore previous layout and Rename themselves.
  4. Report what they saw. Change nothing on screen settings.
