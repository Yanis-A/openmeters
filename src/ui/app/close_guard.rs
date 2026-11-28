// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! Closing OpenMeters from outside (Windows).
//!
//! winit keeps a hidden "thread event target" window that Windows counts as
//! visible, so a tool closing the app's first window (an installer, a task
//! manager, `Process.CloseMainWindow`) may send WM_CLOSE there. Its default
//! handling destroys it, which leaves the process running with no window at
//! all. Here WM_CLOSE on it becomes a close of the main window: a normal quit.
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, GetClassNameW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
    WM_NCDESTROY,
};
use windows::core::BOOL;

const SUBCLASS_ID: usize = 0x0C10;
const TARGET_CLASS: &str = "Winit Thread Event Target";

/// The main window, which a close aimed at winit's hidden window is passed to.
static MAIN_WINDOW: AtomicIsize = AtomicIsize::new(0);

/// Records `main` as the main window and guards its thread's hidden window.
/// Call again whenever the main window is replaced.
pub(super) fn install(main: isize) {
    MAIN_WINDOW.store(main, Ordering::Relaxed);
    let mut target: isize = 0;
    // SAFETY: `find` only runs during this call, while `target` is borrowed for it;
    // `subclass` matches SUBCLASSPROC and removes itself on WM_NCDESTROY.
    // Installing it twice with the same id just replaces the first.
    unsafe {
        let thread = GetWindowThreadProcessId(HWND(main as *mut _), None);
        let _ = EnumThreadWindows(thread, Some(find), LPARAM(&raw mut target as isize));
        if target != 0 {
            let _ = SetWindowSubclass(HWND(target as *mut _), Some(subclass), SUBCLASS_ID, 0);
        }
    }
}

unsafe extern "system" fn find(window: HWND, data: LPARAM) -> BOOL {
    let mut name = [0u16; 64];
    // SAFETY: `name` is a writable buffer of the length passed.
    let len = unsafe { GetClassNameW(window, &mut name) } as usize;
    if String::from_utf16_lossy(&name[..len]) != TARGET_CLASS {
        return true.into();
    }
    // SAFETY: `install` passes a live `isize` for the duration of the enumeration.
    unsafe { *(data.0 as *mut isize) = window.0 as isize };
    false.into()
}

unsafe extern "system" fn subclass(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_CLOSE => {
            let main = MAIN_WINDOW.load(Ordering::Relaxed);
            if main != 0 {
                // SAFETY: a stale handle only makes the post fail.
                let _ = unsafe {
                    PostMessageW(Some(HWND(main as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0))
                };
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            // SAFETY: removes this subclass from the window being destroyed.
            unsafe {
                let _ = RemoveWindowSubclass(window, Some(subclass), id);
                DefSubclassProc(window, message, wparam, lparam)
            }
        }
        // SAFETY: forwards the message this subclass received.
        _ => unsafe { DefSubclassProc(window, message, wparam, lparam) },
    }
}
