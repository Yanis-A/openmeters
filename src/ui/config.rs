// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

use crate::domain::routing::{CaptureMode, StreamIdentity};
use crate::domain::visuals::{InstanceId, RowMode, VisualKind};
use crate::infra::capture::{CaptureControl, CaptureView};
use crate::persistence::layouts::{Fits, LayoutEntry, LayoutName, LayoutSource, grouped};
use crate::persistence::settings::{
    BarAlignment, BarHeight, SettingsHandle, ThemeChoice, ThemeName, ThemeRecipe, ThemeStyle,
    UiSettings, VisualFrameRate, VisualRow, clamp_bar_height,
};
use crate::ui::outputs::{BarMonitorOption, BarOutputs};
use crate::ui::theme;
use crate::ui::visuals::{schematic_blocks, short_label};
use crate::ui::widgets::palette_editor::{PaletteChange, PaletteEditor, PaletteEvent};
use crate::ui::widgets::scroll_glow::{ScrollEvent, ScrollGlow};
use crate::ui::widgets::{
    Disclosure, SliderRange, action_button, card, chip, page_body, pick, split, toggle,
};
use iced::alignment::Vertical;
use iced::widget::text::{IntoFragment, Wrapping};
use iced::widget::{
    Column, Space, Text, button, column, container, pick_list, row, text, text_input,
};
use iced::{Color, Element, Length, Size};
use std::collections::BTreeMap;
use std::sync::Arc;

const SIDEBAR_WIDTH: f32 = 190.0;

/// The pages of the settings window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigTab {
    General,
    Audio,
    Bar,
    Appearance,
    Layouts,
    Visual(InstanceId),
}

/// The Layouts page's name field, which the menu's "Save current layout as…" focuses.
pub(in crate::ui) const LAYOUT_NAME_INPUT: iced::widget::Id = iced::widget::Id::new("layout-name");

/// The pages listed above the visual pages in the sidebar, in order.
fn page_entries(has_bar: bool) -> Vec<(&'static str, ConfigTab)> {
    let mut entries = vec![("General", ConfigTab::General), ("Audio", ConfigTab::Audio)];
    if has_bar {
        entries.push(("Bar", ConfigTab::Bar));
    }
    entries.extend([
        ("Appearance", ConfigTab::Appearance),
        ("Layouts", ConfigTab::Layouts),
    ]);
    entries
}

/// A connected monitor, as the Layouts page's sketches need it: its width in logical
/// pixels (physical width over the monitor's DPI scale), like a bar's height.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::ui) struct MonitorWidth {
    pub name: String,
    pub primary: bool,
    pub width: u32,
}

/// The largest a layout's sketch is drawn.
const SCHEMATIC_MAX: Size = Size::new(240.0, 72.0);
/// The lowest a sketch is drawn, so a label fits in a thin bar's blocks.
const SCHEMATIC_MIN_HEIGHT: f32 = 14.0;
/// A bar's width when no monitor is known.
const FALLBACK_BAR_WIDTH: u32 = 1920;

/// What the layouts' sketches show, in logical pixels: in bar mode the bar, as wide as its monitor
/// (else the primary, else 1920 px); in window mode the main window.
fn schematic_frame(data: &UiSettings, monitors: &[MonitorWidth]) -> Size {
    match data.row_mode() {
        RowMode::Window => {
            let window = data.main_window;
            Size::new(window.width as f32, window.height as f32)
        }
        RowMode::Bar => {
            let named = (data.bar.monitor.as_deref())
                .and_then(|name| monitors.iter().find(|monitor| monitor.name == name));
            let monitor = named.or_else(|| monitors.iter().find(|monitor| monitor.primary));
            let width = monitor.map_or(FALLBACK_BAR_WIDTH, |monitor| monitor.width);
            Size::new(width as f32, data.bar.height.get() as f32)
        }
    }
}

/// The size of the sketch of a `frame`: scaled to fit `SCHEMATIC_MAX`, keeping its
/// proportions, and no lower than `SCHEMATIC_MIN_HEIGHT`.
fn schematic_size(frame: Size) -> Size {
    let (width, height) = (frame.width.max(1.0), frame.height.max(1.0));
    let size = if width * SCHEMATIC_MAX.height >= height * SCHEMATIC_MAX.width {
        Size::new(SCHEMATIC_MAX.width, SCHEMATIC_MAX.width * height / width)
    } else {
        Size::new(SCHEMATIC_MAX.height * width / height, SCHEMATIC_MAX.height)
    };
    Size::new(size.width, size.height.max(SCHEMATIC_MIN_HEIGHT))
}

/// A small sketch of `row` in a `frame`: one labelled block per shown visual, as wide as
/// the grid would make it, scaled down with the frame.
fn layout_schematic<'a>(row: &VisualRow, frame: Size) -> Element<'a, ConfigMessage> {
    let size = schematic_size(frame);
    let scale = size.width / frame.width.max(1.0);
    let blocks = schematic_blocks(row, frame)
        .into_iter()
        .map(|(kind, width)| {
            let label = text(short_label(kind))
                .size(theme::SMALL_TEXT_SIZE)
                .wrapping(Wrapping::None);
            container(label)
                .width(Length::Fixed(width * scale))
                .height(Length::Fixed(size.height))
                .padding([0, 3])
                .align_y(Vertical::Center)
                .clip(true)
                .style(theme::chip)
                .into()
        });
    iced::widget::Row::with_children(blocks).into()
}

/// Whether "Save current layout as…" can save `name`: not when it is blank.
fn can_save_layout(name: &str) -> bool {
    LayoutName::new(name).is_some()
}

/// The mark beside a layout's name: the modes it was made for.
fn fits_mark(fits: Fits) -> &'static str {
    match fits {
        Fits::Bar => "Bar",
        Fits::Window => "Window",
        Fits::Both => "Bar + Window",
    }
}

/// A layout action waiting for the user's yes, as the Layouts page shows it.
#[derive(Debug, Clone, Copy)]
pub(in crate::ui) enum LayoutPrompt<'a> {
    /// Saving replaces the user's layout of this name.
    Replace(&'a str),
    /// Deleting the user's layout of this name.
    Delete(&'a str),
}

/// What the settings call each instance of `row`: its type, numbered from the
/// second instance of a type on ("Stereometer", "Stereometer 2").
pub(in crate::ui) fn instance_names(row: &VisualRow) -> BTreeMap<InstanceId, String> {
    let mut seen: BTreeMap<VisualKind, usize> = BTreeMap::new();
    row.instances
        .iter()
        .map(|instance| {
            let count = seen.entry(instance.kind).or_default();
            *count += 1;
            let label = instance.kind.label();
            let name = match *count {
                1 => label.to_owned(),
                n => format!("{label} {n}"),
            };
            (instance.id, name)
        })
        .collect()
}
const MAX_DEVICE_NAME_LEN: usize = 48;
#[cfg(target_os = "linux")]
const REGISTRY_UNAVAILABLE_MESSAGE: &str = "PipeWire unavailable; reconnecting...";
#[cfg(windows)]
const REGISTRY_UNAVAILABLE_MESSAGE: &str = "Windows audio unavailable; reconnecting...";
#[cfg(target_os = "linux")]
const DEFAULT_DEVICE_LABEL: &str = "Default sink";
#[cfg(windows)]
const DEFAULT_DEVICE_LABEL: &str = "Default output";

#[derive(Clone, PartialEq, Eq)]
struct DeviceOption {
    label: Arc<str>,
    selection: Option<Arc<str>>,
}

impl std::fmt::Display for DeviceOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.label.chars().nth(MAX_DEVICE_NAME_LEN).is_some() {
            write!(f, "{:.1$}...", self.label, MAX_DEVICE_NAME_LEN - 3)
        } else {
            f.write_str(&self.label)
        }
    }
}

#[derive(Debug, Clone)]
pub enum ConfigMessage {
    ToggleChanged {
        identity: StreamIdentity,
        enabled: bool,
    },
    ToggleSection(&'static str),
    VisualToggled {
        id: InstanceId,
        enabled: bool,
    },
    // The row the sidebar, General and the visual pages edit.
    EditRow(RowMode),
    ToggleAddList,
    // Handled by the app, which owns the row edits.
    AddVisual(VisualKind),
    CaptureModeChanged(CaptureMode),
    CaptureDeviceChanged(Option<Arc<str>>),
    BgPalette(PaletteEvent),
    // A theme recipe: its colours, style and the visuals taking the other style.
    CreateRecipe,
    RecipePalette(PaletteEvent),
    RecipeStyle(ThemeStyle),
    RecipeException(VisualKind, bool),
    // FL Studio themes (Windows): pick one, import it, or follow the active one.
    #[cfg(windows)]
    FlThemePicked(FlChoice),
    #[cfg(windows)]
    ImportFlTheme,
    #[cfg(windows)]
    FollowFlToggled(bool),
    VisualFrameRateChanged(VisualFrameRate),
    DecorationsToggled(bool),
    AlwaysOnTopToggled(bool),
    ResetLayout,
    // Handled by the app, which owns the windows.
    Quit,
    BarModeToggled(bool),
    BarAlignmentChanged(BarAlignment),
    BarHeightChanged(u32),
    BarMonitorChanged(Option<String>),
    // Handled by the app, which owns the visual pages' panels.
    TabSelected(ConfigTab),
    ThemeChanged(Option<ThemeName>),
    SaveTheme(ThemeName),
    ThemeNameInput(String),
    // The Layouts page. Handled by the app, which owns the layouts, but for the name.
    ApplyLayout(String),
    SaveLayout(String),
    DeleteLayout(String),
    ConfirmLayoutReplace,
    ConfirmLayoutDelete,
    CancelLayoutConfirm,
    LayoutNameInput(String),
    // Renaming one of the user's layouts: the name field takes the new name, and the app
    // carries out the rename; Cancel is the page's own.
    RenameLayout(String),
    ConfirmRename(String),
    CancelRename,
    // The Layouts page's dice and "Restore previous layout", which the app carries out.
    RandomLayout,
    RestorePreviousLayout,
    Scrolled(ScrollEvent),
}

pub struct ConfigPage {
    capture: CaptureControl,
    // None while PipeWire is unreachable. Refreshed before the page is shown.
    capture_view: Option<Arc<CaptureView>>,
    settings: SettingsHandle,
    disclosure: Disclosure,
    tab: ConfigTab,
    /// The row the sidebar, General's list and the visual pages edit.
    edited_mode: RowMode,
    add_list_open: bool,
    bg_palette: PaletteEditor,
    recipe_palette: PaletteEditor,
    #[cfg(windows)]
    fl_themes: crate::persistence::flstudio::FlThemes,
    #[cfg(windows)]
    fl_choice: FlChoice,
    scroll: ScrollGlow,
    theme_choices: Vec<ThemeChoice>,
    save_theme_name: String,
    // The layouts as the store last listed them: read when the Layouts page opens and
    // after each save or delete, with the monitors their sketches are drawn for.
    layouts: Vec<LayoutEntry>,
    monitors: Vec<MonitorWidth>,
    save_layout_name: String,
    // The old name of the layout being renamed, while the name field holds its new one.
    renaming: Option<String>,
    pub(super) window_themes: [iced::Theme; 3],
}

impl ConfigPage {
    pub fn new(capture: CaptureControl, settings: SettingsHandle) -> Self {
        let theme_choices = settings.borrow().themes();
        let edited_mode = settings.borrow().data.row_mode();
        let mut page = Self {
            capture,
            capture_view: None,
            settings,
            disclosure: Disclosure::default(),
            tab: ConfigTab::General,
            edited_mode,
            add_list_open: false,
            bg_palette: PaletteEditor::new(theme::background::PALETTE),
            recipe_palette: PaletteEditor::new(crate::visuals::palettes::recipe::PALETTE),
            #[cfg(windows)]
            fl_themes: crate::persistence::flstudio::find(),
            #[cfg(windows)]
            fl_choice: FlChoice::Active,
            scroll: ScrollGlow::default(),
            theme_choices,
            save_theme_name: String::new(),
            layouts: Vec::new(),
            monitors: Vec::new(),
            save_layout_name: String::new(),
            renaming: None,
            window_themes: theme::window_themes(theme::BG_BASE),
        };
        page.show_background();
        page
    }

    /// The page outlives its window, so closing it commits unfinished edits.
    pub(in crate::ui) fn commit_edits(&mut self) {
        self.update(ConfigMessage::BgPalette(PaletteEvent::Commit));
        self.update(ConfigMessage::RecipePalette(PaletteEvent::Commit));
        self.finish_rename();
    }

    pub(in crate::ui) fn refresh_registry(&mut self) {
        if !self.capture.is_alive() {
            self.capture_view = None;
            return;
        }
        let view = self.capture.view();
        if self
            .capture_view
            .as_ref()
            .is_none_or(|current| !Arc::ptr_eq(current, &view))
        {
            if let Some(selected) = &view.selected_device {
                let selected = Some(Arc::clone(selected));
                self.settings
                    .observe(|s| s.last_device_name.clone_from(&selected));
            }
            self.capture_view = Some(view);
        }
    }

    pub(in crate::ui) fn update(&mut self, message: ConfigMessage) {
        let settings = &self.settings;
        match message {
            ConfigMessage::ToggleChanged { identity, enabled } => settings.edit(|s| {
                if enabled {
                    s.disabled_streams.remove(&identity);
                } else {
                    s.disabled_streams.insert(identity);
                }
            }),
            ConfigMessage::ToggleSection(title) => self.disclosure.toggle(title),
            // The app shows or hides it, and resets the layout (`UiApp::edit_row`).
            ConfigMessage::VisualToggled { .. } | ConfigMessage::ResetLayout => {}
            ConfigMessage::EditRow(mode) => self.set_edited_mode(mode),
            ConfigMessage::ToggleAddList => self.add_list_open = !self.add_list_open,
            // The app adds it (`UiApp::edit_row`); the list closes either way.
            ConfigMessage::AddVisual(_) => self.add_list_open = false,
            ConfigMessage::CaptureModeChanged(mode) => settings.edit(|s| s.capture_mode = mode),
            ConfigMessage::CaptureDeviceChanged(token) => {
                settings.edit(|s| s.last_device_name = token);
            }
            ConfigMessage::BgPalette(event) => {
                let Some(change) = self.bg_palette.update(event) else {
                    return;
                };
                let color = self.bg_palette.colors()[0];
                self.window_themes = theme::window_themes(color);
                if change == PaletteChange::Save {
                    // Stored only while it differs from the default.
                    let background = (!self.bg_palette.is_default()).then(|| color.into());
                    settings.edit_theme(|theme| theme.background = background);
                }
            }
            ConfigMessage::CreateRecipe => {
                let [background, accent, accent2] = recipe_defaults();
                let shown = settings.borrow().resolved_theme().background;
                let background = shown.map_or(background, Color::from);
                settings.edit_recipe(|theme| {
                    theme.background = None;
                    theme.recipe = Some(ThemeRecipe {
                        background: background.into(),
                        accent: accent.into(),
                        accent2: Some(accent2.into()),
                        style: ThemeStyle::Audio,
                        exceptions: Default::default(),
                        ramp: Vec::new(),
                    });
                });
            }
            ConfigMessage::RecipePalette(event) => {
                let Some(change) = self.recipe_palette.update(event) else {
                    return;
                };
                let [background, accent, accent2] =
                    std::array::from_fn(|i| self.recipe_palette.colors()[i]);
                self.window_themes = theme::window_themes(background);
                if change == PaletteChange::Save {
                    settings.edit_recipe(|theme| {
                        if let Some(recipe) = &mut theme.recipe {
                            recipe.background = background.into();
                            recipe.accent = accent.into();
                            recipe.accent2 = Some(accent2.into());
                        }
                    });
                }
            }
            ConfigMessage::RecipeStyle(style) => settings.edit_recipe(|theme| {
                if let Some(recipe) = &mut theme.recipe {
                    recipe.style = style;
                }
            }),
            ConfigMessage::RecipeException(kind, on) => settings.edit_recipe(|theme| {
                if let Some(recipe) = &mut theme.recipe {
                    if on {
                        recipe.exceptions.insert(kind);
                    } else {
                        recipe.exceptions.remove(&kind);
                    }
                }
            }),
            #[cfg(windows)]
            ConfigMessage::FlThemePicked(choice) => self.fl_choice = choice,
            #[cfg(windows)]
            ConfigMessage::ImportFlTheme => self.import_fl_theme(),
            #[cfg(windows)]
            ConfigMessage::FollowFlToggled(on) => settings.edit(|s| s.follow_fl_theme = on),
            ConfigMessage::VisualFrameRateChanged(rate) => {
                settings.edit(|s| s.visual_frame_rate = rate);
            }
            ConfigMessage::DecorationsToggled(value) => settings.edit(|s| s.decorations = value),
            ConfigMessage::AlwaysOnTopToggled(value) => settings.edit(|s| s.always_on_top = value),
            ConfigMessage::Quit => {}
            ConfigMessage::BarModeToggled(value) => settings.edit(|s| s.bar.enabled = value),
            ConfigMessage::BarAlignmentChanged(value) => {
                settings.edit(|s| s.bar.alignment = value);
            }
            ConfigMessage::BarHeightChanged(value) => {
                settings.edit(|s| s.bar.height = clamp_bar_height(value));
            }
            ConfigMessage::BarMonitorChanged(value) => settings.edit(|s| s.bar.monitor = value),
            ConfigMessage::ThemeChanged(name) => settings.edit(|s| s.theme = name),
            ConfigMessage::SaveTheme(name) => {
                settings.save_theme_as(name);
                self.save_theme_name.clear();
            }
            ConfigMessage::ThemeNameInput(val) => self.save_theme_name = val,
            // The app saves, deletes and applies (`UiApp::save_layout` and the rest).
            ConfigMessage::ApplyLayout(_)
            | ConfigMessage::SaveLayout(_)
            | ConfigMessage::DeleteLayout(_)
            | ConfigMessage::ConfirmLayoutReplace
            | ConfigMessage::ConfirmLayoutDelete
            | ConfigMessage::CancelLayoutConfirm
            | ConfigMessage::RenameLayout(_)
            | ConfigMessage::ConfirmRename(_)
            | ConfigMessage::RandomLayout
            | ConfigMessage::RestorePreviousLayout => {}
            ConfigMessage::LayoutNameInput(name) => self.save_layout_name = name,
            ConfigMessage::CancelRename => self.finish_rename(),
            ConfigMessage::TabSelected(tab) => self.set_tab(tab),
            ConfigMessage::Scrolled(event) => self.scroll.update(event),
        }
    }

    /// The row the sidebar, General's list and the visual pages edit.
    pub(in crate::ui) fn edited_mode(&self) -> RowMode {
        self.edited_mode
    }

    pub(in crate::ui) fn set_edited_mode(&mut self, mode: RowMode) {
        self.edited_mode = mode;
        self.add_list_open = false;
    }

    pub(in crate::ui) fn tab(&self) -> ConfigTab {
        self.tab
    }

    /// The layouts the Layouts page lists, as the store gives them, and the connected
    /// monitors, whose widths a bar's sketches follow.
    pub(in crate::ui) fn set_layouts(
        &mut self,
        layouts: Vec<LayoutEntry>,
        monitors: Vec<MonitorWidth>,
    ) {
        self.layouts = layouts;
        self.monitors = monitors;
    }

    #[cfg(test)]
    pub(in crate::ui) fn listed_layouts(&self) -> &[LayoutEntry] {
        &self.layouts
    }

    /// Empties the Layouts page's name field, once its layout is saved.
    pub(in crate::ui) fn clear_layout_name(&mut self) {
        self.save_layout_name.clear();
    }

    /// Starts renaming the layout `name`: the field holds it, to be typed over.
    pub(in crate::ui) fn start_rename(&mut self, name: &str) {
        self.save_layout_name = name.to_owned();
        self.renaming = Some(name.to_owned());
    }

    /// Ends a rename, done or given up: the field empties.
    pub(in crate::ui) fn finish_rename(&mut self) {
        self.save_layout_name.clear();
        self.renaming = None;
    }

    /// The old name of the layout being renamed.
    pub(in crate::ui) fn renaming(&self) -> Option<&str> {
        self.renaming.as_deref()
    }

    #[cfg(test)]
    pub(in crate::ui) fn layout_name(&self) -> &str {
        &self.save_layout_name
    }

    /// Shows another page, from its top.
    pub(in crate::ui) fn set_tab(&mut self, tab: ConfigTab) {
        if self.tab != tab {
            if self.tab == ConfigTab::Layouts {
                self.finish_rename();
            }
            self.tab = tab;
            self.scroll = ScrollGlow::default();
        }
    }

    /// The list of pages down the window's left side, as a full-height panel.
    /// `notice` is a refused edit's reason, shown under the list it concerns.
    pub(in crate::ui) fn sidebar(
        &self,
        has_bar: bool,
        notice: Option<&str>,
    ) -> Element<'_, ConfigMessage> {
        let entry =
            |label: String, tab: ConfigTab, state: Option<bool>| -> Element<'_, ConfigMessage> {
                let selected = self.tab == tab;
                let marker = container(Space::new().width(2).height(14))
                    .style(move |theme: &iced::Theme| theme::sidebar_marker(theme, selected));
                let mut line = row![
                    marker,
                    text(label)
                        .size(theme::BODY_TEXT_SIZE)
                        .wrapping(iced::widget::text::Wrapping::None)
                        .width(Length::Fill),
                ]
                .spacing(10)
                .align_y(Vertical::Center);
                if let Some(on) = state {
                    line = line.push(
                        text(if on { "\u{25CF}" } else { "\u{25CB}" })
                            .size(theme::SMALL_TEXT_SIZE)
                            .style(theme::weak_text_style),
                    );
                }
                button(line)
                    .width(Length::Fill)
                    .padding([7, 8])
                    .style(move |theme: &iced::Theme, status| {
                        theme::sidebar_item(theme, selected, status)
                    })
                    .on_press(ConfigMessage::TabSelected(tab))
                    .into()
            };
        let heading = |label: String| -> Element<'_, ConfigMessage> {
            container(
                text(label)
                    .size(theme::SMALL_TEXT_SIZE)
                    .style(theme::weak_text_style),
            )
            .padding(iced::Padding {
                top: 16.0,
                bottom: 4.0,
                left: 21.0,
                right: 0.0,
            })
            .into()
        };
        let mut items: Vec<Element<'_, ConfigMessage>> = vec![
            container(text("Settings").size(theme::TITLE_TEXT_SIZE + 3.0))
                .padding(iced::Padding {
                    top: 2.0,
                    bottom: 12.0,
                    left: 8.0,
                    right: 0.0,
                })
                .into(),
        ];
        for (label, tab) in page_entries(has_bar) {
            items.push(entry(label.into(), tab, None));
        }
        let mode = self.edited_mode;
        // Said only where there are two rows to tell apart.
        items.push(heading(visuals_title("VISUALS", has_bar.then_some(mode))));
        if has_bar {
            items.push(self.row_switch());
        }
        let settings = self.settings.borrow();
        let row = settings.data.visuals.row(mode);
        let mut names = instance_names(row);
        for instance in &row.instances {
            let name = names.remove(&instance.id).unwrap_or_default();
            let tab = ConfigTab::Visual(instance.id);
            items.push(entry(name, tab, Some(instance.enabled)));
        }
        drop(settings);
        items.push(self.add_visual_entry());
        if let Some(notice) = notice {
            items.push(
                container(
                    text(notice.to_owned())
                        .size(theme::SMALL_TEXT_SIZE)
                        .style(theme::weak_text_style),
                )
                .padding([4, 8])
                .into(),
            );
        }
        container(column(items).spacing(2))
            .width(Length::Fixed(SIDEBAR_WIDTH))
            .height(Length::Fill)
            .padding([20, 12])
            .style(theme::sidebar_panel)
            .into()
    }

    /// The selected page, unless it is a visual's, which the app draws.
    /// `prompt` is a layout action waiting for a yes, which the Layouts page shows;
    /// `can_restore` says whether it has a previous layout to restore.
    pub(in crate::ui) fn page<'a>(
        &'a self,
        bar_outputs: Option<&BarOutputs>,
        prompt: Option<LayoutPrompt<'a>>,
        can_restore: bool,
    ) -> Element<'a, ConfigMessage> {
        let (title, subtitle) = match self.tab {
            ConfigTab::General => (
                "General",
                "Frame rate, windows, the visuals shown, and shortcuts.",
            ),
            ConfigTab::Audio => ("Audio", "What the meters listen to."),
            ConfigTab::Bar => ("Bar", "A strip of the screen kept for the meters."),
            ConfigTab::Appearance => ("Appearance", "Themes and colors, for every visual at once."),
            ConfigTab::Layouts => (
                "Layouts",
                "Rows of visuals saved by name, to put back in one click.",
            ),
            // The app draws a visual's page; this one only shows until its panel opens.
            ConfigTab::Visual(id) => {
                let settings = self.settings.borrow();
                let instance = settings.data.visuals.row(self.edited_mode).instance(id);
                (
                    instance.map_or("Visual", |instance| instance.kind.label()),
                    "",
                )
            }
        };
        let cards: Element<'_, ConfigMessage> = match self.tab {
            ConfigTab::General => column![
                self.render_global_card(),
                self.render_visuals_card(bar_outputs.is_some()),
                render_shortcuts_card(),
            ]
            .spacing(theme::SECTION_GAP)
            .into(),
            ConfigTab::Audio => self.render_capture_card().into(),
            ConfigTab::Bar => match bar_outputs {
                Some(outputs) => self.render_bar_card(outputs).into(),
                None => card("Bar Mode", note("Bar mode is not available here.")).into(),
            },
            ConfigTab::Appearance => self.render_appearance_card().into(),
            ConfigTab::Layouts => self.render_layouts_card(prompt, can_restore).into(),
            ConfigTab::Visual(_) => column![].into(),
        };
        let content =
            column![page_header(title, subtitle, None), cards].spacing(theme::SECTION_GAP);
        self.scroll
            .vertical(page_body(content), ConfigMessage::Scrolled)
    }

    /// A compact two-segment switch for the row being edited.
    fn row_switch(&self) -> Element<'_, ConfigMessage> {
        let segment = |label: &'static str, mode: RowMode| -> Element<'_, ConfigMessage> {
            let selected = self.edited_mode == mode;
            button(
                text(label)
                    .size(theme::BODY_TEXT_SIZE)
                    .width(Length::Fill)
                    .align_x(iced::alignment::Horizontal::Center),
            )
            .width(Length::Fill)
            .padding([5, 8])
            .style(move |theme: &iced::Theme, status| theme::sidebar_item(theme, selected, status))
            .on_press(ConfigMessage::EditRow(mode))
            .into()
        };
        container(
            row![
                segment("Bar", RowMode::Bar),
                segment("Window", RowMode::Window)
            ]
            .spacing(2),
        )
        .padding([0, 0])
        .into()
    }

    /// "+ Add a visual", and under it, once opened, the six kinds to pick from.
    fn add_visual_entry(&self) -> Element<'_, ConfigMessage> {
        let add = button(
            text("+ Add a visual")
                .size(theme::BODY_TEXT_SIZE)
                .wrapping(iced::widget::text::Wrapping::None),
        )
        .width(Length::Fill)
        .padding([7, 8])
        .style(|theme: &iced::Theme, status| theme::sidebar_item(theme, false, status))
        .on_press(ConfigMessage::ToggleAddList);
        let mut list = column![add].spacing(2);
        if self.add_list_open {
            for &kind in VisualKind::ALL {
                list = list.push(
                    button(text(kind.label()).size(theme::BODY_TEXT_SIZE))
                        .width(Length::Fill)
                        .padding([5, 8])
                        .style(|theme: &iced::Theme, status| {
                            theme::sidebar_item(theme, false, status)
                        })
                        .on_press(ConfigMessage::AddVisual(kind)),
                );
            }
        }
        container(list).padding([6, 0]).into()
    }

    /// The top of a visual's page: its name, what opens it, and whether it shows.
    pub(in crate::ui) fn visual_header(&self, id: InstanceId) -> Element<'_, ConfigMessage> {
        let settings = self.settings.borrow();
        let row = settings.data.visuals.row(self.edited_mode);
        // From the settings, so an instance of the row not on screen has its switch too.
        let enabled = row.instance(id).is_some_and(|instance| instance.enabled);
        let switch = toggle("Enabled", enabled, move |enabled| {
            ConfigMessage::VisualToggled { id, enabled }
        });
        let name = instance_names(row).remove(&id);
        let hint = if self.edited_mode == settings.data.row_mode() {
            "Right click this visual to open this page."
        } else {
            "In the row of the other mode, which is not on screen."
        };
        page_header(name.unwrap_or_default(), hint, Some(switch.into()))
    }

    fn render_capture_card(&self) -> container::Container<'_, ConfigMessage> {
        let mode = self.settings.borrow().data.capture_mode;
        let content = form!(
            pick("Mode", CaptureMode::ALL, mode, ConfigMessage::CaptureModeChanged);
            match mode {
                CaptureMode::Applications => self.render_applications_section(),
                CaptureMode::Device => self.render_device_section().into(),
            };
        );
        card("Audio Capture", content)
    }

    fn render_applications_section(&self) -> Element<'_, ConfigMessage> {
        let applications = self
            .capture_view
            .as_ref()
            .map_or_default(|view| view.applications.as_slice());
        let settings = self.settings.borrow();
        let disabled = &settings.data.disabled_streams;
        let (empty_status, empty_message) = if self.capture_view.is_some() {
            (
                "none detected",
                "No audio applications detected. Launch something to see it here.",
            )
        } else {
            ("unavailable", REGISTRY_UNAVAILABLE_MESSAGE)
        };
        let summary = || {
            let disabled_count = applications
                .iter()
                .filter(|application| disabled.contains(&application.identity))
                .count();
            let status = if applications.is_empty() {
                empty_status.to_owned()
            } else {
                format!("{} total", applications.len())
            };
            let muted = (disabled_count > 0).then(|| format!("{disabled_count} disabled"));
            [Some(status), muted].into_iter().flatten().map(chip)
        };
        let body = || -> Element<'_, _> {
            if applications.is_empty() {
                return text(empty_message).size(theme::BODY_TEXT_SIZE).into();
            }
            toggle_grid(applications.iter().map(|application| {
                let enabled = !disabled.contains(&application.identity);
                let paused = if application.active { "" } else { " (paused)" };
                let message = ConfigMessage::ToggleChanged {
                    identity: application.identity.clone(),
                    enabled: !enabled,
                };
                (format!("{}{paused}", application.label), enabled, message)
            }))
            .into()
        };
        self.disclosure
            .card("Applications", summary, ConfigMessage::ToggleSection, body)
            .into()
    }

    fn render_device_section(&self) -> Column<'_, ConfigMessage> {
        let Some(view) = &self.capture_view else {
            return column![note(REGISTRY_UNAVAILABLE_MESSAGE)];
        };
        let choices = self.device_choices(view);
        let selected_token = self.settings.borrow().data.last_device_name.clone();
        let selected = choices
            .iter()
            .find(|opt| opt.selection == selected_token)
            .cloned();
        let picker = pick_list(choices, selected, |opt| {
            ConfigMessage::CaptureDeviceChanged(opt.selection)
        })
        .text_size(theme::BODY_TEXT_SIZE)
        .width(Length::Fill);

        column![
            container(picker).width(Length::Fill).clip(true),
            note("Direct device capture. Per-application taps disabled."),
        ]
        .spacing(6)
    }

    fn render_appearance_card(&self) -> container::Container<'_, ConfigMessage> {
        let active = self.settings.borrow().active_theme().cloned();
        let body = || {
            let selected = ThemeChoice(active.clone());
            let picker = pick_list(self.theme_choices.as_slice(), Some(selected), |choice| {
                ConfigMessage::ThemeChanged(choice.0)
            })
            .text_size(theme::BODY_TEXT_SIZE)
            .width(Length::Fill);

            let save = active.clone().map(ConfigMessage::SaveTheme);
            let save_btn = action_button("Save", save).padding([4, 8]);

            let save_as_input = text_input("New theme name...", &self.save_theme_name)
                .on_input(ConfigMessage::ThemeNameInput)
                .size(theme::BODY_TEXT_SIZE)
                .width(Length::Fill);
            let save_as = ThemeName::new(&self.save_theme_name).map(ConfigMessage::SaveTheme);
            let save_as_btn = action_button("Save as", save_as).padding([4, 8]);

            let recipe = self.settings.borrow().theme().recipe.clone();
            let colors = match recipe {
                Some(recipe) => self.render_recipe(&recipe),
                None => column![
                    self.bg_palette.view().map(ConfigMessage::BgPalette),
                    row![
                        note("Set a background and accent, and every visual follows.")
                            .width(Length::Fill),
                        action_button("Create from colors", Some(ConfigMessage::CreateRecipe)),
                    ]
                    .spacing(theme::CONTROL_GAP)
                    .align_y(Vertical::Center),
                ]
                .spacing(theme::CONTROL_GAP),
            };
            #[cfg(windows)]
            let fl_studio = Some(self.render_fl_studio());
            #[cfg(not(windows))]
            let fl_studio: Option<Column<'_, ConfigMessage>> = None;
            form!(
                row![picker, save_btn].spacing(theme::CONTROL_GAP);
                row![save_as_input, save_as_btn].spacing(theme::CONTROL_GAP);
                fl_studio;
                colors;
            )
        };
        card("Appearance", body())
    }

    /// "Random layout" and "Restore previous layout" (greyed without `can_restore`), then
    /// the layouts under their groups, each with its sketch, Apply and, for the user's own,
    /// Rename and Delete; under them the name field and "Save current layout as…". A
    /// pending delete asks in its layout's line, a pending replace under the field.
    fn render_layouts_card<'a>(
        &'a self,
        prompt: Option<LayoutPrompt<'a>>,
        can_restore: bool,
    ) -> container::Container<'a, ConfigMessage> {
        let settings = self.settings.borrow();
        let mode = settings.data.row_mode();
        // From the settings at each view, so a mode switch shows at once.
        let frame = schematic_frame(&settings.data, &self.monitors);
        drop(settings);
        let restore = can_restore.then_some(ConfigMessage::RestorePreviousLayout);
        let actions = row![
            action_button("Random layout", Some(ConfigMessage::RandomLayout)),
            action_button("Restore previous layout", restore),
        ]
        .spacing(theme::CONTROL_GAP);
        let deleting = match prompt {
            Some(LayoutPrompt::Delete(name)) => Some(name),
            _ => None,
        };
        let is_deleting = |entry: &LayoutEntry| {
            deleting.is_some_and(|name| name.to_lowercase() == entry.layout.name.key())
        };
        // A delete whose layout this list does not hold asks under the list instead.
        let unlisted = deleting.filter(|_| !self.layouts.iter().any(is_deleting));
        let mut list = column![].spacing(2);
        for (group, entries) in grouped(&self.layouts, mode) {
            list = list.push(group_heading(group.label()));
            for (index, entry) in entries.into_iter().enumerate() {
                list = list.push(Self::layout_line(entry, index, frame, is_deleting(entry)));
            }
        }

        let name = &self.save_layout_name;
        let save = can_save_layout(name).then(|| match self.renaming {
            Some(_) => ConfigMessage::ConfirmRename(name.clone()),
            None => ConfigMessage::SaveLayout(name.clone()),
        });
        let input = text_input("Layout name", name)
            .id(LAYOUT_NAME_INPUT)
            .on_input(ConfigMessage::LayoutNameInput)
            .on_submit_maybe(save.clone())
            .size(theme::BODY_TEXT_SIZE)
            .width(Length::Fill);
        let label = if self.renaming.is_some() {
            "Save"
        } else {
            "Save current layout as…"
        };
        let save_btn = action_button(label, save).padding([4, 8]);
        let cancel_btn = self
            .renaming
            .is_some()
            .then(|| action_button("Cancel", Some(ConfigMessage::CancelRename)).padding([4, 8]));
        let replace = match prompt {
            Some(LayoutPrompt::Replace(name)) => Some(confirm_line(
                format!("Replace \"{name}\"?"),
                "Replace",
                ConfigMessage::ConfirmLayoutReplace,
            )),
            _ => None,
        };
        card(
            "Layouts",
            form!(
                actions;
                list;
                unlisted.map(delete_confirm);
                row![input, save_btn, cancel_btn].spacing(theme::CONTROL_GAP);
                replace;
            ),
        )
    }

    /// One layout of the page, the `index`th of its group: its name over its sketch in a
    /// `frame`, the modes it fits, Apply, and for the user's own Rename and Delete; while
    /// `deleting` it, the delete's question instead of the buttons.
    fn layout_line<'a>(
        entry: &'a LayoutEntry,
        index: usize,
        frame: Size,
        deleting: bool,
    ) -> Element<'a, ConfigMessage> {
        let name = entry.layout.name.as_str();
        let about = column![
            text(name).size(theme::BODY_TEXT_SIZE),
            layout_schematic(&entry.layout.row, frame),
        ]
        .spacing(4)
        .width(Length::Fill);
        let mut line = row![about, chip(fits_mark(entry.layout.fits))]
            .spacing(theme::CONTROL_GAP)
            .align_y(Vertical::Center);
        if deleting {
            line = line.push(delete_confirm(name));
        } else {
            let apply = ConfigMessage::ApplyLayout(name.to_owned());
            line = line.push(action_button("Apply", Some(apply)).padding([4, 8]));
            if matches!(entry.source, LayoutSource::Own(_)) {
                let delete = ConfigMessage::DeleteLayout(name.to_owned());
                let rename = ConfigMessage::RenameLayout(name.to_owned());
                line = line.push(action_button("Rename", Some(rename)).padding([4, 8]));
                line = line.push(action_button("Delete", Some(delete)).padding([4, 8]));
            }
        }
        let striped = index.is_multiple_of(2);
        container(line)
            .padding([5, 8])
            .width(Length::Fill)
            .style(move |theme: &iced::Theme| theme::stripe(theme, striped))
            .into()
    }

    fn render_global_card(&self) -> container::Container<'_, ConfigMessage> {
        use ConfigMessage::{
            AlwaysOnTopToggled as OnTop, DecorationsToggled as Decorations,
            VisualFrameRateChanged as FrameRate,
        };
        let data = &self.settings.borrow().data;
        let frame_rate = data.visual_frame_rate;
        let frame_rate = pick("Frame rate", VisualFrameRate::ALL, frame_rate, FrameRate);
        let decorations = toggle("Window decorations", data.decorations, Decorations);
        let on_top = toggle("Always on top", data.always_on_top, OnTop);
        let actions = row![
            action_button("Reset layout", Some(ConfigMessage::ResetLayout)),
            action_button("Quit (q, q)", Some(ConfigMessage::Quit)),
        ]
        .spacing(theme::CONTROL_GAP);
        card(
            "Global",
            form!(
                split(frame_rate, decorations).align_y(Vertical::Center);
                split(on_top, actions).align_y(Vertical::Center);
            ),
        )
    }

    fn render_recipe(&self, recipe: &ThemeRecipe) -> Column<'_, ConfigMessage> {
        let style = pick(
            "Style",
            ThemeStyle::ALL,
            recipe.style,
            ConfigMessage::RecipeStyle,
        );
        let (hint, other) = match recipe.style {
            ThemeStyle::Audio => (
                "Audio: meters keep their usual colors, the rest takes yours.",
                "In design style instead:",
            ),
            ThemeStyle::Design => (
                "Design: every visual takes your colors, still readable.",
                "In audio style instead:",
            ),
        };
        let exception = |kind: VisualKind| {
            let on = recipe.exceptions.contains(&kind);
            toggle(kind.label(), on, move |on| {
                ConfigMessage::RecipeException(kind, on)
            })
        };
        // Two per row, like the other cards' controls.
        let grid = column(VisualKind::ALL.chunks(2).map(|pair| match *pair {
            [left, right] => split(exception(left), exception(right)).into(),
            [single] => split(exception(single), text("")).into(),
            _ => text("").into(),
        }))
        .spacing(theme::CONTROL_GAP);
        column![
            self.recipe_palette.view().map(ConfigMessage::RecipePalette),
            style,
            note(hint),
            note(other),
            grid,
        ]
        .spacing(theme::CONTROL_GAP)
    }

    pub(in crate::ui) fn show_background(&mut self) {
        let settings = self.settings.borrow();
        let background = settings.resolved_theme().background;
        let background = background.map_or(theme::BG_BASE, Color::from);
        let recipe = settings.theme().recipe.clone();
        drop(settings);
        if let Some(recipe) = recipe {
            let [_, _, accent2] = recipe_defaults();
            self.recipe_palette.set_colors([
                recipe.background.into(),
                recipe.accent.into(),
                recipe.accent2.map_or(accent2, Color::from),
            ]);
        }
        self.bg_palette.set_colors([background]);
        self.window_themes = theme::window_themes(background);
    }

    pub(in crate::ui) fn refresh_theme_choices(&mut self) {
        self.theme_choices = self.settings.borrow().themes();
        #[cfg(windows)]
        {
            self.fl_themes = crate::persistence::flstudio::find();
        }
    }

    #[cfg(windows)]
    fn render_fl_studio(&self) -> Column<'_, ConfigMessage> {
        let mut choices = Vec::new();
        if self.fl_themes.active.is_some() {
            choices.push(FlChoice::Active);
        }
        choices.extend(self.fl_themes.saved.keys().cloned().map(FlChoice::Named));
        if choices.is_empty() {
            return column![note("No FL Studio themes found.")];
        }
        let selected = if choices.contains(&self.fl_choice) {
            self.fl_choice.clone()
        } else {
            choices[0].clone()
        };
        let picker = pick_list(choices, Some(selected), ConfigMessage::FlThemePicked)
            .text_size(theme::BODY_TEXT_SIZE)
            .width(Length::Fill);
        let import = action_button("Import", Some(ConfigMessage::ImportFlTheme)).padding([4, 8]);
        let follow = self.settings.borrow().data.follow_fl_theme;
        let showing = self.settings.borrow().overlay_active();
        let status = if showing {
            "FL Studio is open: the meters show its theme. Yours below comes back \
             when FL is minimized or closed."
        } else if follow {
            "The meters show FL Studio's theme whenever FL is open, and yours otherwise."
        } else {
            "Tick to show FL Studio's theme whenever FL is open, and yours otherwise."
        };
        column![
            row![
                text("FL Studio").size(theme::BODY_TEXT_SIZE),
                picker,
                import
            ]
            .spacing(theme::CONTROL_GAP)
            .align_y(Vertical::Center),
            toggle(
                "Show FL Studio's theme while FL is open",
                follow,
                ConfigMessage::FollowFlToggled
            ),
            note(status),
        ]
        .spacing(theme::CONTROL_GAP)
    }

    #[cfg(windows)]
    fn import_fl_theme(&mut self) {
        use crate::persistence::flstudio;
        let (path, name) = match &self.fl_choice {
            FlChoice::Active => (
                self.fl_themes.active.clone(),
                "FL Studio (active)".to_owned(),
            ),
            FlChoice::Named(name) => (
                self.fl_themes.saved.get(name).cloned(),
                format!("FL - {name}"),
            ),
        };
        let mut theme = path.and_then(|path| flstudio::load(&path, &name));
        // FL shows the active theme: its real top bar colour beats any estimate.
        if self.fl_choice == FlChoice::Active
            && let (Some(theme), Some(color)) = (theme.as_mut(), crate::ui::app::fl_toolbar_color())
        {
            flstudio::set_background(theme, color);
        }
        if let (Some(theme), Some(name)) = (theme, ThemeName::new(&name)) {
            self.settings.import_theme(name, theme);
            self.refresh_theme_choices();
        }
    }

    fn render_bar_card(&self, outputs: &BarOutputs) -> container::Container<'_, ConfigMessage> {
        use ConfigMessage::{
            BarAlignmentChanged as Alignment, BarHeightChanged, BarModeToggled, BarMonitorChanged,
        };
        let bar = &self.settings.borrow().data.bar;
        let mut content = form!(toggle("Enabled", bar.enabled, BarModeToggled););
        if bar.enabled {
            let height = bar.height.get();
            let (monitors, selected) = outputs.choices(bar.monitor.as_deref());
            let status = matches!(selected, BarMonitorOption::Disconnected(_)).then(|| {
                outputs.current_name().map_or_else(
                    || "Finding a fallback...".into(),
                    |current| format!("Fallback: {current}"),
                )
            });
            let monitor = pick("Monitor", monitors, selected, |choice| {
                BarMonitorChanged(choice.monitor())
            });
            let alignment = pick("Alignment", BarAlignment::ALL, bar.alignment, Alignment);
            let height_range = SliderRange::new(BarHeight::MIN as f32, BarHeight::MAX as f32, 1.0);
            let height_slider = slider!(
                "Height",
                height as f32,
                height_range,
                |value| BarHeightChanged(value.round() as u32),
                format!("{height} px")
            );
            content = content
                .push(split(monitor, alignment))
                .push(status.map(|status| note(status).width(Length::Fill)))
                .push(height_slider);
        }
        card("Bar Mode", content)
    }

    fn render_visuals_card(&self, has_bar: bool) -> container::Container<'_, ConfigMessage> {
        let settings = self.settings.borrow();
        let row = settings.data.visuals.row(self.edited_mode);
        let mut names = instance_names(row);
        let grid = toggle_grid(row.instances.iter().map(|instance| {
            let message = ConfigMessage::VisualToggled {
                id: instance.id,
                enabled: !instance.enabled,
            };
            let name = names.remove(&instance.id).unwrap_or_default();
            (name, instance.enabled, message)
        }));
        let title = visuals_title("Visuals", has_bar.then_some(self.edited_mode));
        card(title, grid)
    }

    fn device_choices(&self, view: &CaptureView) -> Vec<DeviceOption> {
        let mut choices = vec![DeviceOption {
            label: Arc::from(format!(
                "{DEFAULT_DEVICE_LABEL} - {}",
                view.default_sink.as_deref().unwrap_or("(none)")
            )),
            selection: None,
        }];
        choices.extend(view.devices.iter().map(|token| DeviceOption {
            label: Arc::clone(token),
            selection: Some(Arc::clone(token)),
        }));
        if let Some(token) = &self.settings.borrow().data.last_device_name
            && !choices
                .iter()
                .any(|choice| choice.selection.as_ref() == Some(token))
        {
            choices.push(DeviceOption {
                label: Arc::from(format!("{token} (unavailable)")),
                selection: Some(Arc::clone(token)),
            });
        }
        choices
    }

    pub(in crate::ui) fn dispatch_capture_config(&self) {
        if !self
            .capture
            .configure(self.settings.borrow().data.capture_config())
        {
            tracing::error!("[ui] PipeWire capture backend is unavailable");
        }
    }
}

/// `question`, with a button that says yes and one that cancels.
fn confirm_line<'a>(
    question: String,
    yes: &'a str,
    on_yes: ConfigMessage,
) -> iced::widget::Row<'a, ConfigMessage> {
    row![
        note(question),
        action_button(yes, Some(on_yes)).padding([4, 8]),
        action_button("Cancel", Some(ConfigMessage::CancelLayoutConfirm)).padding([4, 8]),
    ]
    .spacing(theme::CONTROL_GAP)
    .align_y(Vertical::Center)
}

/// A group's heading in a list, like the shortcuts' groups.
fn group_heading<'a>(label: &'a str) -> Element<'a, ConfigMessage> {
    container(note(label))
        .padding(iced::Padding {
            top: 8.0,
            bottom: 2.0,
            ..iced::Padding::ZERO
        })
        .into()
}

/// `Delete "<name>"?` with Delete and Cancel.
fn delete_confirm(name: &str) -> iced::widget::Row<'_, ConfigMessage> {
    let question = format!("Delete \"{name}\"?");
    confirm_line(question, "Delete", ConfigMessage::ConfirmLayoutDelete)
}

fn note<'a>(content: impl IntoFragment<'a>) -> Text<'a> {
    text(content)
        .size(theme::BODY_TEXT_SIZE)
        .style(theme::weak_text_style)
}

/// On/off switches, two per row. Each message already flips its item.
fn toggle_grid<'a>(
    items: impl Iterator<Item = (String, bool, ConfigMessage)>,
) -> Column<'a, ConfigMessage> {
    let switches: Vec<Element<'a, ConfigMessage>> = items
        .map(|(name, enabled, message)| toggle(name, enabled, move |_| message.clone()).into())
        .collect();
    let mut rows = column![].spacing(theme::CONTROL_GAP);
    let mut switches = switches.into_iter();
    while let Some(left) = switches.next() {
        let right: Element<'a, ConfigMessage> = switches.next().unwrap_or_else(|| text("").into());
        rows = rows.push(split(left, right));
    }
    rows
}

fn recipe_defaults() -> [Color; 3] {
    crate::visuals::palettes::recipe::COLORS
}

/// An FL Studio theme to import.
#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlChoice {
    /// Whatever FL Studio uses now.
    Active,
    Named(String),
}

#[cfg(windows)]
impl std::fmt::Display for FlChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Active => f.write_str("Active theme"),
            Self::Named(name) => f.write_str(name),
        }
    }
}

#[cfg(windows)]
const RIGHT_CLICK: &str = "Menu of the visual under the pointer";
#[cfg(not(windows))]
const RIGHT_CLICK: &str = "Settings of the visual under the pointer";

/// Every keyboard shortcut and mouse gesture, by where it applies: the action
/// first, its keys as a keycap at the end of a striped row, so the eye keeps
/// to its line.
const SHORTCUTS: [(&str, &[(&str, &str)]); 4] = [
    (
        "Everywhere",
        &[
            ("Open or close these settings", "Ctrl+Shift+H"),
            ("Edit the layout", "Ctrl+L"),
            ("Undo a layout change", "Ctrl+Z"),
            (RIGHT_CLICK, "Right click"),
            ("Pause or resume the meters", "P"),
            (
                "Pop out the hovered visual, or dock a pop-out",
                "Ctrl+Space",
            ),
            ("Quit", "Q, Q"),
        ],
    ),
    (
        "Windows and bar",
        &[
            (
                "Move a borderless window, or resize it near an edge",
                "Alt + drag",
            ),
            ("Change the bar's height", "Drag its inner edge"),
            (
                "Rearrange visuals, while these settings are open",
                "Drag a visual",
            ),
        ],
    ),
    (
        "Spectrogram",
        &[
            ("Show frequency, note and time", "Hold click"),
            ("Zoom the frequency axis", "Ctrl + scroll"),
            ("Pan while zoomed", "Ctrl + drag"),
        ],
    ),
    ("Loudness", &[("Reset integrated LUFS", "Double click")]),
];

fn render_shortcuts_card<'a>() -> container::Container<'a, ConfigMessage> {
    let mut content = column![].spacing(2);
    for (group, shortcuts) in SHORTCUTS {
        content = content.push(group_heading(group));
        for (index, &(action, keys)) in shortcuts.iter().enumerate() {
            let line = row![
                text(action).size(theme::BODY_TEXT_SIZE).width(Length::Fill),
                keycap(keys),
            ]
            .spacing(theme::CONTROL_GAP)
            .align_y(Vertical::Center);
            let striped = index % 2 == 0;
            content = content.push(
                container(line)
                    .padding([5, 8])
                    .width(Length::Fill)
                    .style(move |theme: &iced::Theme| theme::stripe(theme, striped)),
            );
        }
    }
    card("Shortcuts and gestures", content)
}

/// Keys drawn like a key on a keyboard.
fn keycap<'a>(keys: &'a str) -> Element<'a, ConfigMessage> {
    container(text(keys).size(theme::SMALL_TEXT_SIZE))
        .padding([2, 8])
        .style(theme::keycap)
        .into()
}

/// A page's title, a line on what it holds, and an optional control on the right.
fn page_header<'a>(
    title: impl IntoFragment<'a>,
    subtitle: &'a str,
    trailing: Option<Element<'a, ConfigMessage>>,
) -> Element<'a, ConfigMessage> {
    let mut heading = column![text(title).size(theme::PAGE_TITLE_SIZE)].spacing(4);
    if !subtitle.is_empty() {
        heading = heading.push(note(subtitle));
    }
    container(
        row![heading.width(Length::Fill), trailing]
            .spacing(theme::CONTROL_GAP)
            .align_y(Vertical::Center),
    )
    .padding(iced::Padding {
        bottom: 6.0,
        ..iced::Padding::ZERO
    })
    .into()
}

/// A visuals heading, told apart by row only where both rows exist.
fn visuals_title(base: &str, row: Option<RowMode>) -> String {
    let Some(row) = row else {
        return base.to_owned();
    };
    let name = match row {
        RowMode::Bar => "Bar",
        RowMode::Window => "Window",
    };
    let name = if base.chars().all(char::is_uppercase) {
        name.to_uppercase()
    } else {
        name.to_owned()
    };
    format!("{base} \u{2014} {name}")
}

#[cfg(test)]
mod title_tests {
    use super::*;

    #[test]
    fn the_visuals_headings_name_the_row_only_when_there_are_two() {
        let title = visuals_title;
        assert_eq!(title("VISUALS", None), "VISUALS");
        assert_eq!(title("VISUALS", Some(RowMode::Bar)), "VISUALS \u{2014} BAR");
        assert_eq!(
            title("VISUALS", Some(RowMode::Window)),
            "VISUALS \u{2014} WINDOW"
        );
        assert_eq!(title("Visuals", None), "Visuals");
        assert_eq!(title("Visuals", Some(RowMode::Bar)), "Visuals \u{2014} Bar");
        assert_eq!(
            title("Visuals", Some(RowMode::Window)),
            "Visuals \u{2014} Window"
        );
    }
}

#[cfg(test)]
mod layouts_page_tests {
    use super::*;

    #[test]
    fn the_layouts_tab_follows_appearance() {
        for has_bar in [true, false] {
            let tabs: Vec<_> = page_entries(has_bar).into_iter().map(|(_, t)| t).collect();
            assert!(
                tabs.ends_with(&[ConfigTab::Appearance, ConfigTab::Layouts]),
                "{tabs:?}"
            );
            assert_eq!(tabs[0], ConfigTab::General);
        }
        let labels: Vec<_> = page_entries(true).into_iter().map(|(l, _)| l).collect();
        assert_eq!(
            labels,
            ["General", "Audio", "Bar", "Appearance", "Layouts"],
            "the visual pages come after these"
        );
    }

    fn monitor(name: &str, primary: bool, width: u32) -> MonitorWidth {
        MonitorWidth {
            name: name.to_owned(),
            primary,
            width,
        }
    }

    #[test]
    fn the_schematic_frame_follows_the_mode() {
        let monitors = [monitor("A", true, 2560), monitor("B", false, 1920)];
        let mut data = UiSettings::default();
        data.bar.enabled = true;
        data.bar.height = BarHeight::must(90);
        let frame = schematic_frame;

        data.bar.monitor = Some("B".to_owned());
        assert_eq!(frame(&data, &monitors), Size::new(1920.0, 90.0));
        data.bar.monitor = None;
        assert_eq!(frame(&data, &monitors), Size::new(2560.0, 90.0));
        data.bar.monitor = Some("Gone".to_owned());
        assert_eq!(frame(&data, &monitors), Size::new(2560.0, 90.0));
        let no_primary = [monitor("A", false, 2560), monitor("B", false, 1920)];
        assert_eq!(frame(&data, &no_primary), Size::new(1920.0, 90.0));

        data.bar.enabled = false;
        data.main_window.width = 1100;
        data.main_window.height = 480;
        assert_eq!(frame(&data, &monitors), Size::new(1100.0, 480.0));
    }

    #[test]
    fn schematic_sizes_keep_proportions_within_bounds() {
        let window = schematic_size(Size::new(1200.0, 520.0));
        assert_eq!(window.height, 72.0);
        assert!((window.width - 166.15).abs() < 0.01, "{window:?}");
        // A thin bar's sketch is floored, so a label fits in its blocks.
        let bar = schematic_size(Size::new(1920.0, 100.0));
        assert_eq!(bar, Size::new(240.0, 14.0));
    }

    #[test]
    fn save_is_disabled_for_a_blank_name() {
        assert!(!can_save_layout(""));
        assert!(!can_save_layout("   \t"));
        assert!(can_save_layout("Reel EDM"));
        assert!(can_save_layout("  a  "));
    }

    #[test]
    fn the_marks_name_the_modes_a_layout_fits() {
        assert_eq!(fits_mark(Fits::Bar), "Bar");
        assert_eq!(fits_mark(Fits::Window), "Window");
        assert_eq!(fits_mark(Fits::Both), "Bar + Window");
    }
}
