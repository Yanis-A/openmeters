// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

use super::{RowEdit, TOAST_DISPLAY_DURATION, UiApp, dice_roll, windowing::AppWindow};
use crate::ui::config::{ConfigMessage, ConfigTab};
use crate::ui::outputs::BarOutputEvent;
use crate::ui::settings::SettingsMessage;
use crate::ui::theme;
use crate::ui::visuals::{VisualsMessage, visual_area};
use crate::ui::widgets::{fill, page, page_body, scroll_glow::ScrollEvent};
use iced::event::{self, Event};
use iced::keyboard::{self, Key};
use iced::widget::{column, row, text};
use iced::{Element, Size, Task, mouse, touch, window};
#[cfg(target_os = "linux")]
use iced_exwlshell::actions::IcedXdgWindowSettings;
#[cfg(target_os = "linux")]
use iced_exwlshell::reexport::NewLayerShellSettings;
#[cfg(target_os = "linux")]
use iced_exwlshell::shell::ShellEvent;
#[cfg(target_os = "linux")]
use iced_exwlshell::to_exwlshell_message;
use std::time::{Duration, Instant};

// A held key repeats well within this, so a later press is fresh even if focus took the
// release before it.
const KEY_REPEAT_GAP: Duration = Duration::from_secs(1);

#[cfg_attr(target_os = "linux", to_exwlshell_message)]
#[derive(Debug, Clone)]
pub(super) enum Message {
    Config(ConfigMessage),
    Visuals(VisualsMessage),
    Refresh,
    SettingsFilesChanged,
    Watchdog(u64),
    AudioWake,
    // Monitors a bar can go to: layer-shell outputs on Wayland, monitors on Windows.
    #[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
    BarOutput(u32, Option<String>, BarOutputEvent),
    #[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
    BarWindowOutput(window::Id, Option<u32>),
    // Key repeats can arrive as fresh presses (layer shell; X11 after a focus change), so a
    // shortcut acts on its key's first press and ignores more until that key is released.
    Shortcut(keyboard::key::Physical, Instant, Box<Message>),
    ShortcutReleased(keyboard::key::Physical),
    ToggleConfig,
    TogglePause,
    ToggleLayoutMode,
    UndoLayout,
    // The Layouts page: a layout by name applied to the mode in use, the row of the mode
    // in use saved under a name, a layout deleted, and the yes or no to a replace or a
    // delete.
    ApplyLayout(String),
    SaveLayout(String),
    DeleteLayout(String),
    ConfirmLayoutReplace,
    ConfirmLayoutDelete,
    CancelLayoutConfirm,
    // A ready-made layout picked at random for the mode in use, and the row the last
    // layout applied or restored replaced put back.
    RandomLayout,
    RestorePreviousLayout,
    PopOutOrDock(window::Id),
    BarResizeStart,
    BarResizeMove(iced::Point),
    BarResizeEnd,
    // The right-click menu's pick, for the visual it opened on (Windows).
    // The right-click menu lost focus, or Escape was pressed in a window (Windows).
    #[cfg(windows)]
    WindowUnfocused(window::Id),
    EscapePressed(window::Id),
    #[cfg(windows)]
    MenuPicked(
        crate::domain::visuals::InstanceId,
        Option<super::context_menu::MenuChoice>,
    ),
    // The right-click menu's window is placed, opened upwards or not (Windows).
    #[cfg(windows)]
    MenuPlaced(window::Id, bool),
    // The main window's display refreshes at this interval (Windows).
    #[cfg(windows)]
    DisplayInterval(Option<std::time::Duration>),
    // Monitors were plugged, removed or set to another mode (Windows).
    #[cfg(windows)]
    DisplaysChanged,
    // A full-screen application covered or uncovered the bar (Windows).
    #[cfg(windows)]
    BarCovered,
    // A launch with `--layout` handed this layout over, to apply and report on screen
    // (Windows).
    #[cfg(windows)]
    LayoutHandedOver(super::handover::Handover),
    // A frame of this window was drawn while a handed-over layout waits to be on screen
    // (Windows).
    #[cfg(windows)]
    HandoverFrame(window::Id),
    // FL Studio's active theme changed, or Follow FL Studio just started (Windows).
    #[cfg(windows)]
    FlActiveTheme(crate::persistence::settings::ThemeFile),
    // FL Studio opened, or was minimized or closed (Windows).
    #[cfg(windows)]
    FlPresence(bool),
    Quit,
    WindowClosed(window::Id),
    WindowResized(window::Id, Size),
    // A window's scale factor, on its opening or when it changed.
    WindowRescaled(window::Id, f32),
    #[cfg_attr(not(windows), allow(dead_code))]
    WindowMoved(window::Id),
    Settings(window::Id, SettingsMessage),
    SettingsScrolled(ScrollEvent),
}

#[cfg(target_os = "linux")]
pub(super) fn base_window_open(settings: IcedXdgWindowSettings) -> (window::Id, Task<Message>) {
    Message::base_window_open(settings)
}

#[cfg(target_os = "linux")]
pub(super) fn layershell_open(settings: NewLayerShellSettings) -> (window::Id, Task<Message>) {
    Message::layershell_open(settings)
}

#[cfg(target_os = "linux")]
pub(super) fn shell_event(event: ShellEvent) -> Option<Message> {
    use BarOutputEvent as Change;

    match event {
        ShellEvent::OutputAdded(o) => Some(Message::BarOutput(o.id, o.info.name, Change::Added)),
        ShellEvent::OutputUpdated(o) => {
            Some(Message::BarOutput(o.id, o.info.name, Change::Updated))
        }
        ShellEvent::OutputRemoved(o) => {
            Some(Message::BarOutput(o.id, o.info.name, Change::Removed))
        }
        ShellEvent::WindowOutputChanged { window, output } => Some(Message::BarWindowOutput(
            window,
            output.map(|output| output.id),
        )),
        _ => None,
    }
}

pub(super) fn bar_drag_events(evt: Event, _: event::Status, _: window::Id) -> Option<Message> {
    match evt {
        Event::Mouse(mouse::Event::CursorMoved { position })
        | Event::Touch(touch::Event::FingerMoved { position, .. }) => {
            Some(Message::BarResizeMove(position))
        }
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
        | Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. }) => {
            Some(Message::BarResizeEnd)
        }
        _ => None,
    }
}

/// The windows that drew a frame, which `app_event` never sees.
#[cfg(windows)]
pub(super) fn redraw_events(
    event: Event,
    _: event::Status,
    window: window::Id,
) -> Option<window::Id> {
    matches!(event, Event::Window(window::Event::RedrawRequested(_))).then_some(window)
}

/// A frame of `window` when it is the main window `main`, the one a handover waits on;
/// other windows' frames never turn into messages.
#[cfg(windows)]
pub(super) fn main_window_frame(
    (main, window): (Option<window::Id>, window::Id),
) -> Option<Message> {
    (main == Some(window)).then_some(Message::HandoverFrame(window))
}

pub(super) fn app_event(
    event: Event,
    status: event::Status,
    window_id: window::Id,
) -> Option<Message> {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        modifiers,
        physical_key,
        ..
    }) = event
    else {
        return match event {
            Event::Keyboard(keyboard::Event::KeyReleased { physical_key, .. }) => {
                Some(Message::ShortcutReleased(physical_key))
            }
            #[cfg(windows)]
            Event::Window(window::Event::Unfocused) => Some(Message::WindowUnfocused(window_id)),
            Event::Window(window::Event::Closed) => Some(Message::WindowClosed(window_id)),
            Event::Window(window::Event::Resized(size)) => {
                Some(Message::WindowResized(window_id, size))
            }
            Event::Window(window::Event::Rescaled(scale)) => {
                Some(Message::WindowRescaled(window_id, scale))
            }
            // Another monitor may refresh at another rate.
            Event::Window(window::Event::Moved(_) | window::Event::Opened { .. })
                if cfg!(windows) =>
            {
                Some(Message::WindowMoved(window_id))
            }
            _ => None,
        };
    };
    let (ctrl, shift, no_modifiers) =
        (modifiers.control(), modifiers.shift(), modifiers.is_empty());
    let action = match key {
        Key::Character(ch) if ctrl && shift && ch.eq_ignore_ascii_case("h") => {
            Some(Message::ToggleConfig)
        }
        Key::Character(ch)
            if ctrl
                && !shift
                && status != event::Status::Captured
                && ch.eq_ignore_ascii_case("l") =>
        {
            Some(Message::ToggleLayoutMode)
        }
        Key::Character(ch)
            if ctrl
                && !shift
                && status != event::Status::Captured
                && ch.eq_ignore_ascii_case("z") =>
        {
            Some(Message::UndoLayout)
        }
        Key::Named(keyboard::key::Named::Space) if ctrl => Some(Message::PopOutOrDock(window_id)),
        // A grid cancelling its gesture keeps the Escape that did it.
        Key::Named(keyboard::key::Named::Escape) if status != event::Status::Captured => {
            Some(Message::EscapePressed(window_id))
        }
        Key::Character(ch) if no_modifiers && status != event::Status::Captured => {
            if ch.eq_ignore_ascii_case("p") {
                Some(Message::TogglePause)
            } else {
                ch.eq_ignore_ascii_case("q").then_some(Message::Quit)
            }
        }
        _ => None,
    };
    action.map(|action| Message::Shortcut(physical_key, Instant::now(), Box::new(action)))
}

pub(super) fn update(app: &mut UiApp, msg: Message) -> Task<Message> {
    // A shortcut wakes through the action it runs.
    let quiet = matches!(
        &msg,
        Message::Refresh
            | Message::Watchdog(_)
            | Message::Shortcut(..)
            | Message::ShortcutReleased(_)
    );
    // A frame drawn wakes nothing either.
    #[cfg(windows)]
    let quiet = quiet || matches!(msg, Message::HandoverFrame(_));
    if !quiet {
        app.frames.borrow_mut().wake();
    }
    let task = handle(app, msg);
    match app.apply_settings_changes() {
        Some(applied) => Task::batch([task, applied]),
        None => task,
    }
}

fn handle(app: &mut UiApp, msg: Message) -> Task<Message> {
    match msg {
        Message::Config(ConfigMessage::Quit) => return app.quit(),
        Message::Config(ConfigMessage::TabSelected(tab)) => return app.show_tab(tab),
        Message::Config(ConfigMessage::EditRow(mode)) => {
            let previous = app.config_page.edited_mode();
            app.config_page.update(ConfigMessage::EditRow(mode));
            app.follow_edited_row(previous);
        }
        Message::Config(ConfigMessage::AddVisual(kind)) => {
            app.config_page.update(ConfigMessage::AddVisual(kind));
            let mode = app.config_page.edited_mode();
            return app.edit_row(mode, RowEdit::Add(kind, None));
        }
        Message::Config(ConfigMessage::VisualToggled { id, enabled }) => {
            let mode = app.config_page.edited_mode();
            return app.edit_row(mode, RowEdit::SetEnabled(id, enabled));
        }
        // The screen's layout, like the menu's: the mode in use, not the row edited. It
        // applies the built-in Default layout, which is exactly a reset.
        Message::Config(ConfigMessage::ResetLayout) => {
            return app.reset_layout();
        }
        // The Layouts page's buttons, which the app carries out.
        Message::Config(ConfigMessage::ApplyLayout(name)) => {
            app.config_page.finish_rename();
            return handle(app, Message::ApplyLayout(name));
        }
        Message::Config(ConfigMessage::SaveLayout(name)) => {
            return handle(app, Message::SaveLayout(name));
        }
        Message::Config(ConfigMessage::DeleteLayout(name)) => {
            app.config_page.finish_rename();
            return handle(app, Message::DeleteLayout(name));
        }
        Message::Config(ConfigMessage::RenameLayout(name)) => {
            app.cancel_layout_confirm();
            app.config_page.start_rename(&name);
            return iced::widget::operation::focus(crate::ui::config::LAYOUT_NAME_INPUT);
        }
        Message::Config(ConfigMessage::ConfirmRename(to)) => app.rename_layout(&to),
        Message::Config(ConfigMessage::ConfirmLayoutReplace) => {
            return handle(app, Message::ConfirmLayoutReplace);
        }
        Message::Config(ConfigMessage::ConfirmLayoutDelete) => {
            return handle(app, Message::ConfirmLayoutDelete);
        }
        Message::Config(ConfigMessage::CancelLayoutConfirm) => {
            return handle(app, Message::CancelLayoutConfirm);
        }
        Message::Config(ConfigMessage::RandomLayout) => {
            return handle(app, Message::RandomLayout);
        }
        Message::Config(ConfigMessage::RestorePreviousLayout) => {
            return handle(app, Message::RestorePreviousLayout);
        }
        Message::Config(config_msg) => app.config_page.update(config_msg),
        Message::Visuals(VisualsMessage::SettingsRequested(id)) => {
            #[cfg(windows)]
            return app.show_context_menu(id);
            #[cfg(not(windows))]
            return app.show_tab(crate::ui::config::ConfigTab::Visual(id));
        }
        #[cfg(windows)]
        Message::MenuPicked(id, Some(choice)) => {
            if !choice.closes_menu() {
                return app.on_menu_choice(id, choice);
            }
            let close = app.close_menu();
            return Task::batch([close, app.on_menu_choice(id, choice)]);
        }
        #[cfg(windows)]
        Message::MenuPlaced(id, flipped) => app.on_menu_placed(id, flipped),
        #[cfg(windows)]
        // A menu previewed in a development build stays put to be looked at.
        #[cfg(all(windows, debug_assertions))]
        Message::WindowUnfocused(_)
            if std::env::var("OPENMETERS_SETTINGS_PAGE").is_ok_and(|page| page == "menu") => {}
        Message::WindowUnfocused(id) | Message::EscapePressed(id)
            if app.menu.as_ref().is_some_and(|(menu, _)| *menu == id) =>
        {
            tracing::debug!("[ui] the right-click menu lost focus or got Escape");
            return app.close_menu();
        }
        // A kind chip carried out of the window is let go; the release that follows would
        // otherwise add a visual to the next click on the grid.
        #[cfg(windows)]
        Message::WindowUnfocused(id) if Some(id) == app.main_window.id() => {
            app.adding = None;
            app.add_list_open = false;
        }
        // The grid cancels its own gestures (it captures the key then); a carried kind chip
        // is let go first, then the kind list closes, and only then does Escape leave
        // layout mode.
        Message::EscapePressed(id) if app.layout_mode && Some(id) == app.main_window.id() => {
            if app.adding.take().is_none() {
                if app.add_list_open {
                    app.add_list_open = false;
                } else {
                    app.set_layout_mode(false);
                }
            }
        }
        Message::Visuals(VisualsMessage::PaneDropped(id, to)) => {
            return app.edit_row(app.mode_in_use(), RowEdit::Drop(id, to));
        }
        Message::Visuals(VisualsMessage::PaneResized(widths)) => {
            return app.edit_row(app.mode_in_use(), RowEdit::Resize(widths));
        }
        Message::Visuals(VisualsMessage::DuplicateRequested(id)) => {
            return app.edit_row(app.mode_in_use(), RowEdit::Duplicate(id));
        }
        Message::Visuals(VisualsMessage::OpenSettings(id)) => {
            return app.show_tab(ConfigTab::Visual(id));
        }
        Message::Visuals(VisualsMessage::RemoveRequested(id)) => {
            return app.edit_row(app.mode_in_use(), RowEdit::Remove(id));
        }
        Message::Visuals(VisualsMessage::AddRequested(kind, at)) => {
            return app.add_visual(kind, at);
        }
        Message::Visuals(VisualsMessage::ToggleAddList) if app.layout_mode => {
            app.add_list_open = !app.add_list_open;
        }
        Message::Visuals(VisualsMessage::KindPressed(kind)) if app.layout_mode => {
            app.adding = Some(kind);
        }
        // Pressed and let go on the same chip: a click, which adds it last.
        Message::Visuals(VisualsMessage::KindReleased(kind)) if app.adding == Some(kind) => {
            return app.add_visual(kind, None);
        }
        Message::Visuals(VisualsMessage::KindReleased(_) | VisualsMessage::KindDragCancelled) => {
            app.adding = None;
        }
        Message::Visuals(visuals_msg) => app.visuals_page.update(visuals_msg),
        Message::Shortcut(key, at, action) => {
            let previous = app.held_shortcut.replace((key, at));
            let repeat = previous.is_some_and(|(held, last)| {
                held == key && at.saturating_duration_since(last) < KEY_REPEAT_GAP
            });
            if !repeat {
                return update(app, *action);
            }
        }
        Message::ShortcutReleased(key) => {
            app.held_shortcut.take_if(|(held, _)| *held == key);
        }
        Message::ToggleConfig => return app.toggle_config_window(),
        Message::ToggleLayoutMode => app.set_layout_mode(!app.layout_mode),
        Message::UndoLayout => return app.undo_layout(),
        Message::ApplyLayout(name) => return app.apply_named_layout(&name),
        Message::SaveLayout(name) => app.save_layout(&name),
        Message::DeleteLayout(name) => app.delete_layout(&name),
        Message::ConfirmLayoutReplace => app.confirm_layout_replace(),
        Message::ConfirmLayoutDelete => app.confirm_layout_delete(),
        Message::CancelLayoutConfirm => app.cancel_layout_confirm(),
        Message::RandomLayout => return app.roll_dice(dice_roll()),
        Message::RestorePreviousLayout => return app.restore_previous(),
        Message::TogglePause => app.set_rendering_paused(!app.rendering_paused),
        Message::PopOutOrDock(window_id) => app.pop_out_or_dock(window_id),
        Message::BarResizeStart => app.begin_bar_resize(),
        Message::BarResizeMove(pos) => app.handle_bar_resize(pos),
        Message::BarResizeEnd => app.finish_bar_resize(),
        Message::Quit => {
            if app.exit_warning_until.is_some_and(|d| Instant::now() < d) {
                return app.quit();
            }
            app.exit_warning_until = Some(Instant::now() + TOAST_DISPLAY_DURATION);
        }
        #[cfg(windows)]
        Message::BarCovered => app.sync_frame_pause(),
        #[cfg(windows)]
        Message::LayoutHandedOver(handover) => {
            return app.apply_handover(handover, Instant::now());
        }
        #[cfg(windows)]
        Message::HandoverFrame(window) => return app.on_handover_frame(window, Instant::now()),
        #[cfg(windows)]
        Message::DisplayInterval(interval) => {
            app.frames.borrow_mut().set_display_interval(interval);
        }
        #[cfg(windows)]
        Message::WindowMoved(id) => {
            return Task::batch([app.query_display_interval(id), app.query_scale_factor(id)]);
        }
        // The refresh rate may have changed with them.
        #[cfg(windows)]
        Message::DisplaysChanged => {
            if let Some(id) = app.main_window.id() {
                return app.query_display_interval(id);
            }
        }
        #[cfg(windows)]
        Message::FlActiveTheme(theme) => {
            app.fl_theme = Some(theme);
            app.sync_fl_overlay();
        }
        #[cfg(windows)]
        Message::FlPresence(open) => {
            app.fl_open = open;
            app.sync_fl_overlay();
        }
        Message::Refresh => app.refresh(),
        Message::SettingsFilesChanged => {
            // Edits from outside replace the row, so what was undoable no longer is.
            if app.settings_handle.reload() {
                app.layout_history.clear();
            }
            app.config_page.refresh_theme_choices();
        }
        Message::Watchdog(generation) => {
            app.frames.borrow_mut().watchdog(generation, Instant::now())
        }
        Message::BarOutput(id, name, event) => {
            let has_surface = app.main_window.id().is_some();
            let recreate = {
                let settings = app.settings_handle.borrow();
                let selected = settings.data.bar.monitor.as_deref();
                app.bar_outputs.sync(id, name, event, selected, has_surface)
            };
            if recreate && app.main_window.is_bar() {
                return app.recreate_main_window();
            }
        }
        Message::BarWindowOutput(window, output)
            if app.main_window.is_bar()
                && Some(window) == app.main_window.id()
                && app.bar_outputs.set_current(
                    output,
                    app.settings_handle.borrow().data.bar.monitor.as_deref(),
                ) =>
        {
            return app.recreate_main_window();
        }
        // The bar is placed now, on the monitor whose refresh rate paces it.
        #[cfg(windows)]
        Message::BarWindowOutput(window, _) => {
            app.on_bar_placed(window);
            return app.query_display_interval(window);
        }
        Message::WindowClosed(window) => return app.on_window_closed(window),
        Message::Settings(window_id, settings_msg) => {
            if let Some((wid, panel)) = app.settings_window.as_mut()
                && *wid == window_id
            {
                panel.handle(settings_msg, &app.visual_manager, &app.settings_handle);
            }
        }
        Message::SettingsScrolled(event) => app.settings_scroll.update(event),
        Message::WindowResized(id, size) => return app.handle_window_resize(id, size),
        Message::WindowRescaled(id, scale)
            if Some(id) == app.main_window.id() && scale.is_finite() && scale > 0.0 =>
        {
            app.main_scale = scale;
        }
        #[cfg(not(windows))]
        Message::WindowMoved(_) => {}
        _ => {}
    }
    Task::none()
}

pub(super) fn view(app: &UiApp, window_id: window::Id) -> Element<'_, Message> {
    match app.window(window_id) {
        AppWindow::Main => app.main_window_view(window_id),
        #[cfg(windows)]
        AppWindow::Menu(state) => {
            let id = state.id;
            super::context_menu::view(state, move |choice| Message::MenuPicked(id, Some(choice)))
        }
        AppWindow::Config => {
            let bar_outputs = app.bar_supported().then_some(&app.bar_outputs);
            let sidebar = app
                .config_page
                .sidebar(bar_outputs.is_some(), app.refusal_notice())
                .map(Message::Config);
            let visual_page = match (app.config_page.tab(), &app.settings_window) {
                (ConfigTab::Visual(id), Some((_, panel))) if panel.id() == id => Some((id, panel)),
                _ => None,
            };
            let content = match visual_page {
                Some((id, panel)) => {
                    let header = app.config_page.visual_header(id).map(Message::Config);
                    let body = panel
                        .view()
                        .map(move |message| Message::Settings(window_id, message));
                    let content = column![header, body].spacing(theme::SECTION_GAP);
                    let id = super::windowing::VISUAL_PAGE_SCROLL;
                    app.settings_scroll.vertical_with_id(
                        id,
                        page_body(content),
                        Message::SettingsScrolled,
                    )
                }
                None => {
                    let prompt = app.layout_prompt();
                    let can_restore = app.can_restore_layout();
                    let page = app.config_page.page(bar_outputs, prompt, can_restore);
                    page.map(Message::Config)
                }
            };
            page(row![sidebar, content]).into()
        }
        AppWindow::Popout(id, popout) => {
            let visual = Element::from(fill(visual_area(id, popout))).map(Message::Visuals);
            app.with_frame_clock(window_id, visual)
        }
        AppWindow::Unknown => fill(text("")).into(),
    }
}

// These drive layer-shell and xdg window actions, which only exist on Linux.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{Message::*, *};
    use crate::domain::visuals::VisualKind;
    use crate::infra::capture::{CaptureControl, test_audio_reader};
    use crate::persistence::settings::{BarAlignment, SettingsHandle};
    use crate::ui::app::UiConfig;
    use crate::ui::app::windowing::{MainWindow, bar_anchor};
    use BarOutputEvent::{Added, Removed};
    use iced::futures::{StreamExt, executor::block_on};
    use iced::window::Action::Close;
    use iced_exwlshell::reexport::{
        KeyboardInteractivity, Layer, LayerSize, OutputOption, PixelSize,
    };
    use iced_runtime::Action::{Exit, Output, Window};
    use iced_runtime::{Action, task};
    use std::{assert_matches, cell::RefCell, rc::Rc};

    fn app(settings: &str) -> (tempfile::TempDir, UiApp, Task<Message>) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), settings).unwrap();
        let (app, task) = UiApp::new(
            UiConfig {
                capture: CaptureControl::for_test(),
                audio: Rc::new(RefCell::new(Some(test_audio_reader()))),
                settings_handle: SettingsHandle::load_from(dir.path()),
                start_note: None,
            },
            true,
        );
        (dir, app, task)
    }

    fn actions(task: Task<Message>) -> Vec<Action<Message>> {
        task::into_stream(task).map_or_default(|stream| block_on(stream.collect()))
    }

    macro_rules! assert_actions {
        ($task:expr, $pattern:pat $(if $guard:expr)?) => {{
            let actions = actions($task);
            assert_matches!(actions.as_slice(), $pattern $(if $guard)?);
        }};
    }

    fn base(task: Task<Message>) -> window::Id {
        let actions = actions(task);
        let [Output(NewBaseWindow { id, .. })] = actions.as_slice() else {
            panic!("expected one base window: {actions:?}");
        };
        *id
    }

    fn layer(task: Task<Message>, closed: Option<window::Id>, output: OutputOption) -> window::Id {
        let mut actions = actions(task);
        if let Some(old) = closed {
            let index = actions
                .iter()
                .position(|action| matches!(action, Window(Close(id)) if *id == old));
            actions
                .remove(index.unwrap_or_else(|| panic!("missing close for {old:?}: {actions:?}")));
        }
        let [Output(NewLayerShell { id, settings })] = actions.as_slice() else {
            panic!("expected one layer creation: {actions:?}");
        };
        assert_eq!(
            settings,
            &NewLayerShellSettings {
                size: LayerSize::fill_width(100),
                layer: Layer::Top,
                anchor: bar_anchor(BarAlignment::Bottom),
                exclusive_zone: Some(100),
                keyboard_interactivity: KeyboardInteractivity::OnDemand,
                output_option: output,
                ..Default::default()
            }
        );
        *id
    }

    fn output(
        app: &mut UiApp,
        id: u32,
        name: Option<&str>,
        event: BarOutputEvent,
    ) -> Task<Message> {
        update(app, BarOutput(id, name.map(str::to_owned), event))
    }

    #[test]
    fn bar_waits_for_outputs_and_ignores_retired_window_events() {
        let (_dir, mut app, initial) = app("{}");
        assert_actions!(initial, []);
        for output_id in 1..=3 {
            let id = layer(
                output(&mut app, output_id, None, Added),
                None,
                OutputOption::Active,
            );
            assert_actions!(output(&mut app, output_id, None, Added), []);
            if output_id % 2 == 0 {
                assert_actions!(update(&mut app, BarWindowOutput(id, Some(output_id))), []);
            }
            assert_actions!(output(&mut app, output_id, None, Removed), [Window(Close(old))] if *old == id);
            assert_actions!(update(&mut app, WindowClosed(id)), []);
            assert_actions!(update(&mut app, BarWindowOutput(id, Some(output_id))), []);
            assert_actions!(update(&mut app, Refresh), []);
            assert_actions!(output(&mut app, output_id, None, Removed), []);
        }
    }

    #[test]
    fn bar_closure_before_removal_waits_then_recovers_and_restores_selected_monitor() {
        let (_dir, mut app, initial) = app(r#"{"bar":{"monitor":"HDMI"}}"#);
        assert_actions!(initial, []);
        let selected = || OutputOption::OutputName("HDMI".into());
        let first = layer(output(&mut app, 1, Some("HDMI"), Added), None, selected());
        assert_actions!(output(&mut app, 2, Some("DP"), Added), []);
        assert_actions!(update(&mut app, BarWindowOutput(first, Some(1))), []);
        // A shell close is not an application quit, even before output removal arrives.
        assert_actions!(update(&mut app, WindowClosed(first)), []);
        assert_actions!(output(&mut app, 2, Some("DP"), Added), []);
        assert_actions!(update(&mut app, Refresh), []);
        let fallback = layer(output(&mut app, 1, Some("HDMI"), Removed), None, selected());
        assert_actions!(update(&mut app, BarWindowOutput(fallback, Some(2))), []);
        let restored = layer(
            output(&mut app, 3, Some("HDMI"), Added),
            Some(fallback),
            selected(),
        );
        assert_ne!(restored, fallback);
        assert_actions!(update(&mut app, WindowClosed(fallback)), []);
        assert_eq!(
            app.settings_handle.borrow().data.bar.monitor.as_deref(),
            Some("HDMI")
        );
        // Rejection before the first configure must not start a retry loop either.
        assert_actions!(update(&mut app, WindowClosed(restored)), []);
        assert_actions!(update(&mut app, BarWindowOutput(restored, Some(3))), []);
        assert_actions!(update(&mut app, Refresh), []);
        let key_event = |code, pressed| {
            let event = Event::Keyboard(if pressed {
                keyboard::Event::KeyPressed {
                    key: Key::Character("q".into()),
                    modified_key: Key::Character("q".into()),
                    physical_key: keyboard::key::Physical::Code(code),
                    location: keyboard::Location::Standard,
                    modifiers: keyboard::Modifiers::empty(),
                    text: None,
                    repeat: false,
                }
            } else {
                keyboard::Event::KeyReleased {
                    key: Key::Character("q".into()),
                    modified_key: Key::Character("q".into()),
                    physical_key: keyboard::key::Physical::Code(code),
                    location: keyboard::Location::Standard,
                    modifiers: keyboard::Modifiers::empty(),
                }
            });
            app_event(event, event::Status::Ignored, window::Id::unique()).unwrap()
        };
        let q = keyboard::key::Code::KeyQ;
        assert_actions!(update(&mut app, key_event(q, true)), []);
        // Repeats of the held key, and other keys' releases, are not the confirming keystroke.
        assert_actions!(update(&mut app, key_event(q, true)), []);
        let ctrl = key_event(keyboard::key::Code::ControlLeft, false);
        assert_actions!(update(&mut app, ctrl), []);
        assert_actions!(update(&mut app, key_event(q, false)), []);
        assert_actions!(update(&mut app, key_event(q, true)), [Exit]);
        // Focus can take a release elsewhere; a press after the repeat gap is still fresh.
        let later = Instant::now() + KEY_REPEAT_GAP;
        let quit = |at| Shortcut(keyboard::key::Physical::Code(q), at, Box::new(Quit));
        assert_actions!(update(&mut app, quit(later)), [Exit]);
        assert_actions!(update(&mut app, quit(later + KEY_REPEAT_GAP / 2)), []);
    }

    #[test]
    fn switching_to_bar_without_outputs_retires_only_the_previous_window() {
        let (_dir, mut app, initial) = app("{}");
        assert_actions!(initial, []);
        // The mode setting has changed, but the previous normal window still exists.
        let old = window::Id::unique();
        app.main_window = MainWindow::Window(old);
        let settings = app.settings_handle.borrow().data.clone();
        let rebuilt = app.sync_main_window(&settings, &settings);
        assert_actions!(rebuilt, [Window(Close(id))] if *id == old);
        assert_actions!(update(&mut app, WindowClosed(old)), []);
        assert_actions!(app.sync_main_window(&settings, &settings), []);
        assert_actions!(app.sync_visual_windows(&settings, &settings), []);
        assert_actions!(update(&mut app, BarResizeStart), []);
        assert!(app.bar_resize_state.is_none());
        let id = base(update(&mut app, ToggleConfig));
        assert_actions!(update(&mut app, WindowClosed(id)), []);
        assert!(app.config_window.is_none());
        let bar = layer(output(&mut app, 1, None, Added), None, OutputOption::Active);
        // A compositor resize is recorded, and not sent back by later changes.
        let resized = update(&mut app, WindowResized(bar, Size::new(1920.0, 120.0)));
        assert_actions!(
            resized,
            [Output(ExclusiveZoneChange { zone_size: 120, .. })]
        );
        assert_eq!(app.settings_handle.borrow().data.bar.height.get(), 120);
        let decorations = Config(ConfigMessage::DecorationsToggled(true));
        assert_actions!(update(&mut app, decorations), []);
    }

    #[test]
    fn background_drags_save_on_release_or_window_close_and_follow_external_edits() {
        use crate::ui::widgets::palette_editor::{HsvEdit::SatVal, PaletteEvent::*};
        let (dir, mut app, initial) = app(r#"{"bar":{"enabled":false}}"#);
        let main = base(initial);
        let saved = |app: &UiApp| {
            let background = app.settings_handle.borrow().theme().background;
            background.map(iced::Color::from)
        };
        let bg = |app: &mut UiApp, event| update(app, Config(ConfigMessage::BgPalette(event)));
        let edit_theme = |app: &UiApp, edit: &dyn Fn(&mut serde_json::Value)| {
            app.settings_handle.flush();
            let settings = app.settings_handle.borrow();
            let name = settings.active_theme().unwrap();
            let path = dir.path().join(format!("themes/{name}.json"));
            let mut theme = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            edit(&mut theme);
            std::fs::write(path, theme.to_string()).unwrap();
        };
        let id = base(update(&mut app, ToggleConfig));
        assert_actions!(bg(&mut app, Select(Some(0))), []);
        for value in [0.5, 0.25] {
            assert_actions!(bg(&mut app, Adjust(SatVal(0.0, value))), []);
            assert_eq!(saved(&app), None);
        }
        assert_actions!(bg(&mut app, Commit), []);
        let released = saved(&app);
        assert!(released.is_some());
        assert_actions!(bg(&mut app, Adjust(SatVal(0.0, 0.75))), []);
        assert_eq!(saved(&app), released);
        // Reloading the app's own write keeps the unsaved drag.
        assert_actions!(update(&mut app, SettingsFilesChanged), []);
        assert_actions!(update(&mut app, WindowClosed(id)), []);
        let closed = saved(&app);
        assert_ne!(closed, released);
        // Outside edits that keep the saved background keep the finer color shown.
        let shown = app.theme(main).palette().background;
        edit_theme(&app, &|theme| theme["author"] = "Elsewhere".into());
        assert_actions!(update(&mut app, SettingsFilesChanged), []);
        assert_eq!(app.theme(main).palette().background, shown);
        edit_theme(&app, &|theme| theme["background"] = "#123456".into());
        assert_actions!(update(&mut app, SettingsFilesChanged), []);
        assert_eq!(Some(app.theme(main).palette().background), saved(&app));
        assert_ne!(saved(&app), closed);
        let closed = saved(&app);
        assert_actions!(bg(&mut app, Adjust(SatVal(0.0, 0.5))), []);
        assert_actions!(update(&mut app, Quit), []);
        assert_actions!(update(&mut app, Quit), [Exit]);
        assert_ne!(saved(&app), closed);
    }

    #[test]
    fn outside_settings_edits_reach_the_running_app() {
        let (dir, mut app, initial) = app(r#"{"bar":{"enabled":false}}"#);
        let main = base(initial);
        let path = dir.path().join("settings.json");
        let handle = app.settings_handle.clone();
        let edit_file = |edit: &dyn Fn(&mut serde_json::Value)| {
            handle.flush();
            let mut value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            edit(&mut value);
            let written = value.to_string();
            std::fs::write(&path, &written).unwrap();
            written
        };
        let spectrum = |app: &UiApp| {
            let manager = app.visual_manager.borrow();
            manager
                .slots()
                .any(|slot| slot.kind() == VisualKind::Spectrum && slot.enabled)
        };

        edit_file(&|value| {
            value["visuals"]["window"] = serde_json::json!({"instances": [
                {"id": 1, "kind": "spectrum", "popout": {"width": 300, "height": 200}},
            ]});
        });
        let opened = actions(update(&mut app, SettingsFilesChanged));
        let [Output(NewBaseWindow { id, settings })] = opened.as_slice() else {
            panic!("expected one base window: {opened:?}");
        };
        assert_eq!(settings.size, Some(PixelSize::px(300, 200)));
        let popout = *id;

        edit_file(&|value| value["decorations"] = true.into());
        let actions = actions(update(&mut app, SettingsFilesChanged));
        let closed = |id| {
            actions
                .iter()
                .any(|action| matches!(action, Window(Close(c)) if *c == id))
        };
        let opened = actions
            .iter()
            .filter(|action| matches!(action, Output(NewBaseWindow { .. })));
        assert!(
            closed(main) && closed(popout) && opened.count() == 2,
            "{actions:?}"
        );

        assert!(spectrum(&app));
        let written = edit_file(&|value| {
            let instances = value["visuals"]["window"]["instances"].as_array_mut();
            let spectrum = instances
                .unwrap()
                .iter_mut()
                .find(|i| i["kind"] == "spectrum");
            spectrum.unwrap()["enabled"] = false.into();
        });
        let [(&popout, _)] = Vec::from_iter(&app.popout_windows)[..] else {
            panic!("expected one popout");
        };
        assert_actions!(update(&mut app, SettingsFilesChanged), [Window(Close(id))] if *id == popout);
        assert!(!spectrum(&app));
        assert!(
            app.settings_handle
                .borrow()
                .data
                .current_row()
                .first_of(VisualKind::Spectrum)
                .is_some_and(|spectrum| spectrum.popout.popped_out)
        );
        handle.flush();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), written);
    }

    #[test]
    fn one_outside_edit_of_mode_and_decorations_rebuilds_the_main_window_once() {
        let (dir, mut app, initial) = app("{}");
        assert_actions!(initial, []);
        let bar = layer(output(&mut app, 1, None, Added), None, OutputOption::Active);
        let edited = r#"{"bar":{"enabled":false},"decorations":true}"#;
        std::fs::write(dir.path().join("settings.json"), edited).unwrap();
        let actions = actions(update(&mut app, SettingsFilesChanged));
        let opened = actions.iter().filter(|action| match action {
            Output(NewBaseWindow { settings, .. }) => !settings.client_side_decorations,
            _ => false,
        });
        let closed = actions
            .iter()
            .filter(|action| matches!(action, Window(Close(id)) if *id == bar));
        assert!(
            actions.len() == 2 && opened.count() == 1 && closed.count() == 1,
            "{actions:?}"
        );
    }

    #[test]
    fn normal_window_closing_still_quits_without_outputs() {
        let (_dir, mut app, initial) = app(r#"{"bar":{"enabled":false}}"#);
        let id = base(initial);
        assert_actions!(update(&mut app, WindowClosed(id)), [Exit]);

        // Switching out of bar mode must work even when its surface is absent.
        app.main_window = MainWindow::Bar(None);
        let settings = app.settings_handle.borrow().data.clone();
        let new_id = base(app.sync_main_window(&settings, &settings));
        assert_ne!(new_id, id);
        assert_actions!(update(&mut app, WindowClosed(id)), []);
        assert_actions!(update(&mut app, WindowClosed(new_id)), [Exit]);
    }
}

// Instance-keyed interface tests that need no window system, so they run everywhere.
#[cfg(test)]
mod instance_tests {
    use super::*;
    use crate::domain::visuals::{InstanceId, RowMode, VisualKind};
    use crate::infra::capture::{CaptureControl, test_audio_reader};
    use crate::persistence::settings::{SettingsHandle, VisualConfig, VisualInstance, VisualRow};
    use crate::ui::app::UiConfig;
    use crate::ui::config::instance_names;
    use crate::ui::visuals::VisualsPage;
    use std::{cell::RefCell, rc::Rc};

    fn app(settings: &serde_json::Value) -> (tempfile::TempDir, UiApp) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), settings.to_string()).unwrap();
        let (app, _) = UiApp::new(
            UiConfig {
                capture: CaptureControl::for_test(),
                audio: Rc::new(RefCell::new(Some(test_audio_reader()))),
                settings_handle: SettingsHandle::load_from(dir.path()),
                start_note: None,
            },
            false,
        );
        (dir, app)
    }

    #[test]
    fn a_start_note_shows_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let (noted, _) = UiApp::new(
            UiConfig {
                capture: CaptureControl::for_test(),
                audio: Rc::new(RefCell::new(Some(test_audio_reader()))),
                settings_handle: SettingsHandle::load_from(dir.path()),
                start_note: Some("saved monitor not connected; using Desk".to_owned()),
            },
            false,
        );
        assert_eq!(
            noted.refusal_toast(),
            Some("saved monitor not connected; using Desk")
        );
        let (_dir, plain) = app(&serde_json::json!({}));
        assert_eq!(plain.refusal_toast(), None);
    }

    fn window_row(instances: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "bar": {"enabled": false},
            "visuals": {"window": {"instances": instances}},
        })
    }

    fn ctrl_l(status: event::Status) -> Option<Message> {
        let key = Key::Character("l".into());
        let event = Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyL),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::CTRL,
            text: None,
            repeat: false,
        });
        app_event(event, status, window::Id::unique())
    }

    #[test]
    fn the_row_is_locked_outside_layout_mode() {
        assert!(!VisualsPage::grid_is_editable(false));
        assert!(VisualsPage::grid_is_editable(true));
    }

    #[test]
    fn ctrl_l_and_the_menu_toggle_layout_mode() {
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "stereometer"},
        ])));
        assert!(!app.layout_mode);
        let press = ctrl_l(event::Status::Ignored).expect("Ctrl+L is a shortcut");
        let _ = update(&mut app, press);
        assert!(app.layout_mode);
        let _ = update(&mut app, Message::ToggleLayoutMode);
        assert!(!app.layout_mode);
        #[cfg(windows)]
        {
            use crate::ui::app::context_menu::MenuChoice;
            let _ = app.on_menu_choice(InstanceId(1), MenuChoice::EditLayout);
            assert!(app.layout_mode);
            let _ = app.on_menu_choice(InstanceId(1), MenuChoice::EditLayout);
            assert!(!app.layout_mode);
        }
    }

    #[test]
    fn escape_leaves_layout_mode_when_no_gesture_runs() {
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "stereometer"},
        ])));
        let main = app.main_window.id().expect("a main window");
        let _ = update(&mut app, Message::EscapePressed(main));
        assert!(!app.layout_mode);
        let _ = update(&mut app, Message::ToggleLayoutMode);
        // Another window's Escape is not the row's.
        let _ = update(&mut app, Message::EscapePressed(window::Id::unique()));
        assert!(app.layout_mode);
        let _ = update(&mut app, Message::EscapePressed(main));
        assert!(!app.layout_mode);
    }

    #[test]
    fn ctrl_l_is_ignored_while_a_text_field_has_focus() {
        assert!(ctrl_l(event::Status::Captured).is_none());
    }

    // The shell sizes a Windows bar; a smaller strip it imposes is not the user's choice.
    #[cfg(windows)]
    #[test]
    fn a_bar_squeezed_by_the_shell_keeps_its_saved_height() {
        use crate::ui::app::windowing::MainWindow;
        let (_dir, mut app) = app(&serde_json::json!({"bar": {"enabled": true, "height": 100}}));
        let bar = window::Id::unique();
        app.main_window = MainWindow::Bar(Some(bar));
        let _ = update(
            &mut app,
            Message::WindowResized(bar, Size::new(1920.0, 76.0)),
        );
        assert_eq!(app.settings_handle.borrow().data.bar.height.get(), 100);
    }

    #[test]
    fn instance_names_number_repeated_kinds() {
        use VisualKind::*;
        let row = VisualRow {
            instances: [(1, Spectrum), (2, Stereometer), (3, Stereometer)]
                .map(|(id, kind)| VisualInstance::new(InstanceId(id), kind))
                .into(),
        };
        let names = instance_names(&row);
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            [
                (InstanceId(1), Spectrum.label().to_owned()),
                (InstanceId(2), "Stereometer".to_owned()),
                (InstanceId(3), "Stereometer 2".to_owned()),
            ]
        );
    }

    #[test]
    fn right_click_opens_the_clicked_instance_page() {
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "stereometer"},
            {"id": 2, "kind": "stereometer"},
        ])));
        let second = InstanceId(2);
        let _ = update(
            &mut app,
            Message::Visuals(VisualsMessage::SettingsRequested(second)),
        );
        #[cfg(windows)]
        {
            use crate::ui::app::context_menu::MenuChoice;
            let state = app
                .menu
                .as_ref()
                .map(|(_, state)| (state.id, state.name.as_str()));
            assert_eq!(state, Some((second, "Stereometer 2")));
            let pick = Message::MenuPicked(second, Some(MenuChoice::VisualSettings));
            let _ = update(&mut app, pick);
            assert!(app.menu.is_none());
        }
        assert_eq!(app.config_page.tab(), ConfigTab::Visual(second));
        let panel = app.settings_window.as_ref().map(|(_, panel)| panel.id());
        assert_eq!(panel, Some(second));
    }

    #[test]
    fn hidden_visuals_keep_their_place_in_the_settings_order() {
        use VisualKind::*;
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "waveform"},
            {"id": 2, "kind": "spectrum", "popout": {}},
            {"id": 3, "kind": "spectrogram"},
            {"id": 4, "kind": "oscilloscope"},
            {"id": 5, "kind": "stereometer"},
            {"id": 6, "kind": "loudness"},
        ])));
        let popouts: Vec<_> = app
            .popout_windows
            .iter()
            .map(|(&w, &(id, _))| (w, id))
            .collect();
        let [(popout, InstanceId(2))] = popouts[..] else {
            panic!("expected the spectrum's pop-out: {popouts:?}");
        };
        let move_pane = Message::Visuals(VisualsMessage::PaneDropped(InstanceId(6), 0));
        let _ = update(&mut app, move_pane);
        let _ = update(&mut app, Message::PopOutOrDock(popout));
        assert!(app.popout_windows.is_empty());
        let ids: Vec<_> = {
            let settings = app.settings_handle.borrow();
            let row = settings.data.current_row();
            assert!(row.instances.iter().all(|i| !i.popout.popped_out));
            row.instances.iter().map(|i| (i.id.0, i.kind)).collect()
        };
        // The popped-out spectrum stays between its neighbours.
        assert_eq!(
            ids,
            [
                (6, Loudness),
                (1, Waveform),
                (2, Spectrum),
                (3, Spectrogram),
                (4, Oscilloscope),
                (5, Stereometer),
            ]
        );
        let order = app.visual_manager.borrow().order();
        assert_eq!(
            order,
            ids.iter()
                .map(|&(id, _)| InstanceId(id))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_shown_row_and_its_open_page_follow_bar_mode() {
        let (_dir, mut app) = app(&serde_json::json!({
            "bar": {"enabled": false},
            "visuals": {
                "window": {"instances": [{"id": 1, "kind": "stereometer"}]},
                "bar": {"instances": [
                    {"id": 2, "kind": "spectrum"},
                    {"id": 3, "kind": "stereometer"},
                ]},
            },
        }));
        let order = |app: &UiApp| app.visual_manager.borrow().order();
        assert_eq!(order(&app), [InstanceId(1)]);
        let page = ConfigMessage::TabSelected(ConfigTab::Visual(InstanceId(1)));
        let _ = update(&mut app, Message::Config(page));
        let _ = update(
            &mut app,
            Message::Config(ConfigMessage::BarModeToggled(true)),
        );
        assert_eq!(order(&app), [InstanceId(2), InstanceId(3)]);
        assert_eq!(app.config_page.tab(), ConfigTab::Visual(InstanceId(3)));
        let panel = app.settings_window.as_ref().map(|(_, panel)| panel.id());
        assert_eq!(panel, Some(InstanceId(3)));
        let _ = update(
            &mut app,
            Message::Config(ConfigMessage::BarModeToggled(false)),
        );
        assert_eq!(order(&app), [InstanceId(1)]);
        assert_eq!(app.config_page.tab(), ConfigTab::Visual(InstanceId(1)));
    }

    #[test]
    fn each_copy_keeps_its_own_width_and_switch() {
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "stereometer"},
            {"id": 2, "kind": "stereometer"},
        ])));
        let resized =
            VisualsMessage::PaneResized(vec![(InstanceId(1), 150.0), (InstanceId(2), 300.0)]);
        let _ = update(&mut app, Message::Visuals(resized));
        let toggled = ConfigMessage::VisualToggled {
            id: InstanceId(1),
            enabled: false,
        };
        let _ = update(&mut app, Message::Config(toggled));
        let settings = app.settings_handle.borrow();
        let row = settings.data.current_row();
        let state = |id| {
            let instance = row.instance(InstanceId(id)).unwrap();
            (instance.enabled, instance.width.map(|width| width.get()))
        };
        assert_eq!(state(1), (false, Some(150.0)));
        assert_eq!(state(2), (true, Some(300.0)));
    }

    fn two_rows(popout: bool) -> serde_json::Value {
        let mut spectrum = serde_json::json!({"id": 1, "kind": "spectrum"});
        if popout {
            spectrum["popout"] = serde_json::json!({});
        }
        serde_json::json!({
            "bar": {"enabled": false},
            "visuals": {
                "window": {"instances": [spectrum]},
                "bar": {"instances": [
                    {"id": 2, "kind": "spectrogram"},
                    {"id": 3, "kind": "loudness"},
                ]},
            },
        })
    }

    #[test]
    fn each_mode_shows_its_own_row() {
        let (_dir, mut app) = app(&two_rows(false));
        let order = |app: &UiApp| app.visual_manager.borrow().order();
        assert_eq!(order(&app), [InstanceId(1)]);
        let toggle = |app: &mut UiApp, on| {
            let _ = update(app, Message::Config(ConfigMessage::BarModeToggled(on)));
        };
        toggle(&mut app, true);
        assert_eq!(order(&app), [InstanceId(2), InstanceId(3)]);
        toggle(&mut app, false);
        assert_eq!(order(&app), [InstanceId(1)]);
    }

    #[test]
    fn popouts_follow_their_row() {
        let (_dir, mut app) = app(&two_rows(true));
        let popped = |app: &UiApp| {
            app.popout_windows
                .values()
                .map(|&(id, _)| id)
                .collect::<Vec<_>>()
        };
        assert_eq!(popped(&app), [InstanceId(1)]);
        let toggle = |app: &mut UiApp, on| {
            let _ = update(app, Message::Config(ConfigMessage::BarModeToggled(on)));
        };
        toggle(&mut app, true);
        assert!(popped(&app).is_empty());
        toggle(&mut app, false);
        assert_eq!(popped(&app), [InstanceId(1)]);
    }

    #[test]
    fn only_the_popped_out_copy_gets_a_window() {
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "stereometer"},
            {"id": 2, "kind": "stereometer", "popout": {}},
        ])));
        let [(&window, &(InstanceId(2), _))] = Vec::from_iter(&app.popout_windows)[..] else {
            panic!("expected one pop-out for id 2");
        };
        let panes = app.visuals_page.pane_ids();
        assert_eq!(panes, [InstanceId(1)]);
        let _ = update(
            &mut app,
            Message::WindowResized(window, Size::new(410.0, 230.0)),
        );
        let settings = app.settings_handle.borrow();
        let row = settings.data.current_row();
        let size = |id| {
            let popout = &row.instance(InstanceId(id)).unwrap().popout;
            (popout.width, popout.height)
        };
        assert_eq!(size(1), (0, 0));
        assert_eq!(size(2), (410, 230));
    }

    #[test]
    fn a_popout_whose_instance_changed_kind_is_reopened() {
        let (dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "spectrum", "popout": {}},
        ])));
        let old = *app.popout_windows.keys().next().unwrap();
        let path = dir.path().join("settings.json");
        let mut value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        value["visuals"]["window"]["instances"][0]["kind"] = "waveform".into();
        std::fs::write(&path, value.to_string()).unwrap();
        let _ = update(&mut app, Message::SettingsFilesChanged);
        let windows = Vec::from_iter(&app.popout_windows);
        let [(&new, &(InstanceId(1), ref content))] = windows[..] else {
            panic!("expected one pop-out, got {}", windows.len());
        };
        assert_ne!(new, old);
        assert_eq!(content.kind(), VisualKind::Waveform);
    }

    fn rows_to_edit() -> serde_json::Value {
        serde_json::json!({
            "bar": {"enabled": false},
            "visuals": {
                "window": {"instances": [
                    {"id": 1, "kind": "stereometer"},
                    {"id": 2, "kind": "spectrum"},
                ]},
                "bar": {"instances": [
                    {"id": 3, "kind": "waveform"},
                    {"id": 4, "kind": "spectrum"},
                ]},
            },
        })
    }

    #[test]
    fn the_switch_edits_the_other_row_without_switching_mode() {
        let (_dir, mut app) = app(&rows_to_edit());
        let order = |app: &UiApp| app.visual_manager.borrow().order();
        let window_before = app.settings_handle.borrow().data.visuals.window.clone();
        assert_eq!(order(&app), [InstanceId(1), InstanceId(2)]);
        assert_eq!(app.config_page.edited_mode(), RowMode::Window);
        let _ = update(
            &mut app,
            Message::Config(ConfigMessage::EditRow(RowMode::Bar)),
        );
        assert_eq!(app.config_page.edited_mode(), RowMode::Bar);
        let off = ConfigMessage::VisualToggled {
            id: InstanceId(3),
            enabled: false,
        };
        let _ = update(&mut app, Message::Config(off));
        let settings = app.settings_handle.borrow();
        assert_eq!(settings.data.row_mode(), RowMode::Window);
        let bar = &settings.data.visuals.bar;
        assert!(!bar.instance(InstanceId(3)).unwrap().enabled);
        assert!(bar.instance(InstanceId(4)).unwrap().enabled);
        assert_eq!(settings.data.visuals.window, window_before);
        drop(settings);
        assert_eq!(order(&app), [InstanceId(1), InstanceId(2)]);
        // Back on the mode in use when it changes.
        let _ = update(
            &mut app,
            Message::Config(ConfigMessage::BarModeToggled(true)),
        );
        assert_eq!(app.config_page.edited_mode(), RowMode::Bar);
        let _ = update(
            &mut app,
            Message::Config(ConfigMessage::BarModeToggled(false)),
        );
        assert_eq!(app.config_page.edited_mode(), RowMode::Window);
    }

    #[test]
    fn add_from_the_settings_appends_to_the_edited_row() {
        let (_dir, mut app) = app(&rows_to_edit());
        let _ = update(
            &mut app,
            Message::Config(ConfigMessage::EditRow(RowMode::Bar)),
        );
        let _ = update(&mut app, Message::Config(ConfigMessage::ToggleAddList));
        let add = ConfigMessage::AddVisual(VisualKind::Loudness);
        let _ = update(&mut app, Message::Config(add));
        let settings = app.settings_handle.borrow();
        let kinds = |row: &VisualRow| row.instances.iter().map(|i| i.kind).collect::<Vec<_>>();
        use VisualKind::*;
        assert_eq!(
            kinds(&settings.data.visuals.bar),
            [Waveform, Spectrum, Loudness]
        );
        assert_eq!(
            kinds(&settings.data.visuals.window),
            [Stereometer, Spectrum]
        );
        // Ids stay unique across the rows.
        let added = settings.data.visuals.bar.instances[2].id;
        assert!(![1, 2, 3, 4].contains(&added.0));
        drop(settings);
        // Nothing opens for the new instance, nothing changes on screen.
        assert_eq!(app.config_page.tab(), ConfigTab::General);
        assert_eq!(
            app.visual_manager.borrow().order(),
            [InstanceId(1), InstanceId(2)]
        );
        assert!(app.refusal_toast().is_none());
    }

    #[test]
    fn a_refused_add_in_the_other_row_says_why() {
        let instances: Vec<_> = (3..11)
            .map(|id| serde_json::json!({"id": id, "kind": "spectrum"}))
            .collect();
        let mut settings = rows_to_edit();
        settings["visuals"]["bar"]["instances"] = instances.into();
        let (_dir, mut app) = app(&settings);
        let _ = update(
            &mut app,
            Message::Config(ConfigMessage::EditRow(RowMode::Bar)),
        );
        let add = ConfigMessage::AddVisual(VisualKind::Waveform);
        let _ = update(&mut app, Message::Config(add));
        assert_eq!(app.refusal_toast(), Some("at most 8 visuals at once"));
        assert_eq!(
            app.settings_handle
                .borrow()
                .data
                .visuals
                .bar
                .instances
                .len(),
            8
        );
    }

    #[test]
    fn a_visual_page_of_the_other_row_opens_without_a_live_entry() {
        let (_dir, mut app) = app(&rows_to_edit());
        // The switch lives in the settings window, so it is open.
        let general = ConfigMessage::TabSelected(ConfigTab::General);
        let _ = update(&mut app, Message::Config(general));
        let _ = update(
            &mut app,
            Message::Config(ConfigMessage::EditRow(RowMode::Bar)),
        );
        let page = ConfigMessage::TabSelected(ConfigTab::Visual(InstanceId(3)));
        let _ = update(&mut app, Message::Config(page));
        assert!(!app.visual_manager.borrow().order().contains(&InstanceId(3)));
        assert_eq!(app.config_page.tab(), ConfigTab::Visual(InstanceId(3)));
        let panel = app.settings_window.as_ref().map(|(_, panel)| panel.id());
        assert_eq!(panel, Some(InstanceId(3)));
        // The page's switch edits the bar row.
        let off = ConfigMessage::VisualToggled {
            id: InstanceId(3),
            enabled: false,
        };
        let _ = update(&mut app, Message::Config(off));
        let settings = app.settings_handle.borrow();
        assert!(
            !settings
                .data
                .visuals
                .bar
                .instance(InstanceId(3))
                .unwrap()
                .enabled
        );
        drop(settings);
        // Switching to the window row, which has no waveform, leaves the page for General.
        let _ = update(
            &mut app,
            Message::Config(ConfigMessage::EditRow(RowMode::Window)),
        );
        assert_eq!(app.config_page.tab(), ConfigTab::General);
    }

    #[test]
    fn a_page_of_the_row_on_screen_opens_while_the_other_row_is_edited() {
        let (_dir, mut app) = app(&rows_to_edit());
        let edit_bar = Message::Config(ConfigMessage::EditRow(RowMode::Bar));
        let general = ConfigMessage::TabSelected(ConfigTab::General);
        let _ = update(&mut app, Message::Config(general));
        let page = |app: &UiApp| {
            let panel = app.settings_window.as_ref().map(|(_, panel)| panel.id());
            (app.config_page.tab(), panel, app.config_page.edited_mode())
        };

        // A copy made on screen opens on its page, in the row on screen.
        let _ = update(&mut app, edit_bar.clone());
        let duplicate = VisualsMessage::DuplicateRequested(InstanceId(1));
        let _ = update(&mut app, Message::Visuals(duplicate));
        let copy = InstanceId(row_ids(&app)[1]);
        assert!(![1, 2, 3, 4].contains(&copy.0));
        let opened = (ConfigTab::Visual(copy), Some(copy), RowMode::Window);
        assert_eq!(page(&app), opened);

        // The strip's Settings button too.
        let _ = update(&mut app, edit_bar.clone());
        let open = VisualsMessage::OpenSettings(InstanceId(2));
        let _ = update(&mut app, Message::Visuals(open));
        let opened = (
            ConfigTab::Visual(InstanceId(2)),
            Some(InstanceId(2)),
            RowMode::Window,
        );
        assert_eq!(page(&app), opened);

        // And the menu's "settings…" entry.
        #[cfg(windows)]
        {
            use crate::ui::app::context_menu::MenuChoice;
            let _ = update(&mut app, edit_bar.clone());
            open_menu(&mut app, 1);
            pick(&mut app, 1, MenuChoice::VisualSettings);
            let opened = (
                ConfigTab::Visual(InstanceId(1)),
                Some(InstanceId(1)),
                RowMode::Window,
            );
            assert_eq!(page(&app), opened);
        }

        // A page of the row edited stays in that row.
        let _ = update(&mut app, edit_bar);
        let other = ConfigMessage::TabSelected(ConfigTab::Visual(InstanceId(4)));
        let _ = update(&mut app, Message::Config(other));
        let opened = (
            ConfigTab::Visual(InstanceId(4)),
            Some(InstanceId(4)),
            RowMode::Bar,
        );
        assert_eq!(page(&app), opened);
    }

    fn row_ids(app: &UiApp) -> Vec<u32> {
        let settings = app.settings_handle.borrow();
        let row = settings.data.current_row();
        row.instances.iter().map(|i| i.id.0).collect()
    }

    fn four_blocks() -> serde_json::Value {
        window_row(serde_json::json!([
            {"id": 1, "kind": "spectrum"},
            {"id": 2, "kind": "waveform"},
            {"id": 3, "kind": "oscilloscope"},
            {"id": 4, "kind": "spectrogram"},
        ]))
    }

    #[test]
    fn a_drop_writes_the_row_once() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let ids = app.visuals_page.pane_ids();
        assert_eq!(ids.len(), 4);
        let before = app.settings_handle.writes();
        // The first block's grip, dragged past its three neighbours to the end.
        let path = [60.0, 140.0, 220.0, 300.0, 390.0];
        let messages = VisualsPage::drag_in_row(&ids, &[100.0; 4], 0, &path);
        for message in messages {
            let _ = update(&mut app, Message::Visuals(message));
        }
        assert_eq!(app.settings_handle.writes() - before, 1);
        assert_eq!(row_ids(&app), [2, 3, 4, 1]);
        let order = app.visual_manager.borrow().order();
        assert_eq!(order, [2, 3, 4, 1].map(InstanceId));
    }

    #[test]
    fn a_drop_counts_only_the_docked_blocks() {
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "waveform"},
            {"id": 2, "kind": "spectrum", "popout": {}},
            {"id": 3, "kind": "spectrogram"},
        ])));
        assert_eq!(app.visuals_page.pane_ids(), [InstanceId(1), InstanceId(3)]);
        // Waveform to the end of the docked row: after the spectrogram.
        let dropped = VisualsMessage::PaneDropped(InstanceId(1), 1);
        let _ = update(&mut app, Message::Visuals(dropped));
        assert_eq!(row_ids(&app), [2, 3, 1]);
        assert_eq!(app.visuals_page.pane_ids(), [InstanceId(3), InstanceId(1)]);
    }

    fn escape(status: event::Status) -> Option<Message> {
        let key = Key::Named(keyboard::key::Named::Escape);
        let event = Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Escape),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
            text: None,
            repeat: false,
        });
        app_event(event, status, window::Id::unique())
    }

    #[test]
    fn an_escape_the_grid_took_stays_in_layout_mode() {
        // The grid captures Escape while it cancels a drag or a resize.
        assert!(escape(event::Status::Captured).is_none());
        let Some(Message::Shortcut(_, _, action)) = escape(event::Status::Ignored) else {
            panic!("Escape is a shortcut");
        };
        assert!(matches!(*action, Message::EscapePressed(_)));
    }

    #[test]
    fn duplicate_from_the_strip_opens_the_copy_settings() {
        let (_dir, mut app) = app(&four_blocks());
        let duplicate = VisualsMessage::DuplicateRequested(InstanceId(2));
        let _ = update(&mut app, Message::Visuals(duplicate));
        let ids = row_ids(&app);
        assert_eq!(ids.len(), 5);
        let copy = InstanceId(ids[2]);
        assert!(![1, 2, 3, 4].contains(&copy.0));
        {
            let settings = app.settings_handle.borrow();
            let row = settings.data.current_row();
            assert_eq!(row.instance(copy).unwrap().kind, VisualKind::Waveform);
        }
        assert!(app.visual_manager.borrow().order().contains(&copy));
        assert_eq!(app.config_page.tab(), ConfigTab::Visual(copy));
        let panel = app.settings_window.as_ref().map(|(_, panel)| panel.id());
        assert_eq!(panel, Some(copy));
    }

    #[test]
    fn settings_from_the_strip_opens_the_instance_page() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let second = InstanceId(2);
        let open = VisualsMessage::OpenSettings(second);
        let _ = update(&mut app, Message::Visuals(open));
        // Straight to the page, on every platform: no menu in between.
        #[cfg(windows)]
        assert!(app.menu.is_none());
        assert_eq!(app.config_page.tab(), ConfigTab::Visual(second));
        let panel = app.settings_window.as_ref().map(|(_, panel)| panel.id());
        assert_eq!(panel, Some(second));
        assert_eq!(row_ids(&app), [1, 2, 3, 4]);
    }

    #[test]
    fn remove_from_the_strip_remembers_the_settings() {
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "spectrum"},
            {"id": 2, "kind": "waveform"},
            {"id": 3, "kind": "oscilloscope", "config": {"stacked": true}},
            {"id": 4, "kind": "spectrogram"},
        ])));
        let removed_config = {
            let settings = app.settings_handle.borrow();
            settings
                .data
                .current_row()
                .instance(InstanceId(3))
                .unwrap()
                .config
        };
        assert_ne!(
            removed_config,
            VisualConfig::default_for(VisualKind::Oscilloscope)
        );
        let remove = VisualsMessage::RemoveRequested(InstanceId(3));
        let _ = update(&mut app, Message::Visuals(remove));
        assert_eq!(row_ids(&app), [1, 2, 4]);
        assert!(!app.visual_manager.borrow().order().contains(&InstanceId(3)));
        {
            let settings = app.settings_handle.borrow();
            let remembered = settings
                .data
                .visuals
                .last_settings
                .get(&VisualKind::Oscilloscope);
            assert_eq!(remembered, Some(&removed_config));
        }
        assert!(app.refusal_toast().is_none());

        // A later one of that kind starts from them.
        let add = VisualsMessage::AddRequested(VisualKind::Oscilloscope, None);
        let _ = update(&mut app, Message::Visuals(add));
        let ids = row_ids(&app);
        let settings = app.settings_handle.borrow();
        let added = settings.data.current_row().instance(InstanceId(ids[3]));
        assert_eq!(
            added.map(|i| (i.kind, i.config)),
            Some((VisualKind::Oscilloscope, removed_config))
        );
    }

    #[cfg(windows)]
    fn open_menu(app: &mut UiApp, id: u32) {
        let _ = update(
            app,
            Message::Visuals(VisualsMessage::SettingsRequested(InstanceId(id))),
        );
    }

    #[cfg(windows)]
    fn pick(app: &mut UiApp, id: u32, choice: crate::ui::app::context_menu::MenuChoice) {
        let _ = update(app, Message::MenuPicked(InstanceId(id), Some(choice)));
    }

    #[cfg(windows)]
    #[test]
    fn duplicate_from_the_menu_opens_the_copy_settings() {
        use crate::ui::app::context_menu::MenuChoice;
        let (_dir, mut app) = app(&four_blocks());
        let before = app.settings_handle.writes();
        open_menu(&mut app, 2);
        pick(&mut app, 2, MenuChoice::Duplicate);
        assert!(app.menu.is_none(), "the menu closes");
        let ids = row_ids(&app);
        assert_eq!(ids.len(), 5);
        let copy = InstanceId(ids[2]);
        assert_eq!(app.settings_handle.writes() - before, 1);
        assert!(app.visual_manager.borrow().order().contains(&copy));
        assert_eq!(app.config_page.tab(), ConfigTab::Visual(copy));
        let panel = app.settings_window.as_ref().map(|(_, panel)| panel.id());
        assert_eq!(panel, Some(copy));

        // Remove too, in and out of layout mode.
        let _ = update(&mut app, Message::ToggleLayoutMode);
        open_menu(&mut app, 3);
        pick(&mut app, 3, MenuChoice::Remove);
        assert_eq!(row_ids(&app), [1, 2, copy.0, 4]);
        assert!(app.layout_mode);
    }

    #[cfg(windows)]
    #[test]
    fn add_from_the_menu_goes_right_of_its_instance() {
        use crate::ui::app::context_menu::MenuChoice;
        let (_dir, mut app) = app(&four_blocks());
        open_menu(&mut app, 2);
        let height = |app: &UiApp| {
            let (_, state) = app.menu.as_ref().expect("the menu is open");
            crate::ui::app::context_menu::size(state).height
        };
        let closed = height(&app);
        // "Add a visual" unfolds the kinds in the menu itself, which stays open.
        pick(&mut app, 2, MenuChoice::AddList);
        assert!(height(&app) > closed);
        let before = app.settings_handle.writes();
        pick(&mut app, 2, MenuChoice::AddVisual(VisualKind::Loudness));
        assert!(app.menu.is_none());
        assert_eq!(app.settings_handle.writes() - before, 1);
        let ids = row_ids(&app);
        assert_eq!(ids.len(), 5);
        assert_eq!([ids[0], ids[1], ids[3], ids[4]], [1, 2, 3, 4]);
        let added = InstanceId(ids[2]);
        {
            let settings = app.settings_handle.borrow();
            let row = settings.data.current_row();
            assert_eq!(row.instance(added).unwrap().kind, VisualKind::Loudness);
        }
        assert!(app.visual_manager.borrow().order().contains(&added));
        // Only a copy opens its page.
        assert!(app.config_window.is_none());
    }

    fn many(count: u32, shown: u32) -> serde_json::Value {
        let kinds = ["spectrum", "waveform", "oscilloscope", "spectrogram"];
        let instances: Vec<_> = (1..=count)
            .map(|id| {
                let kind = kinds[id as usize % 4];
                serde_json::json!({"id": id, "kind": kind, "enabled": id <= shown})
            })
            .collect();
        window_row(instances.into())
    }

    #[test]
    fn refusals_show_a_toast_and_change_nothing() {
        // Eight shown: no copy and no new one.
        let (_dir, mut app) = app(&many(8, 8));
        let before = app.settings_handle.writes();
        let add = VisualsMessage::AddRequested(VisualKind::Loudness, Some(1));
        let _ = update(&mut app, Message::Visuals(add));
        assert_eq!(app.refusal_toast(), Some("at most 8 visuals at once"));
        #[cfg(windows)]
        {
            use crate::ui::app::context_menu::MenuChoice;
            app.refusal_toast = None;
            open_menu(&mut app, 1);
            pick(&mut app, 1, MenuChoice::Duplicate);
            assert_eq!(app.refusal_toast(), Some("at most 8 visuals at once"));
            assert!(app.config_window.is_none());
        }
        assert_eq!(row_ids(&app), (1..=8).collect::<Vec<_>>());
        assert_eq!(app.settings_handle.writes(), before);

        // Sixteen in the row, eight of them hidden: the row is full.
        let (_dir2, mut app) = self::app(&many(16, 7));
        let before = app.settings_handle.writes();
        let add = VisualsMessage::AddRequested(VisualKind::Loudness, None);
        let _ = update(&mut app, Message::Visuals(add));
        assert_eq!(app.refusal_toast(), Some("this row is full (16)"));
        assert_eq!(row_ids(&app), (1..=16).collect::<Vec<_>>());
        assert_eq!(app.settings_handle.writes(), before);

        // The only one left stays.
        let (_dir3, mut app) = self::app(&window_row(serde_json::json!([
            {"id": 1, "kind": "stereometer"},
        ])));
        #[cfg(windows)]
        {
            use crate::ui::app::context_menu::MenuChoice;
            open_menu(&mut app, 1);
            pick(&mut app, 1, MenuChoice::Remove);
        }
        #[cfg(not(windows))]
        let _ = update(
            &mut app,
            Message::Visuals(VisualsMessage::RemoveRequested(InstanceId(1))),
        );
        assert_eq!(row_ids(&app), [1]);
        assert_eq!(app.refusal_toast(), Some("keep at least one visual"));
    }

    #[test]
    fn dropping_a_kind_chip_adds_it_where_dropped() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let _ = update(&mut app, Message::Visuals(VisualsMessage::ToggleAddList));
        let kind = VisualKind::Stereometer;
        let _ = update(
            &mut app,
            Message::Visuals(VisualsMessage::KindPressed(kind)),
        );
        assert_eq!(app.adding, Some(kind));
        let ids = app.visuals_page.pane_ids();
        // Carried over the row, then let go over the first block's right half.
        let path = [(390.0, 50.0), (260.0, 50.0), (160.0, 50.0), (75.0, 50.0)];
        let messages = VisualsPage::carry_kind_in_row(&ids, &[100.0; 4], kind, &path);
        assert!(
            messages.iter().any(|m| matches!(
                m,
                VisualsMessage::AddRequested(VisualKind::Stereometer, Some(1))
            )),
            "{messages:?}"
        );
        let before = app.settings_handle.writes();
        for message in messages {
            let _ = update(&mut app, Message::Visuals(message));
        }
        assert_eq!(app.settings_handle.writes() - before, 1);
        let ids = row_ids(&app);
        assert_eq!([ids[0], ids[2], ids[3], ids[4]], [1, 2, 3, 4]);
        let added = InstanceId(ids[1]);
        {
            let settings = app.settings_handle.borrow();
            let row = settings.data.current_row();
            assert_eq!(row.instance(added).unwrap().kind, kind);
        }
        assert_eq!(app.visuals_page.pane_ids()[1], added);
        assert_eq!(app.adding, None);
        assert!(app.config_window.is_none());
        assert!(app.layout_mode);
    }

    #[test]
    fn a_cancelled_kind_drag_adds_nothing() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let _ = update(&mut app, Message::Visuals(VisualsMessage::ToggleAddList));
        let before = app.settings_handle.writes();
        let kind = VisualKind::Waveform;
        let ids = app.visuals_page.pane_ids();

        // Let go below the row.
        let _ = update(
            &mut app,
            Message::Visuals(VisualsMessage::KindPressed(kind)),
        );
        let path = [(150.0, 50.0), (150.0, 140.0)];
        for message in VisualsPage::carry_kind_in_row(&ids, &[100.0; 4], kind, &path) {
            let _ = update(&mut app, Message::Visuals(message));
        }
        assert_eq!(app.adding, None);

        // Escape: the drag ends, layout mode stays.
        let _ = update(
            &mut app,
            Message::Visuals(VisualsMessage::KindPressed(kind)),
        );
        let main = app.main_window.id().expect("a main window");
        let _ = update(&mut app, Message::EscapePressed(main));
        assert_eq!(app.adding, None);
        assert!(app.layout_mode);
        // A release over the chip after that is no click.
        let _ = update(
            &mut app,
            Message::Visuals(VisualsMessage::KindReleased(kind)),
        );

        assert_eq!(row_ids(&app), [1, 2, 3, 4]);
        assert_eq!(app.settings_handle.writes(), before);
        assert!(app.refusal_toast().is_none());
    }

    #[test]
    fn a_click_on_a_kind_adds_it_at_the_end() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let toggle = || Message::Visuals(VisualsMessage::ToggleAddList);
        let _ = update(&mut app, toggle());
        assert!(app.add_list_open);
        let _ = update(&mut app, toggle());
        assert!(!app.add_list_open);
        let _ = update(&mut app, toggle());
        let kind = VisualKind::Spectrogram;
        let before = app.settings_handle.writes();
        // Pressed and released on the chip; the row below, under the chip, lets it go.
        for message in [
            VisualsMessage::KindPressed(kind),
            VisualsMessage::KindReleased(kind),
            VisualsMessage::KindDragCancelled,
        ] {
            let _ = update(&mut app, Message::Visuals(message));
        }
        assert_eq!(app.settings_handle.writes() - before, 1);
        let ids = row_ids(&app);
        assert_eq!(ids[..4], [1, 2, 3, 4]);
        let settings = app.settings_handle.borrow();
        let last = settings.data.current_row().instance(InstanceId(ids[4]));
        assert_eq!(last.map(|i| i.kind), Some(kind));
        assert!(!app.add_list_open, "the list closes");
        assert_eq!(app.adding, None);
    }

    #[test]
    fn the_kind_list_hides_the_layout_hint_it_would_cover() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let now = Instant::now();
        let hint = |app: &UiApp| app.toasts(now)[0].is_some();
        assert!(app.layout_hint_shown(now) && hint(&app));
        let _ = update(&mut app, Message::Visuals(VisualsMessage::ToggleAddList));
        assert!(
            !app.layout_hint_shown(now),
            "hidden while the kinds are listed"
        );
        assert!(!hint(&app));
        let kind = VisualKind::Waveform;
        let _ = update(
            &mut app,
            Message::Visuals(VisualsMessage::KindPressed(kind)),
        );
        let _ = update(&mut app, Message::Visuals(VisualsMessage::ToggleAddList));
        assert!(!app.add_list_open);
        assert!(!app.layout_hint_shown(now), "and while a kind is carried");
        // Other toasts still show.
        app.refusal_toast = Some(("refused".to_owned(), now + Duration::from_secs(5)));
        app.rendering_paused = true;
        let shown: Vec<_> = app.toasts(now).into_iter().flatten().collect();
        assert_eq!(shown, ["paused (p to resume)", "refused"]);
        let _ = update(
            &mut app,
            Message::Visuals(VisualsMessage::KindDragCancelled),
        );
        assert!(app.layout_hint_shown(now), "back once the kind is let go");
    }

    #[test]
    fn leaving_layout_mode_closes_the_kind_list() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let _ = update(&mut app, Message::Visuals(VisualsMessage::ToggleAddList));
        let kind = VisualKind::Loudness;
        let _ = update(
            &mut app,
            Message::Visuals(VisualsMessage::KindPressed(kind)),
        );
        let _ = update(&mut app, Message::ToggleLayoutMode);
        assert!(!app.add_list_open);
        assert_eq!(app.adding, None);
    }

    #[test]
    fn repeated_kinds_are_numbered_in_menus_and_popout_titles() {
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "spectrum"},
            {"id": 2, "kind": "spectrum", "popout": {}},
            {"id": 3, "kind": "stereometer", "popout": {}},
        ])));
        let titles = |app: &UiApp| {
            let mut titles: Vec<_> = (app.popout_windows.keys())
                .map(|&window| app.title(window))
                .collect();
            titles.sort();
            titles
        };
        let spectrum = VisualKind::Spectrum.label();
        assert_eq!(
            titles(&app),
            [
                format!("{spectrum} 2 - Sightline Meters"),
                "Stereometer - Sightline Meters".to_owned(),
            ]
        );
        #[cfg(windows)]
        {
            open_menu(&mut app, 2);
            let (_, state) = app.menu.as_ref().expect("the menu is open");
            assert_eq!(state.name, format!("{spectrum} 2"));
        }
        // The first spectrum goes: the copy's window takes the plain name.
        let remove = VisualsMessage::RemoveRequested(InstanceId(1));
        let _ = update(&mut app, Message::Visuals(remove));
        assert_eq!(
            titles(&app),
            [
                format!("{spectrum} - Sightline Meters"),
                "Stereometer - Sightline Meters".to_owned(),
            ]
        );
    }

    #[test]
    fn strip_refusals_show_a_toast_and_change_nothing() {
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "stereometer"},
        ])));
        let before = app.settings_handle.writes();
        let remove = VisualsMessage::RemoveRequested(InstanceId(1));
        let _ = update(&mut app, Message::Visuals(remove));
        assert_eq!(row_ids(&app), [1]);
        assert_eq!(app.refusal_toast(), Some("keep at least one visual"));
        assert_eq!(app.settings_handle.writes(), before);

        let kinds = ["spectrum", "waveform", "oscilloscope", "spectrogram"];
        let eight: Vec<_> = (1..=8)
            .map(|id| serde_json::json!({"id": id, "kind": kinds[id % 4]}))
            .collect();
        let (_dir2, mut app) = self::app(&window_row(eight.into()));
        let duplicate = VisualsMessage::DuplicateRequested(InstanceId(1));
        let _ = update(&mut app, Message::Visuals(duplicate));
        assert_eq!(row_ids(&app), (1..=8).collect::<Vec<_>>());
        assert_eq!(app.refusal_toast(), Some("at most 8 visuals at once"));

        // An instance that is gone shows nothing.
        let (_dir3, mut app) = self::app(&four_blocks());
        let before = app.settings_handle.writes();
        let remove = VisualsMessage::RemoveRequested(InstanceId(99));
        let _ = update(&mut app, Message::Visuals(remove));
        assert_eq!(row_ids(&app), [1, 2, 3, 4]);
        assert!(app.refusal_toast().is_none());
        assert_eq!(app.settings_handle.writes(), before);
    }

    fn ctrl_z(status: event::Status) -> Option<Message> {
        let key = Key::Character("z".into());
        let event = Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyZ),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::CTRL,
            text: None,
            repeat: false,
        });
        app_event(event, status, window::Id::unique())
    }

    fn drop_first_last(app: &mut UiApp) {
        let drop = VisualsMessage::PaneDropped(InstanceId(1), 3);
        let _ = update(app, Message::Visuals(drop));
    }

    #[test]
    fn ctrl_z_undoes_the_last_layout_change() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        drop_first_last(&mut app);
        assert_eq!(row_ids(&app), [2, 3, 4, 1]);
        let before = app.settings_handle.writes();
        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(row_ids(&app), [1, 2, 3, 4]);
        assert_eq!(app.settings_handle.writes() - before, 1);
        let order = app.visual_manager.borrow().order();
        assert_eq!(order, [1, 2, 3, 4].map(InstanceId));
        assert!(app.layout_history.is_empty(), "an undo is no new entry");

        // Nothing left: nothing happens, and no toast.
        let before = app.settings_handle.writes();
        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(app.settings_handle.writes(), before);
        assert!(app.refusal_toast().is_none());

        // The shortcut reaches it, unless a text field has the key.
        let Some(Message::Shortcut(_, _, action)) = ctrl_z(event::Status::Ignored) else {
            panic!("Ctrl+Z is a shortcut");
        };
        assert!(matches!(*action, Message::UndoLayout));
        assert!(ctrl_z(event::Status::Captured).is_none());
    }

    #[test]
    fn ctrl_z_does_nothing_outside_layout_mode() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        drop_first_last(&mut app);
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let mut older = app.settings_handle.borrow().data.current_row().clone();
        older.instances.reverse();
        app.layout_history.push((RowMode::Window, older));
        let before = app.settings_handle.writes();
        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(row_ids(&app), [2, 3, 4, 1]);
        assert_eq!(app.settings_handle.writes(), before);
    }

    #[test]
    fn the_history_clears_when_leaving_layout_mode_or_reloading() {
        let (dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        drop_first_last(&mut app);
        assert_eq!(app.layout_history.len(), 1);
        // The app's own write read back is no outside change.
        app.settings_handle.flush();
        let _ = update(&mut app, Message::SettingsFilesChanged);
        assert_eq!(app.layout_history.len(), 1);

        let _ = update(&mut app, Message::ToggleLayoutMode);
        assert!(app.layout_history.is_empty());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let before = app.settings_handle.writes();
        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(app.settings_handle.writes(), before);

        // An outside edit of the file clears it too.
        let drop = VisualsMessage::PaneDropped(InstanceId(2), 3);
        let _ = update(&mut app, Message::Visuals(drop));
        assert_eq!(app.layout_history.len(), 1);
        app.settings_handle.flush();
        let path = dir.path().join("settings.json");
        let mut value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        value["visuals"]["window"]["instances"]
            .as_array_mut()
            .unwrap()
            .reverse();
        std::fs::write(&path, value.to_string()).unwrap();
        let before = row_ids(&app);
        let _ = update(&mut app, Message::SettingsFilesChanged);
        assert_ne!(row_ids(&app), before);
        assert!(app.layout_history.is_empty());
    }

    #[test]
    fn a_refused_edit_or_a_no_op_records_nothing() {
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "stereometer"},
            {"id": 2, "kind": "spectrum"},
        ])));
        let _ = update(&mut app, Message::ToggleLayoutMode);
        // One of the two can go, the last one left is refused.
        let remove = |id| Message::Visuals(VisualsMessage::RemoveRequested(InstanceId(id)));
        let _ = update(&mut app, remove(1));
        assert_eq!(app.layout_history.len(), 1);
        let _ = update(&mut app, remove(2));
        assert_eq!(app.refusal_toast(), Some("keep at least one visual"));
        assert_eq!(app.layout_history.len(), 1);
        // A vanished instance and a drop that moves nothing change nothing either.
        let _ = update(&mut app, remove(99));
        let drop = VisualsMessage::PaneDropped(InstanceId(2), 0);
        let _ = update(&mut app, Message::Visuals(drop));
        assert_eq!(app.layout_history.len(), 1);

        // Outside layout mode nothing is recorded at all.
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let add = VisualsMessage::AddRequested(VisualKind::Loudness, None);
        let _ = update(&mut app, Message::Visuals(add));
        assert_eq!(row_ids(&app).len(), 2);
        assert!(app.layout_history.is_empty());
    }

    #[test]
    fn ctrl_z_skips_the_other_modes_entries() {
        let (_dir, mut app) = app(&serde_json::json!({
            "bar": {"enabled": false},
            "visuals": {
                "window": {"instances": [
                    {"id": 1, "kind": "spectrum"},
                    {"id": 2, "kind": "waveform"},
                    {"id": 3, "kind": "oscilloscope"},
                ]},
                "bar": {"instances": [
                    {"id": 4, "kind": "spectrogram"},
                    {"id": 5, "kind": "loudness"},
                ]},
            },
        }));
        let toggle = |app: &mut UiApp, on| {
            let _ = update(app, Message::Config(ConfigMessage::BarModeToggled(on)));
        };
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let drop = |app: &mut UiApp, id, to| {
            let drop = VisualsMessage::PaneDropped(InstanceId(id), to);
            let _ = update(app, Message::Visuals(drop));
        };
        drop(&mut app, 1, 2);
        assert_eq!(row_ids(&app), [2, 3, 1]);
        toggle(&mut app, true);
        drop(&mut app, 4, 1);
        assert_eq!(row_ids(&app), [5, 4]);
        // The newest entry is the bar's; the window's waits underneath it.
        toggle(&mut app, false);
        let bar_row = |app: &UiApp| {
            let settings = app.settings_handle.borrow();
            settings.data.visuals.row(RowMode::Bar).clone()
        };
        let bar = bar_row(&app);
        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(row_ids(&app), [1, 2, 3]);
        assert_eq!(bar_row(&app), bar);
        let modes: Vec<_> = app.layout_history.iter().map(|(mode, _)| *mode).collect();
        assert_eq!(modes, [RowMode::Bar]);

        // And the bar's, in its turn.
        toggle(&mut app, true);
        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(row_ids(&app), [4, 5]);
        assert!(app.layout_history.is_empty());
    }

    #[test]
    fn undoing_a_removal_docks_the_instance_and_undoing_a_copy_closes_its_popout() {
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "waveform"},
            {"id": 2, "kind": "spectrum", "popout": {}},
        ])));
        let popouts = |app: &UiApp| {
            let mut ids: Vec<_> = app.popout_windows.values().map(|&(id, _)| id.0).collect();
            ids.sort();
            ids
        };
        assert_eq!(popouts(&app), [2]);
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let remove = VisualsMessage::RemoveRequested(InstanceId(2));
        let _ = update(&mut app, Message::Visuals(remove));
        assert_eq!(row_ids(&app), [1]);
        assert!(popouts(&app).is_empty());
        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(row_ids(&app), [1, 2]);
        {
            let settings = app.settings_handle.borrow();
            let back = settings.data.current_row().instance(InstanceId(2)).unwrap();
            assert!(!back.popout.popped_out, "it comes back docked");
        }
        assert!(popouts(&app).is_empty());
        assert_eq!(app.visuals_page.pane_ids(), [InstanceId(1), InstanceId(2)]);

        // A copy that was popped out: its window closes with the undo.
        let duplicate = VisualsMessage::DuplicateRequested(InstanceId(2));
        let _ = update(&mut app, Message::Visuals(duplicate));
        let copy = *row_ids(&app)
            .iter()
            .find(|id| ![1, 2].contains(id))
            .unwrap();
        app.settings_handle.edit(|s| {
            let row = s.current_row_mut();
            row.instance_mut(InstanceId(copy))
                .unwrap()
                .popout
                .popped_out = true;
        });
        let _ = update(&mut app, Message::Refresh);
        assert_eq!(popouts(&app), [copy]);
        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(row_ids(&app), [1, 2]);
        assert!(popouts(&app).is_empty());
    }

    #[test]
    fn the_history_keeps_the_last_twenty() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        // Twenty-five alternating drops, each a real change.
        for round in 0..25 {
            let to = if round % 2 == 0 { 3 } else { 0 };
            let drop = VisualsMessage::PaneDropped(InstanceId(1), to);
            let _ = update(&mut app, Message::Visuals(drop));
        }
        assert_eq!(app.layout_history.len(), 20);
        let before = app.settings_handle.writes();
        for _ in 0..30 {
            let _ = update(&mut app, Message::UndoLayout);
        }
        assert_eq!(app.settings_handle.writes() - before, 20);
        assert!(app.layout_history.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn losing_focus_lets_go_of_a_carried_kind_chip() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let _ = update(&mut app, Message::Visuals(VisualsMessage::ToggleAddList));
        let kind = VisualKind::Loudness;
        let _ = update(
            &mut app,
            Message::Visuals(VisualsMessage::KindPressed(kind)),
        );
        assert_eq!(app.adding, Some(kind));
        // Another window's focus loss is not the main window's.
        let _ = update(&mut app, Message::WindowUnfocused(window::Id::unique()));
        assert_eq!(app.adding, Some(kind));
        let main = app.main_window.id().expect("a main window");
        let _ = update(&mut app, Message::WindowUnfocused(main));
        assert_eq!(app.adding, None);
        assert!(!app.add_list_open);
        assert!(app.layout_mode);
        // The release that comes later adds nothing.
        let before = app.settings_handle.writes();
        let _ = update(
            &mut app,
            Message::Visuals(VisualsMessage::KindReleased(kind)),
        );
        assert_eq!(app.settings_handle.writes(), before);
        assert_eq!(row_ids(&app), [1, 2, 3, 4]);
    }

    fn speed_of(app: &UiApp, id: u32) -> f32 {
        let settings = app.settings_handle.borrow();
        match settings
            .data
            .current_row()
            .instance(InstanceId(id))
            .unwrap()
            .config
        {
            VisualConfig::Waveform(config) => config.scroll_speed.get(),
            _ => unreachable!(),
        }
    }

    fn is_stacked(app: &UiApp, id: u32) -> bool {
        let settings = app.settings_handle.borrow();
        match settings
            .data
            .current_row()
            .instance(InstanceId(id))
            .unwrap()
            .config
        {
            VisualConfig::Oscilloscope(config) => config.stacked,
            _ => unreachable!(),
        }
    }

    #[test]
    fn an_undo_keeps_the_settings_tuned_since() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        // Move the waveform to the end, then tune it from its settings page and the
        // oscilloscope straight in the settings.
        let drop = VisualsMessage::PaneDropped(InstanceId(2), 3);
        let _ = update(&mut app, Message::Visuals(drop));
        assert_eq!(row_ids(&app), [1, 3, 4, 2]);
        let _ = update(
            &mut app,
            Message::Visuals(VisualsMessage::OpenSettings(InstanceId(2))),
        );
        let page = app
            .settings_window
            .as_ref()
            .map(|(id, _)| *id)
            .expect("the page is open");
        let tune = crate::ui::settings::waveform::Message::ScrollSpeed(123.0);
        let _ = update(
            &mut app,
            Message::Settings(page, SettingsMessage::Waveform(tune)),
        );
        app.settings_handle.edit(|s| {
            let row = s.current_row_mut();
            let instance = row.instance_mut(InstanceId(3)).unwrap();
            let VisualConfig::Oscilloscope(config) = &mut instance.config else {
                unreachable!()
            };
            config.stacked = true;
        });
        assert_eq!(speed_of(&app, 2), 123.0);

        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(row_ids(&app), [1, 2, 3, 4], "the order is back");
        assert_eq!(speed_of(&app, 2), 123.0);
        assert!(is_stacked(&app, 3));
    }

    #[test]
    fn an_instance_back_from_a_removal_has_its_own_settings() {
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "spectrum"},
            {"id": 2, "kind": "waveform"},
            {"id": 3, "kind": "oscilloscope", "config": {"stacked": true}},
        ])));
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let remove = VisualsMessage::RemoveRequested(InstanceId(3));
        let _ = update(&mut app, Message::Visuals(remove));
        // Another instance is tuned meanwhile; the one that left keeps what it had.
        app.settings_handle.edit(|s| {
            let row = s.current_row_mut();
            let instance = row.instance_mut(InstanceId(2)).unwrap();
            let VisualConfig::Waveform(config) = &mut instance.config else {
                unreachable!()
            };
            assert!(config.scroll_speed.set(77.0));
        });
        let tuned = speed_of(&app, 2);
        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(row_ids(&app), [1, 2, 3]);
        assert!(is_stacked(&app, 3));
        assert_eq!(speed_of(&app, 2), tuned);
    }

    fn switch(id: u32, enabled: bool) -> Message {
        let id = InstanceId(id);
        Message::Config(ConfigMessage::VisualToggled { id, enabled })
    }

    fn is_enabled(app: &UiApp, id: u32) -> bool {
        let settings = app.settings_handle.borrow();
        let row = settings.data.current_row();
        row.instance(InstanceId(id)).unwrap().enabled
    }

    fn popouts(app: &UiApp) -> Vec<u32> {
        let mut ids: Vec<_> = app.popout_windows.values().map(|&(id, _)| id.0).collect();
        ids.sort();
        ids
    }

    #[test]
    fn the_enabled_switch_shows_at_most_eight_and_is_never_undone() {
        // Eight shown, the ninth hidden.
        let (_dir, mut app) = app(&many(9, 8));
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let before = app.settings_handle.writes();
        let _ = update(&mut app, switch(9, true));
        assert_eq!(app.refusal_toast(), Some("at most 8 visuals at once"));
        assert!(!is_enabled(&app, 9));
        assert_eq!(app.settings_handle.writes(), before);

        // Hiding one makes room for it; neither switch is a layout change to undo.
        let _ = update(&mut app, switch(1, false));
        let _ = update(&mut app, switch(9, true));
        assert!(!is_enabled(&app, 1) && is_enabled(&app, 9));
        assert!(app.layout_history.is_empty());
        let _ = update(&mut app, Message::UndoLayout);
        assert!(!is_enabled(&app, 1) && is_enabled(&app, 9));
    }

    #[test]
    fn an_undo_keeps_a_popout_opened_since() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        drop_first_last(&mut app);
        // Ctrl+Space over the oscilloscope pops it out.
        let hovered = VisualsMessage::PaneHovered(Some(InstanceId(3)));
        let _ = update(&mut app, Message::Visuals(hovered));
        let main = app.main_window.id().expect("a main window");
        let _ = update(&mut app, Message::PopOutOrDock(main));
        assert_eq!(popouts(&app), [3]);

        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(row_ids(&app), [1, 2, 3, 4], "the order is back");
        assert_eq!(popouts(&app), [3], "the pop-out stays open");
        let settings = app.settings_handle.borrow();
        let row = settings.data.current_row();
        assert!(row.instance(InstanceId(3)).unwrap().popout.popped_out);
    }

    #[test]
    fn an_undo_keeps_a_visual_hidden_since() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        drop_first_last(&mut app);
        let _ = update(&mut app, switch(2, false));
        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(row_ids(&app), [1, 2, 3, 4]);
        assert!(!is_enabled(&app, 2));
        let docked = [1, 3, 4].map(InstanceId);
        assert_eq!(app.visuals_page.pane_ids(), docked);
    }

    #[test]
    fn a_visual_back_from_a_removal_comes_hidden_when_eight_are_shown() {
        // Eight shown, the ninth hidden.
        let (_dir, mut app) = app(&many(9, 8));
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let remove = VisualsMessage::RemoveRequested(InstanceId(1));
        let _ = update(&mut app, Message::Visuals(remove));
        // The ninth takes its place on screen meanwhile.
        let _ = update(&mut app, switch(9, true));
        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(row_ids(&app), (1..=9).collect::<Vec<_>>());
        assert!(!is_enabled(&app, 1), "it comes back hidden");
        assert!(is_enabled(&app, 9));
        let settings = app.settings_handle.borrow();
        assert_eq!(settings.data.current_row().shown().count(), 8);
    }

    #[test]
    fn ctrl_z_undoes_a_reset_alone() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        drop_first_last(&mut app);
        let before_reset = app.settings_handle.borrow().data.current_row().clone();
        let _ = update(&mut app, Message::Config(ConfigMessage::ResetLayout));
        let kinds = |app: &UiApp| {
            let settings = app.settings_handle.borrow();
            let row = settings.data.current_row();
            row.instances.iter().map(|i| i.kind).collect::<Vec<_>>()
        };
        assert_eq!(kinds(&app), crate::domain::visuals::DEFAULT_ORDER);
        assert_eq!(app.layout_history.len(), 2);

        // The reset goes, and only the reset.
        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(
            app.settings_handle.borrow().data.current_row(),
            &before_reset
        );
        let _ = update(&mut app, Message::UndoLayout);
        assert_eq!(row_ids(&app), [1, 2, 3, 4]);

        // The menu's Reset is recorded too.
        #[cfg(windows)]
        {
            use crate::ui::app::context_menu::MenuChoice;
            open_menu(&mut app, 1);
            pick(&mut app, 1, MenuChoice::ResetLayout);
            assert_eq!(kinds(&app), crate::domain::visuals::DEFAULT_ORDER);
            let _ = update(&mut app, Message::UndoLayout);
            assert_eq!(row_ids(&app), [1, 2, 3, 4]);
        }
    }

    #[test]
    fn a_reset_after_a_removal_brings_the_type_back_with_its_settings() {
        let (_dir, mut app) = app(&window_row(serde_json::json!([
            {"id": 1, "kind": "spectrum"},
            {"id": 2, "kind": "waveform"},
            {"id": 3, "kind": "oscilloscope", "config": {"stacked": true}},
        ])));
        let remove = VisualsMessage::RemoveRequested(InstanceId(3));
        let _ = update(&mut app, Message::Visuals(remove));
        let _ = update(&mut app, Message::Config(ConfigMessage::ResetLayout));
        let back = {
            let settings = app.settings_handle.borrow();
            let row = settings.data.current_row();
            row.first_of(VisualKind::Oscilloscope).unwrap().id
        };
        assert_ne!(back, InstanceId(3));
        assert!(is_stacked(&app, back.0));
    }

    #[test]
    fn escape_closes_the_kind_list_before_leaving_layout_mode() {
        let (_dir, mut app) = app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let _ = update(&mut app, Message::Visuals(VisualsMessage::ToggleAddList));
        let main = app.main_window.id().expect("a main window");
        let _ = update(&mut app, Message::EscapePressed(main));
        assert!(!app.add_list_open, "the first Escape closes the list");
        assert!(app.layout_mode);
        let _ = update(&mut app, Message::EscapePressed(main));
        assert!(!app.layout_mode, "the second leaves layout mode");
    }

    #[test]
    fn a_bar_s_chips_lie_over_its_lower_right_corner_clear_of_the_handle() {
        use crate::persistence::settings::BarAlignment;
        use crate::ui::app::{BAR_RESIZE_HANDLE_THICKNESS, bar_chips_inset};
        let top = bar_chips_inset(BarAlignment::Top);
        let bottom = bar_chips_inset(BarAlignment::Bottom);
        // Along the top, the handle runs along the bar's lower edge: the chips sit above it.
        assert_eq!(top.bottom, bottom.bottom + BAR_RESIZE_HANDLE_THICKNESS);
        assert_eq!((bottom.bottom, bottom.right), (2.0, 8.0));
        assert_eq!(top.right, bottom.right);
    }

    #[cfg(windows)]
    #[test]
    fn a_bar_tells_its_row_the_full_width_and_its_monitor_scale() {
        use crate::ui::app::windowing::MainWindow;
        use crate::ui::widgets::pane_grid::FullRow;
        let (_dir, mut app) = app(&serde_json::json!({"bar": {"enabled": true}}));
        let bar = window::Id::unique();
        app.main_window = MainWindow::Bar(Some(bar));
        assert_eq!(
            app.full_row(),
            None,
            "outside layout mode nothing is arranged"
        );
        let _ = update(&mut app, Message::ToggleLayoutMode);
        assert_eq!(app.full_row(), Some(FullRow { scale: 1.0 }));
        let _ = update(&mut app, Message::WindowRescaled(bar, 1.25));
        // Another window's scale is not the bar's.
        let other = window::Id::unique();
        let _ = update(&mut app, Message::WindowRescaled(other, 2.0));
        assert_eq!(app.full_row(), Some(FullRow { scale: 1.25 }));

        // A window's row is the one it keeps.
        let (_dir2, mut app) = self::app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        assert_eq!(app.full_row(), None);
    }

    #[cfg(windows)]
    #[test]
    fn in_a_bar_the_layout_hint_shows_only_for_a_moment() {
        use crate::ui::app::BAR_RESIZE_HANDLE_THICKNESS;
        let later = TOAST_DISPLAY_DURATION + Duration::from_millis(1);
        let (_dir, mut app) = app(&serde_json::json!({"bar": {"enabled": true}}));
        assert!(app.main_window.is_bar());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let now = Instant::now();
        assert!(app.layout_hint_shown(now));
        assert!(
            !app.layout_hint_shown(now + later),
            "then the blocks are clear"
        );
        assert!(app.layout_mode, "layout mode stays on");
        // Its strips start below the resize handle along the top of a bottom bar.
        assert_eq!(app.strip_top(), BAR_RESIZE_HANDLE_THICKNESS);
        let top =
            ConfigMessage::BarAlignmentChanged(crate::persistence::settings::BarAlignment::Top);
        let _ = update(&mut app, Message::Config(top));
        assert_eq!(app.strip_top(), 0.0);

        // In a window the hint stays, and the strips start at the top.
        let (_dir2, mut app) = self::app(&four_blocks());
        let _ = update(&mut app, Message::ToggleLayoutMode);
        assert!(app.layout_hint_shown(Instant::now() + later * 10));
        assert_eq!(app.strip_top(), 0.0);
    }

    #[cfg(windows)]
    #[test]
    fn a_menu_opened_upwards_unfolds_its_kinds_above_add_a_visual() {
        use crate::ui::app::context_menu::{MenuChoice, entries};
        let (_dir, mut app) = app(&four_blocks());
        open_menu(&mut app, 2);
        let menu = app
            .menu
            .as_ref()
            .map(|(id, _)| *id)
            .expect("the menu is open");
        // Another window's placement is not the menu's.
        let _ = update(&mut app, Message::MenuPlaced(window::Id::unique(), true));
        assert!(!app.menu.as_ref().unwrap().1.flipped);
        let _ = update(&mut app, Message::MenuPlaced(menu, true));
        pick(&mut app, 2, MenuChoice::AddList);
        let (_, state) = app.menu.as_ref().expect("the menu stays open");
        let choices: Vec<_> = entries(state).into_iter().map(|(c, _)| c).collect();
        let add = choices
            .iter()
            .position(|c| *c == MenuChoice::AddList)
            .unwrap();
        let last_kind = *VisualKind::ALL.last().unwrap();
        assert_eq!(choices[add - 1], MenuChoice::AddVisual(last_kind));
    }

    /// How many widget operations, such as a scroll, `task` holds.
    fn widget_operations(task: Task<Message>) -> usize {
        use iced::futures::{StreamExt, executor::block_on};
        let actions: Vec<_> = iced_runtime::task::into_stream(task)
            .map_or_default(|stream| block_on(stream.collect()));
        let is_widget = |action: &&iced_runtime::Action<Message>| {
            matches!(action, iced_runtime::Action::Widget(_))
        };
        actions.iter().filter(is_widget).count()
    }

    #[test]
    fn another_visual_page_opens_at_its_top() {
        let (_dir, mut app) = app(&four_blocks());
        // The settings window opens first, on one visual's page.
        let _ = app.show_tab(ConfigTab::Visual(InstanceId(1)));
        assert!(app.config_window.is_some());
        // A copy's page, however far the page before it was scrolled.
        let _ = update(&mut app, Message::ToggleLayoutMode);
        let duplicate = VisualsMessage::DuplicateRequested(InstanceId(2));
        let task = update(&mut app, Message::Visuals(duplicate));
        let copy = InstanceId(row_ids(&app)[2]);
        assert_eq!(app.config_page.tab(), ConfigTab::Visual(copy));
        assert_eq!(widget_operations(task), 1, "scrolled to its top");
        // Another page, from the sidebar.
        let task = app.show_tab(ConfigTab::Visual(InstanceId(3)));
        assert_eq!(widget_operations(task), 1);
        // The page already shown stays where it is.
        let task = app.show_tab(ConfigTab::Visual(InstanceId(3)));
        assert_eq!(widget_operations(task), 0);
        let task = app.show_tab(ConfigTab::General);
        assert_eq!(widget_operations(task), 0);
    }

    mod layouts {
        use super::*;
        use crate::persistence::layouts::{BarPlacement, Fits, Layout, LayoutName, LayoutSource};
        use crate::persistence::settings::{BarAlignment, BarHeight};
        use crate::ui::app::LayoutConfirm;

        fn kinds(app: &UiApp) -> Vec<VisualKind> {
            let settings = app.settings_handle.borrow();
            let row = settings.data.current_row();
            row.instances.iter().map(|i| i.kind).collect()
        }

        fn current_row(app: &UiApp) -> VisualRow {
            app.settings_handle.borrow().data.current_row().clone()
        }

        /// The file holding the user's layout `name`.
        fn file_of(app: &UiApp, name: &str) -> std::path::PathBuf {
            match app.layouts.find(name).map(|entry| entry.source) {
                Some(LayoutSource::Own(path)) => path,
                other => panic!("no own layout {name:?}: {other:?}"),
            }
        }

        fn two_kinds(name: &str) -> Layout {
            let instances = [(1, VisualKind::Loudness), (2, VisualKind::Stereometer)]
                .map(|(id, kind)| VisualInstance::new(InstanceId(id), kind));
            Layout {
                name: LayoutName::new(name).unwrap(),
                fits: Fits::Both,
                placement: None,
                category: None,
                named: None,
                row: VisualRow {
                    instances: instances.into(),
                },
            }
        }

        fn save(app: &mut UiApp, name: &str) {
            let _ = update(app, Message::SaveLayout(name.to_owned()));
        }

        #[test]
        fn the_store_lives_in_the_settings_folder() {
            let (dir, mut app) = app(&four_blocks());
            save(&mut app, "A");
            let path = file_of(&app, "A");
            assert_eq!(path.parent(), Some(dir.path().join("layouts").as_path()));
        }

        #[test]
        fn applying_a_layout_is_one_write_and_undoable_in_layout_mode() {
            let (_dir, mut app) = app(&four_blocks());
            app.layouts.save(&two_kinds("Two")).unwrap();
            let _ = update(&mut app, Message::ToggleLayoutMode);
            let before_row = current_row(&app);
            let before = app.settings_handle.writes();

            let _ = update(&mut app, Message::ApplyLayout("two".to_owned()));

            assert_eq!(app.settings_handle.writes() - before, 1);
            assert_eq!(kinds(&app), [VisualKind::Loudness, VisualKind::Stereometer]);
            assert_eq!(app.layout_history.len(), 1);
            let _ = update(&mut app, Message::UndoLayout);
            assert_eq!(current_row(&app), before_row);
        }

        #[test]
        fn applying_outside_layout_mode_records_nothing() {
            let (_dir, mut app) = app(&four_blocks());
            app.layouts.save(&two_kinds("Two")).unwrap();
            let _ = update(&mut app, Message::ApplyLayout("Two".to_owned()));
            assert_eq!(kinds(&app), [VisualKind::Loudness, VisualKind::Stereometer]);
            assert!(app.layout_history.is_empty());
        }

        #[test]
        fn a_launch_that_switches_modes_records_the_row_it_replaced() {
            use crate::persistence::layouts::ApplyTarget;
            let (_dir, mut app) = app(&four_blocks());
            let _ = update(&mut app, Message::ToggleLayoutMode);
            let bar_before = app.settings_handle.borrow().data.visuals.bar.clone();
            let mut layout = two_kinds("Bar only");
            layout.fits = Fits::Bar;

            let edit = RowEdit::Apply(Box::new(layout), ApplyTarget::Launch);
            let _ = app.edit_row(RowMode::Window, edit);

            assert_eq!(app.mode_in_use(), RowMode::Bar);
            assert_eq!(kinds(&app), [VisualKind::Loudness, VisualKind::Stereometer]);
            assert_eq!(app.layout_history, [(RowMode::Bar, bar_before.clone())]);
            let _ = update(&mut app, Message::UndoLayout);
            assert_eq!(app.settings_handle.borrow().data.visuals.bar, bar_before);
        }

        #[test]
        fn applying_default_is_reset() {
            let settings = four_blocks();
            let (_dir, mut applied) = app(&settings);
            let (_dir2, mut reset) = app(&settings);
            for app in [&mut applied, &mut reset] {
                drop_first_last(app);
            }

            let _ = update(&mut applied, Message::ApplyLayout("Default".to_owned()));
            let _ = update(&mut reset, Message::Config(ConfigMessage::ResetLayout));

            assert_eq!(current_row(&applied), current_row(&reset));
            assert_eq!(
                applied.settings_handle.borrow().data,
                reset.settings_handle.borrow().data
            );
        }

        #[test]
        fn reset_uses_the_built_in_even_when_shadowed() {
            use crate::domain::visuals::DEFAULT_ORDER;
            let (dir, mut app) = app(&four_blocks());
            // `save` refuses the name, so the file goes straight into the folder.
            let folder = dir.path().join("layouts");
            std::fs::create_dir_all(&folder).unwrap();
            let own = serde_json::to_string_pretty(&two_kinds("Default")).unwrap();
            std::fs::write(folder.join("Default.json"), own).unwrap();
            let kinds = |app: &UiApp| {
                let settings = app.settings_handle.borrow();
                let row = settings.data.current_row();
                row.instances.iter().map(|i| i.kind).collect::<Vec<_>>()
            };

            let _ = update(&mut app, Message::Config(ConfigMessage::ResetLayout));
            assert_eq!(kinds(&app), DEFAULT_ORDER);

            let _ = update(&mut app, Message::ApplyLayout("Default".to_owned()));
            assert_eq!(kinds(&app), [VisualKind::Loudness, VisualKind::Stereometer]);
        }

        #[test]
        fn a_vanished_layout_is_told_and_changes_nothing() {
            let (_dir, mut app) = app(&four_blocks());
            let before = app.settings_handle.writes();
            let _ = update(&mut app, Message::ApplyLayout("Gone".to_owned()));
            assert_eq!(app.settings_handle.writes(), before);
            assert_eq!(row_ids(&app), [1, 2, 3, 4]);
            assert_eq!(
                app.refusal_toast(),
                Some(r#"layout "Gone" no longer exists"#)
            );
        }

        #[test]
        fn an_absent_monitor_is_told_and_the_bar_stays_on_its_own() {
            let monitor = "Sightline test monitor, never connected";
            let (_dir, mut app) = app(&serde_json::json!({"bar": {"enabled": true}}));
            let mut layout = two_kinds("Away");
            layout.placement = Some(BarPlacement {
                height: BarHeight::must(80),
                alignment: BarAlignment::Top,
                monitor: Some(monitor.to_owned()),
            });
            app.layouts.save(&layout).unwrap();

            let _ = update(&mut app, Message::ApplyLayout("Away".to_owned()));

            assert_eq!(
                app.refusal_toast(),
                Some("saved monitor not connected; using the default monitor")
            );
            let bar = app.settings_handle.borrow().data.bar.clone();
            assert_eq!((bar.height.get(), bar.alignment), (80, BarAlignment::Top));
            assert_eq!(bar.monitor, None);

            // A monitor chosen in the settings is named.
            let _ = app.reset_layout();
            app.settings_handle
                .edit(|s| s.bar.monitor = Some("Desk".to_owned()));
            let _ = update(&mut app, Message::ApplyLayout("Away".to_owned()));
            assert_eq!(
                app.refusal_toast(),
                Some("saved monitor not connected; using Desk")
            );
        }

        #[test]
        fn saving_takes_the_mode_in_use_with_its_placement() {
            // 80, not the default 100, so a copied height shows.
            let (_dir, mut app) = app(&serde_json::json!({
                "bar": {"enabled": true, "height": 80, "alignment": "top", "monitor": "X"},
            }));
            assert_eq!(app.mode_in_use(), RowMode::Bar);

            save(&mut app, "Reel EDM");

            let layout = app.layouts.find("Reel EDM").unwrap().layout;
            assert_eq!(layout.name.as_str(), "Reel EDM");
            assert_eq!(layout.fits, Fits::Bar);
            assert_eq!(
                layout.placement,
                Some(BarPlacement {
                    height: BarHeight::must(80),
                    alignment: BarAlignment::Top,
                    monitor: Some("X".to_owned()),
                })
            );
            assert_eq!(layout.row, app.settings_handle.borrow().data.visuals.bar);
            assert_eq!(app.refusal_toast(), Some(r#"saved layout "Reel EDM""#));

            // From the window: the window row, and no placement.
            let (_dir2, mut app) = self::app(&four_blocks());
            save(&mut app, "Desk");
            let layout = app.layouts.find("Desk").unwrap().layout;
            assert_eq!(layout.fits, Fits::Window);
            assert_eq!(layout.placement, None);
            assert_eq!(layout.row, current_row(&app));
        }

        #[test]
        fn saving_over_an_own_layout_asks_first() {
            let (_dir, mut app) = app(&four_blocks());
            save(&mut app, "A");
            let path = file_of(&app, "A");
            let first = std::fs::read(&path).unwrap();
            drop_first_last(&mut app);

            save(&mut app, " a ");
            assert!(matches!(
                app.layout_confirm,
                Some(LayoutConfirm::Replace(_))
            ));
            assert_eq!(std::fs::read(&path).unwrap(), first, "nothing yet");
            let _ = update(&mut app, Message::ConfirmLayoutReplace);
            assert_eq!(app.layout_confirm, None);
            assert_eq!(app.layouts.find("A").unwrap().layout.row, current_row(&app));
            assert_eq!(file_of(&app, "A"), path, "the same file");
            assert_eq!(app.refusal_toast(), Some(r#"saved layout "a""#));

            // A cancel keeps the file as it is.
            let saved = std::fs::read(&path).unwrap();
            let remove = VisualsMessage::RemoveRequested(InstanceId(2));
            let _ = update(&mut app, Message::Visuals(remove));
            save(&mut app, "A");
            let _ = update(&mut app, Message::CancelLayoutConfirm);
            assert_eq!(app.layout_confirm, None);
            let _ = update(&mut app, Message::ConfirmLayoutReplace);
            assert_eq!(std::fs::read(&path).unwrap(), saved);
        }

        #[test]
        fn a_reserved_name_is_refused_with_a_note() {
            let (dir, mut app) = app(&four_blocks());
            save(&mut app, "default");
            assert!(!dir.path().join("layouts").exists());
            assert_eq!(app.layout_confirm, None);
            assert_eq!(
                app.refusal_toast(),
                Some(r#""default" is a built-in layout; pick another name"#)
            );
        }

        #[test]
        fn an_empty_name_saves_nothing() {
            let (dir, mut app) = app(&four_blocks());
            save(&mut app, "   ");
            assert!(!dir.path().join("layouts").exists());
            assert_eq!(app.layout_confirm, None);
        }

        #[test]
        fn changing_the_row_never_rewrites_a_layout() {
            let (_dir, mut app) = app(&four_blocks());
            save(&mut app, "A");
            let path = file_of(&app, "A");
            let bytes = std::fs::read(&path).unwrap();
            let _ = update(&mut app, Message::ToggleLayoutMode);

            drop_first_last(&mut app);
            let resized =
                VisualsMessage::PaneResized(vec![(InstanceId(1), 150.0), (InstanceId(2), 300.0)]);
            let _ = update(&mut app, Message::Visuals(resized));
            let remove = VisualsMessage::RemoveRequested(InstanceId(3));
            let _ = update(&mut app, Message::Visuals(remove));
            let _ = update(&mut app, Message::UndoLayout);
            let _ = update(&mut app, Message::ApplyLayout("A".to_owned()));
            app.settings_handle.flush();

            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }

        /// The names the Layouts page lists, in the store's order.
        fn listed(app: &UiApp) -> Vec<String> {
            let entries = app.config_page.listed_layouts();
            entries.iter().map(|e| e.layout.name.to_string()).collect()
        }

        #[test]
        fn the_page_lists_the_layouts_again_after_a_save_or_a_delete() {
            let (_dir, mut app) = app(&four_blocks());
            app.layouts.save(&two_kinds("Two")).unwrap();
            assert!(listed(&app).is_empty(), "read only when the page opens");
            let _ = app.show_tab(ConfigTab::Layouts);
            assert_eq!(app.config_page.tab(), ConfigTab::Layouts);
            let built_ins = listed(&app).len() - 1;
            assert_eq!(listed(&app)[..2], ["Default", "Default mirrored"]);
            assert_eq!(listed(&app)[built_ins..], ["Two"]);

            let typed = ConfigMessage::LayoutNameInput("A".to_owned());
            let _ = update(&mut app, Message::Config(typed));
            let _ = update(
                &mut app,
                Message::Config(ConfigMessage::SaveLayout("A".into())),
            );
            assert_eq!(listed(&app)[built_ins..], ["A", "Two"]);
            assert_eq!(
                app.config_page.layout_name(),
                "",
                "the field empties once saved"
            );

            // A replace waits for its yes, and the name stays typed until then.
            let typed = ConfigMessage::LayoutNameInput("a".to_owned());
            let _ = update(&mut app, Message::Config(typed));
            let _ = update(
                &mut app,
                Message::Config(ConfigMessage::SaveLayout("a".into())),
            );
            assert!(matches!(
                app.layout_confirm,
                Some(LayoutConfirm::Replace(_))
            ));
            assert_eq!(app.config_page.layout_name(), "a");
            let _ = update(
                &mut app,
                Message::Config(ConfigMessage::ConfirmLayoutReplace),
            );
            assert_eq!(app.layout_confirm, None);
            assert_eq!(app.config_page.layout_name(), "");

            let delete = ConfigMessage::DeleteLayout("Two".to_owned());
            let _ = update(&mut app, Message::Config(delete));
            let _ = update(
                &mut app,
                Message::Config(ConfigMessage::CancelLayoutConfirm),
            );
            assert_eq!(app.layout_confirm, None);
            let delete = ConfigMessage::DeleteLayout("Two".to_owned());
            let _ = update(&mut app, Message::Config(delete));
            let _ = update(
                &mut app,
                Message::Config(ConfigMessage::ConfirmLayoutDelete),
            );
            // The replace kept the name as typed then.
            assert_eq!(listed(&app)[built_ins..], ["a"]);

            // Apply, from the page.
            let apply = ConfigMessage::ApplyLayout("Default".to_owned());
            drop_first_last(&mut app);
            let _ = update(&mut app, Message::Config(apply));
            assert_eq!(row_ids(&app).len(), VisualKind::ALL.len());
        }

        #[cfg(windows)]
        #[test]
        fn the_menu_entry_opens_the_layouts_page() {
            use crate::ui::app::context_menu::MenuChoice;
            let (_dir, mut app) = app(&four_blocks());
            let _ = app.on_menu_choice(InstanceId(1), MenuChoice::SaveLayout);
            assert!(app.config_window.is_some());
            assert_eq!(app.config_page.tab(), ConfigTab::Layouts);
            assert_eq!(listed(&app).first().map(String::as_str), Some("Default"));

            // A rename left open does not turn the menu's Save into a rename.
            app.config_page.start_rename("Old");
            let _ = app.on_menu_choice(InstanceId(1), MenuChoice::SaveLayout);
            assert_eq!(app.config_page.renaming(), None);
            assert_eq!(app.config_page.layout_name(), "");

            // With the settings already open: the page, and its name field focused.
            let _ = app.show_tab(ConfigTab::General);
            let task = app.on_menu_choice(InstanceId(1), MenuChoice::SaveLayout);
            assert_eq!(app.config_page.tab(), ConfigTab::Layouts);
            assert_eq!(widget_operations(task), 1, "the name field takes the focus");
        }

        #[test]
        fn delete_asks_then_removes() {
            let (_dir, mut app) = app(&four_blocks());
            save(&mut app, "A");
            let path = file_of(&app, "A");

            let _ = update(&mut app, Message::DeleteLayout("a".to_owned()));
            assert!(matches!(app.layout_confirm, Some(LayoutConfirm::Delete(_))));
            assert!(path.exists(), "nothing yet");
            let _ = update(&mut app, Message::CancelLayoutConfirm);
            let _ = update(&mut app, Message::ConfirmLayoutDelete);
            assert!(path.exists(), "cancelled");

            let _ = update(&mut app, Message::DeleteLayout("A".to_owned()));
            // The other confirm is not this one's.
            let _ = update(&mut app, Message::ConfirmLayoutReplace);
            assert!(path.exists());
            let _ = update(&mut app, Message::ConfirmLayoutDelete);
            assert!(!path.exists());
            assert_eq!(app.layouts.find("A"), None);
            assert_eq!(app.layout_confirm, None);
            assert_eq!(app.refusal_toast(), Some(r#"deleted layout "A""#));
        }

        #[test]
        fn rename_from_the_page() {
            let (_dir, mut app) = app(&four_blocks());
            save(&mut app, "A");

            let rename = ConfigMessage::RenameLayout("A".to_owned());
            let _ = update(&mut app, Message::Config(rename));
            assert_eq!(app.config_page.layout_name(), "A");
            assert_eq!(app.config_page.renaming(), Some("A"));

            let typed = ConfigMessage::LayoutNameInput("B".to_owned());
            let _ = update(&mut app, Message::Config(typed));
            let confirm = ConfigMessage::ConfirmRename("B".to_owned());
            let _ = update(&mut app, Message::Config(confirm));

            let found = app.layouts.find("B").unwrap();
            assert!(matches!(found.source, LayoutSource::Own(_)));
            assert_eq!(app.layouts.find("A"), None);
            assert_eq!(app.config_page.layout_name(), "");
            assert_eq!(app.config_page.renaming(), None);
            assert_eq!(app.refusal_toast(), Some(r#"renamed "A" to "B""#));
        }

        #[test]
        fn a_rename_ends_with_the_page_or_the_window() {
            let (_dir, mut app) = app(&four_blocks());
            save(&mut app, "A");
            let rename = || Message::Config(ConfigMessage::RenameLayout("A".to_owned()));

            // Leaving the Layouts tab.
            let _ = app.show_tab(ConfigTab::Layouts);
            let _ = update(&mut app, rename());
            let _ = app.show_tab(ConfigTab::General);
            assert_eq!(app.config_page.renaming(), None);
            assert_eq!(app.config_page.layout_name(), "");

            // Applying or deleting from the page.
            let _ = app.show_tab(ConfigTab::Layouts);
            let _ = update(&mut app, rename());
            let apply = ConfigMessage::ApplyLayout("Default".to_owned());
            let _ = update(&mut app, Message::Config(apply));
            assert_eq!(app.config_page.renaming(), None);
            let _ = update(&mut app, rename());
            let delete = ConfigMessage::DeleteLayout("A".to_owned());
            let _ = update(&mut app, Message::Config(delete));
            assert_eq!(app.config_page.renaming(), None);

            // Closing the window.
            let _ = update(&mut app, rename());
            app.config_page.commit_edits();
            assert_eq!(app.config_page.renaming(), None);
            assert_eq!(app.config_page.layout_name(), "");
        }

        #[test]
        fn starting_a_rename_drops_a_pending_confirm() {
            let (_dir, mut app) = app(&four_blocks());
            save(&mut app, "A");
            let _ = update(&mut app, Message::DeleteLayout("A".to_owned()));
            assert!(app.layout_confirm.is_some());

            let rename = ConfigMessage::RenameLayout("A".to_owned());
            let _ = update(&mut app, Message::Config(rename));

            assert_eq!(app.layout_confirm, None);
            assert_eq!(app.config_page.renaming(), Some("A"));
        }

        #[test]
        fn a_taken_name_keeps_the_rename_open() {
            let (_dir, mut app) = app(&four_blocks());
            save(&mut app, "A");
            save(&mut app, "B");
            let (a, b) = (file_of(&app, "A"), file_of(&app, "B"));
            let (a_bytes, b_bytes) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());

            let rename = ConfigMessage::RenameLayout("A".to_owned());
            let _ = update(&mut app, Message::Config(rename));
            let confirm = ConfigMessage::ConfirmRename("b".to_owned());
            let _ = update(&mut app, Message::Config(confirm));

            assert_eq!(std::fs::read(&a).unwrap(), a_bytes);
            assert_eq!(std::fs::read(&b).unwrap(), b_bytes);
            let note = r#"a layout called "b" already exists"#;
            assert_eq!(app.refusal_toast(), Some(note));
            assert_eq!(app.config_page.renaming(), Some("A"));
        }

        #[test]
        fn the_built_in_layout_cannot_be_deleted() {
            let (_dir, mut app) = app(&four_blocks());
            let _ = update(&mut app, Message::DeleteLayout("Default".to_owned()));
            assert_eq!(app.layout_confirm, None);
            assert_eq!(
                app.refusal_toast(),
                Some(r#""Default" is a built-in layout"#)
            );
        }

        #[test]
        fn the_layout_saved_is_the_one_asked_for() {
            // A replace confirmed later saves the row as it was when Save was pressed.
            let (_dir, mut app) = app(&four_blocks());
            save(&mut app, "A");
            drop_first_last(&mut app);
            let asked = current_row(&app);
            save(&mut app, "A");
            let remove = VisualsMessage::RemoveRequested(InstanceId(2));
            let _ = update(&mut app, Message::Visuals(remove));
            let _ = update(&mut app, Message::ConfirmLayoutReplace);
            assert_eq!(app.layouts.find("A").unwrap().layout.row, asked);
        }

        /// Bar mode, 80 px along the top on the default monitor, with a tuned row of four.
        fn tuned_bar() -> serde_json::Value {
            serde_json::json!({
                "bar": {"enabled": true, "height": 80, "alignment": "top"},
                "visuals": {"bar": {"instances": [
                    {"id": 1, "kind": "spectrum", "width": 300.0, "config": {"bar_count": 32}},
                    {"id": 2, "kind": "waveform", "enabled": false},
                    {"id": 3, "kind": "oscilloscope", "width": 150.0},
                    {"id": 4, "kind": "spectrogram"},
                ]}},
            })
        }

        /// What a row keeps of a layout: all but the ids and whether a pop-out is open.
        fn shape(row: &VisualRow) -> Vec<VisualInstance> {
            let mut row = row.clone();
            for instance in &mut row.instances {
                instance.id = InstanceId(0);
                instance.popout.popped_out = false;
            }
            row.instances
        }

        fn bar_shape(app: &UiApp) -> Vec<VisualInstance> {
            shape(&app.settings_handle.borrow().data.visuals.bar)
        }

        fn placement(app: &UiApp) -> (u32, BarAlignment, Option<String>) {
            let bar = &app.settings_handle.borrow().data.bar;
            (bar.height.get(), bar.alignment, bar.monitor.clone())
        }

        fn shown(app: &UiApp, mode: RowMode) -> Option<&str> {
            app.shown_in(mode).map(LayoutName::as_str)
        }

        /// A visual of the row, whose menu to open: applying a layout renumbers them.
        #[cfg(windows)]
        fn first_id(app: &UiApp) -> u32 {
            app.settings_handle.borrow().data.current_row().instances[0]
                .id
                .0
        }

        #[cfg(windows)]
        #[test]
        fn the_menu_page_applies_a_layout_and_closes() {
            use crate::persistence::layouts::{Category, LayoutGroup};
            use crate::ui::app::context_menu::{MenuChoice, MenuPage};
            let (_dir, mut app) = app(&four_blocks());
            let _ = update(&mut app, Message::ApplyLayout("Default".to_owned()));
            let default = kinds(&app);
            let mut own = two_kinds("Mine");
            own.fits = Fits::Both;
            app.layouts.save(&own).unwrap();

            let id = first_id(&app);
            open_menu(&mut app, id);
            pick(&mut app, id, MenuChoice::LayoutsPage);
            let menu = |app: &UiApp| app.menu.as_ref().map(|(_, state)| state.clone());
            let state = menu(&app).expect("the menu stays open");
            assert_eq!(state.page, MenuPage::Layouts);
            assert_eq!(state.open_group, None);
            assert_eq!(state.layouts[0].0, LayoutGroup::Mine);

            let overview = LayoutGroup::Category(Category::Overview);
            pick(&mut app, id, MenuChoice::LayoutGroup(overview));
            assert_eq!(menu(&app).unwrap().open_group, Some(overview));
            pick(&mut app, id, MenuChoice::LayoutGroup(LayoutGroup::Mine));
            assert_eq!(menu(&app).unwrap().open_group, Some(LayoutGroup::Mine));
            pick(&mut app, id, MenuChoice::LayoutGroup(LayoutGroup::Mine));
            assert_eq!(menu(&app).unwrap().open_group, None);
            pick(&mut app, id, MenuChoice::Back);
            assert_eq!(menu(&app).unwrap().page, MenuPage::Main);

            pick(&mut app, id, MenuChoice::LayoutsPage);
            pick(
                &mut app,
                2,
                MenuChoice::ApplyLayout("Default mirrored".into()),
            );
            assert!(app.menu.is_none(), "applying closes the menu");
            let mirrored: Vec<_> = default.iter().rev().copied().collect();
            assert_eq!(kinds(&app), mirrored);

            let id = first_id(&app);
            open_menu(&mut app, id);
            assert!(menu(&app).unwrap().can_restore);
            pick(&mut app, id, MenuChoice::RestorePrevious);
            assert!(app.menu.is_none());
            assert_eq!(kinds(&app), default);
        }

        #[cfg(windows)]
        #[test]
        fn the_menu_rolls_the_dice() {
            use crate::ui::app::context_menu::MenuChoice;
            let (_dir, mut app) = app(&four_blocks());
            let mode = app.mode_in_use();
            assert_eq!(app.shown_in(mode), None);
            open_menu(&mut app, 2);
            pick(&mut app, 2, MenuChoice::RandomLayout);
            assert!(app.menu.is_none());
            let name = app.shown_in(mode).expect("a layout is shown").to_string();
            let built_in = app.layouts.list().into_iter().any(|entry| {
                entry.source == LayoutSource::BuiltIn && entry.layout.name.as_str() == name
            });
            assert!(built_in, "{name}");
        }

        /// One way a layout gets applied.
        type ApplySource = fn(&mut UiApp);

        #[test]
        fn restore_previous_undoes_each_apply_source() {
            #[cfg_attr(not(windows), allow(unused_mut))]
            let mut sources: Vec<(&str, ApplySource)> = vec![
                ("the page", |app| {
                    let apply = ConfigMessage::ApplyLayout("Default mirrored".to_owned());
                    let _ = update(app, Message::Config(apply));
                }),
                ("the dice", |app| {
                    let _ = update(app, Message::RandomLayout);
                }),
                ("reset", |app| {
                    let _ = update(app, Message::Config(ConfigMessage::ResetLayout));
                }),
                ("an own layout", |app| {
                    let mut layout = two_kinds("Placed");
                    layout.fits = Fits::Bar;
                    layout.placement = Some(BarPlacement {
                        height: BarHeight::must(120),
                        alignment: BarAlignment::Bottom,
                        monitor: None,
                    });
                    app.layouts.save(&layout).unwrap();
                    let _ = update(app, Message::ApplyLayout("Placed".to_owned()));
                    assert_eq!(placement(app), (120, BarAlignment::Bottom, None));
                }),
            ];
            #[cfg(windows)]
            sources.push(("a handover", |app| {
                let _ = handover::hand_over(app, "Default mirrored");
            }));

            for (source, apply) in sources {
                let (_dir, mut app) = app(&tuned_bar());
                let start = (bar_shape(&app), placement(&app));
                assert_eq!(start.1, (80, BarAlignment::Top, None));
                assert!(!app.can_restore_layout(), "{source}");

                apply(&mut app);
                assert_ne!(bar_shape(&app), start.0, "{source}");
                assert!(app.can_restore_layout(), "{source}");
                let _ = update(&mut app, Message::RestorePreviousLayout);

                assert_eq!(app.mode_in_use(), RowMode::Bar, "{source}");
                assert_eq!((bar_shape(&app), placement(&app)), start, "{source}");
            }
        }

        #[test]
        fn restoring_twice_toggles() {
            let (_dir, mut app) = app(&tuned_bar());
            let _ = update(
                &mut app,
                Message::ApplyLayout("Default mirrored".to_owned()),
            );
            let mirrored = bar_shape(&app);
            assert_eq!(shown(&app, RowMode::Bar), Some("Default mirrored"));

            let _ = update(&mut app, Message::RestorePreviousLayout);
            assert_ne!(bar_shape(&app), mirrored);
            assert_eq!(shown(&app, RowMode::Bar), None);
            let _ = update(&mut app, Message::RestorePreviousLayout);

            assert_eq!(bar_shape(&app), mirrored);
            assert_eq!(shown(&app, RowMode::Bar), Some("Default mirrored"));
        }

        #[test]
        fn the_page_buttons_roll_and_restore() {
            let (_dir, mut app) = app(&tuned_bar());
            let start = (bar_shape(&app), placement(&app));
            assert_eq!(shown(&app, RowMode::Bar), None);

            let _ = update(&mut app, Message::Config(ConfigMessage::RandomLayout));
            assert!(app.shown_in(RowMode::Bar).is_some());
            assert_ne!(bar_shape(&app), start.0);

            let restore = ConfigMessage::RestorePreviousLayout;
            let _ = update(&mut app, Message::Config(restore));
            assert_eq!((bar_shape(&app), placement(&app)), start);
        }

        #[test]
        fn nothing_to_restore_changes_nothing() {
            let (_dir, mut app) = app(&tuned_bar());
            assert!(!app.can_restore_layout());
            let before = app.settings_handle.writes();
            let row = current_row(&app);

            let _ = update(&mut app, Message::RestorePreviousLayout);

            assert_eq!(app.settings_handle.writes(), before);
            assert_eq!(current_row(&app), row);
        }

        #[test]
        fn restore_never_switches_mode() {
            use crate::persistence::layouts::ApplyTarget;
            let (_dir, mut app) = app(&four_blocks());
            assert_eq!(app.mode_in_use(), RowMode::Window);
            let bar_before = (bar_shape(&app), placement(&app));
            let mut layout = two_kinds("Bar only");
            layout.fits = Fits::Bar;
            layout.placement = Some(BarPlacement {
                height: BarHeight::must(120),
                alignment: BarAlignment::Top,
                monitor: None,
            });
            assert_ne!(bar_before.1, (120, BarAlignment::Top, None));

            let edit = RowEdit::Apply(Box::new(layout), ApplyTarget::Launch);
            let _ = app.edit_row(RowMode::Window, edit);
            assert_eq!(app.mode_in_use(), RowMode::Bar);
            app.settings_handle.edit(|s| s.bar.enabled = false);
            let window_row = app.settings_handle.borrow().data.visuals.window.clone();

            let _ = update(&mut app, Message::RestorePreviousLayout);

            assert_eq!(app.mode_in_use(), RowMode::Window);
            assert_eq!((bar_shape(&app), placement(&app)), bar_before);
            assert_eq!(app.settings_handle.borrow().data.visuals.window, window_row);
            // Nothing on screen changed, so the user is told.
            assert_eq!(
                app.refusal_toast(),
                Some("restored the bar's previous layout")
            );
        }

        #[test]
        fn restoring_the_mode_in_use_adds_no_note() {
            let (_dir, mut app) = app(&tuned_bar());
            let apply = Message::ApplyLayout("Default mirrored".to_owned());
            let _ = update(&mut app, apply);
            app.refusal_toast = None;
            let _ = update(&mut app, Message::RestorePreviousLayout);
            assert_eq!(app.refusal_toast(), None);
        }

        #[test]
        fn the_shown_layout_is_forgotten_by_any_other_edit() {
            use crate::persistence::settings::SpectrumSettings;
            let (_dir, mut app) = app(&tuned_bar());
            assert_eq!(shown(&app, RowMode::Bar), None);
            let _ = update(&mut app, Message::Config(ConfigMessage::ResetLayout));
            assert_eq!(shown(&app, RowMode::Bar), Some("Default"));
            assert_eq!(shown(&app, RowMode::Window), None);

            let first = InstanceId(row_ids(&app)[0]);
            let remove = VisualsMessage::RemoveRequested(first);
            let _ = update(&mut app, Message::Visuals(remove));
            assert_eq!(shown(&app, RowMode::Bar), None);

            let _ = update(&mut app, Message::Config(ConfigMessage::ResetLayout));
            assert_eq!(shown(&app, RowMode::Bar), Some("Default"));
            app.settings_handle.edit(|s| {
                let spectrum = (s.visuals.bar.instances.iter_mut())
                    .find(|i| i.kind == VisualKind::Spectrum)
                    .unwrap();
                spectrum.config = VisualConfig::Spectrum(SpectrumSettings {
                    bar_count: 7,
                    ..Default::default()
                });
            });
            assert_eq!(shown(&app, RowMode::Bar), None);
        }

        #[test]
        fn the_dice_never_repeats_the_layout_on_show() {
            let (_dir, mut app) = app(&tuned_bar());
            app.layouts.save(&two_kinds("Mine")).unwrap();
            let _ = update(&mut app, Message::Config(ConfigMessage::ResetLayout));

            let built_ins: Vec<_> = (app.layouts.list().into_iter())
                .filter(|entry| entry.source == crate::persistence::layouts::LayoutSource::BuiltIn)
                .map(|entry| entry.layout.name.to_string())
                .collect();
            let mut names = vec!["Default".to_owned()];
            for roll in 0..40 {
                let _ = app.roll_dice(roll);
                let name = shown(&app, RowMode::Bar).unwrap().to_owned();
                assert_ne!(Some(&name), names.last(), "roll {roll}");
                assert!(built_ins.contains(&name), "{name} is a built-in");
                names.push(name);
            }
            names.sort();
            names.dedup();
            assert!(names.len() > 2, "the dice reaches past the starters");
        }

        // A launch with `--layout` handing its layout over to this instance.
        #[cfg(windows)]
        mod handover {
            use super::*;
            use crate::ui::app::handover::Handover;
            use crate::ui::app::windowing::MainWindow;

            const EVENT: &str = "Local\\SightlineMeters.Applied.1234.0";

            thread_local! {
                static SIGNALLED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
            }

            /// Records the events the app sets, in place of `SetEvent`.
            fn record(event: &str) {
                SIGNALLED.with_borrow_mut(|names| names.push(event.to_owned()));
            }

            fn signalled() -> Vec<String> {
                SIGNALLED.with_borrow(Clone::clone)
            }

            /// The `app` fixture, recording the events it sets from an empty record.
            fn handover_app(settings: &serde_json::Value) -> (tempfile::TempDir, UiApp) {
                SIGNALLED.with_borrow_mut(Vec::clear);
                let (dir, mut app) = app(settings);
                app.signal_on_screen = record;
                (dir, app)
            }

            pub(super) fn hand_over(app: &mut UiApp, layout: &str) -> Task<Message> {
                let handover = Handover {
                    layout: layout.to_owned(),
                    event: EVENT.to_owned(),
                };
                update(app, Message::LayoutHandedOver(handover))
            }

            fn layout_kinds(layout: &Layout) -> Vec<VisualKind> {
                layout.row.instances.iter().map(|i| i.kind).collect()
            }

            /// How many window actions, such as a focus, `task` holds.
            fn window_actions(task: Task<Message>) -> usize {
                use iced::futures::{StreamExt, executor::block_on};
                let actions: Vec<_> = iced_runtime::task::into_stream(task)
                    .map_or_default(|stream| block_on(stream.collect()));
                let is_window = |action: &&iced_runtime::Action<Message>| {
                    matches!(action, iced_runtime::Action::Window(_))
                };
                actions.iter().filter(is_window).count()
            }

            #[test]
            fn a_handover_mid_gesture_leaves_layout_mode_first() {
                let (_dir, mut app) = handover_app(&four_blocks());
                let layout = two_kinds("Two");
                app.layouts.save(&layout).unwrap();
                let _ = update(&mut app, Message::ToggleLayoutMode);
                let remove = VisualsMessage::RemoveRequested(InstanceId(2));
                let _ = update(&mut app, Message::Visuals(remove));
                assert_eq!(app.layout_history.len(), 1);
                app.add_list_open = true;
                app.adding = Some(VisualKind::Spectrum);

                let _ = hand_over(&mut app, "two");

                assert!(!app.layout_mode);
                assert!(app.layout_history.is_empty());
                assert!(!app.add_list_open);
                assert_eq!(app.adding, None);
                assert_eq!(kinds(&app), layout_kinds(&layout));
            }

            #[test]
            fn a_handover_dismisses_a_pending_confirm() {
                let (_dir, mut app) = handover_app(&four_blocks());
                save(&mut app, "A");
                let path = file_of(&app, "A");
                let bytes = std::fs::read(&path).unwrap();
                drop_first_last(&mut app);
                save(&mut app, "A");
                assert!(matches!(
                    app.layout_confirm,
                    Some(LayoutConfirm::Replace(_))
                ));

                let _ = hand_over(&mut app, "A");

                assert_eq!(app.layout_confirm, None);
                let _ = update(&mut app, Message::ConfirmLayoutReplace);
                assert_eq!(std::fs::read(&path).unwrap(), bytes);
            }

            #[test]
            fn the_event_is_signalled_after_the_next_frame() {
                let (_dir, mut app) = handover_app(&four_blocks());
                app.layouts.save(&two_kinds("Two")).unwrap();
                let main = app.main_window.id().expect("a main window");

                let _ = hand_over(&mut app, "Two");
                assert!(signalled().is_empty(), "not before a frame");
                // Another window's frame is not the row's.
                let _ = update(&mut app, Message::HandoverFrame(window::Id::unique()));
                assert!(signalled().is_empty());

                let task = update(&mut app, Message::HandoverFrame(main));
                assert_eq!(signalled(), [EVENT]);
                assert!(app.pending_handover.is_none());
                assert_eq!(window_actions(task), 0, "a handover never takes the focus");
                let _ = update(&mut app, Message::HandoverFrame(main));
                assert_eq!(signalled(), [EVENT], "once");
            }

            #[test]
            fn a_vanished_layout_is_never_signalled() {
                let (_dir, mut app) = handover_app(&four_blocks());
                let before = current_row(&app);
                let _ = hand_over(&mut app, "Gone");
                assert!(app.pending_handover.is_none());
                let main = app.main_window.id().unwrap();
                let _ = update(&mut app, Message::HandoverFrame(main));
                assert!(signalled().is_empty());
                assert_eq!(current_row(&app), before);
            }

            #[test]
            fn a_bar_layout_handed_to_a_window_switches_to_the_bar() {
                let (_dir, mut app) = handover_app(&four_blocks());
                let added = BarOutputEvent::Added;
                let _ = update(&mut app, Message::BarOutput(1, Some("Desk".into()), added));
                let mut layout = two_kinds("Bar only");
                layout.fits = Fits::Bar;
                layout.placement = Some(BarPlacement {
                    height: BarHeight::must(80),
                    alignment: BarAlignment::Top,
                    monitor: None,
                });
                app.layouts.save(&layout).unwrap();
                let window = app.main_window.id().unwrap();

                let _ = hand_over(&mut app, "Bar only");

                assert_eq!(app.mode_in_use(), RowMode::Bar);
                assert_eq!(kinds(&app), layout_kinds(&layout));
                let MainWindow::Bar(Some(bar)) = app.main_window else {
                    panic!("the bar opens in place of the window");
                };
                assert_ne!(bar, window);
                // Not on screen until the shell gives the new bar its strip.
                let _ = update(&mut app, Message::HandoverFrame(bar));
                assert!(signalled().is_empty());
                let _ = update(&mut app, Message::BarWindowOutput(bar, Some(1)));
                assert!(signalled().is_empty(), "placed, not drawn yet");
                let _ = update(&mut app, Message::HandoverFrame(bar));
                assert_eq!(signalled(), [EVENT]);
            }

            #[test]
            fn a_bar_that_moves_is_on_screen_once_placed_again() {
                let (_dir, mut app) = handover_app(&serde_json::json!({"bar": {"enabled": true}}));
                let bar = window::Id::unique();
                app.main_window = MainWindow::Bar(Some(bar));
                let mut layout = two_kinds("Top");
                layout.placement = Some(BarPlacement {
                    height: BarHeight::must(80),
                    alignment: BarAlignment::Top,
                    monitor: None,
                });
                app.layouts.save(&layout).unwrap();
                app.layouts.save(&two_kinds("Same place")).unwrap();

                let _ = hand_over(&mut app, "Top");
                let _ = update(&mut app, Message::HandoverFrame(bar));
                assert!(signalled().is_empty(), "the bar moves first");
                let _ = update(&mut app, Message::BarWindowOutput(bar, None));
                let _ = update(&mut app, Message::HandoverFrame(bar));
                assert_eq!(signalled(), [EVENT]);

                // A layout that leaves the bar where it is needs only a frame.
                let _ = hand_over(&mut app, "Same place");
                let _ = update(&mut app, Message::HandoverFrame(bar));
                assert_eq!(signalled(), [EVENT, EVENT]);
            }

            #[test]
            fn a_handover_mid_bar_resize_keeps_the_layout_s_height() {
                let (_dir, mut app) = handover_app(&serde_json::json!({"bar": {"enabled": true}}));
                let bar = window::Id::unique();
                app.main_window = MainWindow::Bar(Some(bar));
                let mut layout = two_kinds("Tall");
                layout.placement = Some(BarPlacement {
                    height: BarHeight::must(80),
                    alignment: BarAlignment::Bottom,
                    monitor: None,
                });
                app.layouts.save(&layout).unwrap();
                let _ = update(&mut app, Message::BarResizeStart);
                let _ = update(
                    &mut app,
                    Message::BarResizeMove(iced::Point::new(0.0, 300.0)),
                );
                let _ = update(
                    &mut app,
                    Message::BarResizeMove(iced::Point::new(0.0, 150.0)),
                );
                let dragged = app.bar_resize_state.as_ref().unwrap().pending_height;
                assert_ne!(dragged, BarHeight::must(80));

                let _ = hand_over(&mut app, "Tall");
                // The button's release still arrives after the handover.
                let _ = update(&mut app, Message::BarResizeEnd);

                let bar_settings = app.settings_handle.borrow().data.bar.clone();
                assert_eq!(bar_settings.height, BarHeight::must(80));
            }

            #[test]
            fn a_window_layout_handed_to_a_bar_signals_on_the_new_window() {
                let (_dir, mut app) = handover_app(&serde_json::json!({"bar": {"enabled": true}}));
                let bar = window::Id::unique();
                app.main_window = MainWindow::Bar(Some(bar));
                let mut layout = two_kinds("Desk");
                layout.fits = Fits::Window;
                app.layouts.save(&layout).unwrap();

                let _ = hand_over(&mut app, "Desk");

                assert_eq!(app.mode_in_use(), RowMode::Window);
                let MainWindow::Window(window) = app.main_window else {
                    panic!("the window opens in place of the bar");
                };
                assert_ne!(window, bar);
                // The old bar, still closing, is not the layout on screen.
                let _ = update(&mut app, Message::HandoverFrame(bar));
                assert!(signalled().is_empty());
                let _ = update(&mut app, Message::HandoverFrame(window));
                assert_eq!(signalled(), [EVENT]);
            }

            #[test]
            fn only_the_main_window_s_frames_are_listened_to() {
                let (main, other) = (window::Id::unique(), window::Id::unique());
                let frame = main_window_frame((Some(main), main));
                assert!(matches!(frame, Some(Message::HandoverFrame(id)) if id == main));
                assert!(main_window_frame((Some(main), other)).is_none());
                assert!(main_window_frame((None, other)).is_none());
            }

            #[test]
            fn the_instance_waits_as_long_as_the_launch() {
                let (_dir, mut app) = handover_app(&four_blocks());
                app.layouts.save(&two_kinds("Two")).unwrap();
                let before = Instant::now();
                let _ = hand_over(&mut app, "Two");
                let after = Instant::now();
                let deadline = app.pending_handover.as_ref().unwrap().deadline;
                let budget = crate::single_instance::HANDOVER_WAIT;
                assert!(before + budget <= deadline && deadline <= after + budget);
            }

            #[test]
            fn a_pending_handover_expires_without_any_frame() {
                // A minimized window draws no frame: only the timer ends the wait.
                let (_dir, mut app) = handover_app(&four_blocks());
                app.layouts.save(&two_kinds("Two")).unwrap();
                let idle = app.subscription().units();

                let _ = hand_over(&mut app, "Two");
                let deadline = app.pending_handover.as_ref().unwrap().deadline;
                assert_eq!(
                    app.subscription().units(),
                    idle + 2,
                    "the frames and the deadline"
                );
                // The timer's tick before the deadline keeps it.
                let _ = update(&mut app, Message::Refresh);
                app.expire_handover(deadline - Duration::from_millis(1));
                assert!(app.pending_handover.is_some());

                app.expire_handover(deadline);
                assert!(app.pending_handover.is_none());
                // And through the timer's own tick, once the deadline is reached.
                let _ = hand_over(&mut app, "Two");
                app.pending_handover.as_mut().unwrap().deadline = Instant::now();
                let _ = update(&mut app, Message::Refresh);
                assert!(app.pending_handover.is_none());
                assert_eq!(app.subscription().units(), idle, "the listener stops");
                let main = app.main_window.id().unwrap();
                let _ = update(&mut app, Message::HandoverFrame(main));
                assert!(signalled().is_empty());
            }

            #[test]
            fn a_frame_past_the_deadline_signals_nothing() {
                let (_dir, mut app) = handover_app(&four_blocks());
                app.layouts.save(&two_kinds("Two")).unwrap();
                let main = app.main_window.id().unwrap();
                let _ = hand_over(&mut app, "Two");
                let deadline = app.pending_handover.as_ref().unwrap().deadline;

                let _ = app.on_handover_frame(main, deadline);

                assert!(signalled().is_empty());
                assert!(app.pending_handover.is_none());
            }
        }
    }
}
