// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

use crate::domain::visuals::{InstanceId, VisualKind};
use crate::persistence::settings::{SettingsHandle, VisualRow};
use crate::ui::config::instance_names;
use crate::ui::widgets::pane_grid::{self, Content as PaneContent, Editing, Pane, WidthCap};
use crate::visuals::registry::{VisualContent, VisualSlot};
use iced::widget::{MouseArea, container, mouse_area, text};
use iced::{Element, Length};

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

    /// The row; only in layout mode do its blocks get a strip, a grip and dividers.
    pub fn view(&self, layout_mode: bool) -> Element<'_, VisualsMessage> {
        if self.panes.is_empty() {
            return container(text("enable some visuals to see them here (Ctrl+Shift+H)"))
                .center(Length::Fill)
                .into();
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
        );
        Element::new(grid.on_context(VisualsMessage::SettingsRequested))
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

    /// The docked blocks, in the order the grid shows them.
    pub(in crate::ui) fn pane_ids(&self) -> Vec<InstanceId> {
        self.panes.iter().map(|visual| visual.id).collect()
    }

    /// The position among `row`'s shown instances that puts `id` at position `to` among
    /// the grid's docked blocks: just before the block now there, or right after the last
    /// one. Shown instances the grid lacks (popped out) keep their place between theirs.
    pub(in crate::ui) fn row_position(
        &self,
        row: &VisualRow,
        id: InstanceId,
        to: usize,
    ) -> Option<usize> {
        let others: Vec<_> = (self.panes.iter().map(|visual| visual.id))
            .filter(|&pane| pane != id)
            .collect();
        let shown: Vec<_> = (row.shown().map(|instance| instance.id))
            .filter(|&shown| shown != id)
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
}
