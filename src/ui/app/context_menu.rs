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
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowRect, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuChoice {
    VisualSettings,
    Configuration,
    BarMode,
    AlwaysOnTop,
    Pause,
    PopOut,
    ResetLayout,
    EditLayout,
    Shortcuts,
    Quit,
}

/// What the menu shows as checked or names, for the visual it opened on.
#[derive(Debug, Clone, Copy)]
pub(super) struct MenuState {
    pub id: InstanceId,
    pub kind: VisualKind,
    pub bar: bool,
    pub on_top: bool,
    pub paused: bool,
    pub popped_out: bool,
    pub layout_mode: bool,
}

const WIDTH: f32 = 290.0;
const ROW_HEIGHT: f32 = 30.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
const PADDING: f32 = 6.0;

enum Line {
    Item(MenuChoice, String, Option<bool>, &'static str),
    Separator,
}

fn lines(state: &MenuState) -> Vec<Line> {
    use Line::{Item, Separator};
    use MenuChoice::*;
    let visual = state.kind.label();
    let pop = if state.popped_out { "Dock" } else { "Pop out" };
    let edit = if state.layout_mode {
        "Done editing layout"
    } else {
        "Edit layout"
    };
    vec![
        Item(VisualSettings, format!("{visual} settings…"), None, ""),
        Item(Configuration, "Settings…".into(), None, "Ctrl+Shift+H"),
        Separator,
        Item(BarMode, "Bar mode".into(), Some(state.bar), ""),
        Item(AlwaysOnTop, "Always on top".into(), Some(state.on_top), ""),
        Item(Pause, "Pause".into(), Some(state.paused), "P"),
        Item(PopOut, format!("{pop} {visual}"), None, "Ctrl+Space"),
        Item(EditLayout, edit.into(), None, "Ctrl+L"),
        Item(ResetLayout, "Reset layout".into(), None, ""),
        Separator,
        Item(Shortcuts, "Shortcuts and gestures…".into(), None, ""),
        Separator,
        Item(Quit, "Quit".into(), None, "Q, Q"),
    ]
}

/// The menu's size in logical pixels.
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
        Line::Item(choice, label, checked, shortcut) => {
            let mark = match checked {
                Some(true) => "✓",
                _ => "",
            };
            let content = row![
                text(mark)
                    .size(theme::BODY_TEXT_SIZE)
                    .width(Length::Fixed(16.0)),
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
    use super::opening;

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
