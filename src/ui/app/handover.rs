// SPDX-License-Identifier: GPL-3.0-or-later

//! A `--layout` launch handed over to this instance (Windows).
//!
//! The launch sends the layout's name to the main window in a `WM_COPYDATA`
//! (`single_instance::hand_over`). A hook on the main window, in bar and in window mode,
//! answers at once with a code and passes the layout to the app through [`events`]. The
//! app sets the launch's event ([`signal_on_screen`]) once the layout is on screen; the
//! launch exits with the code then.
#![allow(unsafe_code)]

use crate::cli::LaunchCode;
use crate::persistence::layouts::{Fits, Layout, LayoutStore};
use crate::single_instance::{COPYDATA_TAG, decode, reply};
use std::sync::LazyLock;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{WM_COPYDATA, WM_NCDESTROY};
use windows::core::HSTRING;

const SUBCLASS_ID: usize = 0x0D1F;

/// A layout a launch handed over, and the event to set once it is on screen.
#[derive(Debug, Clone)]
pub(super) struct Handover {
    pub(super) layout: String,
    pub(super) event: String,
}

type Channel = (
    async_channel::Sender<Handover>,
    async_channel::Receiver<Handover>,
);

/// The layouts the hook passed on, until the app takes them.
static HANDOVERS: LazyLock<Channel> = LazyLock::new(async_channel::unbounded);

/// The layouts launches hand over, as the hook accepted them.
pub(super) fn events(_: &()) -> async_channel::Receiver<Handover> {
    HANDOVERS.1.clone()
}

/// Hooks the main window `main` for handovers; `in_bar` tells whether it is the bar.
/// Call again for every new main window, as after a mode switch.
pub(super) fn install(main: isize, in_bar: bool) {
    // SAFETY: `subclass` matches SUBCLASSPROC and removes itself on WM_NCDESTROY;
    // installing it again with the same id only replaces its data.
    unsafe {
        let _ = SetWindowSubclass(
            HWND(main as *mut _),
            Some(subclass),
            SUBCLASS_ID,
            usize::from(in_bar),
        );
    }
}

/// Tells the launch that handed a layout over with `event` that the layout is on screen.
#[expect(
    dead_code,
    reason = "the app signals once it applies a handover (task 7)"
)]
pub(super) fn signal_on_screen(event: &str) {
    // SAFETY: opens the launch's event by name and closes the handle before returning;
    // it fails harmlessly once the launch stopped waiting and closed it.
    unsafe {
        match OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(event)) {
            Ok(handle) => {
                let _ = SetEvent(handle);
                let _ = CloseHandle(handle);
            }
            Err(err) => tracing::info!("[handover] the launch stopped waiting: {err}"),
        }
    }
}

/// Checks the layout a launch named, passes it on unless it is unknown, and returns the
/// code to answer at once.
fn receive(layout: String, event: String, in_bar: bool) -> LaunchCode {
    let store = LayoutStore::new(&crate::persistence::config_dir());
    let found = store.find(&layout);
    let connected = super::connected_monitors();
    let code = answer(
        found.as_ref().map(|entry| &entry.layout),
        in_bar,
        &connected,
    );
    tracing::info!("[handover] a launch handed over {layout:?}: {code:?}");
    if code != LaunchCode::UnknownLayout {
        let _ = HANDOVERS.0.try_send(Handover { layout, event });
    }
    code
}

/// What the hook replies at once for the layout a launch names: `layout` is what the
/// store found under that name, `in_bar` whether the main window is the bar, `connected`
/// the monitors there are. As `apply_layout` does for a launch, a bar layout ends in the
/// bar, a window layout in the window, and one for both in the mode in use; only in the
/// bar does a saved monitor count.
fn answer(layout: Option<&Layout>, in_bar: bool, connected: &[String]) -> LaunchCode {
    let Some(layout) = layout else {
        return LaunchCode::UnknownLayout;
    };
    let ends_in_bar = match layout.fits {
        Fits::Bar => true,
        Fits::Window => false,
        Fits::Both => in_bar,
    };
    let monitor = layout.placement.as_ref().and_then(|p| p.monitor.as_ref());
    match monitor {
        Some(name) if ends_in_bar && !connected.contains(name) => LaunchCode::MonitorAbsent,
        _ => LaunchCode::Applied,
    }
}

unsafe extern "system" fn subclass(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    in_bar: usize,
) -> LRESULT {
    match message {
        WM_COPYDATA => {
            // SAFETY: WM_COPYDATA carries a COPYDATASTRUCT valid for this call.
            let copied = unsafe { (lparam.0 as *const COPYDATASTRUCT).as_ref() };
            if let Some(copied) = copied.filter(|copied| copied.dwData == COPYDATA_TAG) {
                let bytes = if copied.lpData.is_null() {
                    &[][..]
                } else {
                    // SAFETY: Windows copied `cbData` bytes to `lpData` for this call.
                    unsafe {
                        std::slice::from_raw_parts(copied.lpData.cast(), copied.cbData as usize)
                    }
                };
                // A payload that does not read gets no code, which the launch takes for no
                // answer.
                let answered = decode(bytes).map_or(0, |(layout, event)| {
                    reply(receive(layout, event, in_bar != 0))
                });
                return LRESULT(answered);
            }
        }
        WM_NCDESTROY => {
            // SAFETY: removes this subclass from the window being destroyed.
            unsafe {
                let _ = RemoveWindowSubclass(window, Some(subclass), id);
            }
        }
        _ => {}
    }
    // SAFETY: forwards the message down the subclass chain.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::visuals::{InstanceId, VisualKind};
    use crate::persistence::layouts::{BarPlacement, LayoutName};
    use crate::persistence::settings::{BarAlignment, BarHeight, VisualInstance, VisualRow};

    fn layout(fits: Fits, monitor: Option<&str>) -> Layout {
        Layout {
            name: LayoutName::new("Reel EDM").unwrap(),
            fits,
            placement: Some(BarPlacement {
                height: BarHeight::must(80),
                alignment: BarAlignment::Top,
                monitor: monitor.map(str::to_owned),
            }),
            row: VisualRow {
                instances: vec![VisualInstance::new(InstanceId(1), VisualKind::Spectrum)],
            },
        }
    }

    #[test]
    fn a_vanished_layout_is_unknown() {
        assert_eq!(answer(None, true, &[]), LaunchCode::UnknownLayout);
        assert_eq!(answer(None, false, &[]), LaunchCode::UnknownLayout);
    }

    #[test]
    fn the_monitor_counts_only_where_the_layout_ends_in_the_bar() {
        let desk = ["Desk".to_owned()];
        let absent = LaunchCode::MonitorAbsent;
        let applied = LaunchCode::Applied;
        // A bar layout switches a window to the bar.
        let bar = layout(Fits::Bar, Some("Away"));
        assert_eq!(answer(Some(&bar), false, &desk), absent);
        assert_eq!(answer(Some(&bar), true, &desk), absent);
        // A layout for both stays in the mode in use.
        let both = layout(Fits::Both, Some("Away"));
        assert_eq!(answer(Some(&both), true, &desk), absent);
        assert_eq!(answer(Some(&both), false, &desk), applied);
        // A window layout never ends in the bar.
        let window = layout(Fits::Window, Some("Away"));
        assert_eq!(answer(Some(&window), true, &desk), applied);
    }

    #[test]
    fn a_connected_or_unsaved_monitor_applies() {
        let desk = ["Desk".to_owned()];
        let on_desk = layout(Fits::Bar, Some("Desk"));
        assert_eq!(answer(Some(&on_desk), true, &desk), LaunchCode::Applied);
        let anywhere = layout(Fits::Bar, None);
        assert_eq!(answer(Some(&anywhere), true, &[]), LaunchCode::Applied);
        let unplaced = Layout {
            placement: None,
            ..layout(Fits::Bar, None)
        };
        assert_eq!(answer(Some(&unplaced), true, &[]), LaunchCode::Applied);
    }
}
