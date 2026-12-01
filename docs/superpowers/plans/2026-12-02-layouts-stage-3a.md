# Layouts Stage 3a Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Save the current row as a named layout, apply or delete layouts from a new Layouts settings page, and launch Sightline with `--layout "<name>"`, handing the layout to a running instance with documented exit codes.

**Architecture:** A pure `persistence::layouts` module holds the layout model, its JSON files in `%APPDATA%\Sightline Meters\layouts\`, and the pure "apply a layout to settings" function. The app applies layouts through the existing single row-edit path (`UiApp::edit_row`). A small `cli` module parses the command line. `single_instance` grows a handover: a `WM_COPYDATA` message to the running instance's window and a deferred "on screen" signal through a named event.

**Tech Stack:** Rust 2024, iced 0.14, winit 0.30, the `windows` crate, serde_json.

**Spec:** `docs/superpowers/specs/2026-12-02-layouts-stage-3a-design.md`. Its parent is `docs/superpowers/specs/2026-11-29-visual-instances-and-layouts-design.md` (section 3).

## Global Constraints

- Code, comments and commit messages are in English. Commits carry no AI attribution (no Co-Authored-By line). Line endings are LF.
- Exit codes, verbatim:
  - 0: applied, or handed over and on screen;
  - 1: bad command line;
  - 2: unknown layout name, with the stderr message `unknown layout: "<name>"`;
  - 3: the running instance did not answer within the timeout;
  - 4: the saved monitor is not connected, so the layout was applied on the settings' monitor.
- Handover timeout: **2.5 s** (2500 ms) for the instance's answer and its "on screen" signal together. The existing `EXIT_WAIT_MS` (5 s) wait for a closing instance is unchanged and comes before it.
- A layout file is written only by "Save current layout as…" and removed only by Delete. Applying a layout never writes a layout file.
- Built-in layout names are reserved, compared case-insensitively after trimming. 3a ships one built-in layout: **Default**. Applying Default is exactly today's `RowEdit::Reset`.
- Applying a layout is one settings write, through `edit_row`. In layout mode it is recorded in the Ctrl+Z history, by stage 2's rules.
- A `--layout` that arrives mid-use wins:
  - it leaves layout mode, which cancels any gesture, closes the kind list and clears the history;
  - it dismisses an open "replace?" confirm as "no";
  - it leaves the text in the Layouts page's name field as it is.
- The bar's saved height changes only through the user's gesture or through applying a layout that holds a placement.
- `WM_CLOSE` still closes the app cleanly and releases the bar's strip. A plain second launch (no `--layout`) still brings the instance to the front and exits 0.
- Never launch the app, drive the mouse or keyboard, or open windows in tests or during implementation. The user is asked before any on-screen check (Task 8). Display settings are never changed; reading them is fine.
- `cargo fmt`, `cargo clippy --all-targets` (no warnings) and the full `cargo test` must be green. The known flaky upstream test `visible_bars_use_configured_modes_and_channel_aggregation` may be rerun once.

## Review Focus

1. **A layout saved after resizing in a bar's layout mode.** There the row is about 99 px narrower, because of the chips' reserve, so the stored width bases sum to the narrower row. The layout copies the bases verbatim, so at any width the applied row solves exactly as the saved row did, and at full width it matches what the row showed outside layout mode before saving. Pinned in Task 2.
2. **A layout file edited by hand, or broken.** Unknown kinds, a missing `instances` array, more than 16 instances or more than 8 shown: it loads lossily like `settings.json` (capped, defaults filled) or is skipped with a warning. It is never rewritten and never panics. Pinned in Task 1.
3. **Two layouts whose names differ only in case or spaces** ("reel edm" and "Reel EDM "). They are the same name: saving asks before replacing, and lookup finds the one file. Pinned in Task 1.
4. **The running instance is closing or hung when `--layout` arrives.** The launch never blocks past about 8 s and exits 3. Pinned in Task 6 through the pure timeout/answer mapping.
5. **`--layout` while the user is mid-gesture in layout mode.** The gesture is cancelled, nothing half-applied is published, and the bar ends full width with the layout's exact widths. Pinned in Task 7.

---

### Task 1: Layout model and files

**Files:**
- Create: `src/persistence/layouts.rs`
- Modify: `src/persistence.rs` or the module root that declares `persistence` submodules (add `pub mod layouts;`)
- Modify: `src/persistence/store.rs` (expose `pub(crate) fn config_dir() -> PathBuf` if it is private)

**Interfaces:**
- Produces:
  - `pub struct LayoutName(String)`, the trimmed display name. `LayoutName::new(&str) -> Option<Self>` refuses names that are empty after trimming. `fn key(&self) -> String` gives the lowercase form used for matching. `Display`.
  - `pub enum Fits { Bar, Window, Both }`, serialized `"bar" | "window" | "both"`.
  - `pub struct BarPlacement { pub height: BarHeight, pub alignment: BarAlignment, pub monitor: Option<String> }`.
  - `pub struct Layout { pub name: LayoutName, pub fits: Fits, pub placement: Option<BarPlacement>, pub row: VisualRow }`. `row` is serialized in exactly the shape `settings.json` uses for a row, and read with the same lossy reader (`VisualRow::from_value_lossy`, made `pub(crate)`).
  - `pub enum LayoutSource { BuiltIn, Own(PathBuf) }`.
  - `pub struct LayoutEntry { pub layout: Layout, pub source: LayoutSource }`.
  - `pub struct LayoutStore { dir: PathBuf }`:
    - `new(config_dir: &Path)` uses `<dir>/layouts`;
    - `list(&self) -> Vec<LayoutEntry>` returns Default first, then own layouts sorted by `key()`;
    - `find(&self, name: &str) -> Option<LayoutEntry>`;
    - `save(&self, layout: &Layout) -> Result<SaveOutcome, LayoutError>`;
    - `delete(&self, name: &LayoutName) -> Result<(), LayoutError>`.
  - `pub enum SaveOutcome { Created, Replaced }`.
  - `pub enum LayoutError { Reserved, NotFound, Io(String) }`. Replacing is not an error: the confirm happens in the UI before `save` is called.
  - `pub const DEFAULT_LAYOUT: &str = "Default";` and `pub fn is_reserved(name: &LayoutName) -> bool`.
- Default's `LayoutEntry` carries `row: VisualRow::default_row(..)`, `fits: Both` and no placement. Applying it is special-cased in Task 3 as `RowEdit::Reset`.

- [ ] **Step 1: Write the failing tests** in `layouts.rs`'s `#[cfg(test)] mod tests`, using `tempfile` dirs as the store tests do:
  - `a_saved_layout_reads_back_unchanged`: a bar layout with 3 instances (one hidden, custom widths, a non-default config on one) and a placement `{100, Top, Some("F24G3xTF")}` → `save` then `find("Reel EDM")` equals it, every field included.
  - `names_match_ignoring_case_and_spaces`: save "Reel EDM", then `find(" reel edm ")` returns it; saving "reel edm" again returns `Replaced` and leaves one file in the dir.
  - `default_is_reserved_in_any_case`: `save` of "default" and of " DEFAULT " returns `Err(Reserved)`; `list()[0]` is Default with `LayoutSource::BuiltIn`.
  - `a_broken_file_is_skipped_and_kept`: write `{not json` as `bad.json` → `list()` has Default only; the file bytes are unchanged afterwards.
  - `an_oversized_row_is_capped_like_settings`: a file with 20 instances, 10 shown → it loads with 16 instances and 8 shown, matching `VisualRow::from_value_lossy`'s rules.
  - `the_newer_of_two_same_name_files_wins`: two files with name "A" and different `fits`, the second with a later modification time → `find("A")` returns the later one.
  - `delete_removes_the_file`: after save then delete, `find` is `None`; deleting Default is `Err(Reserved)`; deleting an unknown name is `Err(NotFound)`.
  - `file_names_are_safe`: a layout named `a/b:c*?"<>|` saves to a file inside `layouts/` (no sub-directory created) and reads back with its name intact.
- [ ] **Step 2: Run them to see them fail:** `cargo test layouts::` gives compile errors.
- [ ] **Step 3: Implement the module.**
  - File names come from the name: replace characters invalid on Windows with `_`, then add `.json`. Before writing, check whether an existing file already holds that `key()` and reuse its path, so a replace keeps one file.
  - Write atomically, the way `store.rs` writes `settings.json`.
  - Read every `*.json` in the dir. Skip what does not parse, with `tracing::warn!("[layouts] …")`.
- [ ] **Step 4: Run the tests to see them pass:** `cargo test layouts::`.
- [ ] **Step 5: Commit:** "Add layouts: a named row saved as a file".

### Task 2: Applying a layout to settings

**Files:**
- Modify: `src/persistence/layouts.rs`
- Modify: `src/persistence/visuals.rs` (one helper to install a row with fresh ids)
- Test: `src/persistence/layouts.rs`, plus one exactness test in `src/ui/widgets/pane_grid.rs` (it needs `solve_widths`)

**Interfaces:**
- Consumes: `Layout`, `BarPlacement`, `Fits` (Task 1); `UiSettings`, `VisualSettings`, `RowMode`.
- Produces:
  - `pub enum ApplyTarget { InUse, Launch }`. `InUse` comes from the page and applies to the mode in use. `Launch` comes from `--layout` and may switch the mode by `fits`.
  - `pub enum Applied { Done, MonitorAbsent }`.
  - `pub fn apply_layout(settings: &mut UiSettings, layout: &Layout, target: ApplyTarget, connected: &[String]) -> (RowMode, Applied)`. It returns the mode whose row it replaced. It is pure; `connected` is the list of connected monitor names (the same identifiers `bar.monitor` holds).
  - `VisualSettings::install_row(&mut self, mode: RowMode, row: &VisualRow)` replaces the row of `mode` with a copy of `row`:
    - every instance gets a fresh id from `new_id()`;
    - every pop-out is docked (`popped_out: false`);
    - the instances that leave the row update `last_settings`, as `remove` does.

**The rules `apply_layout` follows (from the spec):**
- The Default layout (`is_reserved(&layout.name)`) applies through `VisualSettings::reset_row` instead of `install_row`, exactly like today's Reset. It has no placement and fits both.
- With `ApplyTarget::Launch`:
  - a layout that fits only the bar sets `bar.enabled = true`;
  - one that fits only the window sets it to false;
  - one that fits both leaves it alone.
  - `ApplyTarget::InUse` never changes the mode.
- The row of the resulting mode is replaced through `install_row`.
- When the resulting mode is the bar and the layout has a placement:
  - `bar.height` and `bar.alignment` come from the placement;
  - `bar.monitor` comes from the placement if its monitor is in `connected` (or is `None`). Otherwise `bar.monitor` is left unchanged and the result is `MonitorAbsent`.
- When the resulting mode is the window, the placement is ignored.

- [ ] **Step 1: Write the failing tests:**
  - `launch_switches_to_the_bar_for_a_bar_layout`: settings in window mode plus a `Fits::Bar` layout with placement `{100, Top, Some("A")}`, `connected = ["A"]` → `bar.enabled`, height 100, Top, monitor "A", `Applied::Done`, and the bar row equals the layout's row except for ids and pop-outs.
  - `in_use_never_switches_modes`: the same layout with `InUse` while in window mode → still window mode, the window row replaced, `bar` settings untouched.
  - `an_absent_monitor_keeps_the_settings_monitor`: `connected = ["B"]`, settings monitor "B" → monitor stays "B", height and alignment applied, `MonitorAbsent`.
  - `ids_are_fresh_and_popouts_docked`: the layout's ids collide with existing ones and some instances are popped out → after applying, every id is unique and greater than or equal to the old `next_id`, and none is popped out.
  - `instances_that_leave_feed_last_settings`: the current row has a spectrum with a custom config and the layout has no spectrum → `last_settings[Spectrum]` equals that config.
  - `applying_writes_no_layout_file`: apply from a store dir, then check the dir's file list and modification times are unchanged.
- [ ] **Step 2: Write the exactness tests** in `pane_grid.rs`'s test module, named `a_saved_bar_row_reapplies_to_the_pixel`:
  - Use a 4-block bar row at height 100: spectrum, loudness (fixed width), spectrogram, stereometer (capped). Give it width bases whose solve at `available = 1920.0` puts the boundary between blocks 2 and 3 at 960.0, within 0.01.
  - Round-trip the row through `Layout` save, load and `install_row`. Solving the installed row's specs at 1920 gives the same widths, so the boundary is still at 960 within 0.01.
  - Repeat with bases published by a drag in layout mode: solved widths at `1920.0 - 99.0`, stored as bases. After the round trip, the solve at 1920 equals the solve of the original row at 1920.
  - At scale 1.25 (1536 logical px), the physical edges, computed as logical × 1.25 and rounded, are identical before and after the round trip.
- [ ] **Step 3: Run the tests to see them fail:** `cargo test layouts:: a_saved_bar_row`.
- [ ] **Step 4: Implement** `install_row` and `apply_layout`.
- [ ] **Step 5: Run the tests to see them pass**, then the full `cargo test`.
- [ ] **Step 6: Commit:** "Apply a layout to the settings: row, bar placement and mode".

### Task 3: Layouts in the app: apply, save, delete through one path

**Files:**
- Modify: `src/ui/app.rs` (`RowEdit`, `edit_row`, state for pending confirms)
- Modify: `src/ui/app/message.rs` (new messages, and tests in `instance_tests`)
- Modify: `src/ui/app/monitors.rs` (expose `pub(crate) fn connected_names() -> Vec<String>`, built from `scan()`; on non-Windows it returns an empty list)

**Interfaces:**
- Consumes: `LayoutStore`, `apply_layout`, `ApplyTarget`, `Applied` (Tasks 1 and 2).
- Produces:
  - `RowEdit::Apply(Box<Layout>, ApplyTarget)` in `edit_row`:
    - it calls `apply_layout`, which handles Default as Reset, inside the single `settings_handle.edit`;
    - it counts as a layout change for the history, and `before` is the row of the mode it replaced;
    - `MonitorAbsent` shows the toast `saved monitor not connected; using <monitor or "the default monitor">`.
  - `RowEdit::Reset` keeps its current behaviour. The settings window's "Reset layout" and the menu's entry stay wired as they are; they are now documented as applying Default.
  - `UiApp.layouts: LayoutStore`, built from the settings handle's config dir.
  - New messages (variant names are the builder's):
    - **apply a named layout from the page:** looks the name up again at click time, and a vanished name shows a toast;
    - **save the current row under a name:** builds a `Layout` from the mode in use:
      - its `row` is a clone of that row;
      - `fits` matches the mode;
      - for the bar, `placement` comes from `bar.height`, `bar.alignment` and `bar.monitor`;
    - **confirm a replace;**
    - **cancel the confirm;**
    - **delete a layout;**
    - **confirm the delete.**
  - Saving:
    - a reserved name shows the toast `"<name>" is a built-in layout; pick another name`;
    - an existing own name sets a pending "replace?" state and writes nothing until it is confirmed;
    - a successful save shows `saved layout "<name>"`.

- [ ] **Step 1: Write the failing tests** in `message.rs`'s `instance_tests`, using the existing `app(...)` fixture and a temp config dir:
  - `applying_a_layout_is_one_write_and_undoable_in_layout_mode`: in layout mode, apply a 2-instance layout → `writes()` grows by 1, the row has those 2 kinds, and Ctrl+Z (the existing undo message) brings the previous row back.
  - `applying_default_is_reset`: applying Default and sending `RowEdit::Reset` give equal rows.
  - `saving_takes_the_mode_in_use_with_its_placement`: bar mode, height 100, Top, monitor "X", then save "Reel EDM" → the stored file has `fits: Bar`, that placement, and a row equal to the bar row.
  - `saving_over_an_own_layout_asks_first`: save "A", change the row, save "A" again → the file is unchanged while the confirm is pending; after the confirm it holds the new row; after a cancel it does not.
  - `a_reserved_name_is_refused_with_a_note`: save "default" → no file, and the refusal toast is shown.
  - `changing_the_row_never_rewrites_a_layout`: save "A", then drop, resize and remove → the file's bytes are unchanged.
  - `delete_asks_then_removes`.
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** Keep `edit_row` the only place where the row changes.
- [ ] **Step 4: Run them to see them pass**, then the full `cargo test`.
- [ ] **Step 5: Commit:** "Apply, save and delete layouts through the row-edit path".

### Task 4: The Layouts page and the menu entry

**Files:**
- Modify: `src/ui/config.rs` (`ConfigTab::Layouts`, the sidebar entry after Appearance, the page view, `ConfigMessage` variants mapped to Task 3's messages)
- Modify: `src/ui/app/context_menu.rs` (`MenuChoice::SaveLayout`, labelled `Save current layout as…`)
- Modify: `src/ui/app/windowing.rs` (`on_menu_choice` opens the settings on `ConfigTab::Layouts` and focuses the name field, using an iced text-input id and `focus`)

**Interfaces:**
- Consumes: Task 3's messages and `UiApp.layouts`.
- **What the page shows:**
  - the list from `LayoutStore::list()`, with layouts that fit the mode in use first, otherwise in the store's order;
  - per row: the name, a mark `Bar`, `Window` or `Bar + Window`, an **Apply** button, and a **Delete** button for own layouts only;
  - below the list: a text field (placeholder `Layout name`) and a **Save current layout as…** button, which is disabled when the field is empty after trimming;
  - a pending confirm shows inline in the page: `Replace "<name>"?` with **Replace** and **Cancel**, and `Delete "<name>"?` with **Delete** and **Cancel**;
  - the list is refreshed when the page opens and after every save or delete.
- Follow the page style of the Appearance page's theme save field (`ThemeNameInput` / `SaveTheme`).

- [ ] **Step 1: Write the failing tests:**
  - `the_layouts_tab_follows_appearance`: the sidebar entries in order end with `Appearance`, `Layouts`, before the visual pages.
  - `layouts_that_fit_the_mode_come_first`: in bar mode, a `Fits::Window` layout sorts after `Fits::Bar` and `Fits::Both` ones. Test the pure ordering function.
  - `the_menu_entry_opens_the_layouts_page`: `on_menu_choice(_, MenuChoice::SaveLayout)` sets the settings tab to `Layouts`. Windows only, like the existing menu tests.
  - `save_is_disabled_for_a_blank_name`: test the pure predicate.
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement the page.**
- [ ] **Step 4: Run them to see them pass**, then the full `cargo test`.
- [ ] **Step 5: Commit:** "Add the Layouts settings page and the menu's save entry".

### Task 5: Command line and first launch

**Files:**
- Create: `src/cli.rs`
- Modify: `src/main.rs`
- Modify: `src/ui/app.rs` and `UiConfig` (carry an optional start-up toast)

**Interfaces:**
- Produces:
  - `pub struct LaunchRequest { pub layout: Option<String> }`.
  - `pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<LaunchRequest, String>`. It accepts `--layout NAME` and `--layout=NAME`, ignores any other argument, and returns `Err` for `--layout` given without a value.
  - `pub enum LaunchCode { Applied = 0, BadUsage = 1, UnknownLayout = 2, NoAnswer = 3, MonitorAbsent = 4 }` with `impl From<LaunchCode> for ExitCode`.
- **What `main` does:**
  1. Parse the command line. On `Err`, print the message to stderr and exit 1, before anything else.
  2. If there is a layout, look its name up with `LayoutStore::new(&config_dir)` **before** `single_instance::claim()`. If it is unknown, print `unknown layout: "<name>"` to stderr and exit 2, without opening any window and without contacting an instance.
  3. Claim the single instance (Task 6 adds the handover branch).
  4. On a first launch:
     - load the settings;
     - call `apply_layout(.., ApplyTarget::Launch, &monitors::connected_names())` inside one `settings_handle.edit`, before `ui::run`, so the first frame already shows the layout;
     - on `MonitorAbsent`, pass the toast text into `UiConfig`, and the app shows it at start;
     - the process keeps running: no code 4 on a first launch (spec).
- `--layout Default` applies like Reset, because `apply_layout` handles Default (Task 2).

- [ ] **Step 1: Write the failing tests** in `cli.rs`:
  - `parse_reads_both_forms`: `["exe", "--layout", "Reel EDM"]` and `["exe", "--layout=Reel EDM"]` give `Some("Reel EDM")`, and `["exe"]` gives `None`.
  - `a_missing_value_is_bad_usage`: `["exe", "--layout"]` gives `Err`.
  - `other_arguments_are_ignored`: `["exe", "--foo", "--layout", "A"]` gives `Some("A")`.
  - `codes_are_the_documented_numbers`: 0 to 4, as in Global Constraints.
- [ ] **Step 2: Write the failing first-launch test,** `a_first_launch_with_a_bar_layout_starts_in_the_bar`: drive the pure part of the start-up (a function such as `fn prepare_launch(settings: &SettingsHandle, store: &LayoutStore, name: &str, connected: &[String]) -> Result<Option<String>, LaunchCode>`, which returns the toast or an error code). Use settings in window mode and a bar layout → bar mode, the layout's row, `Ok(None)`. An unknown name → `Err(UnknownLayout)`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the tests**, then the full `cargo test`.
- [ ] **Step 5: Commit:** "Launch with --layout and exit with documented codes".

### Task 6: Handover to a running instance (Windows)

**Files:**
- Modify: `src/single_instance.rs`
- Modify: `src/main.rs`
- Create: `src/ui/app/handover.rs`: the main window's message hook and its iced subscription

**Interfaces:**
- Produces:
  - `single_instance::claim()` keeps its signature. It gains a sibling, `pub fn hand_over(layout: &str) -> LaunchCode`. `main` calls it instead of returning `ExitCode::SUCCESS` when `claim()` returns `None` and a layout was asked.
  - The payload: `fn encode(layout: &str, event_name: &str) -> Vec<u8>` and `fn decode(&[u8]) -> Option<(String, String)>`. UTF-8, with a version byte first *(the format is the builder's)*.
  - The deferred reply:
    1. The launch creates a named manual-reset event, `Local\SightlineMeters.Applied.<pid>.<counter>`.
    2. It sends `WM_COPYDATA` with `SendMessageTimeoutW(.., SMTO_ABORTIFHUNG | SMTO_BLOCK, 2500, ..)`.
    3. The hook's immediate result is the code: 2 if the name is no longer found, 4 if the placement's monitor is absent, 0 otherwise.
    4. The launch then waits on the event for the rest of the 2.5 s. If the event is set, it exits with the code from step 3. A timeout or a failed send gives exit 3.
  - `pub fn answer_to_code(sent: Result<isize, ()>, signalled: bool) -> LaunchCode` is pure and holds that mapping.
  - The hook is a window subclass (`SetWindowSubclass`), with its own `SUBCLASS_ID`, distinct from `appbar.rs`'s. It is installed on the main window in **both** bar and window mode, on every main window the app opens, including after a mode switch.
    - On `WM_COPYDATA` with our `dwData` tag, it decodes the payload, checks the name with `LayoutStore::find` and the monitor with `connected_names()`, and pushes `(layout, event_name)` into an `async_channel`. The app subscribes to that channel, the same pattern as `monitors::events`.
    - It returns the code at once and never blocks.
  - A plain second launch (no layout) is unchanged: it activates the instance and exits 0.

- [ ] **Step 1: Write the failing pure tests:**
  - `payload_round_trips`: names with spaces, quotes and non-ASCII characters.
  - `a_foreign_payload_is_ignored`: wrong version or truncated bytes → `None`.
  - `answers_map_to_codes`: `(Ok(0), true)` → `Applied`; `(Ok(4), true)` → `MonitorAbsent`; `(Ok(2), _)` → `UnknownLayout`; `(Ok(0), false)` → `NoAnswer`; `(Err(()), _)` → `NoAnswer`.
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement** `hand_over`, the hook and the subscription. Task 7 does the app side of applying; in this task the subscription only produces a message.
- [ ] **Step 4: Run the tests**, then the full `cargo test`. Never start two app processes in a test.
- [ ] **Step 5: Commit:** "Hand a --layout launch over to the running instance".

### Task 7: The instance applies a handed-over layout and signals "on screen"

**Files:**
- Modify: `src/ui/app/message.rs`, `src/ui/app.rs`, `src/ui/app/handover.rs`

**Interfaces:**
- Consumes: Task 6's subscription message `(layout name, event name)`; Task 3's `RowEdit::Apply` with `ApplyTarget::Launch`.
- **The order on receipt** (spec "VertiRec wins"):
  1. If in layout mode, leave it through `set_layout_mode(false)`. That cancels the grid's gesture, closes the kind list and clears the history.
  2. Drop any pending replace or delete confirm.
  3. Apply the layout through `edit_row`.
  4. Remember the event name as *pending until on screen*.
  5. On the first main-window frame after the settings change has been applied, set the named event and forget it. When the mode switched, that is the first frame of the new main window. Use iced's `window::frames()`, or the app's existing frame clock, whichever already ticks per main-window frame.
  6. Bring the main window to the front, as the plain second launch does.
- The event is opened by name with `OpenEventW` and set with `SetEvent`. If it cannot be opened (the launch gave up), the failure is logged and ignored.

- [ ] **Step 1: Write the failing tests** in `instance_tests`:
  - `a_handover_mid_gesture_leaves_layout_mode_first`: in layout mode with a history entry, a handover message → `layout_mode` is false, the history is empty, and the row equals the layout's.
  - `a_handover_dismisses_a_pending_confirm`: a pending replace confirm, then a handover → no confirm pending, and the file is unchanged.
  - `the_event_is_signalled_after_the_next_frame`: drive the message and then one frame message, and check that the pending event name was consumed. Test through a seam that records the names "set" instead of calling `SetEvent`.
  - `a_bar_layout_handed_to_a_window_switches_to_the_bar`.
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them to see them pass**, then the full `cargo test`.
- [ ] **Step 5: Commit:** "Apply a handed-over layout and signal once it is on screen".

### Task 8: Precision label, docs, and the check on the real thing

**Files:**
- Modify: `src/ui/widgets/pane_grid.rs` (`share_label` gains the final x)
- Modify: `src/ui/visuals.rs` and `src/ui/app.rs` (pass the full row width and the scale factor into the grid's editing state, in bar mode only)
- Modify: `README.md`, under "Usage": a "Launching with a layout" section that lists the exit codes and the VertiRec recipe from the spec

**Interfaces:**
- **The label in a bar, in layout mode:** `"{l} % · {r} % · x {px}"`. `px` is the edge's position once layout mode ends, in physical pixels from the bar's left, rounded.
  - To compute it, take the current widths as bases, solve them with `solve_widths` at the full row width (row width plus the chips' reserve), add the widths left of the edge, and multiply by the scale factor.
  - In a window, the label is unchanged.
- **Docs:** the five codes, their meaning, the 2.5 s timeout plus the 5 s closing wait (allow about 8 s), the first-launch toast for an absent monitor, and the line saying VertiRec must call `--layout` on a running instance instead of adopting it.

- [ ] **Step 1: Write the failing test**, `the_bar_label_shows_the_final_edge_in_pixels`: a bar grid in layout mode whose narrower row, solved at full width 1920 and scale 1.0, puts the edge at 960 → the label ends with `x 960`. At scale 1.25 with a full width of 1536 logical px, it ends with `x 960` for the same proportion. In window mode the label has no `x`.
- [ ] **Step 2: Implement it, write the README section, and run** the full `cargo test`, then `cargo clippy --all-targets` and `cargo fmt --check`.
- [ ] **Step 3: Commit:** "Show a bar edge's final position and document --layout".
- [ ] **Step 4: The on-screen check, only with the user's explicit go.** Ask first. Say what it does: it opens Sightline, launches it a second time, and needs no mouse or keyboard control from you. The user does the arranging and the saving themselves.
  1. The user arranges the bar and saves "Reel EDM" from the Layouts page.
  2. With the user's go, close Sightline (a `WM_CLOSE` to its window), then launch the installed or release exe with `--layout "Reel EDM"`. The bar must appear directly in its final shape.
  3. While it runs, launch again with the same argument → exit code 0, and still one bar.
  4. Launch with `--layout "Nope"` → exit code 2, and the message on stderr.
  5. Report the exit codes as printed by `$LASTEXITCODE`, and ask the user to look at the cut at x = 960 in their OBS scene.
