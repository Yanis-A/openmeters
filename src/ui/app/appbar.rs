// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! Bar mode on Windows: the bar window registers as an AppBar, the way the
//! taskbar does, so the shell reserves its strip of the monitor.
//!
//! Everything here runs on the UI thread, which owns the window.
#![allow(unsafe_code)]

use super::monitors::{self, Monitor};
use crate::persistence::settings::BarAlignment;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_TOP, ABM_ACTIVATE, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS,
    ABM_WINDOWPOSCHANGED, ABN_FULLSCREENAPP, ABN_POSCHANGED, APPBARDATA, DefSubclassProc,
    RemoveWindowSubclass, SHAppBarMessage, SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BOTTOM, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, WINDOWPOS,
    WM_ACTIVATE, WM_APP, WM_NCDESTROY, WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING,
};

/// The message the shell sends AppBar notifications with.
const CALLBACK_MESSAGE: u32 = WM_APP + 0x0BA2;
const SUBCLASS_ID: usize = 0x0BA2;
const BASE_DPI: u32 = 96;

struct Bar {
    /// The monitor picked in the settings; `None` is the primary one.
    monitor: Option<String>,
    edge: BarAlignment,
    /// Logical pixels.
    height: u32,
    /// The reserved strip the window is pinned to, once placed.
    rect: Option<RECT>,
}

thread_local! {
    static BARS: RefCell<HashMap<isize, Bar>> = RefCell::default();
    // Set while placing a bar, whose own moves need no re-placing.
    static PLACING: Cell<bool> = const { Cell::new(false) };
}

/// Registers `hwnd` as an AppBar and places it; returns the monitor it went to.
pub(super) fn attach(
    hwnd: isize,
    monitor: Option<String>,
    edge: BarAlignment,
    height: u32,
) -> Option<u32> {
    let window = HWND(hwnd as *mut _);
    let mut data = appbar_data(window);
    data.uCallbackMessage = CALLBACK_MESSAGE;
    // SAFETY: `data` is a valid APPBARDATA for this thread's window.
    if unsafe { SHAppBarMessage(ABM_NEW, &mut data) } == 0 {
        tracing::warn!("[ui] the shell refused the bar");
        return None;
    }
    BARS.with_borrow_mut(|bars| {
        bars.insert(
            hwnd,
            Bar {
                monitor,
                edge,
                height,
                rect: None,
            },
        )
    });
    // SAFETY: `subclass` matches SUBCLASSPROC and outlives the window.
    unsafe {
        let _ = SetWindowSubclass(window, Some(subclass), SUBCLASS_ID, 0);
    }
    place(window)
}

/// Moves a registered bar to another edge or height.
pub(super) fn update(hwnd: isize, edge: BarAlignment, height: u32) -> Option<u32> {
    let known = BARS.with_borrow_mut(|bars| {
        bars.get_mut(&hwnd).map(|bar| {
            (bar.edge, bar.height) = (edge, height);
        })
    });
    known.and_then(|()| place(HWND(hwnd as *mut _)))
}

fn appbar_data(window: HWND) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: window,
        ..Default::default()
    }
}

fn notify(window: HWND, message: u32) {
    let mut data = appbar_data(window);
    // SAFETY: `data` is a valid APPBARDATA.
    unsafe { SHAppBarMessage(message, &mut data) };
}

fn pick<'a>(monitors: &'a [Monitor], selected: Option<&str>) -> Option<&'a Monitor> {
    selected
        .and_then(|name| monitors.iter().find(|m| m.name == name))
        .or_else(|| monitors.iter().find(|m| m.primary))
        .or_else(|| monitors.first())
}

fn physical_height(height: u32, dpi: u32) -> i32 {
    ((u64::from(height) * u64::from(dpi) + u64::from(BASE_DPI / 2)) / u64::from(BASE_DPI)) as i32
}

/// The `height` strip of `area` along `edge`, as (left, top, right, bottom).
fn bar_rect(area: [i32; 4], edge: BarAlignment, height: i32) -> [i32; 4] {
    let [left, top, right, bottom] = area;
    match edge {
        BarAlignment::Top => [left, top, right, (top + height).min(bottom)],
        BarAlignment::Bottom => [left, (bottom - height).max(top), right, bottom],
    }
}

fn to_array(rect: RECT) -> [i32; 4] {
    [rect.left, rect.top, rect.right, rect.bottom]
}

fn to_rect([left, top, right, bottom]: [i32; 4]) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

/// Asks the shell for the bar's strip, reserves it and moves the window there.
fn place(window: HWND) -> Option<u32> {
    let key = window.0 as isize;
    let (selected, edge, height) = BARS.with_borrow(|bars| {
        let bar = bars.get(&key)?;
        Some((bar.monitor.clone(), bar.edge, bar.height))
    })?;
    let monitors = monitors::scan();
    let monitor = pick(&monitors, selected.as_deref())?;
    let (mut dpi_x, mut dpi_y) = (BASE_DPI, BASE_DPI);
    // SAFETY: plain out-parameters; on failure the base DPI stays.
    let _ = unsafe { GetDpiForMonitor(monitor.handle, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
    let pixels = physical_height(height, dpi_y);

    let mut data = appbar_data(window);
    data.uEdge = match edge {
        BarAlignment::Top => ABE_TOP,
        BarAlignment::Bottom => ABE_BOTTOM,
    };
    data.rc = to_rect(bar_rect(to_array(monitor.rect), edge, pixels));
    PLACING.set(true);
    // SAFETY: `data` is a valid APPBARDATA for a registered bar.
    unsafe {
        SHAppBarMessage(ABM_QUERYPOS, &mut data);
        // The shell may move the strip off the taskbar; keep the height from there.
        data.rc = to_rect(bar_rect(to_array(data.rc), edge, pixels));
        SHAppBarMessage(ABM_SETPOS, &mut data);
    }
    let rect = data.rc;
    BARS.with_borrow_mut(|bars| {
        if let Some(bar) = bars.get_mut(&key) {
            bar.rect = Some(rect);
        }
    });
    // SAFETY: `window` is this thread's live window.
    let moved = unsafe {
        SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOACTIVATE,
        )
    };
    PLACING.set(false);
    if let Err(err) = moved {
        tracing::warn!("[ui] failed to move the bar: {err}");
    }
    Some(monitor.id)
}

unsafe extern "system" fn subclass(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let key = window.0 as isize;
    match message {
        CALLBACK_MESSAGE => {
            match wparam.0 as u32 {
                ABN_POSCHANGED if !PLACING.get() => {
                    place(window);
                }
                // Make way for full-screen applications (videos, games) and come back after.
                ABN_FULLSCREENAPP => {
                    let after = if lparam.0 != 0 {
                        HWND_BOTTOM
                    } else {
                        HWND_TOPMOST
                    };
                    // SAFETY: `window` is this thread's live window.
                    let _ = unsafe {
                        SetWindowPos(
                            window,
                            Some(after),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        )
                    };
                }
                _ => {}
            }
            return LRESULT(0);
        }
        // Pin the window to its strip: DPI changes, snapping or a drag cannot move it off.
        WM_WINDOWPOSCHANGING => {
            let rect = BARS.with_borrow(|bars| bars.get(&key).and_then(|bar| bar.rect));
            if let Some(rect) = rect {
                // SAFETY: WM_WINDOWPOSCHANGING carries a valid WINDOWPOS.
                let pos = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
                (pos.x, pos.y) = (rect.left, rect.top);
                (pos.cx, pos.cy) = (rect.right - rect.left, rect.bottom - rect.top);
                pos.flags &= !(SWP_NOMOVE | SWP_NOSIZE);
            }
        }
        WM_ACTIVATE => notify(window, ABM_ACTIVATE),
        WM_WINDOWPOSCHANGED => notify(window, ABM_WINDOWPOSCHANGED),
        // However the window goes, give the strip back.
        WM_NCDESTROY => {
            notify(window, ABM_REMOVE);
            BARS.with_borrow_mut(|bars| bars.remove(&key));
            // SAFETY: removes the subclass installed by `attach`.
            unsafe {
                let _ = RemoveWindowSubclass(window, Some(subclass), SUBCLASS_ID);
            }
        }
        _ => {}
    }
    // SAFETY: forwards the message down the subclass chain.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::{BarAlignment, bar_rect, physical_height};

    #[test]
    fn bar_strip_sits_on_the_chosen_edge() {
        let monitor = [0, 0, 1920, 1080];
        assert_eq!(bar_rect(monitor, BarAlignment::Top, 100), [0, 0, 1920, 100]);
        assert_eq!(
            bar_rect(monitor, BarAlignment::Bottom, 100),
            [0, 980, 1920, 1080]
        );
        assert_eq!(
            bar_rect([0, 0, 800, 50], BarAlignment::Top, 100),
            [0, 0, 800, 50]
        );
    }

    #[test]
    fn bar_height_scales_with_monitor_dpi() {
        assert_eq!(physical_height(100, 96), 100);
        assert_eq!(physical_height(100, 144), 150);
        assert_eq!(physical_height(100, 120), 125);
    }
}
