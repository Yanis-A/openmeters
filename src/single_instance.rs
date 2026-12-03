// SPDX-License-Identifier: GPL-3.0-or-later

//! One Sightline Meters at a time (Windows).
//!
//! Two instances would share one settings file and, in bar mode, split one
//! reserved strip between two bars. A named mutex marks the running instance;
//! a plain second launch brings that instance's window to the front and exits.
//!
//! An instance that is closing has no window left but still holds the mutex
//! while it saves its settings, so a launch that finds no window waits a
//! little for it to finish instead of giving up at once.
//!
//! A launch with `--layout` hands the layout over to the running instance
//! ([`hand_over`]) and exits with the code its answer gives. It never takes the focus:
//! a minimized window is restored without being activated.
#![allow(unsafe_code)]

use crate::cli::LaunchCode;
use crate::ui::app::APP_NAME;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WAIT_ABANDONED,
    WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW, ReleaseMutex, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    SHOW_WINDOW_CMD, SMTO_ABORTIFHUNG, SMTO_BLOCK, SW_RESTORE, SW_SHOWNOACTIVATE,
    SendMessageTimeoutW, SetForegroundWindow, ShowWindow, WM_COPYDATA,
};
use windows::core::{BOOL, HSTRING, PWSTR, w};

/// How long a launch waits for an instance that has no window, as one closing.
const EXIT_WAIT_MS: u32 = 5000;
/// How long a handover waits for the instance's answer, then for the layout on screen.
/// The instance stops waiting for the screen after as long.
pub(crate) const HANDOVER_WAIT: Duration = Duration::from_millis(2500);
/// Numbers this process's handovers, for their event names.
static HANDOVER_COUNT: AtomicU32 = AtomicU32::new(0);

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

/// Claims the single running instance; `None` if another one runs. That one is
/// brought to the front if `bring_to_front`, as for a plain second launch; a launch
/// with `--layout` leaves it as it is and hands the layout over ([`hand_over`]).
/// Either way, an instance without a window, as one closing, is waited for.
pub fn claim(bring_to_front: bool) -> Option<Guard> {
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
    let has_window = if bring_to_front {
        activate_other()
    } else {
        !instance_windows().is_empty()
    };
    if has_window {
        tracing::info!("[startup] already running (brought to the front: {bring_to_front})");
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
    found: Vec<HWND>,
}

/// Another instance's windows titled as its main window, frontmost first: its main
/// window or bar, and its right-click menu while one is open.
fn instance_windows() -> Vec<HWND> {
    let Ok(own) = std::env::current_exe() else {
        return Vec::new();
    };
    let mut search = Search {
        own,
        own_pid: std::process::id(),
        found: Vec::new(),
    };
    // SAFETY: `search` outlives the enumeration, which runs on this thread.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&raw mut search as isize)) };
    search.found
}

/// Brings another instance's window to the front; false if it has none.
fn activate_other() -> bool {
    let Some(&window) = instance_windows().first() else {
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

/// Restores another instance's first window, if minimized, without activating it, so
/// it draws again; it never comes to the front.
fn restore_other_unfocused() {
    let Some(&window) = instance_windows().first() else {
        return;
    };
    // SAFETY: plain calls on another process's window, which may be gone already.
    unsafe {
        if let Some(command) = unfocused_show(IsIconic(window).as_bool()) {
            let _ = ShowWindow(window, command);
        }
    }
}

/// The `ShowWindow` command a handover gives the instance's window, `iconic` or not:
/// a minimized one is shown in its last place without being activated; any other is
/// left alone.
fn unfocused_show(iconic: bool) -> Option<SHOW_WINDOW_CMD> {
    iconic.then_some(SW_SHOWNOACTIVATE)
}

unsafe extern "system" fn visit(window: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `instance_windows` passes its live `Search`.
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
        search.found.push(window);
    }
    BOOL::from(true)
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

/// Hands the layout called `layout` over to the running instance and returns the code
/// the launch exits with: the instance's answer once it reports the layout on screen, or
/// [`LaunchCode::NoAnswer`] when it has no window or does not answer within
/// [`HANDOVER_WAIT`].
///
/// The instance answers at once with a code ([`reply`]), then sets the named event the
/// payload carries once the layout is on screen. After a 0 or a 4 the launch restores a
/// minimized instance without activating it and waits for the event in the time left.
/// It never takes the focus.
pub fn hand_over(layout: &str) -> LaunchCode {
    let started = Instant::now();
    let left_ms = || {
        let left = HANDOVER_WAIT.saturating_sub(started.elapsed());
        u32::try_from(left.as_millis()).unwrap_or(u32::MAX)
    };
    let windows = instance_windows();
    if windows.is_empty() {
        tracing::info!("[startup] already running, without a window to hand the layout to");
        return LaunchCode::NoAnswer;
    }
    let name = event_name(
        std::process::id(),
        HANDOVER_COUNT.fetch_add(1, Ordering::Relaxed),
    );
    // SAFETY: a named manual-reset event in this session, closed before returning.
    let event = match unsafe { CreateEventW(None, true, false, &HSTRING::from(name.as_str())) } {
        Ok(event) => event,
        Err(err) => {
            tracing::warn!("[startup] cannot wait for the layout handover: {err}");
            return LaunchCode::NoAnswer;
        }
    };
    let mut payload = encode(layout, &name);
    let data = COPYDATASTRUCT {
        dwData: COPYDATA_TAG,
        cbData: u32::try_from(payload.len()).unwrap_or(u32::MAX),
        lpData: payload.as_mut_ptr().cast(),
    };
    // The menu shares the main window's title: the first window whose hook answers counts.
    let mut sent = Err(());
    for window in windows {
        let timeout = left_ms();
        if timeout == 0 {
            break;
        }
        let mut raw = 0usize;
        // SAFETY: `data` and the payload it points to outlive the call, which returns
        // once the instance has handled the message or the timeout passed; Windows
        // copies them into the instance's process.
        let delivered = unsafe {
            SendMessageTimeoutW(
                window,
                WM_COPYDATA,
                WPARAM(0),
                LPARAM(&raw const data as isize),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                timeout,
                Some(&mut raw),
            )
        };
        if delivered.0 != 0
            && let Some(code) = reply_code(raw)
        {
            sent = Ok(code);
            break;
        }
    }
    let waits = waits_for_screen(sent);
    // Restored before the wait, but never brought to the front: a minimized window draws
    // no frame, so it could never report the layout on screen.
    if waits {
        restore_other_unfocused();
    }
    // SAFETY: waits on our own handle to the event.
    let signalled = waits && unsafe { WaitForSingleObject(event, left_ms()) } == WAIT_OBJECT_0;
    // SAFETY: the handle is ours and not used again.
    let _ = unsafe { CloseHandle(event) };
    let code = answer_to_code(sent, signalled);
    tracing::info!("[startup] already running; handed the layout over: {code:?}");
    code
}

/// Tags a `WM_COPYDATA` that carries a handed-over layout.
pub(crate) const COPYDATA_TAG: usize = 0x534C_4C59;
/// The payload format [`encode`] writes.
const PAYLOAD_VERSION: u8 = 1;
/// What every event name [`hand_over`] creates starts with.
const EVENT_PREFIX: &str = "Local\\SightlineMeters.Applied.";

/// The bytes a launch hands `layout` over in, with the name of the event the instance
/// sets once the layout is on screen: a version byte, then the layout and the event name,
/// each as its length in UTF-8 bytes (four bytes, little-endian) and its bytes.
pub(crate) fn encode(layout: &str, event_name: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(9 + layout.len() + event_name.len());
    bytes.push(PAYLOAD_VERSION);
    for text in [layout, event_name] {
        let length = u32::try_from(text.len()).unwrap_or(u32::MAX);
        bytes.extend_from_slice(&length.to_le_bytes());
        bytes.extend_from_slice(text.as_bytes());
    }
    bytes
}

/// The layout and event name [`encode`] wrote, or `None` for any other bytes, among them
/// an event name no launch creates.
pub(crate) fn decode(bytes: &[u8]) -> Option<(String, String)> {
    fn text(bytes: &[u8]) -> Option<(&str, &[u8])> {
        let (length, rest) = bytes.split_first_chunk::<4>()?;
        let length = usize::try_from(u32::from_le_bytes(*length)).ok()?;
        let (text, rest) = rest.split_at_checked(length)?;
        Some((std::str::from_utf8(text).ok()?, rest))
    }
    let (&version, rest) = bytes.split_first()?;
    if version != PAYLOAD_VERSION {
        return None;
    }
    let (layout, rest) = text(rest)?;
    let (event, rest) = text(rest)?;
    (rest.is_empty() && is_event_name(event)).then(|| (layout.to_owned(), event.to_owned()))
}

/// The name of the event the `counter`th handover of process `pid` waits on.
fn event_name(pid: u32, counter: u32) -> String {
    format!("{EVENT_PREFIX}{pid}.{counter}")
}

/// Whether `name` is one [`event_name`] gives.
fn is_event_name(name: &str) -> bool {
    let number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    name.strip_prefix(EVENT_PREFIX)
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(pid, counter)| number(pid) && number(counter))
}

/// Marks the hook's replies; the code is the low byte.
const REPLY_TAG: isize = 0x534C_0000;

/// What the hook replies for `code`, told apart from the 0 a window without the hook
/// returns.
pub(crate) fn reply(code: LaunchCode) -> isize {
    REPLY_TAG | code as isize
}

/// The code in the instance's [`reply`], or `None` if another window answered.
fn reply_code(raw: usize) -> Option<isize> {
    let raw = raw as isize;
    (raw & !0xFF == REPLY_TAG).then_some(raw & 0xFF)
}

/// Whether the launch waits for the layout on screen after the hook's reply (`Err` when
/// no hook answered): only after 0 and 4, which the instance reports so. Any other reply
/// exits at once.
fn waits_for_screen(sent: Result<isize, ()>) -> bool {
    const APPLIED: isize = LaunchCode::Applied as isize;
    const ABSENT: isize = LaunchCode::MonitorAbsent as isize;
    matches!(sent, Ok(APPLIED | ABSENT))
}

/// The code a handover ends with: what the instance's hook replied (`Err` when no hook
/// answered in time), and whether the instance then reported the layout on screen.
pub fn answer_to_code(sent: Result<isize, ()>, signalled: bool) -> LaunchCode {
    const APPLIED: isize = LaunchCode::Applied as isize;
    const UNKNOWN: isize = LaunchCode::UnknownLayout as isize;
    const ABSENT: isize = LaunchCode::MonitorAbsent as isize;
    match (sent, signalled) {
        (Ok(UNKNOWN), _) => LaunchCode::UnknownLayout,
        (Ok(APPLIED), true) => LaunchCode::Applied,
        (Ok(ABSENT), true) => LaunchCode::MonitorAbsent,
        _ => LaunchCode::NoAnswer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn payload_round_trips() {
        let event = event_name(1234, 0);
        for name in [
            "Reel EDM",
            "  spaced  out ",
            r#"say "hi""#,
            "Café Ünïcødé 日本",
        ] {
            let decoded = decode(&encode(name, &event));
            assert_eq!(decoded, Some((name.to_owned(), event.clone())), "{name}");
        }
    }

    #[test]
    fn a_foreign_payload_is_ignored() {
        let event = event_name(1234, 56);
        let bytes = encode("Reel EDM", &event);
        assert!(decode(&bytes).is_some());
        let mut other_version = bytes.clone();
        other_version[0] = PAYLOAD_VERSION + 1;
        assert_eq!(decode(&other_version), None);
        for cut in 0..bytes.len() {
            assert_eq!(decode(&bytes[..cut]), None, "cut at {cut}");
        }
        assert_eq!(decode(&[]), None);
        assert_eq!(decode(&[bytes.as_slice(), b"x"].concat()), None);
        // An event the launch did not create is never set.
        assert_eq!(decode(&encode("Reel EDM", "Local\\Other")), None);
        let mut bad_utf8 = bytes.clone();
        bad_utf8[5] = 0xFF;
        assert_eq!(decode(&bad_utf8), None);
    }

    #[test]
    fn answers_map_to_codes() {
        use LaunchCode::*;
        assert_eq!(answer_to_code(Ok(0), true), Applied);
        assert_eq!(answer_to_code(Ok(4), true), MonitorAbsent);
        assert_eq!(answer_to_code(Ok(2), true), UnknownLayout);
        assert_eq!(answer_to_code(Ok(2), false), UnknownLayout);
        assert_eq!(answer_to_code(Ok(0), false), NoAnswer);
        assert_eq!(answer_to_code(Ok(4), false), NoAnswer);
        assert_eq!(answer_to_code(Err(()), true), NoAnswer);
        assert_eq!(answer_to_code(Err(()), false), NoAnswer);
        // A reply no hook gives.
        assert_eq!(answer_to_code(Ok(7), true), NoAnswer);
    }

    #[test]
    fn only_codes_that_report_on_screen_are_waited_for() {
        assert!(waits_for_screen(Ok(0)));
        assert!(waits_for_screen(Ok(4)));
        assert!(!waits_for_screen(Ok(2)));
        // A reply no hook gives exits at once, as no answer.
        assert!(!waits_for_screen(Ok(3)));
        assert!(!waits_for_screen(Ok(7)));
        assert!(!waits_for_screen(Err(())));
    }

    #[test]
    fn a_handover_restores_a_minimized_window_without_activating_it() {
        assert_eq!(unfocused_show(true), Some(SW_SHOWNOACTIVATE));
        // A window already showing is left as it is.
        assert_eq!(unfocused_show(false), None);
    }

    #[test]
    fn only_the_hook_s_reply_carries_a_code() {
        for code in [
            LaunchCode::Applied,
            LaunchCode::UnknownLayout,
            LaunchCode::MonitorAbsent,
        ] {
            assert_eq!(reply_code(reply(code) as usize), Some(code as isize));
        }
        // A window without the hook leaves WM_COPYDATA to DefWindowProc: 0.
        assert_eq!(reply_code(0), None);
        assert_eq!(reply_code(1), None);
    }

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
