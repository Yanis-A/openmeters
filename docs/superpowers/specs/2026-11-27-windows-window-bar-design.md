# Windows window handling and bar mode

Status: approved in conversation, 2026-11-27.

## Intent

The meter is meant to sit in the field of view while composing in FL Studio,
for instance as a full-width strip at the top of the laptop screen, below the
external monitor that holds FL Studio. Today, on Windows, a borderless window
can neither be moved nor resized, and any other window covers it as soon as it
takes focus.

## Goals

- Move a borderless window without turning decorations back on.
- Keep a floating window above other windows on demand.
- A bar mode like upstream's Wayland one: full width of a chosen monitor, at
  its top or bottom edge, reserving that strip of the screen the way the
  taskbar does, always visible, height set by dragging its inner edge.

## Non-goals

- Settings UI overhaul, skins, plugin (VST/CLAP) version: separate projects.
- Changing Linux behaviour.

## Approaches

1. **Windows AppBar (picked).** Register the bar with `SHAppBarMessage`, the
   API the taskbar uses. Maximized windows stop at the bar's edge. Needs a few
   Win32 calls, which Rust marks `unsafe`; they live in one Windows-only file.
2. **Topmost borderless window at the screen edge.** No Win32 calls, but
   windows slide under the bar: the very thing to avoid.

## Design

- **Alt + left drag** on the main window or a pop-out moves it. Within 8 px of
  an edge, the same gesture resizes from that edge or corner. Not on the bar.
  Ctrl + drag is already used by the spectrogram, so Alt it is.
- **Always on top**: new `always_on_top` setting (default off), a toggle in
  the Global card next to Window decorations. Applies to the main window and
  pop-outs, in place, without reopening them.
- **Bar mode on Windows** reuses the existing settings and Bar card
  (enabled, alignment, height, monitor):
  - Monitors are listed by friendly name ("SAMSUNG", "Built-in display"…),
    rescanned every 2 s; "Automatic" is the primary monitor.
  - The bar window is borderless and topmost. Once open, it is registered as
    an AppBar on that monitor's edge; its height (logical px) is scaled by the
    monitor DPI.
  - The window is pinned to the reserved rectangle, so DPI changes, Alt drag
    or Win+arrows cannot move it off.
  - It gives way to full-screen applications (ABN_FULLSCREENAPP) and
    re-places itself when the taskbar or another AppBar moves.
  - The reservation is released when the window is destroyed, whatever the
    reason.
- The crate lint `unsafe_code` goes from `forbid` to `deny`; only the AppBar,
  monitor and Alt drag modules allow it.
- Alt drag is driven by the app, not the shell's move loop, which snaps
  windows to half the screen at an edge; the click does not reach the visuals.

## Left to the builder

- Exact monitor naming and disambiguation of identical names.
- Whether the bar shows in the taskbar. Builder's call: no button, since a
  click on it would minimize a window pinned to its strip.
