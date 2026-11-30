// SPDX-License-Identifier: GPL-3.0-or-later AND MIT
// Copyright (C) 2026 Maika Namuo
// Copyright 2019 Hector Ramon, Iced contributors
//
// Adapted from iced_widget v0.13.4 pane_grid.
// See docs/licenses/iced_widget_pane_grid.md for the MIT notice.

use iced::advanced::widget::{self, tree::Tree};
use iced::advanced::{Layout, Renderer as _, Shell, Widget, layout, mouse};
use iced::{Element, Event, Length, Point, Rectangle, Size, keyboard};

use crate::domain::visuals::InstanceId;
use crate::util::color::with_alpha;
use crate::visuals::render::common::{fill_bordered_rect, fill_rect};

pub type Pane = InstanceId;

const DIVIDER_HIT_WIDTH: f32 = 8.0;
const EPS: f32 = 0.001;

struct ResizeState {
    divider: usize,
    origin_x: f32,
    start: Vec<f32>,
    min: Vec<f32>,
    current: Vec<f32>,
}

#[derive(Default)]
enum Gesture {
    #[default]
    Idle,
    // A pane picked up at `origin`; `last_x` tells which way it is moving.
    Dragging {
        pane: Pane,
        origin: Point,
        last_x: f32,
    },
    Resizing(ResizeState),
}

#[derive(Default)]
struct Interaction {
    gesture: Gesture,
    cursor_over: Option<Pane>,
    modifiers: keyboard::Modifiers,
    // Panes can change under a still cursor, so the next move reports the hover again.
    panes: Vec<Pane>,
}

impl Interaction {
    fn resizing(&self) -> Option<&ResizeState> {
        match &self.gesture {
            Gesture::Resizing(resizing) => Some(resizing),
            _ => None,
        }
    }
}

pub type ResizeWidths = Vec<(Pane, f32)>;

/// The widest a block's body is worth drawing, resolved once the row's height is known.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WidthCap {
    /// A multiple of the block's height.
    PerHeight(f32),
    Fixed(f32),
}

impl WidthCap {
    pub fn resolve(self, height: f32) -> f32 {
        match self {
            Self::PerHeight(ratio) => ratio * height,
            Self::Fixed(width) => width,
        }
    }
}

pub struct Content<'a, Message> {
    body: Element<'a, Message>,
    min_width: f32,
    basis_width: f32,
    max_width: Option<WidthCap>,
    // A Ctrl drag pans the pane's view instead of moving the pane.
    pans_with_control: bool,
}

impl<'a, Message> Content<'a, Message> {
    pub fn new(body: impl Into<Element<'a, Message>>, min_width: f32, basis_width: f32) -> Self {
        Self {
            body: body.into(),
            min_width,
            basis_width,
            max_width: None,
            pans_with_control: false,
        }
    }

    /// Stops the body at its largest useful width; the slot still fills the row.
    pub fn max_width(mut self, max: Option<WidthCap>) -> Self {
        self.max_width = max;
        self
    }

    pub fn pans_with_control(mut self, pans: bool) -> Self {
        self.pans_with_control = pans;
        self
    }
}

pub struct PaneGrid<'a, Message> {
    entries: Vec<(Pane, Content<'a, Message>)>,
    // Moves a pane to an index; repeats of one crossing in an event batch are then no-ops.
    on_drag: Option<fn(Pane, usize) -> Message>,
    // Without it the row has no dividers.
    on_resize: Option<fn(ResizeWidths) -> Message>,
    on_hover: fn(Option<Pane>) -> Message,
}

impl<'a, Message: 'a> PaneGrid<'a, Message> {
    pub fn new<T>(
        state: &'a [T],
        view: impl Fn(&'a T) -> (Pane, Content<'a, Message>),
        on_drag: Option<fn(Pane, usize) -> Message>,
        on_resize: Option<fn(ResizeWidths) -> Message>,
        on_hover: fn(Option<Pane>) -> Message,
    ) -> Self {
        Self {
            entries: state.iter().map(view).collect(),
            on_drag,
            on_resize,
            on_hover,
        }
    }

    fn pane_at(&self, layout: Layout<'_>, cursor: Point) -> Option<Pane> {
        self.entries
            .iter()
            .zip(layout.children())
            .find_map(|((pane, _), child)| child.bounds().contains(cursor).then_some(*pane))
    }

    fn divider_at(&self, layout: Layout<'_>, cursor: Point) -> Option<usize> {
        self.on_resize?;
        if !layout.bounds().contains(cursor) {
            return None;
        }
        let half = DIVIDER_HIT_WIDTH / 2.0;
        layout
            .children()
            .take(self.entries.len() - 1)
            .enumerate()
            .find_map(|(i, child)| {
                let x = child.bounds().x + child.bounds().width;
                ((cursor.x - x).abs() <= half).then_some(i)
            })
    }

    /// The pane a press at `position` drags, unless Ctrl makes it a pan of that pane's view.
    fn draggable_at(&self, layout: Layout<'_>, position: Point, control: bool) -> Option<Pane> {
        self.on_drag?;
        let (pane, content) = self
            .entries
            .iter()
            .zip(layout.children())
            .find_map(|(entry, child)| child.bounds().contains(position).then_some(entry))?;
        (!content.pans_with_control || !control).then_some(*pane)
    }

    fn min_widths(&self) -> impl Iterator<Item = f32> + '_ {
        self.entries.iter().map(|(_, content)| content.min_width)
    }

    fn width_specs(&self, height: f32) -> impl Iterator<Item = (f32, f32, Option<f32>)> + '_ {
        self.entries.iter().map(move |(_, content)| {
            let max = content.max_width.map(|cap| cap.resolve(height));
            (content.min_width, content.basis_width, max)
        })
    }
}

impl<Message: 'static> Widget<Message, iced::Theme, iced::Renderer> for PaneGrid<'_, Message> {
    crate::macros::widget_method!(state Interaction);

    fn children(&self) -> Vec<Tree> {
        self.entries
            .iter()
            .map(|(_, content)| Tree::new(&content.body))
            .collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let interaction = tree.state.downcast_mut::<Interaction>();
        let panes = self.entries.iter().map(|&(pane, _)| pane);
        if !interaction.panes.iter().copied().eq(panes.clone()) {
            interaction.panes = panes.collect();
            interaction.cursor_over = None;
        }
        tree.diff_children_custom(
            &self.entries,
            |state, entry| state.diff(&entry.1.body),
            |entry| Tree::new(&entry.1.body),
        );
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let count = self.entries.len();
        let size = limits.resolve(Length::Fill, Length::Fill, Size::ZERO);
        let available_width = size.width.max(0.0);
        let resizing = tree.state.downcast_ref::<Interaction>().resizing();
        let widths = resizing
            .filter(|r| {
                r.current.len() == count
                    && (r.current.iter().sum::<f32>() - available_width).abs() < 0.5
            })
            .map_or_else(
                || solve_widths(self.width_specs(size.height), available_width),
                |r| fit_sum(r.current.clone(), available_width),
            );

        let mut x = 0.0;
        let children = self
            .entries
            .iter_mut()
            .zip(tree.children.iter_mut())
            .zip(widths)
            .map(|(((_, content), child), width)| {
                let width = width.max(0.0);
                let max = content.max_width.map(|cap| cap.resolve(size.height));
                let (body_width, offset) = body_extent(width, content.min_width, max);
                let body_size = Size::new(body_width, size.height);
                let limits = layout::Limits::new(body_size, body_size);
                let body = content
                    .body
                    .as_widget_mut()
                    .layout(child, renderer, &limits)
                    .move_to(Point::new(offset, 0.0));
                // The slot spans the whole share; the body sits inside it.
                let slot = layout::Node::with_children(Size::new(width, size.height), vec![body])
                    .move_to(Point::new(x, 0.0));
                x += width;
                slot
            })
            .collect();
        layout::Node::with_children(size, children)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        for (((_, content), child), child_layout) in self
            .entries
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            content.body.as_widget_mut().operate(
                child,
                body_layout(child_layout),
                renderer,
                operation,
            );
        }
    }

    crate::macros::widget_method!(update Message; this; tree, event, layout, cursor, renderer, clipboard, shell, viewport => {
        let interaction = tree.state.downcast_mut::<Interaction>();
        if let Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) = event {
            interaction.modifiers = *modifiers;
            shell.request_redraw();
        }
        if let Event::Mouse(event) = event
            && (this.update_resize(interaction, event, shell)
                || this.update_interaction(interaction, event, layout, cursor, shell))
        {
            return;
        }

        for (((_, content), child), child_layout) in this
            .entries
            .iter_mut()
            .zip(tree.children.iter_mut())
            .zip(layout.children())
        {
            content.body.as_widget_mut().update(
                child,
                event,
                body_layout(child_layout),
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
        if shell.is_event_captured() {
            return;
        }
        if let Event::Mouse(mouse::Event::CursorMoved { position }) = event {
            let pane = this.pane_at(layout, *position);
            this.hover(interaction, pane, shell);
        }
    });

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let interaction = tree.state.downcast_ref::<Interaction>();
        match interaction.gesture {
            Gesture::Dragging { .. } => return mouse::Interaction::Grabbing,
            Gesture::Resizing(_) => return mouse::Interaction::ResizingHorizontally,
            Gesture::Idle => {}
        }
        let child_interaction = self
            .entries
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|(((_, content), child), child_layout)| {
                content.body.as_widget().mouse_interaction(
                    child,
                    body_layout(child_layout),
                    cursor,
                    viewport,
                    renderer,
                )
            })
            .max()
            .unwrap_or_default();
        if child_interaction == mouse::Interaction::Grabbing {
            return child_interaction;
        }
        let Some(position) = cursor.position() else {
            return child_interaction;
        };
        if self.divider_at(layout, position).is_some() {
            return mouse::Interaction::ResizingHorizontally;
        }
        let control = interaction.modifiers.control();
        if self.draggable_at(layout, position, control).is_some() {
            return mouse::Interaction::Grab;
        }
        child_interaction
    }

    crate::macros::widget_method!(draw this; tree, renderer, theme, defaults, layout, cursor, viewport => {
        let interaction = tree.state.downcast_ref::<Interaction>();
        let accent = || theme.extended_palette().primary.base.color;
        for (((pane, content), child), child_layout) in this
            .entries
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            renderer.with_layer(child_layout.bounds(), |renderer| {
                content.body.as_widget().draw(
                    child,
                    renderer,
                    theme,
                    defaults,
                    body_layout(child_layout),
                    cursor,
                    viewport,
                );
            });
            if matches!(interaction.gesture, Gesture::Dragging { pane: dragged, .. } if dragged == *pane)
            {
                let border = iced::border::color(with_alpha(accent(), 0.9)).width(2);
                let fill = with_alpha(accent(), 0.4);
                fill_bordered_rect(renderer, child_layout.bounds(), fill, border, true);
            }
        }
        if let Some(r) = interaction.resizing()
            && let Some(child) = layout.children().nth(r.divider)
        {
            let b = layout.bounds();
            let x = child.bounds().x + child.bounds().width - 1.0;
            let divider = Rectangle::new(Point::new(x, b.y), Size::new(2.0, b.height));
            fill_rect(renderer, divider, with_alpha(accent(), 0.75));
        }
    });
}

impl<'a, Message: 'a> PaneGrid<'a, Message> {
    fn hover(&self, state: &mut Interaction, pane: Option<Pane>, shell: &mut Shell<'_, Message>) {
        if state.cursor_over != pane {
            state.cursor_over = pane;
            shell.publish((self.on_hover)(pane));
        }
    }

    fn update_interaction(
        &self,
        interaction: &mut Interaction,
        event: &mouse::Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        shell: &mut Shell<'_, Message>,
    ) -> bool {
        if matches!(event, mouse::Event::CursorLeft) {
            let dragging = matches!(interaction.gesture, Gesture::Dragging { .. });
            interaction.gesture = Gesture::Idle;
            self.hover(interaction, None, shell);
            if dragging {
                shell.request_redraw();
                shell.capture_event();
            }
            return dragging;
        }

        if let Gesture::Dragging {
            pane,
            origin,
            last_x,
        } = interaction.gesture
        {
            match event {
                mouse::Event::CursorMoved { position } => {
                    if position.distance(origin) > 5.0
                        && let Some(idx) = self.entries.iter().position(|(p, _)| *p == pane)
                    {
                        let neighbor = if position.x > last_x {
                            Some(idx + 1)
                        } else if position.x < last_x {
                            idx.checked_sub(1)
                        } else {
                            None
                        };
                        if let Some(n) = neighbor
                            && let Some(child) = layout.children().nth(n)
                        {
                            let middle = child.bounds().center_x();
                            let crossed = (n > idx && position.x > middle)
                                || (n < idx && position.x < middle);
                            if crossed && let Some(on_drag) = self.on_drag {
                                shell.publish(on_drag(pane, n));
                            }
                        }
                    }
                    interaction.gesture = Gesture::Dragging {
                        pane,
                        origin,
                        last_x: position.x,
                    };
                }
                mouse::Event::ButtonReleased(mouse::Button::Left) => {
                    interaction.gesture = Gesture::Idle;
                    shell.request_redraw();
                }
                _ => {}
            }
            shell.capture_event();
            return true;
        }

        if let mouse::Event::ButtonPressed(mouse::Button::Left) = event
            && let Some(position) = cursor.position()
        {
            if let Some(divider) = self.divider_at(layout, position) {
                let start: Vec<_> = layout
                    .children()
                    .map(|c| c.bounds().width.max(0.0))
                    .collect();
                interaction.gesture = Gesture::Resizing(ResizeState {
                    divider,
                    origin_x: position.x,
                    min: fit_mins(self.min_widths(), start.iter().sum()),
                    current: start.clone(),
                    start,
                });
                shell.capture_event();
                shell.request_redraw();
                return true;
            }
            if let Some(pane) = self.draggable_at(layout, position, interaction.modifiers.control())
            {
                interaction.gesture = Gesture::Dragging {
                    pane,
                    origin: position,
                    last_x: position.x,
                };
                shell.capture_event();
                shell.request_redraw();
                return true;
            }
        }
        false
    }

    fn update_resize(
        &self,
        interaction: &mut Interaction,
        event: &mouse::Event,
        shell: &mut Shell<'_, Message>,
    ) -> bool {
        let Gesture::Resizing(resizing) = &mut interaction.gesture else {
            return false;
        };

        match event {
            mouse::Event::CursorMoved { position } => {
                let next = resize_widths(
                    &resizing.start,
                    &resizing.min,
                    resizing.divider,
                    position.x - resizing.origin_x,
                );
                if !widths_equal(&next, &resizing.current) {
                    resizing.current = next;
                    shell.invalidate_layout();
                    shell.request_redraw();
                }
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) => {
                if !widths_equal(&resizing.current, &resizing.start) {
                    let widths = self
                        .entries
                        .iter()
                        .map(|(pane, _)| *pane)
                        .zip(resizing.current.iter().copied())
                        .collect();
                    if let Some(on_resize) = self.on_resize {
                        shell.publish(on_resize(widths));
                    }
                    shell.invalidate_layout();
                }
                interaction.gesture = Gesture::Idle;
                shell.request_redraw();
            }
            mouse::Event::CursorLeft => {
                if !widths_equal(&resizing.current, &resizing.start) {
                    shell.invalidate_layout();
                }
                interaction.gesture = Gesture::Idle;
                self.hover(interaction, None, shell);
                shell.request_redraw();
            }
            _ => {}
        }
        shell.capture_event();
        true
    }
}

/// The width of a block's body and its offset inside a slot of `slot` px.
/// A maximum below the minimum counts as the minimum.
fn body_extent(slot: f32, min: f32, max: Option<f32>) -> (f32, f32) {
    let width = max.map_or(slot, |max| {
        slot.min(finite_nonnegative(max).max(finite_nonnegative(min)))
    });
    (width, (slot - width) / 2.0)
}

/// The body's layout inside a block's slot.
fn body_layout(slot: Layout<'_>) -> Layout<'_> {
    slot.children().next().unwrap_or(slot)
}

/// Slot widths from `(min, basis, max)`, always summing to `available`.
/// Widths follow the bases, held between each block's minimum and maximum.
/// Surplus that no block can take goes to the uncapped ones, else to all in
/// proportion to their maximums.
fn solve_widths(
    specs: impl IntoIterator<Item = (f32, f32, Option<f32>)>,
    available: f32,
) -> Vec<f32> {
    let available = finite_nonnegative(available);
    let specs: Vec<_> = specs.into_iter().collect();
    let min = fit_mins(specs.iter().map(|spec| spec.0), available);
    if min.iter().sum::<f32>() >= available - EPS {
        return fit_sum(min, available);
    }
    let basis: Vec<f64> = specs
        .iter()
        .zip(&min)
        .map(|(spec, &min)| width_basis(spec.1, min))
        .collect();
    let max: Vec<Option<f32>> = specs
        .iter()
        .zip(&min)
        .map(|(spec, &min)| spec.2.map(|max| finite_nonnegative(max).max(min)))
        .collect();

    let mut widths = min.clone();
    let mut free: Vec<usize> = (0..specs.len()).collect();
    let mut remaining = available;
    while !free.is_empty() {
        let basis_sum: f64 = free.iter().map(|&i| basis[i]).sum();
        let pool = f64::from(remaining.max(0.0));
        let share = |i: usize| (pool * basis[i] / basis_sum) as f32;
        let too_small: Vec<_> = free
            .iter()
            .copied()
            .filter(|&i| share(i) < min[i] - EPS)
            .collect();
        let too_big: Vec<_> = free
            .iter()
            .copied()
            .filter(|&i| max[i].is_some_and(|max| share(i) > max + EPS))
            .collect();
        if too_small.is_empty() && too_big.is_empty() {
            for &i in &free {
                widths[i] = share(i);
            }
            remaining = 0.0;
            break;
        }
        // Freeze the side that is off by more; the other may settle once the pool shrinks.
        let small_excess: f32 = too_small.iter().map(|&i| min[i] - share(i)).sum();
        let big_excess: f32 = too_big
            .iter()
            .filter_map(|&i| Some(share(i) - max[i]?))
            .sum();
        let (frozen, at_max) = if small_excess >= big_excess {
            (too_small, false)
        } else {
            (too_big, true)
        };
        for &i in &frozen {
            widths[i] = if at_max {
                max[i].unwrap_or(min[i])
            } else {
                min[i]
            };
            remaining -= widths[i];
        }
        free.retain(|i| !frozen.contains(i));
    }

    if remaining > EPS {
        let uncapped: Vec<_> = (0..widths.len()).filter(|&i| max[i].is_none()).collect();
        let (targets, weights): (Vec<_>, Vec<f64>) = if uncapped.is_empty() {
            let all: Vec<_> = (0..widths.len()).collect();
            let weights = all.iter().map(|&i| f64::from(widths[i]).max(1.0)).collect();
            (all, weights)
        } else {
            let weights = uncapped.iter().map(|&i| basis[i]).collect();
            (uncapped, weights)
        };
        let total: f64 = weights.iter().sum();
        let surplus = f64::from(remaining);
        for (&i, weight) in targets.iter().zip(weights) {
            widths[i] += (surplus * weight / total) as f32;
        }
    }
    fit_sum(widths, available)
}

fn fit_mins(mins: impl IntoIterator<Item = f32>, available: f32) -> Vec<f32> {
    let mut min: Vec<_> = mins.into_iter().map(finite_nonnegative).collect();
    let sum = min.iter().sum::<f32>();
    if sum > available {
        for w in &mut min {
            *w *= available / sum;
        }
    }
    min
}

fn width_basis(basis: f32, min: f32) -> f64 {
    f64::from(finite_nonnegative(basis).max(min).max(1.0))
}

fn finite_nonnegative(value: f32) -> f32 {
    crate::util::finite_positive(value).unwrap_or(0.0)
}

fn fit_sum(mut widths: Vec<f32>, available: f32) -> Vec<f32> {
    let delta = available - widths.iter().sum::<f32>();
    if let Some(last) = widths.last_mut() {
        *last = (*last + delta).max(0.0);
    }
    widths
}

fn widths_equal(a: &[f32], b: &[f32]) -> bool {
    std::iter::zip(a, b).all(|(a, b)| (a - b).abs() <= EPS)
}

fn resize_widths(start: &[f32], min: &[f32], divider: usize, delta: f32) -> Vec<f32> {
    if delta.abs() <= EPS {
        return start.to_vec();
    }
    let mut widths = start.to_vec();
    if delta > 0.0 {
        transfer_width(&mut widths, min, divider, divider + 1..start.len(), delta);
    } else {
        transfer_width(&mut widths, min, divider + 1, (0..=divider).rev(), -delta);
    }
    fit_sum(widths, start.iter().sum())
}

fn transfer_width(
    widths: &mut [f32],
    min: &[f32],
    grow: usize,
    shrink: impl Iterator<Item = usize> + Clone,
    requested: f32,
) {
    let mut amount = requested.min(shrink.clone().map(|i| (widths[i] - min[i]).max(0.0)).sum());
    widths[grow] += amount;
    for i in shrink {
        let taken = (widths[i] - min[i]).max(0.0).min(amount);
        widths[i] -= taken;
        amount -= taken;
        if amount <= EPS {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solve_widths_uses_basis_and_minimums() {
        assert_eq!(
            solve_widths([(0.0, 1.0, None), (0.0, 3.0, None)], 800.0),
            [200.0, 600.0]
        );
        assert_eq!(
            solve_widths([(300.0, 1.0, None), (0.0, 100.0, None)], 400.0),
            [300.0, 100.0]
        );
    }

    #[test]
    fn default_window_has_room_for_loudness_labels() {
        let mut manager = crate::visuals::registry::VisualManager::default();
        let settings = crate::persistence::settings::VisualSettings::default();
        manager.apply_row(settings.row(crate::domain::visuals::RowMode::Window), None);
        let panes: Vec<_> = manager.slots().filter(|slot| slot.enabled).collect();
        let widths = solve_widths(
            panes
                .iter()
                .map(|slot| (slot.min_width, slot.width_basis.get(), None)),
            crate::persistence::settings::MainWindowSettings::default().width as f32,
        );
        let loudness = panes
            .iter()
            .position(|slot| slot.kind() == crate::domain::visuals::VisualKind::Loudness)
            .unwrap();
        assert!(
            widths[loudness] >= crate::visuals::loudness::render::MIN_LABELED_WIDTH,
            "room for meters and their value label"
        );
    }

    #[test]
    fn capped_blocks_give_their_extra_width_to_stretchy_ones() {
        assert_eq!(
            solve_widths([(150.0, 100.0, Some(150.0)), (320.0, 300.0, None)], 1000.0),
            [150.0, 850.0]
        );
    }

    #[test]
    fn a_row_of_only_capped_blocks_still_fills_the_width() {
        assert_eq!(
            solve_widths([(150.0, 100.0, Some(150.0))], 1000.0),
            [1000.0]
        );
        // The body keeps its useful width and sits in the middle of the slot.
        let (width, offset) = body_extent(1000.0, 150.0, Some(150.0));
        assert_eq!((width, offset), (150.0, 425.0));

        // Surplus is shared in proportion to the caps.
        let widths = solve_widths(
            [(100.0, 100.0, Some(100.0)), (100.0, 100.0, Some(300.0))],
            800.0,
        );
        assert_eq!(widths, [200.0, 600.0]);
    }

    #[test]
    fn maximums_never_drop_below_minimums() {
        assert_eq!(
            solve_widths([(200.0, 100.0, Some(50.0)), (0.0, 100.0, None)], 1000.0),
            [200.0, 800.0]
        );
        assert_eq!(body_extent(1000.0, 200.0, Some(50.0)), (200.0, 400.0));
    }

    #[test]
    fn uncapped_bodies_fill_their_slot() {
        assert_eq!(body_extent(300.0, 100.0, None), (300.0, 0.0));
        assert_eq!(body_extent(120.0, 100.0, Some(500.0)), (120.0, 0.0));
    }

    #[test]
    fn width_caps_resolve_against_the_block_height() {
        assert_eq!(WidthCap::PerHeight(1.5).resolve(100.0), 150.0);
        assert_eq!(WidthCap::Fixed(140.0).resolve(100.0), 140.0);
    }

    #[test]
    fn resize_widths_takes_from_nearest_pane_first() {
        assert_eq!(
            resize_widths(&[200.0, 300.0, 500.0], &[100.0, 250.0, 100.0], 0, 200.0),
            [400.0, 250.0, 350.0],
        );
    }
}
