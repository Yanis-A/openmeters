// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! The right-click menu on Windows: every action within reach of the mouse,
//! each with its shortcut, so they need not be learned first.
//!
//! A native popup menu, so it can grow past the edges of a thin bar.
#![allow(unsafe_code)]

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, HMENU, MENU_ITEM_FLAGS, MF_CHECKED,
    MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu,
};
use windows::core::PCWSTR;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuChoice {
    VisualSettings,
    Configuration,
    BarMode,
    AlwaysOnTop,
    Pause,
    PopOut,
    ResetLayout,
    Quit,
}

const CHOICES: [MenuChoice; 8] = [
    MenuChoice::VisualSettings,
    MenuChoice::Configuration,
    MenuChoice::BarMode,
    MenuChoice::AlwaysOnTop,
    MenuChoice::Pause,
    MenuChoice::PopOut,
    MenuChoice::ResetLayout,
    MenuChoice::Quit,
];

/// What the menu shows as checked or names.
pub(super) struct MenuState {
    pub visual: &'static str,
    pub bar: bool,
    pub on_top: bool,
    pub paused: bool,
    pub popped_out: bool,
}

/// Gestures with no menu entry, shown for reference.
const GESTURES: [&str; 6] = [
    "Alt + drag\tMove the window (near an edge: resize)",
    "Drag the bar's inner edge\tBar height",
    "Spectrogram: click and hold\tFrequency, note and time",
    "Spectrogram: Ctrl + scroll\tZoom the frequency axis",
    "Spectrogram: Ctrl + drag\tPan while zoomed",
    "Loudness: double click\tReset integrated LUFS",
];

fn id(choice: MenuChoice) -> usize {
    CHOICES
        .iter()
        .position(|c| *c == choice)
        .map_or(0, |i| i + 1)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn append(menu: HMENU, flags: MENU_ITEM_FLAGS, item: usize, text: &str) {
    let text = wide(text);
    // SAFETY: `text` is a NUL-terminated UTF-16 string that outlives the call.
    let _ = unsafe { AppendMenuW(menu, flags, item, PCWSTR(text.as_ptr())) };
}

fn separator(menu: HMENU) {
    // SAFETY: a separator has no text.
    let _ = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };
}

fn checked(on: bool) -> MENU_ITEM_FLAGS {
    if on {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    }
}

/// Shows the menu at the pointer, owned by `hwnd`, and returns the picked action.
pub(super) fn show(hwnd: isize, state: &MenuState) -> Option<MenuChoice> {
    use MenuChoice::*;
    let window = HWND(hwnd as *mut _);
    // SAFETY: a fresh menu, destroyed below with its submenu.
    let (menu, gestures) = unsafe { (CreatePopupMenu().ok()?, CreatePopupMenu().ok()?) };
    let visual_settings = format!("{} settings…", state.visual);
    append(menu, MF_STRING, id(VisualSettings), &visual_settings);
    append(
        menu,
        MF_STRING,
        id(Configuration),
        "Configuration…\tCtrl+Shift+H",
    );
    separator(menu);
    append(menu, checked(state.bar), id(BarMode), "Bar mode");
    append(
        menu,
        checked(state.on_top),
        id(AlwaysOnTop),
        "Always on top",
    );
    append(menu, checked(state.paused), id(Pause), "Pause\tP");
    let pop = if state.popped_out { "Dock" } else { "Pop out" };
    append(
        menu,
        MF_STRING,
        id(PopOut),
        &format!("{pop} {}\tCtrl+Space", state.visual),
    );
    append(menu, MF_STRING, id(ResetLayout), "Reset layout");
    separator(menu);
    for gesture in GESTURES {
        append(gestures, MF_STRING | MF_GRAYED, 0, gesture);
    }
    append(menu, MF_POPUP, gestures.0 as usize, "Mouse gestures");
    separator(menu);
    append(menu, MF_STRING, id(Quit), "Quit\tQ, Q");

    let mut at = POINT::default();
    // SAFETY: plain out-parameter; the menu and window are live. The window must be in
    // front for the menu to close when the user clicks elsewhere.
    let picked = unsafe {
        let _ = GetCursorPos(&mut at);
        let _ = SetForegroundWindow(window);
        let picked = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            at.x,
            at.y,
            None,
            window,
            None,
        );
        let _ = DestroyMenu(menu);
        picked.0 as usize
    };
    picked
        .checked_sub(1)
        .and_then(|index| CHOICES.get(index).copied())
}

#[cfg(test)]
mod tests {
    use super::{CHOICES, id};

    #[test]
    fn menu_ids_round_trip_and_skip_zero() {
        for (index, choice) in CHOICES.iter().enumerate() {
            assert_eq!(id(*choice), index + 1);
        }
    }
}
