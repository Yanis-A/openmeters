// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

use crate::domain::visuals::{InstanceId, VisualKind};
use crate::persistence::settings::{SettingsHandle, WidthBasis};
use crate::ui::widgets::pane_grid::{self, Content as PaneContent, Pane, WidthCap};
use crate::visuals::registry::{VisualContent, VisualSlot};
use iced::widget::{MouseArea, container, mouse_area, text};
use iced::{Element, Length};

#[derive(Debug, Clone)]
pub enum VisualsMessage {
    PaneMoved(Pane, usize),
    PaneResized(pane_grid::ResizeWidths),
    PaneHovered(Option<Pane>),
    SettingsRequested(InstanceId),
}

type DragHandler = fn(Pane, usize) -> VisualsMessage;
type ResizeHandler = fn(pane_grid::ResizeWidths) -> VisualsMessage;

/// What the grid may do: outside layout mode it has no drag and no dividers.
fn grid_handlers(layout_mode: bool) -> (Option<DragHandler>, Option<ResizeHandler>) {
    (
        layout_mode.then_some(VisualsMessage::PaneMoved as DragHandler),
        layout_mode.then_some(VisualsMessage::PaneResized as ResizeHandler),
    )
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
        match message {
            VisualsMessage::PaneResized(widths) => {
                let bases = widths.into_iter().filter_map(|(pane, basis)| {
                    let shown = self.panes.iter().any(|visual| visual.id == pane);
                    shown.then_some((pane, WidthBasis::new(basis)?))
                });
                self.settings.edit(|s| {
                    let row = s.current_row_mut();
                    for (id, basis) in bases {
                        if let Some(instance) = row.instance_mut(id) {
                            instance.width = Some(basis);
                        }
                    }
                });
            }
            VisualsMessage::PaneMoved(pane, to) => {
                let mut shown: Vec<_> = self.panes.iter().map(|visual| visual.id).collect();
                let Some(from) = shown.iter().position(|&id| id == pane) else {
                    return;
                };
                if from == to || to >= shown.len() {
                    return;
                }
                let moved = shown.remove(from);
                shown.insert(to, moved);
                self.settings.edit(|s| {
                    let row = s.current_row_mut();
                    // Shown visuals trade slots; hidden ones keep theirs.
                    let slots: Vec<_> = (row.instances.iter().enumerate())
                        .filter(|(_, instance)| shown.contains(&instance.id))
                        .map(|(slot, _)| slot)
                        .collect();
                    let moved: Vec<_> = (shown.iter())
                        .filter_map(|&id| row.instance(id).cloned())
                        .collect();
                    if moved.len() == slots.len() {
                        for (slot, instance) in slots.into_iter().zip(moved) {
                            row.instances[slot] = instance;
                        }
                    }
                });
            }
            VisualsMessage::PaneHovered(pane) => self.hovered_pane = pane,
            VisualsMessage::SettingsRequested(_) => {}
        }
    }

    pub fn hovered_visual(&self) -> Option<InstanceId> {
        self.hovered_pane
            .filter(|&hovered| self.panes.iter().any(|visual| visual.id == hovered))
    }

    /// The row; only in layout mode can its blocks be dragged or its dividers moved.
    pub fn view(&self, layout_mode: bool) -> Element<'_, VisualsMessage> {
        if self.panes.is_empty() {
            return container(text("enable some visuals to see them here (Ctrl+Shift+H)"))
                .center(Length::Fill)
                .into();
        }

        let (on_drag, on_resize) = grid_handlers(layout_mode);
        Element::new(pane_grid::PaneGrid::new(
            &self.panes,
            |visual| {
                let content = PaneContent::new(
                    visual_area(visual.id, &visual.content),
                    visual.min_width,
                    visual.width_basis.get(),
                )
                .max_width(width_cap(visual.kind()));
                // Ctrl drags pan a zoomed spectrogram.
                let pans = visual.kind() == VisualKind::Spectrogram;
                (visual.id, content.pans_with_control(pans))
            },
            on_drag,
            on_resize,
            VisualsMessage::PaneHovered,
        ))
    }

    /// Whether the row would get drag and resize handlers for `layout_mode`.
    #[cfg(test)]
    pub(in crate::ui) fn grid_is_editable(layout_mode: bool) -> (bool, bool) {
        let (drag, resize) = grid_handlers(layout_mode);
        (drag.is_some(), resize.is_some())
    }

    #[cfg(test)]
    pub(in crate::ui) fn pane_ids(&self) -> Vec<InstanceId> {
        self.panes.iter().map(|visual| visual.id).collect()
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
