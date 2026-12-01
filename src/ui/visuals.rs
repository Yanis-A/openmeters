// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

use crate::domain::visuals::{InstanceId, VisualKind};
use crate::persistence::settings::{SettingsHandle, VisualRow};
use crate::ui::config::instance_names;
use crate::ui::theme;
use crate::ui::widgets::pane_grid::{self, Content as PaneContent, Editing, Pane, WidthCap};
use crate::visuals::registry::{VisualContent, VisualSlot};
use iced::advanced::text::Renderer as TextRenderer;
use iced::widget::text::Wrapping;
use iced::widget::{MouseArea, button, container, mouse_area, row, text};
use iced::{Element, Length};
use std::sync::OnceLock;

const ADD_LABEL: &str = "+ Add";
const DONE_LABEL: &str = "Done";
/// Between the kind chips, and between "+ Add" and "Done".
const KIND_SPACING: f32 = 4.0;
const CHIP_SPACING: f32 = 6.0;
/// Layout mode's chips keep this far from the window's edges, and in a bar from its
/// right end and its edge away from the resize handle.
pub(in crate::ui) const WINDOW_CHIPS_INSET: [u16; 2] = [8, 8];
pub(in crate::ui) const BAR_CHIPS_INSET: [u16; 2] = [2, 8];
/// Between the row and the chips at a bar's right end.
const BAR_CHIPS_GAP: f32 = 4.0;

#[derive(Debug, Clone)]
pub enum VisualsMessage {
    /// A block dropped at its final position among the row's docked blocks.
    PaneDropped(Pane, usize),
    PaneResized(pane_grid::ResizeWidths),
    PaneHovered(Option<Pane>),
    // The block's menu (right click).
    SettingsRequested(InstanceId),
    // The instance's settings page (the strip's Settings button).
    OpenSettings(InstanceId),
    DuplicateRequested(InstanceId),
    RemoveRequested(InstanceId),
    // "+ Add": shows or hides the kinds a new visual can be.
    ToggleAddList,
    // A kind chip pressed: it is carried until let go.
    KindPressed(VisualKind),
    // Let go over a kind chip; over the one pressed, that is a click.
    KindReleased(VisualKind),
    // The carried kind let go off the row, or the pointer left the window.
    KindDragCancelled,
    /// A new visual of the kind at its position among the docked blocks; `None` puts it last.
    AddRequested(VisualKind, Option<usize>),
}

/// What the grid may do: outside layout mode it has no strips, no drag and no dividers.
fn grid_handlers(layout_mode: bool) -> Option<Editing<VisualsMessage>> {
    layout_mode.then_some(Editing {
        on_drop: VisualsMessage::PaneDropped,
        on_resize: VisualsMessage::PaneResized,
        on_duplicate: VisualsMessage::DuplicateRequested,
        on_settings: VisualsMessage::OpenSettings,
        on_remove: VisualsMessage::RemoveRequested,
    })
}

/// Where a kind stops gaining from extra width; the stretchy kinds never do.
fn width_cap(kind: VisualKind) -> Option<WidthCap> {
    match kind {
        VisualKind::Stereometer => Some(WidthCap::PerHeight(1.5)),
        // Loudness: 28 px of dB labels + 40 px of bars at its default 140 px basis + 72 px of value labels.
        VisualKind::Loudness => Some(WidthCap::Fixed(140.0)),
        _ => None,
    }
}

/// The largest width worth giving a visual of `kind` in a block `height` tall.
#[cfg_attr(not(test), allow(dead_code))]
fn useful_width(kind: VisualKind, height: f32) -> Option<f32> {
    width_cap(kind).map(|cap| cap.resolve(height))
}

/// What letting go of a carried `kind` says: added where it landed, or nothing.
fn carried_kind(kind: VisualKind, at: Option<usize>) -> VisualsMessage {
    match at {
        Some(at) => VisualsMessage::AddRequested(kind, Some(at)),
        None => VisualsMessage::KindDragCancelled,
    }
}

/// A kind's name on its chip, short enough for a row of six in a bar.
fn short_label(kind: VisualKind) -> &'static str {
    match kind {
        VisualKind::Spectrum => "Spectrum",
        kind => kind.label(),
    }
}

fn chip_padding(compact: bool) -> [u16; 2] {
    if compact { [1, 6] } else { [2, 8] }
}

fn chip_text_size(compact: bool) -> f32 {
    if compact {
        theme::SMALL_TEXT_SIZE
    } else {
        theme::BODY_TEXT_SIZE
    }
}

/// The width of a layout chip labelled `label`: its text measured as the text widget
/// measures it, and its padding.
fn chip_width(label: &str, compact: bool) -> f32 {
    use iced::advanced::text::{self as core_text, Paragraph as _};
    let paragraph = <iced::Renderer as TextRenderer>::Paragraph::with_text(core_text::Text {
        content: label,
        bounds: iced::Size::INFINITE,
        size: iced::Pixels(chip_text_size(compact)),
        line_height: core_text::LineHeight::default(),
        font: iced::Font::default(),
        align_x: core_text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: core_text::Shaping::default(),
        wrapping: Wrapping::None,
    });
    paragraph.min_bounds().width + 2.0 * f32::from(chip_padding(compact)[1])
}

/// How much of a bar's right end layout mode leaves its "+ Add" and "Done" chips: their
/// width, their inset from the end, and a gap before the row. The kinds "+ Add" lists
/// may run on over the row.
pub(in crate::ui) fn bar_chips_reserve() -> f32 {
    static RESERVE: OnceLock<f32> = OnceLock::new();
    *RESERVE.get_or_init(|| {
        let chips = chip_width(ADD_LABEL, true) + CHIP_SPACING + chip_width(DONE_LABEL, true);
        chips + f32::from(BAR_CHIPS_INSET[1]) + BAR_CHIPS_GAP
    })
}

/// Layout mode's chips: the kinds when `open`, "+ Add" and "Done". `compact` makes them
/// fit a thin bar.
pub(in crate::ui) fn layout_chips<'a, M, R>(
    open: bool,
    adding: Option<VisualKind>,
    compact: bool,
    visuals: fn(VisualsMessage) -> M,
    done: M,
) -> Element<'a, M, iced::Theme, R>
where
    M: Clone + 'a,
    R: TextRenderer + 'a,
{
    let add = VisualsPage::add_chips(open, adding, compact).map(visuals);
    row![add, layout_chip(DONE_LABEL, done, compact)]
        .spacing(CHIP_SPACING)
        .align_y(iced::alignment::Vertical::Center)
        .into()
}

/// A kind chip, lit while it is carried, in the look of the buttons beside it.
fn chip_style(theme: &iced::Theme, carried: bool) -> container::Style {
    let style = theme::button_style(theme, carried, button::Status::Active);
    container::Style {
        text_color: Some(style.text_color),
        background: style.background,
        border: style.border,
        shadow: style.shadow,
        ..container::Style::default()
    }
}

/// One of layout mode's buttons ("+ Add", "Done"); `compact` makes it fit a thin bar.
fn layout_chip<'a, M, R>(
    label: &'a str,
    message: M,
    compact: bool,
) -> Element<'a, M, iced::Theme, R>
where
    M: Clone + 'a,
    R: TextRenderer + 'a,
{
    let size = chip_text_size(compact);
    button(text(label).size(size).wrapping(Wrapping::None))
        .padding(chip_padding(compact))
        .style(|theme, status| theme::button_style(theme, false, status))
        .on_press(message)
        .into()
}

pub(in crate::ui) fn visual_area(
    id: InstanceId,
    content: &VisualContent,
) -> MouseArea<'_, VisualsMessage> {
    mouse_area(content.render()).on_right_press(VisualsMessage::SettingsRequested(id))
}

pub struct VisualsPage {
    settings: SettingsHandle,
    panes: Vec<VisualSlot>,
    hovered_pane: Option<Pane>,
}

impl VisualsPage {
    pub fn new(settings: SettingsHandle) -> Self {
        Self {
            settings,
            panes: Vec::new(),
            hovered_pane: None,
        }
    }

    pub fn update(&mut self, message: VisualsMessage) {
        // Row edits are the app's (`UiApp::edit_row`); this page only follows the pointer.
        if let VisualsMessage::PaneHovered(pane) = message {
            self.hovered_pane = pane;
        }
    }

    pub fn hovered_visual(&self) -> Option<InstanceId> {
        self.hovered_pane
            .filter(|&hovered| self.panes.iter().any(|visual| visual.id == hovered))
    }

    /// The row; only in layout mode do its blocks get a strip, a grip and dividers, and
    /// does a kind chip being carried (`adding`) show where it would land. The strips start
    /// `strip_top` px below the row's top edge.
    pub fn view(
        &self,
        layout_mode: bool,
        adding: Option<VisualKind>,
        strip_top: f32,
    ) -> Element<'_, VisualsMessage> {
        let adding = adding.filter(|_| layout_mode);
        if self.panes.is_empty() {
            let empty = container(text("enable some visuals to see them here (Ctrl+Shift+H)"))
                .center(Length::Fill);
            // No row to land in: a kind let go here is let go off the row.
            return match adding {
                Some(_) => mouse_area(empty)
                    .on_release(VisualsMessage::KindDragCancelled)
                    .into(),
                None => empty.into(),
            };
        }

        let names = instance_names(self.settings.borrow().data.current_row());
        let grid = pane_grid::PaneGrid::new(
            &self.panes,
            move |visual| {
                let name = names.get(&visual.id).cloned();
                let content = PaneContent::new(
                    visual.content.render(),
                    visual.min_width,
                    visual.width_basis.get(),
                )
                .max_width(width_cap(visual.kind()))
                .title(name.unwrap_or_else(|| visual.kind().label().to_owned()));
                (visual.id, content)
            },
            grid_handlers(layout_mode),
            VisualsMessage::PaneHovered,
        )
        .on_context(VisualsMessage::SettingsRequested)
        .strip_top(strip_top);
        match adding {
            Some(kind) => Element::new(grid.incoming(move |at| carried_kind(kind, at))),
            None => Element::new(grid),
        }
    }

    /// Layout mode's "+ Add" chip, after the kinds it lists while open. A kind chip
    /// clicked adds that kind at the row's end; pressed and carried onto the row, it
    /// lands where it is let go. `compact` makes the chips fit a thin bar.
    fn add_chips<'a, R: TextRenderer + 'a>(
        open: bool,
        adding: Option<VisualKind>,
        compact: bool,
    ) -> Element<'a, VisualsMessage, iced::Theme, R> {
        let kinds = if open { VisualKind::ALL } else { &[] };
        let kinds = kinds.iter().map(|&kind| {
            let carried = adding == Some(kind);
            let label = text(short_label(kind))
                .size(theme::SMALL_TEXT_SIZE)
                .wrapping(Wrapping::None);
            let chip = container(label)
                .padding(chip_padding(compact))
                .style(move |theme| chip_style(theme, carried));
            mouse_area(chip)
                .on_press(VisualsMessage::KindPressed(kind))
                .on_release(VisualsMessage::KindReleased(kind))
                .interaction(iced::mouse::Interaction::Grab)
                .into()
        });
        let add = layout_chip(ADD_LABEL, VisualsMessage::ToggleAddList, compact);
        row(kinds.chain([add]))
            .spacing(KIND_SPACING)
            .align_y(iced::alignment::Vertical::Center)
            .into()
    }

    /// Whether the row would get its layout-mode handlers for `layout_mode`.
    #[cfg(test)]
    pub(in crate::ui) fn grid_is_editable(layout_mode: bool) -> bool {
        grid_handlers(layout_mode).is_some()
    }

    /// What the grid publishes when block `from`'s grip is pressed and dragged through
    /// `path` (x positions) in a row of `widths`, then released.
    #[cfg(test)]
    pub(in crate::ui) fn drag_in_row(
        ids: &[InstanceId],
        widths: &[f32],
        from: usize,
        path: &[f32],
    ) -> Vec<VisualsMessage> {
        use pane_grid::GridDriver;
        let handlers = grid_handlers(true);
        let mut grid = GridDriver::new(ids, widths, 100.0, handlers, VisualsMessage::PaneHovered);
        grid.press(grid.grip(from));
        for &x in path {
            grid.move_to(iced::Point::new(x, 60.0));
        }
        grid.release();
        grid.into_messages()
    }

    /// What the grid publishes when a `kind` chip, its button held, is carried through
    /// `path` (positions) over a row of `widths`, then let go.
    #[cfg(test)]
    pub(in crate::ui) fn carry_kind_in_row(
        ids: &[InstanceId],
        widths: &[f32],
        kind: VisualKind,
        path: &[(f32, f32)],
    ) -> Vec<VisualsMessage> {
        use pane_grid::GridDriver;
        let handlers = grid_handlers(true);
        let mut grid = GridDriver::new(ids, widths, 100.0, handlers, VisualsMessage::PaneHovered)
            .with_incoming(move |at| carried_kind(kind, at));
        for &(x, y) in path {
            grid.move_to(iced::Point::new(x, y));
        }
        grid.release();
        grid.into_messages()
    }

    /// The docked blocks, in the order the grid shows them.
    pub(in crate::ui) fn pane_ids(&self) -> Vec<InstanceId> {
        self.panes.iter().map(|visual| visual.id).collect()
    }

    /// The position among `row`'s shown instances that puts `id` (`None`: a new one) at
    /// position `to` among the grid's docked blocks: just before the block now there, or
    /// right after the last one. Shown instances the grid lacks (popped out) keep their
    /// place between theirs.
    pub(in crate::ui) fn row_position(
        &self,
        row: &VisualRow,
        id: Option<InstanceId>,
        to: usize,
    ) -> Option<usize> {
        let others: Vec<_> = (self.panes.iter().map(|visual| visual.id))
            .filter(|&pane| Some(pane) != id)
            .collect();
        let shown: Vec<_> = (row.shown().map(|instance| instance.id))
            .filter(|&shown| Some(shown) != id)
            .collect();
        let at = |pane: &InstanceId| shown.iter().position(|shown| shown == pane);
        match others.get(to) {
            Some(before) => at(before),
            None => others.last().and_then(at).map(|last| last + 1),
        }
    }

    pub(in crate::ui) fn show_slots<'a>(
        &mut self,
        slots: impl IntoIterator<Item = &'a VisualSlot>,
        exclude: impl Fn(InstanceId) -> bool,
    ) {
        let shown = slots
            .into_iter()
            .filter(|slot| slot.enabled && !exclude(slot.id));
        self.panes = shown.cloned().collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_settings_button_opens_the_page_not_the_menu() {
        let editing = grid_handlers(true).expect("layout mode has handlers");
        let message = (editing.on_settings)(InstanceId(3));
        assert!(matches!(
            message,
            VisualsMessage::OpenSettings(InstanceId(3))
        ));
    }

    #[test]
    fn useful_widths_match_the_spec() {
        assert_eq!(useful_width(VisualKind::Stereometer, 100.0), Some(150.0));
        assert_eq!(useful_width(VisualKind::Stereometer, 200.0), Some(300.0));
        assert_eq!(useful_width(VisualKind::Loudness, 100.0), Some(140.0));
        assert_eq!(useful_width(VisualKind::Spectrogram, 100.0), None);
        for kind in [
            VisualKind::Spectrum,
            VisualKind::Oscilloscope,
            VisualKind::Waveform,
        ] {
            assert_eq!(useful_width(kind, 100.0), None);
        }
    }

    /// A renderer that draws nothing but lays text out as the app's renderer does, with the
    /// same paragraphs and fonts, so widgets can be laid out without a GPU.
    struct Measuring;

    impl iced::advanced::Renderer for Measuring {
        fn start_layer(&mut self, _bounds: iced::Rectangle) {}
        fn end_layer(&mut self) {}
        fn start_transformation(&mut self, _transformation: iced::Transformation) {}
        fn end_transformation(&mut self) {}
        fn reset(&mut self, _new_bounds: iced::Rectangle) {}
        fn fill_quad(
            &mut self,
            _quad: iced::advanced::renderer::Quad,
            _background: impl Into<iced::Background>,
        ) {
        }
        fn allocate_image(
            &mut self,
            _handle: &iced::advanced::image::Handle,
            callback: impl FnOnce(
                Result<iced::advanced::image::Allocation, iced::advanced::image::Error>,
            ) + Send
            + 'static,
        ) {
            callback(Err(iced::advanced::image::Error::Unsupported));
        }
    }

    impl TextRenderer for Measuring {
        type Font = iced::Font;
        type Paragraph = <iced::Renderer as TextRenderer>::Paragraph;
        type Editor = <iced::Renderer as TextRenderer>::Editor;

        const ICON_FONT: iced::Font = iced::Font::DEFAULT;
        const CHECKMARK_ICON: char = '0';
        const ARROW_DOWN_ICON: char = '0';
        const SCROLL_UP_ICON: char = '0';
        const SCROLL_DOWN_ICON: char = '0';
        const SCROLL_LEFT_ICON: char = '0';
        const SCROLL_RIGHT_ICON: char = '0';
        const ICED_LOGO: char = '0';

        fn default_font(&self) -> iced::Font {
            iced::Font::default()
        }

        fn default_size(&self) -> iced::Pixels {
            iced::Pixels(16.0)
        }

        fn fill_paragraph(
            &mut self,
            _: &Self::Paragraph,
            _: iced::Point,
            _: iced::Color,
            _: iced::Rectangle,
        ) {
        }

        fn fill_editor(
            &mut self,
            _: &Self::Editor,
            _: iced::Point,
            _: iced::Color,
            _: iced::Rectangle,
        ) {
        }

        fn fill_text(
            &mut self,
            _: iced::advanced::Text,
            _: iced::Point,
            _: iced::Color,
            _: iced::Rectangle,
        ) {
        }
    }

    /// Layout mode's chips laid out in a bar `width` px wide, as the app places them: the
    /// bounds of its "+ Add" and "Done" chips.
    fn bar_chips(open: bool, width: f32) -> [iced::Rectangle; 2] {
        use iced::advanced::{Layout, layout, widget::Tree};
        let chips = layout_chips::<_, Measuring>(open, None, true, |_| (), ());
        let mut placed: Element<'_, (), iced::Theme, Measuring> = container(chips)
            .width(Length::Fill)
            .padding(BAR_CHIPS_INSET)
            .align_right(Length::Fill)
            .into();
        let mut tree = Tree::new(&placed);
        let limits = layout::Limits::new(iced::Size::ZERO, iced::Size::new(width, 24.0));
        let node = placed
            .as_widget_mut()
            .layout(&mut tree, &Measuring, &limits);
        let layout = Layout::new(&node);
        let row = layout.children().next().expect("the chips' row");
        let mut parts = row.children();
        let add_row = parts.next().expect("the kinds and + Add");
        let add = add_row.children().last().expect("+ Add").bounds();
        let done = parts.next().expect("Done").bounds();
        [add, done]
    }

    #[test]
    fn a_bar_leaves_add_and_done_the_room_they_take() {
        let width = 1000.0;
        let reserve = bar_chips_reserve();
        let free_from = width - reserve + BAR_CHIPS_GAP;
        let [add, done] = bar_chips(false, width);
        // Laid out by the widgets themselves, "+ Add" starts where the reserve leaves it
        // room, and "Done" ends at the inset.
        assert!((add.x - free_from).abs() < 0.01, "{add:?} from {free_from}");
        let end = width - f32::from(BAR_CHIPS_INSET[1]);
        assert!(
            (done.x + done.width - end).abs() < 0.01,
            "{done:?} to {end}"
        );
        assert!(add.width > 2.0 * 6.0 && done.width > 2.0 * 6.0);
        // With the kinds listed, they run on over the row, but "+ Add" and "Done" stay put.
        let [open_add, open_done] = bar_chips(true, width);
        assert_eq!((open_add, open_done), (add, done));
    }
}
