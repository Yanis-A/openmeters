# Windows window handling and bar mode Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Move and resize borderless windows with Alt + drag, keep windows on top on demand, and port bar mode to Windows as an AppBar.

**Architecture:** Always-on-top uses `window::set_level`. Alt drag is a Windows window subclass (`src/ui/app/grab.rs`) that moves or resizes the window itself: the shell's move loop (`window::drag`) snapped windows to half the screen, so it was dropped after a first try. Bar mode reuses the existing `MainWindow::Bar`, `BarOutputs` and Bar card; a Windows-only monitor scanner feeds `Message::BarOutput`, and a Windows-only AppBar module registers and pins the bar window through `window::run` and a window subclass.

**Tech Stack:** Rust 2024, iced 0.14 (winit 0.30), `windows` 0.62 (already pulled in by wasapi).

**Spec:** `docs/superpowers/specs/2026-11-27-windows-window-bar-design.md`

## Global Constraints

- Linux behaviour unchanged; new platform code is `cfg(windows)`.
- `unsafe_code` lint: `deny` crate-wide, `allow` only in the AppBar and monitor modules.
- Use `windows` 0.62 (same version as wasapi), no new major dependency.
- Resize edge margin: 8 logical px. Monitor rescan: every 2 s. "Automatic" monitor: the primary one.
- Bar height stays in logical px (`BarHeight`, 24..=800), scaled by monitor DPI / 96.

## Review Focus

- Bar enabled with the selected monitor unplugged: the bar falls back like Linux (waits, picker shows "(disconnected)"), never a zero-size window.
- Closing the bar window (taskbar, Alt+F4): the app quits and the screen strip is released.
- Monitors with different DPI: the bar keeps the requested logical height on each.
- Alt pressed alone then released: no stuck system-menu mode swallowing the next key.
- Two monitors with the same friendly name: the picker keeps them apart.

---

### Task 1: Always on top

**Files:** `src/persistence/schema.rs`, `src/ui/config.rs`, `src/ui/app/windowing.rs`

- [ ] Test `always_on_top_defaults_off_and_round_trips` in `schema.rs`: default `UiSettings` has `always_on_top == false`; `{"always_on_top": true}` reads back `true`.
- [ ] Add `pub always_on_top: bool` to `UiSettings` (read through `lossy`).
- [ ] `open_base_window` takes the level; main window and pop-outs use `Level::AlwaysOnTop` when set; tool windows stay normal.
- [ ] On change, `window::set_level` on the main window (not the bar) and every pop-out.
- [ ] Toggle "Always on top" in the Global card, next to "Window decorations".

### Task 2: Alt + drag to move or resize

**Files:** `src/ui/app/message.rs`, `src/ui/app.rs`, `src/ui/app/windowing.rs`

- [ ] Test `resize_direction_picks_edges_and_corners`: size 400x300, margin 8: (2,2) → NorthWest, (200,2) → North, (398,150) → East, (200,150) → None, (398,298) → SouthEast.
- [ ] `fn resize_direction(size: Size, at: Point, margin: f32) -> Option<window::Direction>`.
- [ ] `grab.rs`: on Alt + WM_LBUTTONDOWN, capture the pointer, eat the click, and follow WM_MOUSEMOVE with SetWindowPos (move, or resize from `resize_direction`, kept above `WINDOW_MIN_SIZE`); installed on every base window, not the bar.
- [ ] Test `a_drag_moves_or_resizes_within_the_minimum_size`.

### Task 3: Monitor scanner (Windows)

**Files:** create `src/ui/app/monitors.rs`; modify `src/ui/app.rs`, `Cargo.toml`

- [ ] Tests: `unique_names` turns `["SAMSUNG","SAMSUNG","Built-in display"]` into `["SAMSUNG","SAMSUNG (2)","Built-in display"]`; `monitor_id("\\\\.\\DISPLAY1")` is stable and differs from DISPLAY2.
- [ ] `pub struct Monitor { id: u32, name: String, device: String, primary: bool }`, `pub fn scan() -> Vec<Monitor>` (EnumDisplayMonitors + GetMonitorInfoW + QueryDisplayConfig friendly names).
- [ ] Subscription: thread rescans every 2 s and sends `BarOutput(id, name, Added/Removed/Updated)` diffs.

### Task 4: AppBar (Windows)

**Files:** create `src/ui/app/appbar.rs`; modify `src/ui/app/windowing.rs`, `src/ui/app/message.rs`, `src/ui/app.rs`, `Cargo.toml`

- [ ] Tests: `bar_rect` on monitor (0,0,1920,1080), Top, 100 px → (0,0,1920,100); Bottom → (0,980,1920,1080); `physical_height(100, 144) == 150`.
- [ ] `pub fn attach(hwnd: isize, monitor: Option<&str>, edge: BarAlignment, height: u32) -> Option<u32>` registers (ABM_NEW, QUERYPOS, SETPOS), subclasses the window, returns the monitor id; `pub fn update(hwnd, edge, height)`.
- [ ] Subclass: callback message (POSCHANGED → re-place, FULLSCREENAPP → bottom/topmost), WM_WINDOWPOSCHANGING pins the rect, WM_ACTIVATE / WM_WINDOWPOSCHANGED notify the shell, WM_NCDESTROY → ABM_REMOVE.
- [ ] Wire: `open_main_window` opens a borderless topmost bar on Windows when `bar.enabled` and monitors are known, then `window::run` → `attach` → `BarWindowOutput`; `apply_bar_layout` → `update`; closing the bar quits; Bar card shown on Windows.
- [ ] `cargo test`, `cargo clippy --all-targets`, `cargo fmt --check`; try the bar on both monitors, top and bottom.
- [ ] Commit.
