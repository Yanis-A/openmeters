// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

#[cfg(windows)]
use super::RowEdit;
#[cfg(target_os = "linux")]
use super::message;
use super::message::Message;
use super::{ActiveSettings, UiApp};
use crate::domain::visuals::InstanceId;
#[cfg(target_os = "linux")]
use crate::persistence::settings::BarAlignment;
#[cfg(not(windows))]
use crate::persistence::settings::clamp_bar_height;
use crate::persistence::settings::{
    BarHeight, MainWindowSettings, PopoutWindowSettings, UiSettings,
};
use crate::ui::config::{ConfigTab, instance_names};
use crate::ui::widgets::scroll_glow::ScrollGlow;
use crate::visuals::registry::VisualContent;
use iced::{Size, Task, exit, window};
#[cfg(target_os = "linux")]
use iced_exwlshell::reexport::{
    Anchor, KeyboardInteractivity, Layer, LayerSize, NewLayerShellSettings, OutputOption, PixelSize,
};
use std::collections::HashMap;
#[cfg(target_os = "linux")]
use wayland_client::globals::{GlobalListContents, registry_queue_init};
#[cfg(target_os = "linux")]
use wayland_client::protocol::wl_registry;
#[cfg(target_os = "linux")]
use wayland_client::{Connection, Dispatch, QueueHandle};

pub(super) const APP_ID: &str = "openmeters-ui";
/// The name this fork goes by; it is based on OpenMeters by Maika Namuo.
pub(crate) const APP_NAME: &str = "Sightline Meters";
pub(super) const WINDOW_MIN_SIZE: Size = Size::new(200.0, 150.0);
// The settings window: a sidebar and a page.
const TOOL_WINDOW_SIZE: Size = Size::new(800.0, 620.0);
/// The scrolled body of the settings window's visual pages.
pub(super) const VISUAL_PAGE_SCROLL: iced::widget::Id = iced::widget::Id::new("visual-page");
// How close to an edge an Alt drag resizes instead of moving, in logical pixels.
#[cfg(windows)]
pub(super) const RESIZE_MARGIN: f32 = 8.0;

#[cfg(target_os = "linux")]
struct LayerShellProbe;

#[cfg(target_os = "linux")]
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for LayerShellProbe {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(target_os = "linux")]
pub(super) fn layershell_available() -> bool {
    let Ok(conn) = Connection::connect_to_env() else {
        return false;
    };
    let Ok((globals, _)) = registry_queue_init::<LayerShellProbe>(&conn) else {
        return false;
    };
    globals.contents().with_list(|list| {
        list.iter()
            .any(|global| global.interface == "zwlr_layer_shell_v1" && global.version >= 3)
    })
}

#[cfg(target_os = "linux")]
pub(super) fn bar_anchor(alignment: BarAlignment) -> Anchor {
    match alignment {
        BarAlignment::Top => Anchor::Top | Anchor::Left | Anchor::Right,
        BarAlignment::Bottom => Anchor::Bottom | Anchor::Left | Anchor::Right,
    }
}

fn persisted_window_size(size: Size) -> (u32, u32) {
    let size = size.max(WINDOW_MIN_SIZE);
    (size.width.round() as u32, size.height.round() as u32)
}

fn main_window_size(settings: MainWindowSettings) -> Size {
    Size::new(settings.width as f32, settings.height as f32).max(WINDOW_MIN_SIZE)
}

fn window_level(on_top: bool) -> window::Level {
    if on_top {
        window::Level::AlwaysOnTop
    } else {
        window::Level::Normal
    }
}

fn open_base_window(
    layershell: bool,
    size: Size,
    decorations: bool,
    on_top: bool,
    visible: bool,
) -> (window::Id, Task<Message>) {
    #[cfg(target_os = "linux")]
    if layershell {
        let (width, height) = persisted_window_size(size);
        let settings = iced_exwlshell::actions::IcedXdgWindowSettings {
            size: Some(PixelSize::px(width, height)),
            client_side_decorations: !decorations,
            app_id: Some(APP_ID.into()),
            ..Default::default()
        };
        return message::base_window_open(settings);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = layershell;
    let (id, task) = window::open(window::Settings {
        size,
        visible,
        min_size: Some(WINDOW_MIN_SIZE),
        decorations,
        level: window_level(on_top),
        // Keep one alpha mode across base windows; visual windows need it for background opacity.
        transparent: true,
        icon: window_icon(),
        ..Default::default()
    });
    #[cfg(windows)]
    let task = task.then(|id| {
        window::run(id, |handle| {
            if let Some(hwnd) = hwnd(handle) {
                super::grab::install(hwnd);
            }
        })
    });
    (id, task.discard())
}

// Windows shows a generic icon in the title bar and taskbar unless the window sets one;
// Linux desktops take it from the .desktop entry.
#[cfg(windows)]
fn window_icon() -> Option<window::Icon> {
    const SIZE: u32 = 64;
    const RGBA: &[u8] = include_bytes!("../../../packaging/windows/openmeters-64.rgba");
    window::icon::from_rgba(RGBA.to_vec(), SIZE, SIZE).ok()
}

#[cfg(not(windows))]
fn window_icon() -> Option<window::Icon> {
    None
}

pub(super) fn open_tool_base_window(use_layershell: bool) -> (window::Id, Task<Message>) {
    // Windows: hidden until it sits on the pointer's monitor, then shown and
    // focused (focusing it before it shows did nothing: it opened behind).
    #[cfg(windows)]
    {
        let (id, task) = open_base_window(use_layershell, TOOL_WINDOW_SIZE, true, false, false);
        let place = window::run(id, |handle| {
            if let Some(hwnd) = hwnd(handle) {
                super::context_menu::center_on_pointer(hwnd);
            }
        });
        let show = place
            .discard()
            .chain(window::set_mode(id, window::Mode::Windowed))
            .chain(window::gain_focus(id));
        (id, task.chain(show))
    }
    #[cfg(not(windows))]
    open_base_window(use_layershell, TOOL_WINDOW_SIZE, true, false, true)
}

#[derive(Clone, Copy)]
pub(super) enum MainWindow {
    Window(window::Id),
    Bar(Option<window::Id>),
}

impl MainWindow {
    pub(super) fn id(self) -> Option<window::Id> {
        match self {
            Self::Window(id) => Some(id),
            Self::Bar(id) => id,
        }
    }

    pub(super) fn is_bar(self) -> bool {
        matches!(self, Self::Bar(_))
    }
}

pub(super) fn open_main_window(
    settings: &UiSettings,
    use_layershell: bool,
    has_bar_outputs: bool,
) -> (MainWindow, Task<Message>) {
    let bar = &settings.bar;
    #[cfg(target_os = "linux")]
    if use_layershell && bar.enabled {
        if !has_bar_outputs {
            return (MainWindow::Bar(None), Task::none());
        }
        let height = bar.height.get();
        let (id, task) = message::layershell_open(NewLayerShellSettings {
            size: LayerSize::fill_width(height),
            layer: Layer::Top,
            anchor: bar_anchor(bar.alignment),
            exclusive_zone: Some(height as i32),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            output_option: bar.monitor.clone().map_or_default(OutputOption::OutputName),
            ..Default::default()
        });
        return (MainWindow::Bar(Some(id)), task);
    }
    #[cfg(windows)]
    if bar.enabled {
        if !has_bar_outputs {
            return (MainWindow::Bar(None), Task::none());
        }
        return open_appbar_window(settings);
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = (bar, has_bar_outputs);
    #[cfg(windows)]
    let _ = use_layershell;
    let size = main_window_size(settings.main_window);
    let (id, task) = open_base_window(
        use_layershell,
        size,
        settings.decorations,
        settings.always_on_top,
        true,
    );
    #[cfg(windows)]
    let task = task.chain(
        window::run(id, |handle| {
            if let Some(hwnd) = hwnd(handle) {
                super::close_guard::install(hwnd);
                super::handover::install(hwnd, false);
            }
        })
        .discard(),
    );
    (MainWindow::Window(id), task)
}

// The shell gives the bar its strip once the window exists; until then its size is a guess.
#[cfg(windows)]
fn open_appbar_window(settings: &UiSettings) -> (MainWindow, Task<Message>) {
    let bar = &settings.bar;
    let (id, open) = window::open(window::Settings {
        size: Size::new(800.0, bar.height.get() as f32),
        // Off screen until the shell gives it its strip, so it never flashes over a game.
        position: window::Position::Specific(iced::Point::new(-20000.0, -20000.0)),
        decorations: false,
        resizable: false,
        level: window::Level::AlwaysOnTop,
        transparent: true,
        icon: window_icon(),
        // The bar is always on screen; a taskbar button would only let it be minimized.
        platform_specific: window::settings::PlatformSpecific {
            skip_taskbar: true,
            ..Default::default()
        },
        ..Default::default()
    });
    let (monitor, edge, height) = (bar.monitor.clone(), bar.alignment, bar.height.get());
    let attach = open.then(move |id| {
        let monitor = monitor.clone();
        window::run(id, move |handle| {
            hwnd(handle).and_then(|hwnd| {
                super::close_guard::install(hwnd);
                super::handover::install(hwnd, true);
                super::appbar::attach(hwnd, monitor, edge, height)
            })
        })
    });
    let task = attach.map(move |output| Message::BarWindowOutput(id, output));
    (MainWindow::Bar(Some(id)), task)
}

#[cfg(windows)]
fn hwnd(handle: &dyn window::Window) -> Option<isize> {
    use window::raw_window_handle::RawWindowHandle;
    match handle.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

fn popout_window_size(settings: PopoutWindowSettings) -> Size {
    let dim = |saved: u32, default| if saved > 0 { saved as f32 } else { default };
    Size::new(dim(settings.width, 400.0), dim(settings.height, 300.0)).max(WINDOW_MIN_SIZE)
}

pub(super) struct BarResizeState {
    // Where the drag began, from its first move: the press carries no position.
    pub start_y: Option<f32>,
    pub start_height: BarHeight,
    pub pending_height: BarHeight,
}

type Popouts = HashMap<window::Id, (InstanceId, VisualContent)>;

pub(super) enum AppWindow<'a> {
    Main,
    /// The right-click menu (Windows).
    #[cfg(windows)]
    Menu(&'a super::context_menu::MenuState),
    /// The settings window, whose visual pages show the panel in `settings_window`.
    Config,
    Popout(InstanceId, &'a VisualContent),
    Unknown,
}

impl UiApp {
    pub(super) fn window(&self, id: window::Id) -> AppWindow<'_> {
        #[cfg(windows)]
        if let Some((_, state)) = self.menu.as_ref().filter(|(menu, _)| *menu == id) {
            return AppWindow::Menu(state);
        }
        if Some(id) == self.main_window.id() {
            AppWindow::Main
        } else if self.config_window == Some(id) {
            AppWindow::Config
        } else {
            self.popout_windows
                .get(&id)
                .map_or(AppWindow::Unknown, |(id, content)| {
                    AppWindow::Popout(*id, content)
                })
        }
    }

    /// Opens the settings window, if needed, on `tab`.
    pub(super) fn show_tab(&mut self, tab: ConfigTab) -> Task<Message> {
        let open = match self.config_window {
            Some(_) => Task::none(),
            None => self.toggle_config_window(),
        };
        let Some(config) = self.config_window else {
            return open;
        };
        // A page of the row on screen, asked for while the window edits the other row:
        // the window goes back to the row on screen.
        if let ConfigTab::Visual(id) = tab {
            let mode = self.mode_in_use();
            let edited = self.config_page.edited_mode();
            let settings = self.settings_handle.borrow();
            let visuals = &settings.data.visuals;
            let on_screen = visuals.row(edited).instance(id).is_none()
                && visuals.row(mode).instance(id).is_some();
            drop(settings);
            if on_screen {
                self.config_page.set_edited_mode(mode);
            }
        }
        let panel = |app: &Self| app.settings_window.as_ref().map(|(_, panel)| panel.id());
        let shown = panel(self);
        if tab == ConfigTab::Layouts {
            self.refresh_layouts();
        }
        self.config_page.set_tab(tab);
        self.sync_visual_page(config);
        // Another visual's page opens at its top, where what tells copies apart is set,
        // not where the page before it was scrolled to.
        let top = match panel(self) {
            Some(id) if Some(id) != shown => {
                let start = iced::widget::operation::RelativeOffset::START;
                iced::widget::operation::snap_to(VISUAL_PAGE_SCROLL, start)
            }
            _ => Task::none(),
        };
        Task::batch([open, window::gain_focus(config), top])
    }

    /// Shows `tab` in place of a visual page whose instance left the row edited.
    pub(super) fn move_visual_page(&mut self, tab: ConfigTab) {
        self.config_page.set_tab(tab);
        if let Some(config) = self.config_window {
            self.sync_visual_page(config);
        }
    }

    /// Keeps the panel of the visual page shown, and only that one.
    pub(super) fn sync_visual_page(&mut self, config: window::Id) {
        let ConfigTab::Visual(id) = self.config_page.tab() else {
            self.take_settings_if(|_| true);
            return;
        };
        if self
            .settings_window
            .as_ref()
            .is_some_and(|(_, panel)| panel.id() == id)
        {
            return;
        }
        self.take_settings_if(|_| true);
        self.settings_scroll = ScrollGlow::default();
        match ActiveSettings::open(id, self.config_page.edited_mode(), &self.settings_handle) {
            Some(panel) => self.settings_window = Some((config, panel)),
            // Gone from the row shown: there is no page to show.
            None => self.config_page.set_tab(ConfigTab::General),
        }
    }

    fn open_popout_base_window(&self, id: InstanceId) -> (window::Id, Task<Message>) {
        let settings = &self.settings_handle.borrow().data;
        let saved = settings.current_row().instance(id).map(|i| i.popout);
        let size = popout_window_size(saved.unwrap_or_default());
        open_base_window(
            self.use_layershell,
            size,
            settings.decorations,
            settings.always_on_top,
            true,
        )
    }

    /// Takes the settings window if `take` accepts it, committing its unfinished edits.
    pub(super) fn take_settings_if(
        &mut self,
        take: impl FnOnce(&(window::Id, ActiveSettings)) -> bool,
    ) -> Option<(window::Id, InstanceId)> {
        let (id, mut panel) = self.settings_window.take_if(|window| take(window))?;
        panel.commit_edits(&self.visual_manager, &self.settings_handle);
        Some((id, panel.id()))
    }

    pub(super) fn quit(&mut self) -> Task<Message> {
        self.config_page.commit_edits();
        self.take_settings_if(|_| true);
        #[cfg(windows)]
        super::close_guard::wake_event_loop();
        exit()
    }

    pub(super) fn on_window_closed(&mut self, id: window::Id) -> Task<Message> {
        #[cfg(windows)]
        if self.menu.as_ref().is_some_and(|(menu, _)| *menu == id) {
            self.menu = None;
            return Task::none();
        }
        if Some(id) == self.main_window.id() {
            // A Windows bar only closes when asked to, like any window.
            if !self.main_window.is_bar() || cfg!(windows) {
                return self.quit();
            }
            self.replace_main_window(MainWindow::Bar(None));
            // A layer close does not carry a reason. Await output changes rather
            // than quitting or repeatedly recreating a rejected surface.
            tracing::debug!("[ui] bar surface closed; waiting for output changes");
            return Task::none();
        }
        if self.config_window.take_if(|window| *window == id).is_some() {
            self.config_page.commit_edits();
        }
        self.take_settings_if(|(window, _)| *window == id);
        if let Some((popout, _)) = self.popout_windows.remove(&id) {
            self.set_popped_out(popout, false);
        }
        Task::none()
    }

    pub(super) fn sync_visual_windows(
        &mut self,
        old: &UiSettings,
        new: &UiSettings,
    ) -> Task<Message> {
        // Pop-outs belong to the row shown: the other mode's close.
        let row = new.current_row();
        let wanted = |id| row.shown().any(|i| i.id == id && i.popout.popped_out);
        let restyle = old.decorations != new.decorations;
        // A window keeps showing the visual it was opened with: one whose instance changed
        // kind (same id) is stale and reopens below.
        let kinds: Vec<_> = self
            .visual_manager
            .borrow()
            .slots()
            .map(|slot| (slot.id, slot.kind()))
            .collect();
        let stale = |id, content: &VisualContent| {
            kinds
                .iter()
                .any(|&(slot, kind)| slot == id && kind != content.kind())
        };
        let mut tasks: Vec<_> = self
            .popout_windows
            .extract_if(|_, (popout, content)| {
                restyle || !wanted(*popout) || stale(*popout, content)
            })
            .map(|(id, _)| window::close(id))
            .collect();
        let has_window = |windows: &Popouts, id| windows.values().any(|(popout, _)| *popout == id);
        let manager = self.visual_manager.borrow();
        for slot in manager.slots() {
            if wanted(slot.id) && !has_window(&self.popout_windows, slot.id) {
                let (window, open) = self.open_popout_base_window(slot.id);
                let popout = (slot.id, slot.content.clone());
                self.popout_windows.insert(window, popout);
                tasks.push(open);
            }
        }
        self.visuals_page
            .show_slots(manager.slots(), |id| has_window(&self.popout_windows, id));
        Task::batch(tasks)
    }

    pub(super) fn title(&self, window_id: window::Id) -> String {
        match self.window(window_id) {
            AppWindow::Config => format!("Settings - {APP_NAME}"),
            // Named as in its row, so two of a kind tell their windows apart. The title
            // is read again after every update, so it follows the row's numbering.
            AppWindow::Popout(id, popout) => {
                let settings = self.settings_handle.borrow();
                let name = instance_names(settings.data.current_row()).remove(&id);
                let name = name.unwrap_or_else(|| popout.kind().label().to_owned());
                format!("{name} - {APP_NAME}")
            }
            AppWindow::Main | AppWindow::Unknown => APP_NAME.into(),
            #[cfg(windows)]
            AppWindow::Menu(_) => APP_NAME.into(),
        }
    }

    pub(super) fn theme(&self, window_id: window::Id) -> iced::Theme {
        let [fallback, visual, tool] = &self.config_page.window_themes;
        match self.window(window_id) {
            AppWindow::Config => tool,
            #[cfg(windows)]
            AppWindow::Menu(_) => tool,
            AppWindow::Main | AppWindow::Popout(..) => visual,
            AppWindow::Unknown => fallback,
        }
        .clone()
    }

    /// Reads the refresh rate of the monitor the main window is on.
    #[cfg(windows)]
    pub(super) fn query_display_interval(&self, id: window::Id) -> Task<Message> {
        if Some(id) != self.main_window.id() {
            return Task::none();
        }
        window::run(id, |handle| {
            hwnd(handle).and_then(super::monitors::refresh_interval)
        })
        .map(Message::DisplayInterval)
    }

    /// Reads the main window's scale factor: a bar's labels give positions in its
    /// monitor's physical pixels.
    #[cfg(windows)]
    pub(super) fn query_scale_factor(&self, id: window::Id) -> Task<Message> {
        if Some(id) != self.main_window.id() {
            return Task::none();
        }
        window::scale_factor(id).map(move |scale| Message::WindowRescaled(id, scale))
    }

    /// Opens the right-click menu for instance `id`, on the window that shows it.
    #[cfg(windows)]
    pub(super) fn show_context_menu(&mut self, id: InstanceId) -> Task<Message> {
        use super::context_menu::{MenuPage, MenuState, place, size};
        let close = self.close_menu();
        let state = {
            let data = &self.settings_handle.borrow().data;
            let row = data.current_row();
            let Some(instance) = row.instance(id) else {
                return close;
            };
            let name = instance_names(row).remove(&id);
            MenuState {
                id,
                name: name.unwrap_or_else(|| instance.kind.label().to_owned()),
                bar: data.bar.enabled,
                on_top: data.always_on_top,
                paused: self.rendering_paused,
                popped_out: instance.popout.popped_out,
                layout_mode: self.layout_mode,
                add_open: false,
                flipped: false,
                page: MenuPage::Main,
                layouts: Vec::new(),
                open_group: None,
                can_restore: self.can_restore_layout(),
            }
        };
        let size = size(&state);
        // Opened off screen; Windows then puts it under the pointer, in physical pixels.
        let (id, open) = window::open(window::Settings {
            size,
            position: window::Position::Specific(iced::Point::new(-20000.0, -20000.0)),
            decorations: false,
            resizable: false,
            level: window::Level::AlwaysOnTop,
            platform_specific: window::settings::PlatformSpecific {
                skip_taskbar: true,
                ..Default::default()
            },
            ..Default::default()
        });
        tracing::debug!("[ui] opening the right-click menu");
        self.menu = Some((id, state));
        let placed = open.then(move |id| {
            window::run(id, move |handle| hwnd(handle).is_some_and(place))
                .map(move |flipped| Message::MenuPlaced(id, flipped))
        });
        Task::batch([close, placed])
    }

    /// The menu window `id` is on screen, opened upwards (`flipped`) or not.
    #[cfg(windows)]
    pub(super) fn on_menu_placed(&mut self, id: window::Id, flipped: bool) {
        if let Some((_, state)) = self.menu.as_mut().filter(|(menu, _)| *menu == id) {
            state.flipped = flipped;
        }
    }

    /// Changes what the menu shows (a list unfolded, a page turned). The menu window takes
    /// the height of its entries, kept on its monitor; opened upwards, it grows upwards.
    #[cfg(windows)]
    fn change_menu(
        &mut self,
        change: impl FnOnce(&mut super::context_menu::MenuState),
    ) -> Task<Message> {
        use super::context_menu::{keep_on_screen, size, window_span};
        let Some((id, state)) = self.menu.as_mut() else {
            return Task::none();
        };
        change(state);
        let (id, size, flipped) = (*id, size(state), state.flipped);
        // Where it stands before it changes size: a menu opened upwards keeps its bottom.
        let before = window::run(id, |handle| hwnd(handle).and_then(window_span));
        before.then(move |before| {
            let refit = window::run(id, move |handle| {
                if let (Some(hwnd), Some(before)) = (hwnd(handle), before) {
                    keep_on_screen(hwnd, before, flipped);
                }
            });
            window::resize(id, size).chain(refit.discard())
        })
    }

    /// Closes the right-click menu, if open.
    #[cfg(windows)]
    pub(super) fn close_menu(&mut self) -> Task<Message> {
        match self.menu.take() {
            Some((id, _)) => {
                tracing::debug!("[ui] closing the right-click menu");
                window::close(id)
            }
            None => Task::none(),
        }
    }

    #[cfg(windows)]
    pub(super) fn on_menu_choice(
        &mut self,
        id: InstanceId,
        choice: super::context_menu::MenuChoice,
    ) -> Task<Message> {
        use super::context_menu::MenuChoice::*;
        use super::context_menu::{MenuPage, menu_layouts};
        let settings = &self.settings_handle;
        match choice {
            VisualSettings => return self.show_tab(ConfigTab::Visual(id)),
            Duplicate => return self.edit_row(self.mode_in_use(), RowEdit::Duplicate(id)),
            Remove => return self.edit_row(self.mode_in_use(), RowEdit::Remove(id)),
            AddList => return self.change_menu(|state| state.add_open = !state.add_open),
            LayoutsPage => {
                let entries = self.layouts.list();
                let layouts = menu_layouts(&entries, self.mode_in_use());
                return self.change_menu(|state| {
                    state.layouts = layouts;
                    state.page = MenuPage::Layouts;
                    state.open_group = None;
                    state.add_open = false;
                });
            }
            Back => return self.change_menu(|state| state.page = MenuPage::Main),
            LayoutGroup(group) => {
                return self.change_menu(|state| {
                    let open = state.open_group == Some(group);
                    state.open_group = (!open).then_some(group);
                });
            }
            ApplyLayout(name) => return self.apply_named_layout(&name),
            RandomLayout => return self.roll_dice(super::dice_roll()),
            RestorePrevious => return self.restore_previous(),
            // Just right of the visual the menu opened on.
            AddVisual(kind) => {
                let at = {
                    let row = &settings.borrow().data;
                    let row = row.current_row();
                    row.shown().position(|instance| instance.id == id)
                };
                return self.edit_row(self.mode_in_use(), RowEdit::Add(kind, at.map(|at| at + 1)));
            }
            Configuration => {
                return match self.config_window {
                    Some(id) => window::gain_focus(id),
                    None => self.toggle_config_window(),
                };
            }
            BarMode => settings.edit(|s| s.bar.enabled = !s.bar.enabled),
            AlwaysOnTop => settings.edit(|s| s.always_on_top = !s.always_on_top),
            Pause => self.set_rendering_paused(!self.rendering_paused),
            PopOut => settings.edit(|s| {
                if let Some(instance) = s.current_row_mut().instance_mut(id) {
                    instance.popout.popped_out = !instance.popout.popped_out;
                }
            }),
            EditLayout => self.set_layout_mode(!self.layout_mode),
            // Applies the built-in Default layout, which is exactly a reset.
            ResetLayout => return self.reset_layout(),
            // Once the window is open and shown, the name field takes the typing.
            SaveLayout => {
                self.config_page.finish_rename();
                let focus = iced::widget::operation::focus(crate::ui::config::LAYOUT_NAME_INPUT);
                return self.show_tab(ConfigTab::Layouts).chain(focus);
            }
            Shortcuts => return self.show_tab(ConfigTab::General),
            Quit => return self.quit(),
        }
        Task::none()
    }

    pub(super) fn pop_out_or_dock(&self, source_window: window::Id) {
        let (id, popped_out) = match self.popout_windows.get(&source_window) {
            Some(&(id, _)) => (id, false),
            None => match self.visuals_page.hovered_visual() {
                Some(id) => (id, true),
                None => return,
            },
        };
        self.set_popped_out(id, popped_out);
    }

    fn set_popped_out(&self, id: InstanceId, popped_out: bool) {
        self.settings_handle.edit(|s| {
            if let Some(instance) = s.current_row_mut().instance_mut(id) {
                instance.popout.popped_out = popped_out;
            }
        });
    }

    /// Whether bar mode can be used here: Wayland with layer-shell, or Windows.
    pub(super) fn bar_supported(&self) -> bool {
        cfg!(windows) || self.use_layershell
    }

    #[cfg(not(any(target_os = "linux", windows)))]
    fn apply_bar_layout(&self) -> Task<Message> {
        Task::none()
    }

    #[cfg(windows)]
    fn apply_bar_layout(&self) -> Task<Message> {
        let MainWindow::Bar(Some(id)) = self.main_window else {
            return Task::none();
        };
        let bar = &self.settings_handle.borrow().data.bar;
        let (edge, height) = (bar.alignment, bar.height.get());
        window::run(id, move |handle| {
            hwnd(handle).and_then(|hwnd| super::appbar::update(hwnd, edge, height))
        })
        .map(move |output| Message::BarWindowOutput(id, output))
    }

    #[cfg(target_os = "linux")]
    fn apply_bar_layout(&self) -> Task<Message> {
        let MainWindow::Bar(Some(id)) = self.main_window else {
            return Task::none();
        };
        let bar = &self.settings_handle.borrow().data.bar;
        let height = bar.height.get();
        Task::batch([
            Task::done(Message::LayoutChange {
                id,
                anchor: bar_anchor(bar.alignment),
                size: LayerSize::fill_width(height),
            }),
            Task::done(Message::ExclusiveZoneChange {
                id,
                zone_size: height as i32,
            }),
        ])
    }

    pub(super) fn handle_window_resize(
        &self,
        window_id: window::Id,
        new_size: Size,
    ) -> Task<Message> {
        if let Some(&(id, _)) = self.popout_windows.get(&window_id) {
            let (width, height) = persisted_window_size(new_size);
            self.settings_handle.observe(|s| {
                if let Some(instance) = s.current_row_mut().instance_mut(id) {
                    let popout = &mut instance.popout;
                    (popout.width, popout.height) = (width, height);
                }
            });
            return Task::none();
        }
        if Some(window_id) != self.main_window.id() {
            return Task::none();
        }

        // The shell sizes a Windows bar to the strip it grants, which a neighbouring bar can
        // squeeze; only the settings and the resize handle change the height it asks for.
        #[cfg(windows)]
        if self.main_window.is_bar() {
            return Task::none();
        }
        #[cfg(not(windows))]
        if self.main_window.is_bar() {
            let height = clamp_bar_height(new_size.height.round() as u32);
            self.settings_handle.observe(|s| s.bar.height = height);
            #[cfg(not(target_os = "linux"))]
            return Task::none();
            #[cfg(target_os = "linux")]
            return Task::done(Message::ExclusiveZoneChange {
                id: window_id,
                zone_size: height.get() as i32,
            });
        }

        let (width, height) = persisted_window_size(new_size);
        let settings = MainWindowSettings { width, height };
        self.settings_handle.observe(|s| s.main_window = settings);
        Task::none()
    }

    fn replace_main_window(&mut self, main_window: MainWindow) -> Option<window::Id> {
        self.bar_resize_state = None;
        self.bar_outputs.set_current(None, None);
        std::mem::replace(&mut self.main_window, main_window).id()
    }

    pub(super) fn recreate_main_window(&mut self) -> Task<Message> {
        let (main_window, open_main) = open_main_window(
            &self.settings_handle.borrow().data,
            self.use_layershell,
            !self.bar_outputs.is_empty(),
        );
        let old_main_id = self.replace_main_window(main_window);
        Task::batch(std::iter::once(open_main).chain(old_main_id.map(window::close)))
    }

    /// Rebuilds the main window at most once per change, or updates a bar in place.
    pub(super) fn sync_main_window(&mut self, old: &UiSettings, new: &UiSettings) -> Task<Message> {
        let bar = self.bar_supported() && new.bar.enabled;
        let rebuild = if bar {
            !self.main_window.is_bar() || old.bar.monitor != new.bar.monitor
        } else {
            self.main_window.is_bar() || old.decorations != new.decorations
        };
        if rebuild {
            self.recreate_main_window()
        } else if bar && old.bar != new.bar {
            self.apply_bar_layout()
        } else {
            Task::none()
        }
    }

    /// Raises or lowers the main window and pop-outs in place; a bar keeps its own level.
    pub(super) fn sync_window_levels(&self, old: &UiSettings, new: &UiSettings) -> Task<Message> {
        if old.always_on_top == new.always_on_top {
            return Task::none();
        }
        let level = window_level(new.always_on_top);
        let main = match self.main_window {
            MainWindow::Window(id) => Some(id),
            MainWindow::Bar(_) => None,
        };
        Task::batch(
            main.into_iter()
                .chain(self.popout_windows.keys().copied())
                .map(|id| window::set_level(id, level)),
        )
    }
}

/// The edge or corner of a `size` window that `at` grabs, within `margin` of it.
#[cfg(any(windows, test))]
pub(super) fn resize_direction(
    size: Size,
    at: iced::Point,
    margin: f32,
) -> Option<window::Direction> {
    use window::Direction::*;
    let (west, east) = (at.x <= margin, at.x >= size.width - margin);
    let (north, south) = (at.y <= margin, at.y >= size.height - margin);
    Some(match (north, south, west, east) {
        (true, _, true, _) => NorthWest,
        (true, _, _, true) => NorthEast,
        (_, true, true, _) => SouthWest,
        (_, true, _, true) => SouthEast,
        (true, ..) => North,
        (_, true, ..) => South,
        (.., true, _) => West,
        (.., true) => East,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::resize_direction;
    use iced::window::Direction;
    use iced::{Point, Size};
    use std::assert_matches;

    #[test]
    fn resize_direction_picks_edges_and_corners() {
        let size = Size::new(400.0, 300.0);
        let at = |x, y| resize_direction(size, Point::new(x, y), 8.0);
        assert_matches!(at(2.0, 2.0), Some(Direction::NorthWest));
        assert_matches!(at(200.0, 2.0), Some(Direction::North));
        assert_matches!(at(398.0, 150.0), Some(Direction::East));
        assert_matches!(at(2.0, 150.0), Some(Direction::West));
        assert_matches!(at(398.0, 298.0), Some(Direction::SouthEast));
        assert_matches!(at(200.0, 298.0), Some(Direction::South));
        assert_matches!(at(200.0, 150.0), None);
    }
}
