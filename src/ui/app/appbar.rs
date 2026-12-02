// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! Bar mode on Windows: the bar window registers as an AppBar, the way the
//! taskbar does, so the shell reserves its strip of the monitor.
//!
//! While a full-screen application (a game, a video, F11) covers the bar's
//! monitor, the bar steps behind it and stops drawing. Windows announces
//! full-screen applications without saying where, so the bar checks that the
//! foreground window covers its own monitor, and checks again every second
//! for as long as the announcement holds.
//!
//! Everything here runs on the UI thread, which owns the window.
#![allow(unsafe_code)]

use super::appbar_log::{self as log, rect as show};
use super::monitors::{self, Monitor};
use crate::persistence::settings::BarAlignment;
use crate::util::Notifier;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO,
    MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_TOP, ABM_ACTIVATE, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS,
    ABM_WINDOWPOSCHANGED, ABN_FULLSCREENAPP, ABN_POSCHANGED, APPBARDATA, DefSubclassProc,
    RemoveWindowSubclass, SHAppBarMessage, SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowRect, HWND_BOTTOM, HWND_TOPMOST, KillTimer,
    RegisterWindowMessageW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetTimer, SetWindowPos,
    WINDOWPOS, WM_ACTIVATE, WM_APP, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_NCDESTROY,
    WM_SETTINGCHANGE, WM_TIMER, WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING,
};
use windows::core::w;

/// The message the shell sends AppBar notifications with.
const CALLBACK_MESSAGE: u32 = WM_APP + 0x0BA2;
const SUBCLASS_ID: usize = 0x0BA2;
const BASE_DPI: u32 = 96;
const RECHECK_TIMER: usize = 0x0BA3;
const RECHECK_MS: u32 = 1000;
/// Window classes of the desktop, which covers every monitor without being full screen.
const DESKTOP_CLASSES: [&str; 2] = ["Progman", "WorkerW"];

static COVERED: AtomicBool = AtomicBool::new(false);
static CHANGES: LazyLock<Notifier> = LazyLock::new(Notifier::default);
/// Sent to top-level windows when Explorer (re)starts, which drops every AppBar.
static TASKBAR_CREATED: LazyLock<u32> =
    // SAFETY: registers (or looks up) a system-wide message name.
    LazyLock::new(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });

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
    // Windows says a full-screen application is open, somewhere.
    static ANNOUNCED: Cell<bool> = const { Cell::new(false) };
}

/// Whether a full-screen application covers the bar, which then draws nothing.
pub(super) fn covered() -> bool {
    COVERED.load(Ordering::Acquire)
}

/// Wakes when `covered` changes.
pub(super) fn changes() -> Notifier {
    CHANGES.clone()
}

/// Whether the foreground window, other than `own`, covers all of `monitor`.
fn full_screen_on(monitor: HMONITOR, own: HWND) -> bool {
    // SAFETY: plain queries; the handles may be stale, which the calls report as failures.
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_invalid() || foreground == own {
            return false;
        }
        let mut class = [0u16; 64];
        let length = GetClassNameW(foreground, &mut class).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..length]);
        if DESKTOP_CLASSES.contains(&class.as_str()) {
            return false;
        }
        if MonitorFromWindow(foreground, MONITOR_DEFAULTTONULL) != monitor {
            return false;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut rect = RECT::default();
        if !GetMonitorInfoW(monitor, &mut info).as_bool()
            || GetWindowRect(foreground, &mut rect).is_err()
        {
            return false;
        }
        let area = info.rcMonitor;
        rect.left <= area.left
            && rect.top <= area.top
            && rect.right >= area.right
            && rect.bottom >= area.bottom
    }
}

/// The monitor the bar is on, or is to go to once placed.
fn bar_monitor(window: HWND) -> Option<HMONITOR> {
    let key = window.0 as isize;
    let (placed, selected) = BARS.with_borrow(|bars| {
        let bar = bars.get(&key)?;
        Some((bar.rect.is_some(), bar.monitor.clone()))
    })?;
    if placed {
        // SAFETY: `window` is this thread's live window.
        return Some(unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) });
    }
    let monitors = monitors::scan();
    pick(&monitors, selected.as_deref()).map(|monitor| monitor.handle)
}

/// Steps the bar behind a full-screen application, or brings it back.
fn set_covered(window: HWND, on: bool) {
    let changed = COVERED.swap(on, Ordering::AcqRel) != on;
    if changed {
        CHANGES.notify();
    }
    log::event(format!(
        "covered={on} ({}); z-order {}",
        if changed { "changed" } else { "unchanged" },
        if on { "HWND_BOTTOM" } else { "HWND_TOPMOST" }
    ));
    let placed =
        BARS.with_borrow(|bars| bars.get(&(window.0 as isize)).map(|bar| bar.rect.is_some()));
    if !on && placed == Some(false) {
        // It waited for the full-screen application to close before taking its strip.
        place(window, "full-screen application gone");
        return;
    }
    let after = if on { HWND_BOTTOM } else { HWND_TOPMOST };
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

fn recheck(window: HWND) {
    let covering = bar_monitor(window).is_some_and(|monitor| full_screen_on(monitor, window));
    set_covered(window, covering);
}

/// Starts or stops watching a full-screen application Windows announced.
fn announce(window: HWND, open: bool) {
    log::event(format!("ABN_FULLSCREENAPP open={open}"));
    ANNOUNCED.set(open);
    // SAFETY: a timer on this thread's live window, stopped with it.
    unsafe {
        if open {
            SetTimer(Some(window), RECHECK_TIMER, RECHECK_MS, None);
        } else {
            let _ = KillTimer(Some(window), RECHECK_TIMER);
        }
    }
    if open {
        recheck(window);
    } else {
        set_covered(window, false);
    }
}

/// Asks the shell to treat `window` as an AppBar; false if it refused.
fn register(window: HWND) -> bool {
    let mut data = appbar_data(window);
    data.uCallbackMessage = CALLBACK_MESSAGE;
    // SAFETY: `data` is a valid APPBARDATA for this thread's window.
    let accepted = unsafe { SHAppBarMessage(ABM_NEW, &mut data) != 0 };
    log::event(format!(
        "ABM_NEW window={:#x} {}",
        window.0 as usize,
        if accepted { "accepted" } else { "refused" }
    ));
    accepted
}

/// Registers `hwnd` as an AppBar and places it; returns the monitor it went to.
pub(super) fn attach(
    hwnd: isize,
    monitor: Option<String>,
    edge: BarAlignment,
    height: u32,
) -> Option<u32> {
    let window = HWND(hwnd as *mut _);
    let screens: Vec<String> = monitors::scan()
        .iter()
        .map(|m| {
            let primary = if m.primary { " (primary)" } else { "" };
            format!("{:?}{primary} {}", m.name, show(m.rect))
        })
        .collect();
    log::event(format!(
        "attach: monitor={monitor:?} edge={edge:?} height={height} (logical); monitors: {}",
        screens.join("; ")
    ));
    // Looked up now, so a restart of Explorer is recognised when it comes.
    LazyLock::force(&TASKBAR_CREATED);
    if !register(window) {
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
    // Started under a game: wait behind it, off screen, and take no strip from it yet.
    let target = bar_monitor(window);
    if target.is_some_and(|monitor| full_screen_on(monitor, window)) {
        announce(window, true);
        let monitors = monitors::scan();
        let selected = BARS.with_borrow(|bars| bars.get(&hwnd).and_then(|bar| bar.monitor.clone()));
        return pick(&monitors, selected.as_deref()).map(|monitor| monitor.id);
    }
    place(window, "attach")
}

/// Moves a registered bar to another edge or height.
pub(super) fn update(hwnd: isize, edge: BarAlignment, height: u32) -> Option<u32> {
    let known = BARS.with_borrow_mut(|bars| {
        bars.get_mut(&hwnd).map(|bar| {
            (bar.edge, bar.height) = (edge, height);
        })
    });
    known.and_then(|()| place(HWND(hwnd as *mut _), "edge or height changed"))
}

fn appbar_data(window: HWND) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: window,
        ..Default::default()
    }
}

fn notify(window: HWND, message: u32) {
    log::event(match message {
        ABM_ACTIVATE => "ABM_ACTIVATE",
        ABM_WINDOWPOSCHANGED => "ABM_WINDOWPOSCHANGED",
        ABM_REMOVE => "ABM_REMOVE",
        _ => "ABM_?",
    });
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
fn place(window: HWND, reason: &str) -> Option<u32> {
    let key = window.0 as isize;
    let (selected, edge, height, placed) = BARS.with_borrow(|bars| {
        let bar = bars.get(&key)?;
        Some((
            bar.monitor.clone(),
            bar.edge,
            bar.height,
            bar.rect.is_some(),
        ))
    })?;
    if covered() && !placed {
        log::event(format!(
            "place ({reason}): skipped, covered and not placed yet"
        ));
        return None;
    }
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
    let asked = data.rc;
    PLACING.set(true);
    // SAFETY: `data` is a valid APPBARDATA for a registered bar.
    let queried = unsafe {
        SHAppBarMessage(ABM_QUERYPOS, &mut data);
        let queried = data.rc;
        // The shell may move the strip off the taskbar; keep the height from there.
        data.rc = to_rect(bar_rect(to_array(data.rc), edge, pixels));
        SHAppBarMessage(ABM_SETPOS, &mut data);
        queried
    };
    let rect = data.rc;
    log::event(format!(
        "place ({reason}): monitor {:?} {} dpi {dpi_y}; {height} logical = {pixels} px; \
         ABM_QUERYPOS asked {} got {}; ABM_SETPOS {}",
        monitor.name,
        show(monitor.rect),
        show(asked),
        show(queried),
        show(rect)
    ));
    BARS.with_borrow_mut(|bars| {
        if let Some(bar) = bars.get_mut(&key) {
            bar.rect = Some(rect);
        }
    });
    // SAFETY: `window` is this thread's live window.
    let moved = unsafe {
        SetWindowPos(
            window,
            Some(if covered() { HWND_BOTTOM } else { HWND_TOPMOST }),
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
        log::event(format!("SetWindowPos failed: {err}"));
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
    // Explorer restarted and forgot the bar: register it and take its strip again.
    if message == *TASKBAR_CREATED && message != 0 {
        tracing::info!("[ui] Explorer restarted; registering the bar again");
        log::event("TaskbarCreated: Explorer restarted");
        BARS.with_borrow_mut(|bars| {
            if let Some(bar) = bars.get_mut(&key) {
                bar.rect = None;
            }
        });
        if register(window) {
            place(window, "Explorer restarted");
        }
        return LRESULT(0);
    }
    match message {
        CALLBACK_MESSAGE => {
            match wparam.0 as u32 {
                ABN_POSCHANGED if !PLACING.get() => {
                    log::event("ABN_POSCHANGED");
                    place(window, "ABN_POSCHANGED");
                }
                ABN_POSCHANGED => log::event("ABN_POSCHANGED while placing: ignored"),
                // Make way for full-screen applications (videos, games) and come back after.
                ABN_FULLSCREENAPP => announce(window, lparam.0 != 0),
                other => log::event(format!("AppBar notification {other}")),
            }
            return LRESULT(0);
        }
        // Pin the window to its strip: DPI changes, snapping or a drag cannot move it off.
        WM_WINDOWPOSCHANGING => {
            let rect = BARS.with_borrow(|bars| bars.get(&key).and_then(|bar| bar.rect));
            if let Some(rect) = rect {
                // SAFETY: WM_WINDOWPOSCHANGING carries a valid WINDOWPOS.
                let pos = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
                let size = (rect.right - rect.left, rect.bottom - rect.top);
                let moving =
                    !pos.flags.contains(SWP_NOMOVE) && (pos.x, pos.y) != (rect.left, rect.top);
                let sizing = !pos.flags.contains(SWP_NOSIZE) && (pos.cx, pos.cy) != size;
                if moving || sizing {
                    log::event(format!(
                        "WM_WINDOWPOSCHANGING to {},{} {}x{} pinned back to {}",
                        pos.x,
                        pos.y,
                        pos.cx,
                        pos.cy,
                        show(rect)
                    ));
                }
                (pos.x, pos.y) = (rect.left, rect.top);
                (pos.cx, pos.cy) = (rect.right - rect.left, rect.bottom - rect.top);
                pos.flags &= !(SWP_NOMOVE | SWP_NOSIZE);
            }
        }
        WM_TIMER if wparam.0 == RECHECK_TIMER => {
            if ANNOUNCED.get() {
                recheck(window);
            }
            return LRESULT(0);
        }
        WM_DPICHANGED => log::event(format!("WM_DPICHANGED dpi {}", (wparam.0 >> 16) & 0xFFFF)),
        WM_DISPLAYCHANGE => log::event(format!(
            "WM_DISPLAYCHANGE {}x{} {} bpp",
            lparam.0 & 0xFFFF,
            (lparam.0 >> 16) & 0xFFFF,
            wparam.0
        )),
        WM_SETTINGCHANGE => log::event(format!("WM_SETTINGCHANGE action {:#x}", wparam.0)),
        WM_ACTIVATE => notify(window, ABM_ACTIVATE),
        WM_WINDOWPOSCHANGED => notify(window, ABM_WINDOWPOSCHANGED),
        // However the window goes, give the strip back.
        WM_NCDESTROY => {
            notify(window, ABM_REMOVE);
            // SAFETY: stops this window's timer, if any.
            unsafe {
                let _ = KillTimer(Some(window), RECHECK_TIMER);
            }
            ANNOUNCED.set(false);
            if COVERED.swap(false, Ordering::AcqRel) {
                CHANGES.notify();
            }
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
