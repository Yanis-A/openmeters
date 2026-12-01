// SPDX-License-Identifier: GPL-3.0-or-later

//! One Sightline Meters at a time (Windows).
//!
//! Two instances would share one settings file and, in bar mode, split one
//! reserved strip between two bars. A named mutex marks the running instance;
//! a second launch brings that instance's window to the front and exits.
//!
//! An instance that is closing has no window left but still holds the mutex
//! while it saves its settings, so a launch that finds no window waits a
//! little for it to finish instead of giving up at once.
#![allow(unsafe_code)]

use crate::ui::app::APP_NAME;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WAIT_ABANDONED,
    WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW, ReleaseMutex, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_RESTORE,
    SetForegroundWindow, ShowWindow,
};
use windows::core::{BOOL, PWSTR, w};

/// How long a launch waits for an instance that has no window, as one closing.
const EXIT_WAIT_MS: u32 = 5000;

/// Held for as long as this instance runs.
pub struct Guard(Option<HANDLE>);

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(mutex) = self.0.take() {
            // SAFETY: this thread owns the mutex it created or waited for.
            unsafe {
                let _ = ReleaseMutex(mutex);
                let _ = CloseHandle(mutex);
            }
        }
    }
}

/// Claims the single running instance; `None` if another one runs, which is
/// then brought to the front.
pub fn claim() -> Option<Guard> {
    // SAFETY: a named mutex in this session; the handle is owned by `Guard`.
    let mutex = match unsafe { CreateMutexW(None, true, w!("Local\\SightlineMeters.Instance")) } {
        Ok(mutex) => mutex,
        Err(err) => {
            tracing::warn!("[startup] cannot check for another instance: {err}");
            return Some(Guard(None));
        }
    };
    // SAFETY: reads the error CreateMutexW left on this thread.
    if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
        return Some(Guard(Some(mutex)));
    }
    if activate_other() {
        tracing::info!("[startup] already running; brought it to the front");
        // SAFETY: the handle is ours and not used again.
        let _ = unsafe { CloseHandle(mutex) };
        return None;
    }
    // SAFETY: waits on our own handle to the mutex.
    let wait = unsafe { WaitForSingleObject(mutex, EXIT_WAIT_MS) };
    if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
        return Some(Guard(Some(mutex)));
    }
    tracing::info!("[startup] already running, without a window to show");
    // SAFETY: the handle is ours and not used again.
    let _ = unsafe { CloseHandle(mutex) };
    None
}

/// Whether a window titled `title`, run by the program at `image`, is another
/// instance's main window or bar.
fn is_instance_window(title: &str, image: &Path, own: &Path) -> bool {
    let name = |path: &Path| path.file_name().map(|name| name.to_ascii_lowercase());
    title == APP_NAME && name(image).is_some() && name(image) == name(own)
}

struct Search {
    own: PathBuf,
    own_pid: u32,
    found: Option<HWND>,
}

/// Brings another instance's window to the front; false if it has none.
fn activate_other() -> bool {
    let Ok(own) = std::env::current_exe() else {
        return false;
    };
    let mut search = Search {
        own,
        own_pid: std::process::id(),
        found: None,
    };
    // SAFETY: `search` outlives the enumeration, which runs on this thread.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&raw mut search as isize)) };
    let Some(window) = search.found else {
        return false;
    };
    // SAFETY: plain calls on another process's window, which may be gone already.
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
    }
    true
}

unsafe extern "system" fn visit(window: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `activate_other` passes its live `Search`.
    let search = unsafe { &mut *(lparam.0 as *mut Search) };
    // SAFETY: plain queries on a window that may be gone, reported as failures.
    let found = unsafe {
        let mut title = [0u16; 64];
        let length = GetWindowTextW(window, &mut title).max(0) as usize;
        let title = String::from_utf16_lossy(&title[..length]);
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        IsWindowVisible(window).as_bool()
            && title == APP_NAME
            && pid != search.own_pid
            && image_of(pid).is_some_and(|image| is_instance_window(&title, &image, &search.own))
    };
    if found {
        search.found = Some(window);
    }
    BOOL::from(!found)
}

/// The program process `pid` runs.
fn image_of(pid: u32) -> Option<PathBuf> {
    // SAFETY: a query-only handle, closed before returning.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut path = [0u16; 1024];
        let mut length = path.len() as u32;
        let queried = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(process);
        queried.ok()?;
        Some(String::from_utf16_lossy(&path[..length as usize]).into())
    }
}

#[cfg(test)]
mod tests {
    use super::is_instance_window;
    use std::path::Path;

    #[test]
    fn only_our_main_window_is_another_instance() {
        let own = Path::new(r"C:\Apps\Sightline Meters\sightline-meters.exe");
        let other = Path::new(r"D:\build\release\SIGHTLINE-METERS.EXE");
        let explorer = Path::new(r"C:\Windows\explorer.exe");
        assert!(is_instance_window("Sightline Meters", other, own));
        // A folder of the same name, open in Explorer.
        assert!(!is_instance_window("Sightline Meters", explorer, own));
        assert!(!is_instance_window(
            "Settings - Sightline Meters",
            other,
            own
        ));
    }
}
