// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! Alt + drag on Windows: moves a window, or resizes it from the edge under
//! the pointer. Borderless windows have no frame to grab otherwise.
//!
//! The drag is driven here rather than by the shell's move loop, which would
//! snap the window to half the screen at an edge. The click never reaches the
//! visuals, so nothing under the pointer gets selected or resized.
#![allow(unsafe_code)]

use super::windowing::{RESIZE_MARGIN, WINDOW_MIN_SIZE, resize_direction};
use iced::window::Direction;
use iced::{Point, Size};
use std::cell::Cell;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_MENU,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowRect, SC_KEYMENU, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
    WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_SYSCOMMAND,
};

const SUBCLASS_ID: usize = 0x0A17;
const BASE_DPI: f32 = 96.0;

#[derive(Clone, Copy)]
struct Drag {
    window: isize,
    cursor: POINT,
    rect: [i32; 4],
    direction: Option<Direction>,
    min_size: (i32, i32),
}

thread_local! {
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
    // Releasing Alt after a drag would otherwise open the window menu.
    static SWALLOW_ALT: Cell<bool> = const { Cell::new(false) };
}

/// Lets Alt + drag move or resize `hwnd`.
pub(super) fn install(hwnd: isize) {
    // SAFETY: `subclass` matches SUBCLASSPROC and removes itself on WM_NCDESTROY.
    unsafe {
        let _ = SetWindowSubclass(HWND(hwnd as *mut _), Some(subclass), SUBCLASS_ID, 0);
    }
}

/// `rect` (left, top, right, bottom) after the pointer moved by (`dx`, `dy`).
fn dragged(
    [left, top, right, bottom]: [i32; 4],
    direction: Option<Direction>,
    (dx, dy): (i32, i32),
    (min_width, min_height): (i32, i32),
) -> [i32; 4] {
    use Direction::*;
    let Some(direction) = direction else {
        return [left + dx, top + dy, right + dx, bottom + dy];
    };
    let (west, east, north, south) = match direction {
        North => (false, false, true, false),
        South => (false, false, false, true),
        East => (false, true, false, false),
        West => (true, false, false, false),
        NorthEast => (false, true, true, false),
        NorthWest => (true, false, true, false),
        SouthEast => (false, true, false, true),
        SouthWest => (true, false, false, true),
    };
    let left = if west {
        (left + dx).min(right - min_width)
    } else {
        left
    };
    let right = if east {
        (right + dx).max(left + min_width)
    } else {
        right
    };
    let top = if north {
        (top + dy).min(bottom - min_height)
    } else {
        top
    };
    let bottom = if south {
        (bottom + dy).max(top + min_height)
    } else {
        bottom
    };
    [left, top, right, bottom]
}

fn cursor() -> Option<POINT> {
    let mut point = POINT::default();
    // SAFETY: plain out-parameter.
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some(point)
}

fn begin(window: HWND, lparam: LPARAM) -> Option<Drag> {
    let mut rect = RECT::default();
    // SAFETY: `window` is the live window this message came to.
    unsafe { GetWindowRect(window, &mut rect) }.ok()?;
    // SAFETY: as above.
    let scale = unsafe { GetDpiForWindow(window) } as f32 / BASE_DPI;
    let scale = if scale > 0.0 { scale } else { 1.0 };
    // Client coordinates, in physical pixels; the window has no frame.
    let (x, y) = (lparam.0 as i16 as f32, (lparam.0 >> 16) as i16 as f32);
    let size = Size::new(
        (rect.right - rect.left) as f32,
        (rect.bottom - rect.top) as f32,
    );
    Some(Drag {
        window: window.0 as isize,
        cursor: cursor()?,
        rect: [rect.left, rect.top, rect.right, rect.bottom],
        direction: resize_direction(size, Point::new(x, y), RESIZE_MARGIN * scale),
        min_size: (
            (WINDOW_MIN_SIZE.width * scale).round() as i32,
            (WINDOW_MIN_SIZE.height * scale).round() as i32,
        ),
    })
}

fn follow(window: HWND, drag: Drag) {
    let Some(now) = cursor() else {
        return;
    };
    let delta = (now.x - drag.cursor.x, now.y - drag.cursor.y);
    let [left, top, right, bottom] = dragged(drag.rect, drag.direction, delta, drag.min_size);
    // SAFETY: `window` is the live window being dragged.
    let _ = unsafe {
        SetWindowPos(
            window,
            None,
            left,
            top,
            right - left,
            bottom - top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
}

unsafe extern "system" fn subclass(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let dragging = DRAG.get().filter(|drag| drag.window == window.0 as isize);
    match message {
        // SAFETY: GetKeyState only reads this thread's keyboard state.
        WM_LBUTTONDOWN if unsafe { GetKeyState(i32::from(VK_MENU.0)) } < 0 => {
            if let Some(drag) = begin(window, lparam) {
                DRAG.set(Some(drag));
                SWALLOW_ALT.set(true);
                // SAFETY: capture keeps the moves coming outside the window.
                unsafe { SetCapture(window) };
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE if dragging.is_some() => {
            if let Some(drag) = dragging {
                follow(window, drag);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP if dragging.is_some() => {
            DRAG.set(None);
            // SAFETY: releases the capture taken on the press.
            let _ = unsafe { ReleaseCapture() };
            return LRESULT(0);
        }
        WM_CAPTURECHANGED if dragging.is_some() => DRAG.set(None),
        // The window menu a lone Alt release opens, right after a drag.
        WM_SYSCOMMAND if wparam.0 as u32 & 0xFFF0 == SC_KEYMENU && lparam.0 == 0 => {
            if SWALLOW_ALT.replace(false) {
                return LRESULT(0);
            }
        }
        WM_NCDESTROY => {
            // SAFETY: removes the subclass installed by `install`.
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
    use super::dragged;
    use iced::window::Direction;

    #[test]
    fn a_drag_moves_or_resizes_within_the_minimum_size() {
        let rect = [100, 100, 500, 400];
        let min = (200, 150);
        assert_eq!(dragged(rect, None, (10, -20), min), [110, 80, 510, 380]);
        assert_eq!(
            dragged(rect, Some(Direction::SouthEast), (30, 40), min),
            [100, 100, 530, 440]
        );
        assert_eq!(
            dragged(rect, Some(Direction::West), (350, 0), min),
            [300, 100, 500, 400]
        );
        assert_eq!(
            dragged(rect, Some(Direction::North), (0, -50), min),
            [100, 50, 500, 400]
        );
    }
}
