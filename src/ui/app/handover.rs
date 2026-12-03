// SPDX-License-Identifier: GPL-3.0-or-later

//! A `--layout` launch handed over to this instance (Windows).
//!
//! The launch sends the layout's name to the main window in a `WM_COPYDATA`
//! (`single_instance::hand_over`). A hook on the main window, in bar and in window mode,
//! answers at once with a code and passes the layout to the app through [`events`]. The
//! app sets the launch's event ([`signal_on_screen`]) once the layout is on screen; the
//! launch exits with the code then.
#![allow(unsafe_code)]

use super::{Message, RowEdit, UiApp};
use crate::cli::LaunchCode;
use crate::persistence::layouts::{Applied, ApplyTarget, Layout, LayoutStore, apply_outcome};
use crate::single_instance::{COPYDATA_TAG, HANDOVER_WAIT, decode, reply};
use iced::{Task, window};
use std::sync::LazyLock;
use std::time::Instant;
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
/// the monitors there are. The rule is `apply_layout`'s for a launch ([`apply_outcome`]):
/// a bar layout ends in the bar, a window layout in the window, and one for both in the
/// mode in use; only in the bar does a saved monitor count.
fn answer(layout: Option<&Layout>, in_bar: bool, connected: &[String]) -> LaunchCode {
    let Some(layout) = layout else {
        return LaunchCode::UnknownLayout;
    };
    match apply_outcome(layout, in_bar, ApplyTarget::Launch, connected) {
        (_, Applied::MonitorAbsent) => LaunchCode::MonitorAbsent,
        (_, Applied::Done) => LaunchCode::Applied,
    }
}

/// A launch's event, waiting for the layout it handed over to be on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingHandover {
    pub(super) event: String,
    /// The bar that has its strip since the layout applied. A bar the layout opened or
    /// moved is placed by the shell first; a window needs no placing.
    pub(super) placed_bar: Option<window::Id>,
    /// When the launch stops waiting ([`HANDOVER_WAIT`] after the layout applied), and
    /// with it the instance: a window that draws no frame, as a minimized one, would
    /// otherwise keep every window redrawing for good.
    pub(super) deadline: Instant,
}

impl UiApp {
    /// A launch handed over `handover`: VertiRec wins over whatever is under way. Layout
    /// mode ends first (its gesture cancelled, the kind list closed, the undo history
    /// cleared), a pending replace or delete is dismissed as a no, a bar resize under way
    /// is dropped unwritten, and the layout applies as from a launch. The launch's event waits for [`UiApp::on_handover_frame`]. A
    /// layout gone since the hook found it leaves the event unset, and the launch then
    /// gives up waiting. `received` is when it arrived.
    pub(super) fn apply_handover(
        &mut self,
        handover: Handover,
        received: Instant,
    ) -> Task<Message> {
        let Handover { layout, event } = handover;
        let Some(entry) = self.layouts.find(&layout) else {
            tracing::warn!("[handover] {layout:?} is gone; {event} stays unset");
            return Task::none();
        };
        if self.layout_mode {
            self.set_layout_mode(false);
        }
        self.cancel_layout_confirm();
        // Its release would otherwise write the dragged height over the layout's.
        self.bar_resize_state = None;
        let bar_before = self.settings_handle.borrow().data.bar.clone();
        let main_before = self.main_window.id();
        let edit = RowEdit::Apply(Box::new(entry.layout), ApplyTarget::Launch);
        let edit = self.edit_row(self.mode_in_use(), edit);
        // Applied now, so the main window it leaves is known.
        let applied = self.apply_settings_changes().unwrap_or_else(Task::none);
        // A bar that stays as it was keeps its strip; any other waits for the shell's.
        let unmoved = main_before == self.main_window.id()
            && bar_before == self.settings_handle.borrow().data.bar;
        let placed_bar = self.main_window.id().filter(|_| unmoved);
        let pending = PendingHandover {
            event,
            placed_bar,
            deadline: received + HANDOVER_WAIT,
        };
        // Deliberately left unset: the earlier layout never shows, so its launch times
        // out (exit 3).
        if let Some(earlier) = self.pending_handover.replace(pending) {
            tracing::info!("[handover] {} gave way to a later layout", earlier.event);
        }
        Task::batch([edit, applied])
    }

    /// The bar `window` has its strip: the shell placed it.
    pub(super) fn on_bar_placed(&mut self, window: window::Id) {
        if Some(window) == self.main_window.id()
            && let Some(pending) = &mut self.pending_handover
        {
            pending.placed_bar = Some(window);
        }
    }

    /// Forgets a handover the launch stopped waiting for by `now`, which also stops
    /// listening to the frames.
    pub(super) fn expire_handover(&mut self, now: Instant) {
        if let Some(pending) = self.pending_handover.take_if(|p| now >= p.deadline) {
            tracing::info!("[handover] {} was not on screen in time", pending.event);
        }
    }

    /// A frame of `window` was drawn at `now`. The first of the main window, in its final
    /// place and in time, tells the waiting launch its layout is on screen. A handover
    /// never takes the focus: the launch only restores a minimized window, without
    /// activating it, so the task is always empty.
    pub(super) fn on_handover_frame(&mut self, window: window::Id, now: Instant) -> Task<Message> {
        self.expire_handover(now);
        let main = self.main_window;
        let on_screen = |pending: &mut PendingHandover| {
            Some(window) == main.id() && (!main.is_bar() || pending.placed_bar == Some(window))
        };
        let Some(pending) = self.pending_handover.take_if(on_screen) else {
            return Task::none();
        };
        tracing::info!(
            "[handover] the layout is on screen; setting {}",
            pending.event
        );
        (self.signal_on_screen)(&pending.event);
        Task::none()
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
    use crate::persistence::layouts::{BarPlacement, Fits, LayoutName};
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
            category: None,
            named: None,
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
