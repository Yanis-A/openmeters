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

use crate::domain::visuals::{InstanceId, RowMode, VisualKind};
use crate::persistence::layouts::{LayoutEntry, LayoutGroup, grouped};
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

#[derive(Debug, Clone, PartialEq, Eq)]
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
    // Shows the Layouts page, in the menu itself; Back returns to the main page.
    LayoutsPage,
    Back,
    // Unfolds or folds a group of the Layouts page.
    LayoutGroup(LayoutGroup),
    ApplyLayout(String),
    RandomLayout,
    RestorePrevious,
    // Opens the Layouts page with its name field focused.
    SaveLayout,
    Shortcuts,
    Quit,
}

impl MenuChoice {
    /// Whether picking it is done with the menu; unfolding a list or turning a page is not.
    pub(super) fn closes_menu(&self) -> bool {
        !matches!(
            self,
            Self::AddList | Self::LayoutsPage | Self::Back | Self::LayoutGroup(_)
        )
    }
}

/// The page the menu shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuPage {
    Main,
    Layouts,
}

/// The layouts the Layouts page lists, by group: those that suit `mode`, groups left empty
/// dropped.
pub(super) fn menu_layouts(
    entries: &[LayoutEntry],
    mode: RowMode,
) -> Vec<(LayoutGroup, Vec<String>)> {
    (grouped(entries, mode).into_iter())
        .filter_map(|(group, members)| {
            let names: Vec<_> = (members.into_iter())
                .filter(|entry| entry.layout.fits.suits(mode))
                .map(|entry| entry.layout.name.to_string())
                .collect();
            (!names.is_empty()).then_some((group, names))
        })
        .collect()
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
    // Opened upwards, ending at the pointer: the kinds unfold above "Add a visual".
    pub flipped: bool,
    pub page: MenuPage,
    // The Layouts page's groups, filled when it opens.
    pub layouts: Vec<(LayoutGroup, Vec<String>)>,
    // The group unfolded on the Layouts page.
    pub open_group: Option<LayoutGroup>,
    // "Restore previous layout" has a row to put back.
    pub can_restore: bool,
}

const WIDTH: f32 = 260.0;
const ROW_HEIGHT: f32 = 24.0;
const SEPARATOR_HEIGHT: f32 = 7.0;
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
    // Drawn like an item, in weak text, and not pressable.
    Greyed(String),
    Separator,
}

/// The Layouts page: Back, the tools that act on layouts, then the groups.
fn layouts_lines(state: &MenuState) -> Vec<Line> {
    use Line::{Greyed, Item, Separator};
    use MenuChoice::*;
    let mut lines = vec![
        Item(Back, "‹ Back".into(), Mark::None, ""),
        Separator,
        Item(RandomLayout, "Random layout".into(), Mark::None, ""),
        if state.can_restore {
            Item(
                RestorePrevious,
                "Restore previous layout".into(),
                Mark::None,
                "",
            )
        } else {
            Greyed("Restore previous layout".into())
        },
        Item(ResetLayout, "Reset layout".into(), Mark::None, ""),
        Item(SaveLayout, "Save current layout as…".into(), Mark::None, ""),
        Separator,
    ];
    for (group, names) in &state.layouts {
        let open = state.open_group == Some(*group);
        lines.push(Item(
            MenuChoice::LayoutGroup(*group),
            group.label().into(),
            Mark::Fold(open),
            "",
        ));
        if open {
            let nested = |name: &String| {
                Item(
                    MenuChoice::ApplyLayout(name.clone()),
                    name.clone(),
                    Mark::Nested,
                    "",
                )
            };
            lines.extend(names.iter().map(nested));
        }
    }
    lines
}

fn lines(state: &MenuState) -> Vec<Line> {
    use Line::{Item, Separator};
    use MenuChoice::*;
    if state.page == MenuPage::Layouts {
        return layouts_lines(state);
    }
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
    let add = Item(
        AddList,
        "Add a visual".into(),
        Mark::Fold(state.add_open),
        "",
    );
    // A menu opened upwards grows upwards, so "Add a visual" stays under the pointer.
    let add_and_kinds: Vec<_> = if state.flipped {
        kinds.chain([add]).collect()
    } else {
        std::iter::once(add).chain(kinds).collect()
    };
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
    ];
    lines.extend(add_and_kinds);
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
        Item(LayoutsPage, "Layouts ›".into(), Mark::None, ""),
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
            Line::Greyed(_) | Line::Separator => None,
        })
        .collect()
}

/// The labels of the entries shown greyed out and not pressable.
#[cfg(test)]
pub(super) fn greyed(state: &MenuState) -> Vec<String> {
    (lines(state).into_iter())
        .filter_map(|line| match line {
            Line::Greyed(label) => Some(label),
            Line::Item(..) | Line::Separator => None,
        })
        .collect()
}

impl Line {
    fn height(&self) -> f32 {
        match self {
            Line::Item(..) | Line::Greyed(_) => ROW_HEIGHT,
            Line::Separator => SEPARATOR_HEIGHT,
        }
    }
}

/// The menu's size in logical pixels: its height follows its entries.
pub(super) fn size(state: &MenuState) -> Size {
    let height = lines(state).iter().map(Line::height).sum::<f32>();
    Size::new(WIDTH, height + 2.0 * PADDING)
}

/// How far below the menu's top `choice`'s entry starts, in logical pixels.
#[cfg(test)]
fn entry_top(state: &MenuState, choice: MenuChoice) -> Option<f32> {
    let lines = lines(state);
    let index = lines
        .iter()
        .position(|line| matches!(line, Line::Item(c, ..) if *c == choice))?;
    Some(PADDING + lines[..index].iter().map(Line::height).sum::<f32>())
}

/// An entry's row: its mark, label and shortcut; `greyed` in weak text.
fn row_content<'a, M: 'a>(
    label: String,
    mark: Mark,
    shortcut: &'static str,
    greyed: bool,
) -> Element<'a, M> {
    let indent = match mark {
        Mark::Nested => NESTED_INDENT,
        _ => 0.0,
    };
    let mark: Element<'a, M> = match mark {
        Mark::Check(true) => text("✓").size(theme::BODY_TEXT_SIZE).into(),
        Mark::Fold(open) => crate::ui::widgets::section_mark(open),
        Mark::None | Mark::Check(false) | Mark::Nested => Space::new().into(),
    };
    let label = text(label)
        .size(theme::BODY_TEXT_SIZE)
        .wrapping(iced::widget::text::Wrapping::None)
        .width(Length::Fill);
    let label = if greyed {
        label.style(theme::weak_text_style)
    } else {
        label
    };
    row![
        container(mark)
            .center_y(Length::Fill)
            .width(Length::Fixed(16.0 + indent)),
        label,
        text(shortcut)
            .size(theme::SMALL_TEXT_SIZE)
            .style(theme::weak_text_style),
    ]
    .align_y(iced::alignment::Vertical::Center)
    .spacing(6)
    .into()
}

fn menu_button<'a, M: 'a>(content: Element<'a, M>) -> iced::widget::Button<'a, M> {
    button(content)
        .width(Length::Fill)
        .height(Length::Fixed(ROW_HEIGHT))
        .padding([0, 8])
        .style(theme::menu_item_style)
}

pub(super) fn view<'a, M: Clone + 'a>(
    state: &MenuState,
    on_pick: impl Fn(MenuChoice) -> M + 'a,
) -> Element<'a, M> {
    let rows = lines(state).into_iter().map(|line| match line {
        Line::Item(choice, label, mark, shortcut) => {
            let content = row_content(label, mark, shortcut, false);
            menu_button(content).on_press(on_pick(choice)).into()
        }
        Line::Greyed(label) => {
            let content = row_content(label, Mark::None, "", true);
            menu_button(content).into()
        }
        Line::Separator => {
            container(container(Space::new().width(Length::Fill).height(1)).style(theme::divider))
                .padding([3, 8])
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

/// Puts the menu window under the pointer, kept on its monitor, and in front; whether
/// it opened upwards, ending at the pointer.
///
/// Only moved, never sized: crossing to a monitor of another scale makes Windows
/// rescale the window, and the app keeps its logical size through that. So it
/// hops onto the pointer's monitor first, then fits there with its real size.
pub(super) fn place(hwnd: isize) -> bool {
    let window = HWND(hwnd as *mut _);
    // SAFETY: plain queries and moves of this thread's live window.
    unsafe {
        let mut at = POINT::default();
        if GetCursorPos(&mut at).is_err() {
            return false;
        }
        let monitor = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return false;
        }
        let keep_size = SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), at.x, at.y, 0, 0, keep_size);
        let mut rect = RECT::default();
        if GetWindowRect(window, &mut rect).is_err() {
            return false;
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
        flips(at.y, height, area.bottom)
    }
}

/// Whether a menu of `size` from the pointer at `at` would run past `end`, and so
/// ends at the pointer instead.
fn flips(at: i32, size: i32, end: i32) -> bool {
    at + size > end
}

/// Where a menu of `size` starts along one axis: from the pointer at `at`,
/// or ending there when it would run past `end`, and on screen either way.
fn opening(at: i32, size: i32, start: i32, end: i32) -> i32 {
    let from = if flips(at, size, end) { at - size } else { at };
    from.min(end - size).max(start)
}

/// The menu window's top and height, in physical pixels.
pub(super) fn window_span(hwnd: isize) -> Option<(i32, i32)> {
    let window = HWND(hwnd as *mut _);
    let mut rect = RECT::default();
    // SAFETY: a plain query of this thread's live window.
    unsafe { GetWindowRect(window, &mut rect) }.ok()?;
    Some((rect.top, rect.bottom - rect.top))
}

/// Keeps the menu window on its monitor once it grew or shrank in place (a list
/// unfolded), from its top and height `before`: one opened upwards (`flipped`) keeps
/// its bottom, any other its top, unless it would then run off the monitor.
pub(super) fn keep_on_screen(hwnd: isize, before: (i32, i32), flipped: bool) {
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
        let (top, height) = before;
        let size = rect.bottom - rect.top;
        let y = regrown_top(top, height, size, flipped, area.top, area.bottom);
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

/// Where a menu that stood at `top`, `old` tall, starts once it is `size` tall: one
/// opened upwards (`flipped`) keeps its bottom, so the entry under the pointer stays
/// there as its list unfolds above it; any other keeps its top. Then [`refit`].
fn regrown_top(top: i32, old: i32, size: i32, flipped: bool, start: i32, end: i32) -> i32 {
    let top = if flipped { top + old - size } else { top };
    refit(top, size, start, end)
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
            flipped: false,
            page: MenuPage::Main,
            layouts: Vec::new(),
            open_group: None,
            can_restore: true,
        }
    }

    #[test]
    fn a_menu_opened_upwards_keeps_add_a_visual_under_the_pointer() {
        let flipped = |add_open| MenuState {
            flipped: true,
            ..state(add_open)
        };
        let (folded, unfolded) = (flipped(false), flipped(true));
        let height = |state: &MenuState| size(state).height as i32;
        let entry = |state: &MenuState, top: i32| {
            top as f32 + entry_top(state, MenuChoice::AddList).expect("the entry")
        };
        // Opened from a bar along the bottom of a 1080 px monitor: upwards.
        let (pointer, end) = (1060, 1080);
        assert!(flips(pointer, height(&folded), end));
        let top = opening(pointer, height(&folded), 0, end);
        let grown = regrown_top(top, height(&folded), height(&unfolded), true, 0, end);
        assert!(grown < top, "it grows upwards");
        assert_eq!(entry(&unfolded, grown), entry(&folded, top));
        // And folding back puts it where it was.
        let shrunk = regrown_top(grown, height(&unfolded), height(&folded), true, 0, end);
        assert_eq!(shrunk, top);
        // The kinds come above the entry, in the same order.
        let choices: Vec<_> = entries(&unfolded).into_iter().map(|(c, _)| c).collect();
        let add = choices
            .iter()
            .position(|c| *c == MenuChoice::AddList)
            .unwrap();
        let kinds = VisualKind::ALL
            .iter()
            .map(|&kind| MenuChoice::AddVisual(kind));
        assert!(
            choices[add - VisualKind::ALL.len()..add]
                .iter()
                .cloned()
                .eq(kinds)
        );

        // A menu opened downwards keeps its top and lists the kinds below the entry.
        let (folded, unfolded) = (state(false), state(true));
        assert!(!flips(20, height(&folded), end));
        let top = opening(20, height(&folded), 0, end);
        let grown = regrown_top(top, height(&folded), height(&unfolded), false, 0, end);
        assert_eq!(grown, top);
        assert_eq!(entry(&unfolded, grown), entry(&folded, top));
        let choices: Vec<_> = entries(&unfolded).into_iter().map(|(c, _)| c).collect();
        let add = choices
            .iter()
            .position(|c| *c == MenuChoice::AddList)
            .unwrap();
        assert_eq!(choices[add + 1], MenuChoice::AddVisual(VisualKind::ALL[0]));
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
            "Layouts ›",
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
        use crate::persistence::layouts::Category;
        assert!(!MenuChoice::AddList.closes_menu());
        for choice in [
            MenuChoice::LayoutsPage,
            MenuChoice::Back,
            MenuChoice::LayoutGroup(LayoutGroup::Mine),
            MenuChoice::LayoutGroup(LayoutGroup::Category(Category::Overview)),
        ] {
            assert!(!choice.closes_menu(), "{choice:?}");
        }
        for choice in [
            MenuChoice::ApplyLayout("Default".into()),
            MenuChoice::RandomLayout,
            MenuChoice::RestorePrevious,
            MenuChoice::EditLayout,
            MenuChoice::Duplicate,
            MenuChoice::Remove,
            MenuChoice::AddVisual(VisualKind::Waveform),
            MenuChoice::VisualSettings,
        ] {
            assert!(choice.closes_menu(), "{choice:?}");
        }
    }

    #[test]
    fn the_layout_tools_live_on_the_layouts_page() {
        const TOOLS: [&str; 4] = [
            "Random layout",
            "Restore previous layout",
            "Reset layout",
            "Save current layout as…",
        ];
        let labels = |state: &MenuState| -> Vec<String> {
            entries(state).into_iter().map(|(_, l)| l).collect()
        };
        // The main page keeps Edit layout and the way to the page, nothing more.
        let main = labels(&state(false));
        let at = |label: &str| main.iter().position(|l| l == label).expect(label);
        assert_eq!(at("Edit layout") + 1, at("Layouts ›"), "{main:?}");
        for tool in TOOLS {
            assert!(!main.iter().any(|l| l == tool), "{tool}: {main:?}");
        }

        // The page: Back, the tools in order, then the groups.
        let page = |can_restore| MenuState {
            page: MenuPage::Layouts,
            can_restore,
            ..state(false)
        };
        let with = page(true);
        assert_eq!(
            labels(&with)[..5],
            ["‹ Back", TOOLS[0], TOOLS[1], TOOLS[2], TOOLS[3]]
        );
        assert!(greyed(&with).is_empty());

        let without = page(false);
        assert!(!labels(&without).iter().any(|l| l == TOOLS[1]));
        assert_eq!(greyed(&without), [TOOLS[1]]);
        assert_eq!(size(&without), size(&with));
    }

    #[test]
    fn the_layouts_page_has_back_and_one_open_group() {
        use crate::persistence::layouts::Category;
        let overview = LayoutGroup::Category(Category::Overview);
        let page = |open_group| MenuState {
            page: MenuPage::Layouts,
            layouts: vec![
                (LayoutGroup::Mine, vec!["A".into()]),
                (overview, vec!["Default".into(), "Default mirrored".into()]),
            ],
            open_group,
            ..state(false)
        };
        let choices =
            |state: &MenuState| -> Vec<_> { entries(state).into_iter().map(|(c, _)| c).collect() };
        let open = page(Some(overview));
        assert_eq!(
            choices(&open),
            [
                MenuChoice::Back,
                MenuChoice::RandomLayout,
                MenuChoice::RestorePrevious,
                MenuChoice::ResetLayout,
                MenuChoice::SaveLayout,
                MenuChoice::LayoutGroup(LayoutGroup::Mine),
                MenuChoice::LayoutGroup(overview),
                MenuChoice::ApplyLayout("Default".into()),
                MenuChoice::ApplyLayout("Default mirrored".into()),
            ]
        );
        let labels: Vec<_> = entries(&open).into_iter().map(|(_, l)| l).collect();
        assert_eq!(labels[0], "‹ Back");
        assert_eq!(labels[5], "My layouts");
        let closed = page(None);
        assert_eq!(choices(&closed).len(), 7);
        assert_eq!(size(&open).height - size(&closed).height, 2.0 * ROW_HEIGHT);
        // A flipped menu keeps its rows top-down.
        let flipped = MenuState {
            flipped: true,
            ..page(Some(overview))
        };
        assert_eq!(choices(&flipped), choices(&open));
    }

    #[test]
    fn menu_layouts_lists_only_what_fits() {
        use crate::persistence::layouts::{Fits, Layout, LayoutSource};
        use std::path::PathBuf;
        let store_dir = tempfile::tempdir().expect("a temp dir");
        let store = crate::persistence::layouts::LayoutStore::new(store_dir.path());
        let mut entries = store.list();
        let template = entries[0].layout.clone();
        let own = |name: &str, fits| LayoutEntry {
            layout: Layout {
                name: crate::persistence::layouts::LayoutName::new(name).unwrap(),
                fits,
                category: None,
                named: None,
                ..template.clone()
            },
            source: LayoutSource::Own(PathBuf::from(format!("{name}.json"))),
        };
        let overview = LayoutGroup::Category(crate::persistence::layouts::Category::Overview);
        entries.push(own("Wide", Fits::Window));
        let bar = menu_layouts(&entries, RowMode::Bar);
        assert_eq!(
            bar[0],
            (
                overview,
                vec!["Default".to_owned(), "Default mirrored".to_owned()]
            )
        );
        assert!(bar.iter().all(|(group, names)| {
            *group != LayoutGroup::Mine && !names.contains(&"Wide".to_owned())
        }));
        let window = menu_layouts(&entries, RowMode::Window);
        assert_eq!(window[0], (LayoutGroup::Mine, vec!["Wide".to_owned()]));
        entries.push(own("Both", Fits::Both));
        let bar = menu_layouts(&entries, RowMode::Bar);
        assert_eq!(bar[0], (LayoutGroup::Mine, vec!["Both".to_owned()]));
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
