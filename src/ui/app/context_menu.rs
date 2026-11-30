// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! The right-click menu on Windows: every action within reach of the mouse,
//! each with its shortcut, so they need not be learned first.
//!
//! The app draws it, in the settings window's look, in a small borderless
//! window of its own, so it can reach past the edges of a thin bar. Windows
//! places that window under the pointer, in physical pixels, kept on screen.
//! The settings window opens on the pointer's monitor too: where the user is.
#![allow(unsafe_code)]

use crate::domain::visuals::{InstanceId, VisualKind};
use crate::ui::theme;
use iced::widget::{Space, button, column, container, row, text};
use iced::{Element, Length, Size};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowRect, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuChoice {
    VisualSettings,
    Configuration,
    Duplicate,
    Remove,
    // Unfolds or folds the kinds a new visual can be, in the menu itself.
    AddList,
    AddVisual(VisualKind),
    BarMode,
    AlwaysOnTop,
    Pause,
    PopOut,
    ResetLayout,
    EditLayout,
    Shortcuts,
    Quit,
}

impl MenuChoice {
    /// Whether picking it is done with the menu; unfolding a list is not.
    pub(super) fn closes_menu(self) -> bool {
        self != Self::AddList
    }
}

/// What the menu shows as checked or names, for the visual it opened on.
#[derive(Debug, Clone)]
pub(super) struct MenuState {
    pub id: InstanceId,
    // The instance's name in its row: its kind, numbered when the row repeats it.
    pub name: String,
    pub bar: bool,
    pub on_top: bool,
    pub paused: bool,
    pub popped_out: bool,
    pub layout_mode: bool,
    // "Add a visual" shows its kinds.
    pub add_open: bool,
}

const WIDTH: f32 = 290.0;
const ROW_HEIGHT: f32 = 30.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
const PADDING: f32 = 6.0;
// How far the kinds under "Add a visual" are set in.
const NESTED_INDENT: f32 = 14.0;

/// The mark left of an entry's label.
#[derive(Clone, Copy)]
enum Mark {
    None,
    Check(bool),
    // A list folded (false) or unfolded under the entry.
    Fold(bool),
    // An entry of an unfolded list.
    Nested,
}

enum Line {
    Item(MenuChoice, String, Mark, &'static str),
    Separator,
}

fn lines(state: &MenuState) -> Vec<Line> {
    use Line::{Item, Separator};
    use MenuChoice::*;
    let visual = &state.name;
    let pop = if state.popped_out { "Dock" } else { "Pop out" };
    let edit = if state.layout_mode {
        "Done editing layout"
    } else {
        "Edit layout"
    };
    let kinds = if state.add_open { VisualKind::ALL } else { &[] };
    let kinds =
        (kinds.iter()).map(|&kind| Item(AddVisual(kind), kind.label().into(), Mark::Nested, ""));
    let mut lines = vec![
        Item(
            VisualSettings,
            format!("{visual} settings…"),
            Mark::None,
            "",
        ),
        Item(
            Configuration,
            "Settings…".into(),
            Mark::None,
            "Ctrl+Shift+H",
        ),
        Separator,
        Item(Duplicate, "Duplicate".into(), Mark::None, ""),
        Item(Remove, "Remove".into(), Mark::None, ""),
        Item(
            AddList,
            "Add a visual".into(),
            Mark::Fold(state.add_open),
            "",
        ),
    ];
    lines.extend(kinds);
    lines.extend([
        Separator,
        Item(BarMode, "Bar mode".into(), Mark::Check(state.bar), ""),
        Item(
            AlwaysOnTop,
            "Always on top".into(),
            Mark::Check(state.on_top),
            "",
        ),
        Item(Pause, "Pause".into(), Mark::Check(state.paused), "P"),
        Item(PopOut, format!("{pop} {visual}"), Mark::None, "Ctrl+Space"),
        Item(EditLayout, edit.into(), Mark::None, "Ctrl+L"),
        Item(ResetLayout, "Reset layout".into(), Mark::None, ""),
        Separator,
        Item(Shortcuts, "Shortcuts and gestures…".into(), Mark::None, ""),
        Separator,
        Item(Quit, "Quit".into(), Mark::None, "Q, Q"),
    ]);
    lines
}

/// Every entry the menu shows, with its label.
#[cfg(test)]
pub(super) fn entries(state: &MenuState) -> Vec<(MenuChoice, String)> {
    (lines(state).into_iter())
        .filter_map(|line| match line {
            Line::Item(choice, label, ..) => Some((choice, label)),
            Line::Separator => None,
        })
        .collect()
}

/// The menu's size in logical pixels: its height follows its entries.
pub(super) fn size(state: &MenuState) -> Size {
    let height = lines(state)
        .iter()
        .map(|line| match line {
            Line::Item(..) => ROW_HEIGHT,
            Line::Separator => SEPARATOR_HEIGHT,
        })
        .sum::<f32>();
    Size::new(WIDTH, height + 2.0 * PADDING)
}

pub(super) fn view<'a, M: Clone + 'a>(
    state: &MenuState,
    on_pick: impl Fn(MenuChoice) -> M + 'a,
) -> Element<'a, M> {
    let rows = lines(state).into_iter().map(|line| match line {
        Line::Item(choice, label, mark, shortcut) => {
            let indent = match mark {
                Mark::Nested => NESTED_INDENT,
                _ => 0.0,
            };
            let mark: Element<'a, M> = match mark {
                Mark::Check(true) => text("✓").size(theme::BODY_TEXT_SIZE).into(),
                Mark::Fold(open) => crate::ui::widgets::section_mark(open),
                Mark::None | Mark::Check(false) | Mark::Nested => Space::new().into(),
            };
            let content = row![
                container(mark)
                    .center_y(Length::Fill)
                    .width(Length::Fixed(16.0 + indent)),
                text(label)
                    .size(theme::BODY_TEXT_SIZE)
                    .wrapping(iced::widget::text::Wrapping::None)
                    .width(Length::Fill),
                text(shortcut)
                    .size(theme::SMALL_TEXT_SIZE)
                    .style(theme::weak_text_style),
            ]
            .align_y(iced::alignment::Vertical::Center)
            .spacing(6);
            button(content)
                .width(Length::Fill)
                .height(Length::Fixed(ROW_HEIGHT))
                .padding([0, 10])
                .style(theme::menu_item_style)
                .on_press(on_pick(choice))
                .into()
        }
        Line::Separator => {
            container(container(Space::new().width(Length::Fill).height(1)).style(theme::divider))
                .padding([4, 8])
                .height(Length::Fixed(SEPARATOR_HEIGHT))
                .into()
        }
    });
    container(column(rows))
        .padding(PADDING)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::menu_container)
        .into()
}

/// Puts the menu window under the pointer, kept on its monitor, and in front.
///
/// Only moved, never sized: crossing to a monitor of another scale makes Windows
/// rescale the window, and the app keeps its logical size through that. So it
/// hops onto the pointer's monitor first, then fits there with its real size.
pub(super) fn place(hwnd: isize) {
    let window = HWND(hwnd as *mut _);
    // SAFETY: plain queries and moves of this thread's live window.
    unsafe {
        let mut at = POINT::default();
        if GetCursorPos(&mut at).is_err() {
            return;
        }
        let monitor = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let keep_size = SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), at.x, at.y, 0, 0, keep_size);
        let mut rect = RECT::default();
        if GetWindowRect(window, &mut rect).is_err() {
            return;
        }
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        // The whole monitor, not its work area: that one leaves out the bar's
        // strip, which pushed a menu opened on the bar below it.
        let area = info.rcMonitor;
        let x = opening(at.x, width, area.left, area.right);
        let y = opening(at.y, height, area.top, area.bottom);
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        let _ = SetForegroundWindow(window);
    }
}

/// Where a menu of `size` starts along one axis: from the pointer at `at`,
/// or ending there when it would run past `end`, and on screen either way.
fn opening(at: i32, size: i32, start: i32, end: i32) -> i32 {
    let from = if at + size > end { at - size } else { at };
    from.min(end - size).max(start)
}

/// Keeps the menu window on its monitor once it grew or shrank in place (a list
/// unfolded): it keeps its top unless it would then run past the bottom.
pub(super) fn keep_on_screen(hwnd: isize) {
    let window = HWND(hwnd as *mut _);
    // SAFETY: plain queries and moves of this thread's live window.
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(window, &mut rect).is_err() {
            return;
        }
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let area = info.rcMonitor;
        let y = refit(rect.top, rect.bottom - rect.top, area.top, area.bottom);
        if y != rect.top {
            let keep = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = SetWindowPos(window, None, rect.left, y, 0, 0, keep);
        }
    }
}

/// Where a menu whose top is at `top` starts once it is `size` tall: there still, or
/// risen just enough to end at `end`, but never above `start`.
fn refit(top: i32, size: i32, start: i32, end: i32) -> i32 {
    top.min(end - size).max(start)
}

/// Centers `hwnd` on the work area of the monitor under the pointer. Moved
/// only, like the menu: it hops onto that monitor, then centers with the size
/// Windows gave it there.
pub(super) fn center_on_pointer(hwnd: isize) {
    let window = HWND(hwnd as *mut _);
    // SAFETY: plain queries and moves of this thread's live window.
    unsafe {
        let mut at = POINT::default();
        if GetCursorPos(&mut at).is_err() {
            return;
        }
        let monitor = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let area = info.rcWork;
        let keep = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = SetWindowPos(window, None, area.left, area.top, 0, 0, keep);
        let mut rect = RECT::default();
        if GetWindowRect(window, &mut rect).is_err() {
            return;
        }
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let x = area.left + ((area.right - area.left - width) / 2).max(0);
        let y = area.top + ((area.bottom - area.top - height) / 2).max(0);
        let _ = SetWindowPos(window, None, x, y, 0, 0, keep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(add_open: bool) -> MenuState {
        MenuState {
            id: InstanceId(2),
            name: "Spectrum analyzer 2".into(),
            bar: false,
            on_top: false,
            paused: false,
            popped_out: false,
            layout_mode: false,
            add_open,
        }
    }

    #[test]
    fn the_menu_names_its_instance_and_grows_with_its_add_list() {
        let closed = state(false);
        let labels = entries(&closed);
        for label in [
            "Spectrum analyzer 2 settings…",
            "Pop out Spectrum analyzer 2",
            "Duplicate",
            "Remove",
            "Add a visual",
        ] {
            assert!(
                labels.iter().any(|(_, l)| l == label),
                "{label}: {labels:?}"
            );
        }
        assert!(!labels.iter().any(|(_, l)| l == "Loudness"));

        let open = state(true);
        let labels = entries(&open);
        for &kind in VisualKind::ALL {
            let entry = (MenuChoice::AddVisual(kind), kind.label().to_owned());
            assert!(labels.contains(&entry), "{kind:?}: {labels:?}");
        }
        // Six more rows, and only them.
        let (closed, open) = (size(&closed), size(&open));
        assert_eq!(open.width, closed.width);
        assert_eq!(open.height - closed.height, 6.0 * ROW_HEIGHT);
    }

    #[test]
    fn only_the_add_list_toggle_keeps_the_menu_open() {
        assert!(!MenuChoice::AddList.closes_menu());
        for choice in [
            MenuChoice::Duplicate,
            MenuChoice::Remove,
            MenuChoice::AddVisual(VisualKind::Waveform),
            MenuChoice::VisualSettings,
        ] {
            assert!(choice.closes_menu(), "{choice:?}");
        }
    }

    #[test]
    fn a_grown_menu_stays_on_screen() {
        // Room below: it grows downwards from where it stands.
        assert_eq!(refit(20, 600, 0, 1080), 20);
        // It would run past the bottom: it rises just enough.
        assert_eq!(refit(800, 400, 0, 1080), 680);
        // Taller than the monitor: its top stays on screen.
        assert_eq!(refit(100, 1200, 0, 1080), 0);
        assert_eq!(refit(-500, 400, -1080, 0), -500);
    }

    #[test]
    fn a_menu_opens_from_the_pointer_and_flips_at_the_far_edge() {
        // A bar along the top of a 1080-pixel monitor: the menu opens right at
        // the pointer, over the bar, not below the bar's reserved strip.
        assert_eq!(opening(20, 400, 0, 1080), 20);
        // A bar along the bottom: the menu ends at the pointer instead.
        assert_eq!(opening(1060, 400, 0, 1080), 660);
        // Taller than the room on either side: kept on screen.
        assert_eq!(opening(100, 1000, 0, 1080), 0);
        // A monitor above the primary one has negative coordinates.
        assert_eq!(opening(-1060, 400, -1080, 0), -1060);
    }
}
