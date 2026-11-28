// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! Closing OpenMeters reliably (Windows).
//!
//! winit keeps a hidden "thread event target" window that Windows counts as
//! visible, so a tool closing the app's first window (an installer, a task
//! manager, `Process.CloseMainWindow`) may send WM_CLOSE there. Its default
//! handling destroys it, which leaves the process running with no window at
//! all. Here WM_CLOSE on it asks the app to quit, which works even while a bar
//! waits for a monitor and no main window exists.
//!
//! winit also checks for an exit only once its wait for messages returns; an
//! exit asked for just before it waits, with every window gone, left the
//! process waiting forever. Quitting posts a few empty messages to wake it.
#![allow(unsafe_code)]

use crate::util::Notifier;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, GetClassNameW, GetWindowThreadProcessId, PostThreadMessageW, WM_CLOSE,
    WM_NCDESTROY, WM_NULL,
};
use windows::core::BOOL;

const SUBCLASS_ID: usize = 0x0C10;
const TARGET_CLASS: &str = "Winit Thread Event Target";

/// Wakes when another program asked OpenMeters to close.
static CLOSE_REQUESTS: LazyLock<Notifier> = LazyLock::new(Notifier::default);
/// The thread running the event loop.
static UI_THREAD: AtomicU32 = AtomicU32::new(0);
const WAKE_INTERVAL: Duration = Duration::from_millis(100);
const WAKES: u32 = 20;

/// Wakes when another program asked OpenMeters to close: quit then.
pub(super) fn close_requests() -> Notifier {
    CLOSE_REQUESTS.clone()
}

/// Guards the hidden window of the thread running `main`, the main window.
/// Call again whenever the main window is replaced.
pub(super) fn install(main: isize) {
    let mut target: isize = 0;
    // SAFETY: `find` only runs during this call, while `target` is borrowed for it;
    // `subclass` matches SUBCLASSPROC and removes itself on WM_NCDESTROY.
    // Installing it twice with the same id just replaces the first.
    unsafe {
        let thread = GetWindowThreadProcessId(HWND(main as *mut _), None);
        UI_THREAD.store(thread, Ordering::Relaxed);
        let _ = EnumThreadWindows(thread, Some(find), LPARAM(&raw mut target as isize));
        if target != 0 {
            let _ = SetWindowSubclass(HWND(target as *mut _), Some(subclass), SUBCLASS_ID, 0);
        }
    }
}

/// Wakes the event loop a few times after quitting was asked for, so it sees
/// the exit even if it went back to waiting first.
pub(super) fn wake_event_loop() {
    let thread = UI_THREAD.load(Ordering::Relaxed);
    if thread == 0 {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("openmeters-exit-wake".into())
        .spawn(move || {
            for _ in 0..WAKES {
                std::thread::sleep(WAKE_INTERVAL);
                // SAFETY: an empty message; it fails harmlessly once the thread has no queue.
                if unsafe { PostThreadMessageW(thread, WM_NULL, WPARAM(0), LPARAM(0)) }.is_err() {
                    return;
                }
            }
        });
    if let Err(err) = spawned {
        tracing::warn!("[ui] failed to start the exit wake-up: {err}");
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
            CLOSE_REQUESTS.notify();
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
