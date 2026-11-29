// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

use crate::domain::visuals::{InstanceId, VisualKind};
use crate::persistence::settings::{SettingsHandle, WidthBasis};
use crate::ui::widgets::pane_grid::{self, Content as PaneContent, Pane};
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

    pub fn view(&self, reorder_enabled: bool) -> Element<'_, VisualsMessage> {
        if self.panes.is_empty() {
            return container(text("enable some visuals to see them here (Ctrl+Shift+H)"))
                .center(Length::Fill)
                .into();
        }

        Element::new(pane_grid::PaneGrid::new(
            &self.panes,
            |visual| {
                let content = PaneContent::new(
                    visual_area(visual.id, &visual.content),
                    visual.min_width,
                    visual.width_basis.get(),
                );
                // Ctrl drags pan a zoomed spectrogram.
                let pans = visual.kind() == VisualKind::Spectrogram;
                (visual.id, content.pans_with_control(pans))
            },
            reorder_enabled.then_some(VisualsMessage::PaneMoved),
            VisualsMessage::PaneResized,
            VisualsMessage::PaneHovered,
        ))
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
