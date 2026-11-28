// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! The right-click menu on Windows: every action within reach of the mouse,
//! each with its shortcut, so they need not be learned first.
//!
//! The app draws it, in the settings window's look, in a small borderless
//! window of its own, so it can reach past the edges of a thin bar. Windows
//! places that window under the pointer, in physical pixels, kept on screen.
#![allow(unsafe_code)]

use crate::domain::visuals::VisualKind;
use crate::ui::theme;
use iced::widget::{Space, button, column, container, row, text};
use iced::{Element, Length, Size};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowRect, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SetForegroundWindow, SetWindowPos,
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
    Shortcuts,
    Quit,
}

/// What the menu shows as checked or names, for the visual it opened on.
#[derive(Debug, Clone, Copy)]
pub(super) struct MenuState {
    pub kind: VisualKind,
    pub bar: bool,
    pub on_top: bool,
    pub paused: bool,
    pub popped_out: bool,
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
    vec![
        Item(VisualSettings, format!("{visual} settings…"), None, ""),
        Item(Configuration, "Settings…".into(), None, "Ctrl+Shift+H"),
        Separator,
        Item(BarMode, "Bar mode".into(), Some(state.bar), ""),
        Item(AlwaysOnTop, "Always on top".into(), Some(state.on_top), ""),
        Item(Pause, "Pause".into(), Some(state.paused), "P"),
        Item(PopOut, format!("{pop} {visual}"), None, "Ctrl+Space"),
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
        let area = info.rcWork;
        let x = at.x.min(area.right - width).max(area.left);
        let y = at.y.min(area.bottom - height).max(area.top);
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
