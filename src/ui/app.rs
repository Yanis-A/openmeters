// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

#[cfg(windows)]
mod appbar;
#[cfg(windows)]
mod appbar_log;
#[cfg(windows)]
mod close_guard;
#[cfg(windows)]
mod context_menu;
#[cfg(windows)]
mod fl_sample;
#[cfg(windows)]
mod fl_theme;
#[cfg(windows)]
mod grab;
#[cfg(windows)]
mod handover;
mod message;
#[cfg(windows)]
mod monitors;
mod sync;
mod windowing;

use crate::domain::visuals::{InstanceId, RowMode, VisualKind};
use crate::infra::capture::{AudioReader, CaptureControl};
use crate::meter::MeterEngine;
use crate::persistence::layouts::{
    Applied, ApplyTarget, BarPlacement, Fits, Layout, LayoutEntry, LayoutError, LayoutName,
    LayoutSource, LayoutStore, RowSnapshot, apply_layout, apply_outcome, default_layout, dice,
    is_reserved, monitor_absent_note,
};
use crate::persistence::settings::{
    BarAlignment, MAX_ROW_INSTANCES, MAX_SHOWN_INSTANCES, RowRefusal, SettingsHandle, VisualRow,
    WidthBasis, clamp_bar_height,
};
use crate::ui::config::{ConfigPage, MonitorWidth};
use crate::ui::outputs::BarOutputs;
use crate::ui::settings::ActiveSettings;
use crate::ui::theme;
use crate::ui::visuals::{self, VisualsPage};
use crate::ui::widgets::{
    fill,
    frame_clock::{FrameCoordinator, frame_clock, frame_watchdog},
    pane_grid::FullRow,
    scroll_glow::ScrollGlow,
};
use crate::util::Notifier;
use crate::visuals::registry::{VisualContent, VisualManager, VisualManagerHandle};
use iced::alignment::{Horizontal, Vertical};
use iced::event;
use iced::widget::{Space, container, mouse_area, row, stack, text};
use iced::{
    Element, Length, Settings as IcedSettings, Subscription, Task, daemon as iced_daemon, window,
};
#[cfg(target_os = "linux")]
use iced_exwlshell::settings::{ExWlSettings, LayerShellSettings, StartMode};
#[cfg(target_os = "linux")]
use message::shell_event;
use message::{Message, app_event, update, view};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};
#[cfg(windows)]
pub(crate) use windowing::APP_NAME;
#[cfg(target_os = "linux")]
use windowing::layershell_available;
use windowing::{APP_ID, BarResizeState, MainWindow, open_main_window, open_tool_base_window};

const TOAST_DISPLAY_DURATION: Duration = Duration::from_secs(2);
/// How many layout changes Ctrl+Z can take back.
const LAYOUT_HISTORY_CAP: usize = 20;

/// An edit of a row, made through [`UiApp::edit_row`].
#[derive(Debug, Clone)]
enum RowEdit {
    /// The block at its final position among the docked blocks.
    Drop(InstanceId, usize),
    Resize(crate::ui::widgets::pane_grid::ResizeWidths),
    Duplicate(InstanceId),
    Remove(InstanceId),
    /// A new instance of the kind at its position among the row's shown instances;
    /// `None` puts it last.
    Add(VisualKind, Option<usize>),
    /// Shows or hides an instance (the settings' Enabled switches); never undone.
    SetEnabled(InstanceId, bool),
    /// A layout in place of the row `apply_layout` picks for `ApplyTarget`: the mode in
    /// use, or for a launch the mode the layout was made for. A reset is this edit with the
    /// built-in Default ([`UiApp::reset_layout`]).
    Apply(Box<Layout>, ApplyTarget),
    /// The layout of a row as it was before a layout change, put back by an undo.
    Restore(VisualRow),
    /// What the last layout applied or restored replaced, put back by "Restore previous
    /// layout" in the row of its own mode.
    RestorePrevious(Box<PreviousLayout>),
}

/// What the last layout applied or restored replaced, and the layout that row showed.
#[derive(Debug, Clone, PartialEq)]
struct PreviousLayout {
    snapshot: RowSnapshot,
    shown: Option<LayoutName>,
}

/// The layout last applied or restored, the mode whose row it went to, and that row as it
/// left it: the layout shows as long as the row is still that.
#[derive(Debug, Clone, PartialEq)]
struct ShownLayout {
    name: LayoutName,
    mode: RowMode,
    row: VisualRow,
}

/// A fresh roll for the dice.
fn dice_roll() -> u64 {
    use std::hash::BuildHasher;
    std::hash::RandomState::new().hash_one(Instant::now())
}

/// A layout action on the Layouts page that waits for the user's yes.
#[derive(Debug, Clone, PartialEq)]
enum LayoutConfirm {
    /// Saving this layout replaces the user's layout of the same name.
    Replace(Layout),
    /// Deleting the user's layout of this name.
    Delete(LayoutName),
}

/// The names of the connected monitors, as `bar.monitor` stores them; none are known
/// outside Windows.
pub(crate) fn connected_monitors() -> Vec<String> {
    #[cfg(windows)]
    return monitors::connected_names();
    #[cfg(not(windows))]
    Vec::new()
}

/// The connected monitors' names and widths, for the Layouts page's sketches; none are
/// known outside Windows.
fn connected_monitor_widths() -> Vec<MonitorWidth> {
    #[cfg(windows)]
    return monitors::widths();
    #[cfg(not(windows))]
    Vec::new()
}

/// What the user is told about a refused row edit; a vanished instance is only logged.
fn refusal_text(refusal: RowRefusal) -> Option<String> {
    match refusal {
        RowRefusal::TooManyShown => Some(format!("at most {MAX_SHOWN_INSTANCES} visuals at once")),
        RowRefusal::RowFull => Some(format!("this row is full ({MAX_ROW_INSTANCES})")),
        RowRefusal::LastInstance => Some("keep at least one visual".into()),
        RowRefusal::UnknownInstance => None,
    }
}

/// `current` with the layout of `stored`: its instances, order and widths. An instance
/// that stayed keeps its switch, pop-out and settings as they are now. One back from a
/// removal comes docked with its own settings, and hidden when the row already shows
/// [`MAX_SHOWN_INSTANCES`].
fn restored_layout(current: &VisualRow, mut stored: VisualRow) -> VisualRow {
    let stayed = |id, kind| current.instance(id).filter(|now| now.kind == kind);
    let mut shown = (stored.instances.iter())
        .filter_map(|instance| stayed(instance.id, instance.kind))
        .filter(|now| now.enabled)
        .count();
    for instance in &mut stored.instances {
        match stayed(instance.id, instance.kind) {
            Some(now) => {
                let width = instance.width;
                instance.clone_from(now);
                instance.width = width;
            }
            None => {
                instance.popout.popped_out = false;
                if instance.enabled {
                    instance.enabled = shown < MAX_SHOWN_INSTANCES;
                    shown += usize::from(instance.enabled);
                }
            }
        }
    }
    stored
}

/// The colour of FL Studio's top bar, if FL is open (Windows).
#[cfg(windows)]
pub(in crate::ui) fn fl_toolbar_color() -> Option<iced::Color> {
    fl_sample::toolbar_color()
}

/// The theme Follow FL Studio keeps in step with FL Studio's active theme.
#[cfg(windows)]
const FL_ACTIVE_THEME: &str = "FL Studio (active)";
/// The thickness of the bar's resize handle, along the bar's edge away from the screen edge.
pub(in crate::ui) const BAR_RESIZE_HANDLE_THICKNESS: f32 = 6.0;

/// How far layout mode's chips keep from a bar's lower right corner: the inset, and on a
/// bar along the top also the resize handle along its lower edge.
fn bar_chips_inset(alignment: BarAlignment) -> iced::Padding {
    let [edge, end] = visuals::BAR_CHIPS_INSET.map(f32::from);
    let handle = match alignment {
        BarAlignment::Top => BAR_RESIZE_HANDLE_THICKNESS,
        BarAlignment::Bottom => 0.0,
    };
    iced::Padding::new(edge).right(end).bottom(edge + handle)
}

fn notifications(notifier: Notifier) -> Subscription<()> {
    Subscription::run_with(notifier, Notifier::receiver)
}

fn toast_timer(deadline: &Instant) -> async_channel::Receiver<()> {
    let (sender, receiver) = async_channel::bounded(1);
    let deadline = *deadline;
    if let Err(err) = std::thread::Builder::new()
        .name("openmeters-ui-toast".into())
        .spawn(move || {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
            let _ = sender.try_send(());
        })
    {
        tracing::error!("[ui] failed to start toast timer: {err}");
    }
    receiver
}

#[derive(Clone)]
pub(crate) struct UiConfig {
    pub(crate) capture: CaptureControl,
    pub(crate) audio: Rc<RefCell<Option<AudioReader>>>,
    pub(crate) settings_handle: SettingsHandle,
    /// Shown in the toast as the app starts, e.g. why a launch layout's monitor was not
    /// used.
    pub(crate) start_note: Option<String>,
}

pub(crate) fn run(config: UiConfig) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    #[cfg(target_os = "linux")]
    if layershell_available() {
        let (shell_broadcast, shell_events) = iced_exwlshell::shell::channel();
        iced_exwlshell::daemon(
            move || UiApp::new(config.clone(), true),
            || APP_ID.to_string(),
            update,
            view,
        )
        .wl_settings(ExWlSettings {
            layer_settings: LayerShellSettings {
                start_mode: StartMode::Background,
                ..Default::default()
            },
            shell_broadcast,
            ..Default::default()
        })
        .subscription(move |app| {
            Subscription::batch([
                app.subscription(),
                shell_events.listen().filter_map(shell_event),
            ])
        })
        .title(|app, window_id| Some(app.title(window_id)))
        .theme(|app: &UiApp, window_id| Some(app.theme(window_id)))
        .run()?;
        return Ok(());
    }
    iced_daemon(move || UiApp::new(config.clone(), false), update, view)
        .settings(IcedSettings {
            id: Some(APP_ID.into()),
            ..Default::default()
        })
        .subscription(UiApp::subscription)
        .title(UiApp::title)
        .theme(UiApp::theme)
        .run()?;
    Ok(())
}

struct UiApp {
    config_page: ConfigPage,
    visuals_page: VisualsPage,
    visual_manager: VisualManagerHandle,
    frames: RefCell<FrameCoordinator>,
    audio_wake: Notifier,
    capture_changes: Notifier,
    settings_handle: SettingsHandle,
    config_window: Option<window::Id>,
    bar_resize_state: Option<BarResizeState>,
    rendering_paused: bool,
    // The main row can be dragged and resized only while this is on.
    layout_mode: bool,
    main_window: MainWindow,
    // The main window's scale factor: physical pixels per logical pixel on its monitor.
    main_scale: f32,
    bar_outputs: BarOutputs,
    use_layershell: bool,
    settings_window: Option<(window::Id, ActiveSettings)>,
    settings_scroll: ScrollGlow,
    // At most one pop-out exists for each instance of the current row.
    popout_windows: HashMap<window::Id, (InstanceId, VisualContent)>,
    exit_warning_until: Option<Instant>,
    // Layout mode's hint stays this long in a bar, whose blocks it would cover.
    layout_hint_until: Option<Instant>,
    // Why the last row edit was refused, shown until the deadline.
    refusal_toast: Option<(String, Instant)>,
    // The kinds a new visual can be, shown beside "+ Add" in layout mode.
    add_list_open: bool,
    // A kind chip pressed and carried, until it is let go or Escape ends it.
    adding: Option<VisualKind>,
    // The row as it was before each layout change, newest last, for Ctrl+Z.
    layout_history: Vec<(RowMode, VisualRow)>,
    // The user's saved layouts, in the settings folder.
    layouts: LayoutStore,
    // A replace or a delete of a layout waiting for the user's yes.
    layout_confirm: Option<LayoutConfirm>,
    // What the last layout applied or restored replaced, for "Restore previous layout".
    previous_layout: Option<PreviousLayout>,
    // The layout last applied or restored, while its row stays as it left it.
    shown_layout: Option<ShownLayout>,
    held_shortcut: Option<(iced::keyboard::key::Physical, Instant)>,
    // The right-click menu's window and what it shows (Windows).
    #[cfg(windows)]
    menu: Option<(window::Id, context_menu::MenuState)>,
    // FL Studio's active theme and whether FL is open, while following it (Windows).
    #[cfg(windows)]
    fl_theme: Option<crate::persistence::settings::ThemeFile>,
    #[cfg(windows)]
    fl_open: bool,
    // A launch's handed-over layout, applied and waiting to be on screen (Windows).
    #[cfg(windows)]
    pending_handover: Option<handover::PendingHandover>,
    // Sets a launch's event once its layout is on screen; tests record it instead.
    #[cfg(windows)]
    signal_on_screen: fn(&str),
}

impl UiApp {
    fn new(config: UiConfig, use_layershell: bool) -> (Self, Task<Message>) {
        let UiConfig {
            capture,
            audio,
            settings_handle,
            start_note,
        } = config;
        let data = settings_handle.borrow().data.clone();
        let mut manager = VisualManager::default();
        manager.apply_row(data.current_row(), None);
        manager.apply_palettes(&settings_handle.borrow().resolved_theme(), None);
        let visuals_page = VisualsPage::new(settings_handle.clone());
        let visual_manager = Rc::new(RefCell::new(manager));
        let reader = audio
            .borrow_mut()
            .take()
            .expect("audio reader already taken");
        let audio_wake = reader.wake_handle();
        let mut meter_engine = MeterEngine::new(reader, Rc::clone(&visual_manager));
        meter_engine.set_active(visual_manager.borrow().has_enabled());

        let layouts = LayoutStore::new(settings_handle.borrow().config_dir());
        let capture_changes = capture.changes();
        let config_page = ConfigPage::new(capture, settings_handle.clone());
        // Outputs are announced after startup, and a bar waits for the first.
        let (main_window, open_task) = open_main_window(&data, use_layershell, false);
        let frames = RefCell::new(FrameCoordinator::new(meter_engine, data.visual_frame_rate));
        let mut app = Self {
            config_page,
            visuals_page,
            visual_manager,
            frames,
            audio_wake,
            capture_changes,
            settings_handle,
            config_window: None,
            bar_resize_state: None,
            rendering_paused: false,
            layout_mode: false,
            main_window,
            main_scale: 1.0,
            bar_outputs: BarOutputs::default(),
            use_layershell,
            settings_window: None,
            settings_scroll: ScrollGlow::default(),
            popout_windows: HashMap::default(),
            exit_warning_until: None,
            layout_hint_until: None,
            refusal_toast: None,
            add_list_open: false,
            adding: None,
            layout_history: Vec::new(),
            layouts,
            layout_confirm: None,
            previous_layout: None,
            shown_layout: None,
            held_shortcut: None,
            #[cfg(windows)]
            menu: None,
            #[cfg(windows)]
            fl_theme: None,
            #[cfg(windows)]
            fl_open: false,
            #[cfg(windows)]
            pending_handover: None,
            #[cfg(windows)]
            signal_on_screen: handover::signal_on_screen,
        };
        if let Some(note) = start_note {
            app.show_note(note);
        }
        let restore_popouts = app.sync_visual_windows(&data, &data);
        let preview = app.preview_settings_page();
        (app, Task::batch([open_task, restore_popouts, preview]))
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            event::listen_with(app_event),
            notifications(self.settings_handle.file_changes())
                .map(|()| Message::SettingsFilesChanged),
        ];
        #[cfg(windows)]
        subs.push(Subscription::run_with((), monitors::events));
        #[cfg(windows)]
        subs.push(notifications(appbar::changes()).map(|()| Message::BarCovered));
        #[cfg(windows)]
        subs.push(Subscription::run_with((), handover::events).map(Message::LayoutHandedOver));
        // While a handed-over layout waits to be on screen: the main window's frames, and
        // the moment the launch stops waiting, whether frames come or not.
        #[cfg(windows)]
        if let Some(pending) = &self.pending_handover {
            let frames = event::listen_raw(message::redraw_events)
                .with(self.main_window.id())
                .filter_map(message::main_window_frame);
            let deadline = Subscription::run_with(pending.deadline, toast_timer);
            subs.extend([frames, deadline.map(|()| Message::Refresh)]);
        }
        #[cfg(windows)]
        subs.push(
            notifications(close_guard::close_requests())
                .map(|()| Message::Config(crate::ui::config::ConfigMessage::Quit)),
        );
        #[cfg(windows)]
        if self.settings_handle.borrow().data.follow_fl_theme {
            subs.push(Subscription::run_with((), fl_theme::events));
        }
        if self.bar_resize_state.is_some() {
            subs.push(event::listen_with(message::bar_drag_events));
        }
        if self.rendering() {
            let heartbeat = self.frames.borrow().heartbeat_handle();
            subs.extend([
                notifications(self.audio_wake.clone()).map(|()| Message::AudioWake),
                Subscription::run_with(heartbeat, frame_watchdog).map(Message::Watchdog),
            ]);
        }
        if self.config_window.is_some() {
            subs.push(notifications(self.capture_changes.clone()).map(|()| Message::Refresh));
        }
        let toasts = [
            self.exit_warning_until,
            self.layout_hint_until,
            self.refusal_toast.as_ref().map(|(_, until)| *until),
        ];
        for deadline in toasts.into_iter().flatten() {
            subs.push(Subscription::run_with(deadline, toast_timer).map(|()| Message::Refresh));
        }
        Subscription::batch(subs)
    }

    /// Development builds only: `OPENMETERS_SETTINGS_PAGE` (general, audio, bar,
    /// appearance, layouts, or a visual's name) opens the settings window on that page at
    /// start, and `menu` the right-click menu, to look at them without driving the mouse.
    fn preview_settings_page(&mut self) -> Task<Message> {
        #[cfg(debug_assertions)]
        if let Ok(name) = std::env::var("OPENMETERS_SETTINGS_PAGE") {
            use crate::domain::visuals::VisualKind;
            use crate::ui::config::ConfigTab;
            // A visual's page is its type's first instance in the current row.
            let first = |kind| {
                let settings = self.settings_handle.borrow();
                let row = settings.data.current_row();
                row.first_of(kind).map(|instance| instance.id)
            };
            #[cfg(windows)]
            if name.eq_ignore_ascii_case("menu") {
                let id = first(VisualKind::Spectrogram).or_else(|| {
                    let settings = self.settings_handle.borrow();
                    settings.data.current_row().instances.first().map(|i| i.id)
                });
                return id.map_or_else(Task::none, |id| self.show_context_menu(id));
            }
            let tab = match name.to_lowercase().as_str() {
                "general" => Some(ConfigTab::General),
                "audio" => Some(ConfigTab::Audio),
                "bar" => Some(ConfigTab::Bar),
                "appearance" => Some(ConfigTab::Appearance),
                "layouts" => Some(ConfigTab::Layouts),
                other => VisualKind::ALL
                    .iter()
                    .find(|kind| kind.label().to_lowercase().starts_with(other))
                    .and_then(|&kind| first(kind))
                    .map(ConfigTab::Visual),
            };
            if let Some(tab) = tab {
                return self.show_tab(tab);
            }
        }
        Task::none()
    }

    /// Shows FL Studio's theme over the user's own while following FL and FL is open.
    #[cfg(windows)]
    fn sync_fl_overlay(&self) {
        let follow = self.settings_handle.borrow().data.follow_fl_theme;
        let overlay = (follow && self.fl_open)
            .then(|| self.fl_theme.clone())
            .flatten();
        self.settings_handle.set_overlay(overlay);
    }

    fn visuals_active(&self) -> bool {
        self.visual_manager.borrow().has_enabled()
    }

    fn rendering(&self) -> bool {
        self.visuals_active() && !self.rendering_paused && !self.bar_covered()
    }

    /// Whether a full-screen application hides the bar, which then draws nothing.
    fn bar_covered(&self) -> bool {
        #[cfg(windows)]
        return self.main_window.is_bar() && appbar::covered();
        #[cfg(not(windows))]
        false
    }

    fn sync_frame_pause(&mut self) {
        let paused = self.rendering_paused || self.bar_covered();
        self.frames.borrow_mut().set_paused(paused);
    }

    fn refresh(&mut self) {
        let now = Instant::now();
        if self.config_window.is_some() {
            self.config_page.refresh_registry();
        }
        self.exit_warning_until.take_if(|deadline| now >= *deadline);
        self.layout_hint_until.take_if(|deadline| now >= *deadline);
        self.refusal_toast.take_if(|(_, deadline)| now >= *deadline);
        #[cfg(windows)]
        self.expire_handover(now);
    }

    /// The one path every edit of a row takes: a drop, a resize, a duplicate, a removal, an
    /// addition, a switch shown or hidden, a layout applied (a reset is the built-in Default
    /// applied), the previous layout restored or an undo. It writes the settings once; when
    /// `mode` is the mode in use the change reaches the visuals and the windows like any
    /// settings change, and the other row's leaves the screen alone. A layout applies to
    /// the row `apply_layout` picks instead of `mode`'s. A refused edit changes nothing and
    /// says why. Only a copy opens its page; a new visual starts from known settings. In
    /// layout mode a layout change that took effect is remembered for
    /// [`UiApp::undo_layout`]. A layout applied or restored remembers the row it replaced,
    /// for [`UiApp::restore_previous`], and shows as the layout of its row.
    fn edit_row(&mut self, mode: RowMode, edit: RowEdit) -> Task<Message> {
        let page = &self.visuals_page;
        let mut before = self.settings_handle.borrow().data.visuals.row(mode).clone();
        // An undo is no change to undo, and an undo leaves switches as they are.
        let layout_change = !matches!(edit, RowEdit::Restore(_) | RowEdit::SetEnabled(..));
        let connected = match edit {
            RowEdit::Apply(..) | RowEdit::RestorePrevious(_) => connected_monitors(),
            _ => Vec::new(),
        };
        // A layout replaces the row of the mode it picks, which a launch may switch to: the
        // row as it was, and the layout that row shows once replaced, if any.
        let mut replaced: Option<(RowSnapshot, Option<LayoutName>)> = None;
        let mut applied = Applied::Done;
        let mut outcome = Ok(None);
        self.settings_handle.edit(|s| {
            outcome = match edit {
                RowEdit::Drop(id, to) => {
                    let row = s.visuals.row_mut(mode);
                    if let Some(to) = page.row_position(row, Some(id), to) {
                        row.move_shown(id, to);
                    }
                    Ok(None)
                }
                RowEdit::Resize(widths) => {
                    let docked = page.pane_ids();
                    let row = s.visuals.row_mut(mode);
                    for (id, basis) in widths {
                        if docked.contains(&id)
                            && let Some(basis) = WidthBasis::new(basis)
                            && let Some(instance) = row.instance_mut(id)
                        {
                            instance.width = Some(basis);
                        }
                    }
                    Ok(None)
                }
                RowEdit::Duplicate(id) => s.visuals.duplicate(mode, id).map(Some),
                RowEdit::Remove(id) => s.visuals.remove(mode, id).map(|()| None),
                RowEdit::Add(kind, at) => s.visuals.add(mode, kind, at).map(|_| None),
                RowEdit::SetEnabled(id, enabled) => {
                    s.visuals.set_enabled(mode, id, enabled).map(|()| None)
                }
                RowEdit::Apply(layout, target) => {
                    let (to, _) = apply_outcome(&layout, s.bar.enabled, target, &connected);
                    let snapshot = RowSnapshot::take(s, to);
                    (_, applied) = apply_layout(s, &layout, target, &connected);
                    replaced = Some((snapshot, Some(layout.name)));
                    Ok(None)
                }
                RowEdit::RestorePrevious(previous) => {
                    let PreviousLayout { snapshot, shown } = *previous;
                    let replacing = RowSnapshot::take(s, snapshot.mode);
                    applied = snapshot.restore(s, &connected);
                    replaced = Some((replacing, shown));
                    Ok(None)
                }
                RowEdit::Restore(stored) => {
                    let row = s.visuals.row_mut(mode);
                    *row = restored_layout(row, stored);
                    Ok(None)
                }
            };
        });
        let mode = match replaced {
            Some((snapshot, name)) => {
                let to = snapshot.mode;
                before = snapshot.row.clone();
                self.remember_replaced(snapshot, name);
                to
            }
            None => mode,
        };
        if applied == Applied::MonitorAbsent {
            let note = monitor_absent_note(&self.settings_handle.borrow().data);
            self.show_note(note);
        }
        // Only a layout change that took effect in layout mode can be undone.
        if outcome.is_ok()
            && self.layout_mode
            && layout_change
            && self.settings_handle.borrow().data.visuals.row(mode) != &before
        {
            self.layout_history.push((mode, before));
            let excess = (self.layout_history.len()).saturating_sub(LAYOUT_HISTORY_CAP);
            self.layout_history.drain(..excess);
        }
        match outcome {
            // The copy opens on its own page, where what tells it apart is set.
            Ok(Some(copy)) => {
                let applied = self.apply_settings_changes().unwrap_or_else(Task::none);
                Task::batch([
                    applied,
                    self.show_tab(crate::ui::config::ConfigTab::Visual(copy)),
                ])
            }
            Ok(None) => Task::none(),
            Err(refusal) => {
                match refusal_text(refusal) {
                    Some(text) => self.show_note(text),
                    None => tracing::warn!("[ui] row edit {refusal:?}: the instance is gone"),
                }
                Task::none()
            }
        }
    }

    /// A kind chip clicked (`None`: last) or dropped at `docked` among the docked blocks.
    /// The kind list closes either way.
    fn add_visual(&mut self, kind: VisualKind, docked: Option<usize>) -> Task<Message> {
        self.adding = None;
        self.add_list_open = false;
        let at = docked.and_then(|to| {
            let settings = self.settings_handle.borrow();
            let row = settings.data.current_row();
            self.visuals_page.row_position(row, None, to)
        });
        let mode = self.mode_in_use();
        self.edit_row(mode, RowEdit::Add(kind, at))
    }

    /// Layout mode on or off; leaving it closes the kind list and lets go of a kind chip.
    fn set_layout_mode(&mut self, on: bool) {
        self.layout_mode = on;
        self.layout_hint_until = on.then(|| Instant::now() + TOAST_DISPLAY_DURATION);
        if !on {
            self.layout_history.clear();
            self.add_list_open = false;
            self.adding = None;
        }
    }

    /// Whether layout mode's hint shows: all along in a window; in a bar, over whose low
    /// blocks it would lie, only for a moment after layout mode comes on. Never while the
    /// kinds are listed or one is carried: the kind chips run along the bottom over it.
    fn layout_hint_shown(&self, now: Instant) -> bool {
        let fresh = self.layout_hint_until.is_some_and(|until| now < until);
        let kinds_out = self.add_list_open || self.adding.is_some();
        self.layout_mode && !kinds_out && (fresh || !self.main_window.is_bar())
    }

    /// How far below the row's top edge the blocks' strips start: clear of the resize
    /// handle along the top of a bar at the bottom of the screen.
    fn strip_top(&self) -> f32 {
        let bottom = self.settings_handle.borrow().data.bar.alignment == BarAlignment::Bottom;
        if self.main_window.is_bar() && bottom {
            BAR_RESIZE_HANDLE_THICKNESS
        } else {
            0.0
        }
    }

    /// Ctrl+Z in layout mode: puts back the row as it was before the latest change to the
    /// mode in use. Entries of the other mode wait; with nothing to undo nothing happens.
    fn undo_layout(&mut self) -> Task<Message> {
        if !self.layout_mode {
            return Task::none();
        }
        let mode = self.mode_in_use();
        let Some(at) = self.layout_history.iter().rposition(|(m, _)| *m == mode) else {
            return Task::none();
        };
        let (_, row) = self.layout_history.remove(at);
        self.edit_row(mode, RowEdit::Restore(row))
    }

    /// Shows `text` in the toast a refused edit uses, for a moment.
    fn show_note(&mut self, text: String) {
        self.refusal_toast = Some((text, Instant::now() + TOAST_DISPLAY_DURATION));
    }

    /// Applies the layout called `name` to the row of the mode in use. The name is looked
    /// up again, as its file may have gone since the page listed it.
    fn apply_named_layout(&mut self, name: &str) -> Task<Message> {
        let Some(entry) = self.layouts.find(name) else {
            self.show_note(format!("layout \"{}\" no longer exists", name.trim()));
            return Task::none();
        };
        let mode = self.mode_in_use();
        let edit = RowEdit::Apply(Box::new(entry.layout), ApplyTarget::InUse);
        self.edit_row(mode, edit)
    }

    /// Back to the default layout: the built-in Default applied to the mode in use, even
    /// when an own layout of that name shadows it. What the settings' "Reset layout" and the
    /// menu's entry do.
    fn reset_layout(&mut self) -> Task<Message> {
        let mode = self.mode_in_use();
        let edit = RowEdit::Apply(Box::new(default_layout()), ApplyTarget::InUse);
        self.edit_row(mode, edit)
    }

    /// After a layout applied or restored: `snapshot` is the row it replaced, kept for
    /// "Restore previous layout" with the name of the layout that row showed, and `name`
    /// the layout the row of `snapshot.mode` shows now, if any.
    fn remember_replaced(&mut self, snapshot: RowSnapshot, name: Option<LayoutName>) {
        let shown = (self.shown_layout.take())
            .filter(|shown| shown.mode == snapshot.mode && shown.row == snapshot.row)
            .map(|shown| shown.name);
        let mode = snapshot.mode;
        let row = self.settings_handle.borrow().data.visuals.row(mode).clone();
        self.shown_layout = name.map(|name| ShownLayout { name, mode, row });
        self.previous_layout = Some(PreviousLayout { snapshot, shown });
    }

    /// The layout the row of `mode` shows: the one last applied or restored there, as long
    /// as the row is still as it left it. Any other edit of the row forgets it, and so does
    /// a restart.
    fn shown_in(&self, mode: RowMode) -> Option<&LayoutName> {
        let shown = self
            .shown_layout
            .as_ref()
            .filter(|shown| shown.mode == mode)?;
        let unchanged = self.settings_handle.borrow().data.visuals.row(mode) == &shown.row;
        unchanged.then_some(&shown.name)
    }

    /// Whether "Restore previous layout" has a row to put back.
    fn can_restore_layout(&self) -> bool {
        self.previous_layout.is_some()
    }

    /// "Restore previous layout": puts back the row the last layout applied or restored
    /// replaced, in its own mode, without switching modes; restoring again goes back. With
    /// nothing to restore nothing happens.
    fn restore_previous(&mut self) -> Task<Message> {
        let Some(previous) = self.previous_layout.take() else {
            return Task::none();
        };
        let mode = previous.snapshot.mode;
        if mode != self.mode_in_use() {
            // The mode in use stays, so nothing on screen changes: say what happened.
            let row = match mode {
                RowMode::Bar => "bar's",
                RowMode::Window => "window's",
            };
            self.show_note(format!("restored the {row} previous layout"));
        }
        self.edit_row(mode, RowEdit::RestorePrevious(Box::new(previous)))
    }

    /// "Random layout": a ready-made layout that suits the mode in use, other than the one
    /// it shows, applied to it; `roll` picks it.
    fn roll_dice(&mut self, roll: u64) -> Task<Message> {
        let mode = self.mode_in_use();
        let entries = self.layouts.list();
        let Some(entry) = dice(&entries, mode, self.shown_in(mode), roll) else {
            let row = match mode {
                RowMode::Bar => "the bar",
                RowMode::Window => "the window",
            };
            self.show_note(format!("no ready-made layout fits {row}"));
            return Task::none();
        };
        let edit = RowEdit::Apply(Box::new(entry.layout.clone()), ApplyTarget::InUse);
        self.edit_row(mode, edit)
    }

    /// The row of the mode in use as a layout called `name`, with the bar's placement
    /// when the mode is the bar.
    fn current_layout(&self, name: LayoutName) -> Layout {
        let settings = self.settings_handle.borrow();
        let data = &settings.data;
        let mode = data.row_mode();
        let (fits, placement) = match mode {
            RowMode::Window => (Fits::Window, None),
            RowMode::Bar => {
                let bar = &data.bar;
                let placement = BarPlacement {
                    height: bar.height,
                    alignment: bar.alignment,
                    monitor: bar.monitor.clone(),
                };
                (Fits::Bar, Some(placement))
            }
        };
        Layout {
            name,
            fits,
            placement,
            category: None,
            named: None,
            row: data.visuals.row(mode).clone(),
        }
    }

    /// "Save current layout as…": saves the row of the mode in use as `name`. A built-in
    /// name is refused, and one of the user's own names waits for a yes to replace it.
    fn save_layout(&mut self, name: &str) {
        self.layout_confirm = None;
        let Some(name) = LayoutName::new(name) else {
            return;
        };
        if is_reserved(&name) {
            self.show_note(format!(
                "\"{name}\" is a built-in layout; pick another name"
            ));
            return;
        }
        let layout = self.current_layout(name);
        let own = self.layouts.find(layout.name.as_str());
        if own.is_some_and(|entry| matches!(entry.source, LayoutSource::Own(_))) {
            self.layout_confirm = Some(LayoutConfirm::Replace(layout));
            return;
        }
        self.write_layout(&layout);
    }

    /// Saves `layout` to its file, then lists the layouts again; once saved, the page's
    /// name field empties.
    fn write_layout(&mut self, layout: &Layout) {
        let note = match self.layouts.save(layout) {
            Ok(_) => {
                self.config_page.clear_layout_name();
                format!("saved layout \"{}\"", layout.name)
            }
            Err(err) => {
                tracing::warn!(
                    "[ui] cannot save layout {:?}: {err:?}",
                    layout.name.as_str()
                );
                format!("cannot save layout \"{}\"", layout.name)
            }
        };
        self.show_note(note);
        self.refresh_layouts();
    }

    /// Reads the layouts again for the Layouts page, with the monitors its sketches are
    /// drawn for.
    fn refresh_layouts(&mut self) {
        let monitors = connected_monitor_widths();
        self.config_page.set_layouts(self.layouts.list(), monitors);
    }

    /// The pending replace or delete, as the Layouts page asks it.
    fn layout_prompt(&self) -> Option<crate::ui::config::LayoutPrompt<'_>> {
        use crate::ui::config::LayoutPrompt;
        Some(match self.layout_confirm.as_ref()? {
            LayoutConfirm::Replace(layout) => LayoutPrompt::Replace(layout.name.as_str()),
            LayoutConfirm::Delete(name) => LayoutPrompt::Delete(name.as_str()),
        })
    }

    /// The yes to a pending replace: saves the layout as it was when Save was pressed.
    fn confirm_layout_replace(&mut self) {
        if let Some(LayoutConfirm::Replace(layout)) = self
            .layout_confirm
            .take_if(|confirm| matches!(confirm, LayoutConfirm::Replace(_)))
        {
            self.write_layout(&layout);
        }
    }

    /// Asks before deleting the user's layout called `name`; the built-in one stays.
    fn delete_layout(&mut self, name: &str) {
        self.layout_confirm = None;
        let Some(name) = LayoutName::new(name) else {
            return;
        };
        match self.layouts.find(name.as_str()) {
            Some(LayoutEntry {
                source: LayoutSource::BuiltIn,
                ..
            }) => self.show_note(format!("\"{name}\" is a built-in layout")),
            Some(entry) => self.layout_confirm = Some(LayoutConfirm::Delete(entry.layout.name)),
            None => self.show_note(format!("layout \"{name}\" no longer exists")),
        }
    }

    /// Renames the layout the Layouts page is renaming to `to`. A refused name leaves the
    /// rename open, to type another.
    fn rename_layout(&mut self, to: &str) {
        let Some(from) = self.config_page.renaming().and_then(LayoutName::new) else {
            return;
        };
        let Some(to) = LayoutName::new(to) else {
            return;
        };
        let (note, done) = match self.layouts.rename(&from, &to) {
            Ok(()) => (format!("renamed \"{from}\" to \"{to}\""), true),
            Err(LayoutError::Reserved) => (
                format!("\"{to}\" is a built-in layout; pick another name"),
                false,
            ),
            Err(LayoutError::Taken) => (format!("a layout called \"{to}\" already exists"), false),
            Err(LayoutError::NotFound) => (format!("layout \"{from}\" no longer exists"), true),
            Err(err) => {
                tracing::warn!("[ui] cannot rename layout {:?}: {err:?}", from.as_str());
                (format!("cannot rename layout \"{from}\""), false)
            }
        };
        if done {
            self.config_page.finish_rename();
        }
        self.show_note(note);
        self.refresh_layouts();
    }

    /// The yes to a pending delete.
    fn confirm_layout_delete(&mut self) {
        let Some(LayoutConfirm::Delete(name)) = self
            .layout_confirm
            .take_if(|confirm| matches!(confirm, LayoutConfirm::Delete(_)))
        else {
            return;
        };
        let note = match self.layouts.delete(&name) {
            Ok(()) => format!("deleted layout \"{name}\""),
            Err(LayoutError::NotFound) => format!("layout \"{name}\" no longer exists"),
            Err(err) => {
                tracing::warn!("[ui] cannot delete layout {:?}: {err:?}", name.as_str());
                format!("cannot delete layout \"{name}\"")
            }
        };
        self.show_note(note);
        self.refresh_layouts();
    }

    /// The no to a pending replace or delete, which then writes nothing.
    fn cancel_layout_confirm(&mut self) {
        self.layout_confirm = None;
    }

    /// The reason of a refused edit still on show, for the settings window's sidebar.
    fn refusal_notice(&self) -> Option<&str> {
        let (text, until) = self.refusal_toast.as_ref()?;
        (Instant::now() < *until).then_some(text.as_str())
    }

    fn mode_in_use(&self) -> RowMode {
        self.settings_handle.borrow().data.row_mode()
    }

    #[cfg(test)]
    fn refusal_toast(&self) -> Option<&str> {
        self.refusal_toast.as_ref().map(|(text, _)| text.as_str())
    }

    fn set_rendering_paused(&mut self, paused: bool) {
        self.rendering_paused = paused;
        self.sync_frame_pause();
    }

    fn toggle_config_window(&mut self) -> Task<Message> {
        if let Some(id) = self.config_window.take() {
            self.config_page.commit_edits();
            return window::close(id);
        }
        self.config_page.refresh_registry();
        let (id, task) = open_tool_base_window(self.use_layershell);
        self.config_window = Some(id);
        let mode = self.mode_in_use();
        self.config_page.set_edited_mode(mode);
        // Reopened on the Layouts page: its list is read again.
        if self.config_page.tab() == crate::ui::config::ConfigTab::Layouts {
            self.refresh_layouts();
        }
        // Reopened on a visual's page: that page needs its panel again.
        self.sync_visual_page(id);
        task
    }

    fn begin_bar_resize(&mut self) {
        if !matches!(self.main_window, MainWindow::Bar(Some(_))) {
            return;
        }
        let height = self.settings_handle.borrow().data.bar.height;
        self.bar_resize_state = Some(BarResizeState {
            start_y: None,
            start_height: height,
            pending_height: height,
        });
    }

    fn handle_bar_resize(&mut self, position: iced::Point) {
        if let Some(state) = &mut self.bar_resize_state {
            let alignment = self.settings_handle.borrow().data.bar.alignment;
            let start_y = *state.start_y.get_or_insert(position.y);
            let delta = match alignment {
                BarAlignment::Top => position.y - start_y,
                BarAlignment::Bottom => start_y - position.y,
            };
            state.pending_height =
                clamp_bar_height((state.start_height.get() as f32 + delta).round() as u32);
        }
    }

    fn finish_bar_resize(&mut self) {
        if let Some(state) = self.bar_resize_state.take() {
            self.settings_handle
                .edit(|s| s.bar.height = state.pending_height);
        }
    }

    fn main_window_view(&self, window_id: window::Id) -> Element<'_, Message> {
        self.with_frame_clock(window_id, self.wrap_bar_resize(self.visuals_with_toasts()))
    }

    fn with_frame_clock<'a>(
        &'a self,
        window: window::Id,
        content: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let is_main = Some(window) == self.main_window.id();
        let clock = self
            .rendering()
            .then(|| frame_clock(&self.frames, window, is_main));
        // The optional layer comes last, so pausing or a toast keeps the content's widget state.
        stack![content, clock].into()
    }

    /// The toasts on show at `now`, in the order they line up.
    fn toasts(&self, now: Instant) -> [Option<&str>; 4] {
        let is_active = |deadline: Option<Instant>| deadline.is_some_and(|expires| now < expires);
        [
            self.layout_hint_shown(now)
                .then_some("layout mode: drag to arrange | ctrl+L or Esc to finish"),
            self.rendering_paused.then_some("paused (p to resume)"),
            is_active(self.exit_warning_until).then_some("q again to exit"),
            (self.refusal_toast.as_ref())
                .filter(|&&(_, until)| is_active(Some(until)))
                .map(|(text, _)| text.as_str()),
        ]
    }

    /// In layout mode in a bar, the row being arranged, at the bar's scale. It keeps the
    /// bar's full width: layout mode's chips lie over it.
    fn full_row(&self) -> Option<FullRow> {
        (self.layout_mode && self.main_window.is_bar()).then_some(FullRow {
            scale: self.main_scale,
        })
    }

    fn visuals_with_toasts(&self) -> Element<'_, Message> {
        let visuals_view = self
            .visuals_page
            .view(
                self.layout_mode,
                self.adding,
                self.strip_top(),
                self.full_row(),
            )
            .map(Message::Visuals);

        let toast_msgs = self.toasts(Instant::now());
        let overlay = toast_msgs.iter().any(Option::is_some).then(|| {
            let toast = container(
                row(toast_msgs.into_iter().flatten().map(|m| {
                    let toast = text(m).size(theme::SMALL_TEXT_SIZE);
                    container(toast).padding([2, 6]).into()
                }))
                .spacing(12),
            )
            .padding([6, 10])
            .style(theme::weak_container);
            fill(toast)
                .padding(8)
                .align_x(Horizontal::Center)
                .align_y(Vertical::Bottom)
        });
        stack![visuals_view, overlay, self.layout_chips()].into()
    }

    /// Layout mode's chips: the kinds when listed, "+ Add" and "Done". Bottom right, over
    /// the last block, so the row keeps the width it has once layout mode ends. A bar gets
    /// small chips, clear of its resize handle (see `bar_chips_inset`). From 48 px up they
    /// stay below the blocks' title strips; a lower bar has no room for both, and a narrow
    /// last block may lose its small buttons under them, which its right-click menu
    /// repeats (duplicate, settings, remove).
    fn layout_chips(&self) -> Option<Element<'_, Message>> {
        if !self.layout_mode {
            return None;
        }
        let bar = self.main_window.is_bar();
        let (open, adding) = (self.add_list_open, self.adding);
        let done = Message::ToggleLayoutMode;
        let chips = visuals::layout_chips(open, adding, bar, Message::Visuals, done);
        let inset = if bar {
            bar_chips_inset(self.settings_handle.borrow().data.bar.alignment)
        } else {
            visuals::WINDOW_CHIPS_INSET.into()
        };
        let chips = fill(chips)
            .padding(inset)
            .align_x(Horizontal::Right)
            .align_y(Vertical::Bottom);
        Some(chips.into())
    }

    fn wrap_bar_resize<'a>(&'a self, content: Element<'a, Message>) -> Element<'a, Message> {
        let bar = &self.settings_handle.borrow().data.bar;
        if !self.main_window.is_bar() {
            return content;
        }
        let handle = mouse_area(
            Space::new()
                .width(Length::Fill)
                .height(BAR_RESIZE_HANDLE_THICKNESS),
        )
        .on_press(Message::BarResizeStart)
        // Drag events only flow once the press is handled, so a release batched with it ends here.
        .on_release(Message::BarResizeEnd)
        .interaction(iced::mouse::Interaction::ResizingVertically);
        let handle_layer = fill(handle).align_y(match bar.alignment {
            BarAlignment::Top => Vertical::Bottom,
            BarAlignment::Bottom => Vertical::Top,
        });
        let overlay = self.bar_resize_state.as_ref().map(|state| {
            let (current, pending) = (state.start_height.get(), state.pending_height.get());
            container(text(format!("{current}px -> {pending}px")).size(theme::TITLE_TEXT_SIZE))
                .center(Length::Fill)
                .style(theme::resize_overlay)
        });
        stack![content, overlay, handle_layer].into()
    }
}
