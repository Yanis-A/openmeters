// SPDX-License-Identifier: GPL-3.0-or-later AND MIT
// Copyright (C) 2026 Maika Namuo
// Copyright 2019 Hector Ramon, Iced contributors
//
// Adapted from iced_widget v0.13.4 pane_grid.
// See docs/licenses/iced_widget_pane_grid.md for the MIT notice.

use iced::advanced::text::{self as core_text, Renderer as _};
use iced::advanced::widget::{self, tree::Tree};
use iced::advanced::{Layout, Renderer as _, Shell, Widget, layout, mouse};
use iced::{Color, Element, Event, Length, Point, Rectangle, Size, keyboard};

use crate::domain::visuals::InstanceId;
use crate::util::color::with_alpha;
use crate::visuals::render::common::{fill_bordered_rect, fill_rect};

pub type Pane = InstanceId;

const DIVIDER_HIT_WIDTH: f32 = 8.0;
const EPS: f32 = 0.001;
/// The title strip laid over the top of each block in layout mode.
const STRIP_HEIGHT: f32 = 20.0;
/// Below this grid height the strip shrinks to a row of icons in the block's top-left corner.
const COMPACT_BELOW: f32 = 48.0;
const COMPACT_ICON: f32 = 16.0;
const COMPACT_INSET: f32 = 2.0;
const COMPACT_GAP: f32 = 2.0;
// Controls keep clear of the dividers' hit zones, so a press is never ambiguous.
const SIDE_INSET: f32 = DIVIDER_HIT_WIDTH / 2.0;
const INSERTION_BAR_WIDTH: f32 = 4.0;
// A press on the grip becomes a drag once the pointer has moved this far.
const DRAG_THRESHOLD: f32 = 4.0;
const NAME_TEXT_SIZE: f32 = 11.0;
const GHOST_TEXT_SIZE: f32 = 13.0;

struct ResizeState {
    divider: usize,
    origin_x: f32,
    start: Vec<f32>,
    min: Vec<f32>,
    current: Vec<f32>,
}

/// A block picked up by its grip. Nothing moves until it is dropped.
#[derive(Debug, Clone, Copy)]
struct DragState {
    pane: Pane,
    origin: Point,
    // Where in the block the grip was taken, so the ghost keeps that point under the pointer.
    grab_dx: f32,
    x: f32,
    // Past the threshold: the ghost and the insertion bar show.
    active: bool,
}

#[derive(Default)]
enum Gesture {
    #[default]
    Idle,
    // A strip button held down; it acts when released over itself.
    Pressing {
        pane: Pane,
        control: Control,
    },
    Dragging(DragState),
    Resizing(ResizeState),
}

#[derive(Default)]
struct Interaction {
    gesture: Gesture,
    cursor_over: Option<Pane>,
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

    fn active_drag(&self) -> Option<&DragState> {
        match &self.gesture {
            Gesture::Dragging(drag) if drag.active => Some(drag),
            _ => None,
        }
    }
}

pub type ResizeWidths = Vec<(Pane, f32)>;

/// What the row may do in layout mode. Without it the row has no strips, no drag and no
/// dividers.
pub struct Editing<Message> {
    /// A block dropped at its final position among the blocks.
    pub on_drop: fn(Pane, usize) -> Message,
    pub on_resize: fn(ResizeWidths) -> Message,
    pub on_duplicate: fn(Pane) -> Message,
    pub on_settings: fn(Pane) -> Message,
    pub on_remove: fn(Pane) -> Message,
}

impl<Message> Clone for Editing<Message> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Message> Copy for Editing<Message> {}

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
    // The block's name on its strip and on the ghost that follows a drag.
    title: String,
}

impl<'a, Message> Content<'a, Message> {
    pub fn new(body: impl Into<Element<'a, Message>>, min_width: f32, basis_width: f32) -> Self {
        Self {
            body: body.into(),
            min_width,
            basis_width,
            max_width: None,
            title: String::new(),
        }
    }

    /// Stops the body at its largest useful width; the slot still fills the row.
    pub fn max_width(mut self, max: Option<WidthCap>) -> Self {
        self.max_width = max;
        self
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }
}

/// A control of a block's title strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    Grip,
    Duplicate,
    Settings,
    Remove,
}

impl Control {
    // Glyphs Segoe UI has (a gear is only in the symbol and emoji fonts); shaping falls
    // back elsewhere.
    fn glyph(self) -> &'static str {
        match self {
            Self::Grip => "\u{2261}",
            Self::Duplicate => "+",
            Self::Settings => "*",
            Self::Remove => "\u{00d7}",
        }
    }
}

/// Where a block's title strip and its controls sit.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Strip {
    // Presses anywhere on it stay with the strip.
    band: Rectangle,
    grip: Rectangle,
    duplicate: Rectangle,
    settings: Rectangle,
    remove: Rectangle,
    // Only the full strip names its block.
    name: Option<Rectangle>,
}

impl Strip {
    fn controls(&self) -> [(Control, Rectangle); 4] {
        [
            (Control::Grip, self.grip),
            (Control::Duplicate, self.duplicate),
            (Control::Settings, self.settings),
            (Control::Remove, self.remove),
        ]
    }

    fn control_at(&self, position: Point) -> Option<Control> {
        self.controls()
            .into_iter()
            .find_map(|(control, rect)| rect.contains(position).then_some(control))
    }

    fn compact(&self) -> bool {
        self.name.is_none()
    }
}

/// The strip of the block in `slot`, in a grid `grid_height` tall: a band across the
/// block's top with the grip and name on the left and the buttons on the right, or, in a
/// grid lower than [`COMPACT_BELOW`], the same four controls as small squares over the
/// block's top-left corner. Every control stays inside the block.
fn strip_layout(slot: Rectangle, grid_height: f32) -> Strip {
    let square =
        |x: f32, y: f32, size: f32| Rectangle::new(Point::new(x, y), Size::new(size, size));
    let room = (slot.width - 2.0 * SIDE_INSET).max(0.0);
    let left = slot.x + SIDE_INSET;
    if grid_height < COMPACT_BELOW {
        let size = (grid_height - 2.0 * COMPACT_INSET)
            .min(COMPACT_ICON)
            .min((room - 3.0 * COMPACT_GAP) / 4.0)
            .max(0.0);
        let y = slot.y + COMPACT_INSET;
        let at = |i: f32| square(left + i * (size + COMPACT_GAP), y, size);
        let band = Rectangle::new(
            Point::new(left, y),
            Size::new(4.0 * size + 3.0 * COMPACT_GAP, size),
        );
        return Strip {
            band,
            grip: at(0.0),
            duplicate: at(1.0),
            settings: at(2.0),
            remove: at(3.0),
            name: None,
        };
    }
    let height = STRIP_HEIGHT.min(slot.height);
    let size = height.min(room / 4.0);
    let y = slot.y + (height - size) / 2.0;
    let right = slot.x + slot.width - SIDE_INSET;
    let grip = square(left, y, size);
    let duplicate = square(right - 3.0 * size, y, size);
    let name_x = grip.x + grip.width + 2.0;
    let name_width = duplicate.x - 2.0 - name_x;
    Strip {
        band: Rectangle::new(slot.position(), Size::new(slot.width, height)),
        grip,
        duplicate,
        settings: square(right - 2.0 * size, y, size),
        remove: square(right - size, y, size),
        name: Some(Rectangle::new(
            Point::new(name_x, slot.y),
            Size::new(name_width.max(0.0), height),
        )),
    }
}

/// Where a block dragged from position `dragged` lands for a pointer at `cursor_x`: its
/// final position, counted as if it were taken out of the row first. The pointer picks
/// the nearest gap between blocks, so passing a block's middle moves past it.
fn insertion_index(cursor_x: f32, bounds: &[Rectangle], dragged: usize) -> usize {
    let gap = bounds
        .iter()
        .filter(|slot| slot.center_x() < cursor_x)
        .count();
    if gap > dragged { gap - 1 } else { gap }
}

/// The x of the gap a block dragged from `from` lands in at final position `to`.
fn insertion_x(bounds: &[Rectangle], from: usize, to: usize) -> Option<f32> {
    let slot = bounds.get(to)?;
    match to.cmp(&from) {
        std::cmp::Ordering::Less => Some(slot.x),
        std::cmp::Ordering::Greater => Some(slot.x + slot.width),
        std::cmp::Ordering::Equal => None,
    }
}

pub struct PaneGrid<'a, Message> {
    entries: Vec<(Pane, Content<'a, Message>)>,
    editing: Option<Editing<Message>>,
    on_hover: fn(Option<Pane>) -> Message,
    // A right press anywhere in a block's slot, in and out of layout mode.
    on_context: Option<fn(Pane) -> Message>,
}

impl<'a, Message: 'a> PaneGrid<'a, Message> {
    pub fn new<T>(
        state: &'a [T],
        view: impl Fn(&'a T) -> (Pane, Content<'a, Message>),
        editing: Option<Editing<Message>>,
        on_hover: fn(Option<Pane>) -> Message,
    ) -> Self {
        Self {
            entries: state.iter().map(view).collect(),
            editing,
            on_hover,
            on_context: None,
        }
    }

    pub fn on_context(mut self, on_context: fn(Pane) -> Message) -> Self {
        self.on_context = Some(on_context);
        self
    }

    fn pane_at(&self, layout: Layout<'_>, cursor: Point) -> Option<Pane> {
        self.entries
            .iter()
            .zip(layout.children())
            .find_map(|((pane, _), child)| child.bounds().contains(cursor).then_some(*pane))
    }

    fn divider_at(&self, layout: Layout<'_>, cursor: Point) -> Option<usize> {
        self.editing.as_ref()?;
        if !layout.bounds().contains(cursor) {
            return None;
        }
        let half = DIVIDER_HIT_WIDTH / 2.0;
        layout
            .children()
            .take(self.entries.len().saturating_sub(1))
            .enumerate()
            .find_map(|(i, child)| {
                let x = child.bounds().x + child.bounds().width;
                ((cursor.x - x).abs() <= half).then_some(i)
            })
    }

    /// The block whose strip is under `position`, with that strip; only in layout mode.
    fn strip_at(&self, layout: Layout<'_>, position: Point) -> Option<(usize, Strip)> {
        self.editing.as_ref()?;
        let height = layout.bounds().height;
        layout.children().enumerate().find_map(|(i, child)| {
            let strip = strip_layout(child.bounds(), height);
            strip.band.contains(position).then_some((i, strip))
        })
    }

    fn control_at(&self, layout: Layout<'_>, position: Point) -> Option<(Pane, Control)> {
        let (index, strip) = self.strip_at(layout, position)?;
        let control = strip.control_at(position)?;
        Some((self.entries.get(index)?.0, control))
    }

    /// What the visuals see of the pointer: nothing while it is over a strip.
    fn child_cursor(&self, layout: Layout<'_>, cursor: mouse::Cursor) -> mouse::Cursor {
        match cursor.position() {
            Some(position) if self.strip_at(layout, position).is_some() => cursor.levitate(),
            _ => cursor,
        }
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
            // A gesture over blocks that changed under it would act on the wrong ones.
            interaction.gesture = Gesture::Idle;
        }
        // Leaving layout mode ends any gesture; nothing is published.
        if self.editing.is_none() {
            interaction.gesture = Gesture::Idle;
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
        if this.cancel_on_escape(interaction, event, shell) {
            return;
        }
        if let Event::Mouse(event) = event
            && (this.update_resize(interaction, event, shell)
                || this.update_interaction(interaction, event, layout, cursor, shell))
        {
            return;
        }

        let child_cursor = this.child_cursor(layout, cursor);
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
                child_cursor,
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
        this.context_press(event, layout, cursor, shell);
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
            Gesture::Dragging(_) => return mouse::Interaction::Grabbing,
            Gesture::Pressing { .. } => return mouse::Interaction::Pointer,
            Gesture::Resizing(_) => return mouse::Interaction::ResizingHorizontally,
            Gesture::Idle => {}
        }
        if let Some(position) = cursor.position()
            && let Some((_, strip)) = self.strip_at(layout, position)
        {
            return match strip.control_at(position) {
                Some(Control::Grip) => mouse::Interaction::Grab,
                Some(_) => mouse::Interaction::Pointer,
                None if self.divider_at(layout, position).is_some() => {
                    mouse::Interaction::ResizingHorizontally
                }
                None => mouse::Interaction::Idle,
            };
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
        child_interaction
    }

    crate::macros::widget_method!(draw this; tree, renderer, theme, defaults, layout, cursor, viewport => {
        let interaction = tree.state.downcast_ref::<Interaction>();
        // While a block is carried or a button held, the visuals see no pointer.
        let child_cursor = match interaction.gesture {
            Gesture::Idle | Gesture::Resizing(_) => this.child_cursor(layout, cursor),
            Gesture::Pressing { .. } | Gesture::Dragging(_) => mouse::Cursor::Unavailable,
        };
        for ((_, content), (child, child_layout)) in this
            .entries
            .iter()
            .zip(tree.children.iter().zip(layout.children()))
        {
            renderer.with_layer(child_layout.bounds(), |renderer| {
                content.body.as_widget().draw(
                    child,
                    renderer,
                    theme,
                    defaults,
                    body_layout(child_layout),
                    child_cursor,
                    viewport,
                );
            });
        }
        if this.editing.is_some() {
            // A layer of its own, so it draws over the visuals' layers.
            renderer.with_layer(layout.bounds(), |renderer| {
                this.draw_layout_mode(interaction, renderer, theme, layout, cursor);
            });
        }
    });
}

/// Text for the grid's own labels, `align_x` within `bounds` and centred vertically.
fn label(content: &str, size: f32, bounds: Size, align_x: core_text::Alignment) -> core_text::Text {
    core_text::Text {
        content: content.to_owned(),
        bounds,
        size: iced::Pixels(size),
        line_height: core_text::LineHeight::default(),
        font: iced::Font::default(),
        align_x,
        align_y: iced::alignment::Vertical::Center,
        shaping: core_text::Shaping::Auto,
        wrapping: core_text::Wrapping::None,
    }
}

fn fill_label(
    renderer: &mut iced::Renderer,
    content: &str,
    size: f32,
    rect: Rectangle,
    centred: bool,
    color: Color,
) {
    if rect.width <= 0.0 || rect.height <= 0.0 || content.is_empty() {
        return;
    }
    let (align_x, x) = if centred {
        (core_text::Alignment::Center, rect.center_x())
    } else {
        (core_text::Alignment::Left, rect.x)
    };
    renderer.fill_text(
        label(content, size, rect.size(), align_x),
        Point::new(x, rect.center_y()),
        color,
        rect,
    );
}

impl<'a, Message: 'a> PaneGrid<'a, Message> {
    fn hover(&self, state: &mut Interaction, pane: Option<Pane>, shell: &mut Shell<'_, Message>) {
        if state.cursor_over != pane {
            state.cursor_over = pane;
            shell.publish((self.on_hover)(pane));
        }
    }

    /// Escape ends a running gesture, puts the row back as it was and keeps the key, so
    /// it does not also leave layout mode. With nothing running, the key is the app's.
    fn cancel_on_escape(
        &self,
        interaction: &mut Interaction,
        event: &Event,
        shell: &mut Shell<'_, Message>,
    ) -> bool {
        let Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(keyboard::key::Named::Escape),
            ..
        }) = event
        else {
            return false;
        };
        match std::mem::take(&mut interaction.gesture) {
            Gesture::Idle => return false,
            Gesture::Resizing(resizing) => {
                if !widths_equal(&resizing.current, &resizing.start) {
                    shell.invalidate_layout();
                }
            }
            Gesture::Pressing { .. } | Gesture::Dragging(_) => {}
        }
        shell.request_redraw();
        shell.capture_event();
        true
    }

    /// A right press the visual left alone opens its block's menu. The whole slot
    /// answers, margins beside a centred body included.
    fn context_press(
        &self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        shell: &mut Shell<'_, Message>,
    ) {
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event
            && let Some(on_context) = self.on_context
            && let Some(pane) = cursor.position().and_then(|p| self.pane_at(layout, p))
        {
            shell.publish(on_context(pane));
            shell.capture_event();
        }
    }

    /// Where a drag lands, if it moves its block.
    fn drop_target(&self, layout: Layout<'_>, drag: &DragState) -> Option<(Pane, usize)> {
        if !drag.active {
            return None;
        }
        let from = self.entries.iter().position(|(p, _)| *p == drag.pane)?;
        let bounds: Vec<_> = layout.children().map(|child| child.bounds()).collect();
        let to = insertion_index(drag.x, &bounds, from);
        (to != from).then_some((drag.pane, to))
    }

    fn button_message(&self, pane: Pane, control: Control) -> Option<Message> {
        let editing = self.editing.as_ref()?;
        match control {
            Control::Grip => None,
            Control::Duplicate => Some((editing.on_duplicate)(pane)),
            Control::Settings => Some((editing.on_settings)(pane)),
            Control::Remove => Some((editing.on_remove)(pane)),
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
        match &mut interaction.gesture {
            Gesture::Dragging(drag) => {
                match event {
                    mouse::Event::CursorMoved { position } => {
                        drag.x = position.x;
                        drag.active |= position.distance(drag.origin) > DRAG_THRESHOLD;
                        shell.request_redraw();
                    }
                    mouse::Event::ButtonReleased(mouse::Button::Left) => {
                        let target = self.drop_target(layout, drag);
                        interaction.gesture = Gesture::Idle;
                        if let Some((pane, to)) = target
                            && let Some(editing) = &self.editing
                        {
                            shell.publish((editing.on_drop)(pane, to));
                        }
                        shell.request_redraw();
                    }
                    mouse::Event::CursorLeft => {
                        interaction.gesture = Gesture::Idle;
                        self.hover(interaction, None, shell);
                        shell.request_redraw();
                    }
                    _ => {}
                }
                shell.capture_event();
                return true;
            }
            Gesture::Pressing { pane, control } => {
                let (pane, control) = (*pane, *control);
                match event {
                    mouse::Event::ButtonReleased(mouse::Button::Left) => {
                        interaction.gesture = Gesture::Idle;
                        let over = cursor.position().and_then(|p| self.control_at(layout, p));
                        if over == Some((pane, control))
                            && let Some(message) = self.button_message(pane, control)
                        {
                            shell.publish(message);
                        }
                    }
                    mouse::Event::CursorLeft => {
                        interaction.gesture = Gesture::Idle;
                        self.hover(interaction, None, shell);
                    }
                    _ => {}
                }
                shell.request_redraw();
                shell.capture_event();
                return true;
            }
            Gesture::Resizing(_) | Gesture::Idle => {}
        }

        let (left, right) = match event {
            mouse::Event::CursorLeft => {
                self.hover(interaction, None, shell);
                return false;
            }
            mouse::Event::ButtonPressed(mouse::Button::Left) => (true, false),
            mouse::Event::ButtonPressed(mouse::Button::Right) => (false, true),
            _ => (false, false),
        };
        let Some(position) = cursor.position().filter(|_| left || right) else {
            return false;
        };
        let strip = self.strip_at(layout, position);
        if right {
            // A strip's right click is the block's menu, never the visual's.
            let Some((index, _)) = strip else {
                return false;
            };
            if let Some(on_context) = self.on_context {
                shell.publish(on_context(self.entries[index].0));
            }
            shell.capture_event();
            return true;
        }
        if let Some((index, strip)) = strip
            && let Some(control) = strip.control_at(position)
        {
            let pane = self.entries[index].0;
            interaction.gesture = match control {
                Control::Grip => Gesture::Dragging(DragState {
                    pane,
                    origin: position,
                    grab_dx: position.x
                        - layout.children().nth(index).map_or(0.0, |c| c.bounds().x),
                    x: position.x,
                    active: false,
                }),
                control => Gesture::Pressing { pane, control },
            };
            shell.capture_event();
            shell.request_redraw();
            return true;
        }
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
        // The rest of a strip, around its name, keeps its presses from the visual.
        if strip.is_some() {
            shell.capture_event();
            return true;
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
                    if let Some(editing) = &self.editing {
                        shell.publish((editing.on_resize)(widths));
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

    /// The strips, and while a block is carried its ghost and the insertion bar.
    fn draw_layout_mode(
        &self,
        interaction: &Interaction,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        let palette = theme.extended_palette();
        let (background, text) = (palette.background.base.color, palette.background.base.text);
        let accent = palette.primary.base.color;
        let danger = palette.danger.base.color;
        let grid = layout.bounds();
        let bounds: Vec<_> = layout.children().map(|child| child.bounds()).collect();
        let drag = interaction.active_drag().and_then(|drag| {
            let from = self.entries.iter().position(|(p, _)| *p == drag.pane)?;
            Some((from, drag))
        });
        // The control lit under the pointer, or the one held down.
        let lit = match interaction.gesture {
            Gesture::Idle => cursor.position().and_then(|p| self.control_at(layout, p)),
            Gesture::Pressing { pane, control } => Some((pane, control)),
            Gesture::Dragging(drag) => Some((drag.pane, Control::Grip)),
            Gesture::Resizing(_) => None,
        };

        for (i, ((pane, content), &slot)) in self.entries.iter().zip(&bounds).enumerate() {
            let strip = strip_layout(slot, grid.height);
            let radius = if strip.compact() { 3.0 } else { 0.0 };
            let alpha = if strip.compact() { 0.75 } else { 0.6 };
            fill_bordered_rect(
                renderer,
                strip.band,
                with_alpha(background, alpha),
                iced::border::rounded(radius),
                true,
            );
            for (control, rect) in strip.controls() {
                if lit == Some((*pane, control)) {
                    let fill = match control {
                        Control::Remove => with_alpha(danger, 0.6),
                        _ => with_alpha(text, 0.18),
                    };
                    fill_bordered_rect(renderer, rect, fill, iced::border::rounded(3.0), true);
                }
                let size = (rect.height * 0.8).clamp(9.0, 15.0);
                fill_label(renderer, control.glyph(), size, rect, true, text);
            }
            if let Some(name) = strip.name {
                let color = with_alpha(text, 0.9);
                fill_label(renderer, &content.title, NAME_TEXT_SIZE, name, false, color);
            }
            // The block being carried looks lifted out of its place.
            if drag.is_some_and(|(from, _)| from == i) {
                fill_rect(renderer, slot, with_alpha(background, 0.55));
            }
        }

        if let Some(r) = interaction.resizing()
            && let Some(child) = bounds.get(r.divider)
        {
            let x = child.x + child.width - 1.0;
            let divider = Rectangle::new(Point::new(x, grid.y), Size::new(2.0, grid.height));
            fill_rect(renderer, divider, with_alpha(accent, 0.75));
        }

        let Some((from, drag)) = drag else {
            return;
        };
        // Above the strips' labels.
        renderer.with_layer(grid, |renderer| {
            let width = bounds[from].width.min(grid.width);
            let x = (drag.x - drag.grab_dx).clamp(grid.x, grid.x + grid.width - width);
            let ghost = Rectangle::new(Point::new(x, grid.y), Size::new(width, grid.height));
            let border = iced::border::color(with_alpha(accent, 0.85))
                .width(1.5)
                .rounded(2.0);
            fill_bordered_rect(renderer, ghost, with_alpha(accent, 0.2), border, true);
            let title = &self.entries[from].1.title;
            fill_label(renderer, title, GHOST_TEXT_SIZE, ghost, true, text);

            let to = insertion_index(drag.x, &bounds, from);
            if let Some(gap) = insertion_x(&bounds, from, to) {
                let max_x = grid.x + grid.width - INSERTION_BAR_WIDTH;
                let x = (gap - INSERTION_BAR_WIDTH / 2.0).clamp(grid.x, max_x.max(grid.x));
                let bar = Rectangle::new(
                    Point::new(x, grid.y),
                    Size::new(INSERTION_BAR_WIDTH, grid.height),
                );
                fill_rect(renderer, bar, accent);
            }
        });
    }
}

/// Drives a grid's gestures without a window or a renderer.
#[cfg(test)]
pub(crate) struct GridDriver<Message: 'static> {
    grid: PaneGrid<'static, Message>,
    node: layout::Node,
    interaction: Interaction,
    messages: Vec<Message>,
    cursor: Point,
}

#[cfg(test)]
impl<Message: 'static> GridDriver<Message> {
    pub(crate) fn new(
        panes: &[Pane],
        widths: &[f32],
        height: f32,
        editing: Option<Editing<Message>>,
        on_hover: fn(Option<Pane>) -> Message,
    ) -> Self {
        let entries = panes
            .iter()
            .map(|&pane| {
                let body = iced::widget::Space::new();
                (
                    pane,
                    Content::new(body, 0.0, 1.0).title(format!("{pane:?}")),
                )
            })
            .collect();
        let mut x = 0.0;
        let slots = widths
            .iter()
            .map(|&width| {
                let size = Size::new(width, height);
                let slot = layout::Node::with_children(size, vec![layout::Node::new(size)])
                    .move_to(Point::new(x, 0.0));
                x += width;
                slot
            })
            .collect();
        Self {
            grid: PaneGrid {
                entries,
                editing,
                on_hover,
                on_context: None,
            },
            node: layout::Node::with_children(Size::new(x, height), slots),
            interaction: Interaction {
                panes: panes.to_vec(),
                ..Interaction::default()
            },
            messages: Vec::new(),
            cursor: Point::ORIGIN,
        }
    }

    /// The middle of block `slot`'s grip.
    pub(crate) fn grip(&self, slot: usize) -> Point {
        let layout = Layout::new(&self.node);
        let bounds = layout.children().nth(slot).expect("a block").bounds();
        strip_layout(bounds, layout.bounds().height).grip.center()
    }

    /// Whether the grid took the event.
    pub(crate) fn mouse(&mut self, event: mouse::Event) -> bool {
        if let mouse::Event::CursorMoved { position } = event {
            self.cursor = position;
        }
        let layout = Layout::new(&self.node);
        let mut shell = Shell::new(&mut self.messages);
        let cursor = mouse::Cursor::Available(self.cursor);
        self.grid
            .update_resize(&mut self.interaction, &event, &mut shell)
            || self.grid.update_interaction(
                &mut self.interaction,
                &event,
                layout,
                cursor,
                &mut shell,
            )
    }

    pub(crate) fn press(&mut self, at: Point) -> bool {
        self.cursor = at;
        self.mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
    }

    pub(crate) fn move_to(&mut self, position: Point) {
        self.mouse(mouse::Event::CursorMoved { position });
    }

    pub(crate) fn release(&mut self) {
        self.mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
    }

    pub(crate) fn with_context(mut self, on_context: fn(Pane) -> Message) -> Self {
        self.grid.on_context = Some(on_context);
        self
    }

    /// A right press at `at`, reaching the slot when the grid's own handling leaves it.
    pub(crate) fn right_press(&mut self, at: Point) {
        self.cursor = at;
        let event = mouse::Event::ButtonPressed(mouse::Button::Right);
        if !self.mouse(event) {
            let layout = Layout::new(&self.node);
            let mut shell = Shell::new(&mut self.messages);
            let cursor = mouse::Cursor::Available(at);
            self.grid
                .context_press(&Event::Mouse(event), layout, cursor, &mut shell);
        }
    }

    pub(crate) fn escape(&mut self) -> bool {
        let key = keyboard::Key::Named(keyboard::key::Named::Escape);
        let event = Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Escape),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
            text: None,
            repeat: false,
        });
        let mut shell = Shell::new(&mut self.messages);
        self.grid
            .cancel_on_escape(&mut self.interaction, &event, &mut shell)
    }

    pub(crate) fn dragging(&self) -> bool {
        matches!(self.interaction.gesture, Gesture::Dragging(_))
    }

    /// Everything published so far.
    pub(crate) fn drops(&self) -> &[Message] {
        &self.messages
    }

    pub(crate) fn into_messages(self) -> Vec<Message> {
        self.messages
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

    fn row_of(widths: &[f32]) -> Vec<Rectangle> {
        let mut x = 0.0;
        widths
            .iter()
            .map(|&width| {
                let slot = Rectangle::new(Point::new(x, 0.0), Size::new(width, 100.0));
                x += width;
                slot
            })
            .collect()
    }

    #[test]
    fn insertion_index_follows_the_nearest_gap() {
        let bounds = row_of(&[100.0; 4]);
        // Over the right half of block 1 while dragging block 3: it lands third.
        assert_eq!(insertion_index(175.0, &bounds, 3), 2);
        assert_eq!(insertion_index(125.0, &bounds, 3), 1);
        assert_eq!(insertion_index(-50.0, &bounds, 3), 0);
        // Over itself, or either gap beside it, nothing moves.
        assert_eq!(insertion_index(340.0, &bounds, 3), 3);
        assert_eq!(insertion_index(260.0, &bounds, 3), 3);
        // Counted as if the dragged block were taken out first.
        assert_eq!(insertion_index(390.0, &bounds, 0), 3);
        assert_eq!(insertion_index(260.0, &bounds, 0), 2);
        assert_eq!(insertion_index(160.0, &bounds, 0), 1);
        assert_eq!(insertion_index(40.0, &bounds, 0), 0);
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Test {
        Dropped(Pane, usize),
        Hovered,
        Other,
    }

    fn editing() -> Editing<Test> {
        Editing {
            on_drop: Test::Dropped,
            on_resize: |_| Test::Other,
            on_duplicate: |_| Test::Other,
            on_settings: |_| Test::Other,
            on_remove: |_| Test::Other,
        }
    }

    const PANES: [Pane; 4] = [InstanceId(1), InstanceId(2), InstanceId(3), InstanceId(4)];

    fn grip_of(slot: usize) -> Point {
        let bounds = row_of(&[100.0; 4]);
        strip_layout(bounds[slot], 100.0).grip.center()
    }

    #[test]
    fn a_cancelled_drag_publishes_nothing() {
        let cancels: [fn(&mut GridDriver<Test>) -> bool; 2] = [
            |grid| grid.mouse(mouse::Event::CursorLeft),
            |grid| grid.escape(),
        ];
        for cancel in cancels {
            let mut grid = GridDriver::new(&PANES, &[100.0; 4], 100.0, Some(editing()), |_| {
                Test::Hovered
            });
            assert!(grid.press(grip_of(0)), "the grip takes the press");
            grid.move_to(Point::new(350.0, 50.0));
            assert!(grid.dragging());
            assert!(cancel(&mut grid), "the cancel is captured");
            assert!(!grid.dragging());
            grid.move_to(Point::new(360.0, 50.0));
            grid.release();
            assert_eq!(grid.drops(), [], "nothing moved");
            // With nothing running, Escape is left to the app.
            assert!(!grid.escape());
        }
    }

    #[test]
    fn a_drag_publishes_one_drop_on_release() {
        let mut grid = GridDriver::new(&PANES, &[100.0; 4], 100.0, Some(editing()), |_| {
            Test::Hovered
        });
        grid.press(grip_of(0));
        for x in [60.0, 140.0, 220.0, 260.0, 340.0, 390.0] {
            grid.move_to(Point::new(x, 50.0));
            assert_eq!(grid.drops(), [], "nothing moves before the drop");
        }
        grid.release();
        assert_eq!(grid.drops(), [Test::Dropped(PANES[0], 3)]);
        assert!(!grid.dragging());

        // Dropped where it was: no message.
        let mut grid = GridDriver::new(&PANES, &[100.0; 4], 100.0, Some(editing()), |_| {
            Test::Hovered
        });
        grid.press(grip_of(1));
        grid.move_to(Point::new(240.0, 50.0));
        grid.release();
        assert_eq!(grid.drops(), []);
    }

    #[test]
    fn only_the_grip_starts_a_drag_and_only_in_layout_mode() {
        let mut grid = GridDriver::new(&PANES, &[100.0; 4], 100.0, Some(editing()), |_| {
            Test::Hovered
        });
        // The visual's own area keeps its presses.
        assert!(!grid.press(Point::new(50.0, 70.0)));
        assert!(!grid.dragging());
        let mut locked = GridDriver::new(&PANES, &[100.0; 4], 100.0, None, |_| Test::Hovered);
        assert!(!locked.press(grip_of(0)));
        assert!(!locked.dragging());
    }

    #[test]
    fn a_right_press_anywhere_in_a_slot_opens_its_menu() {
        for editing in [None, Some(editing())] {
            let layout_mode = editing.is_some();
            let mut grid = GridDriver::new(&PANES, &[100.0; 4], 100.0, editing, |_| Test::Hovered)
                .with_context(|pane| Test::Dropped(pane, usize::MAX));
            // The margin of a block, its strip, and another block's body.
            grid.right_press(Point::new(102.0, 95.0));
            grid.right_press(Point::new(150.0, 10.0));
            grid.right_press(Point::new(350.0, 60.0));
            let menus = [PANES[1], PANES[1], PANES[3]].map(|pane| Test::Dropped(pane, usize::MAX));
            assert_eq!(grid.drops(), menus, "layout mode: {layout_mode}");
        }
    }

    #[test]
    fn strip_buttons_act_on_release_over_themselves() {
        let editing = Editing {
            on_duplicate: |pane| Test::Dropped(pane, 0),
            on_remove: |pane| Test::Dropped(pane, 1),
            ..editing()
        };
        let mut grid =
            GridDriver::new(&PANES, &[100.0; 4], 100.0, Some(editing), |_| Test::Hovered);
        let strip = strip_layout(row_of(&[100.0; 4])[2], 100.0);
        assert!(grid.press(strip.duplicate.center()));
        grid.release();
        // Pressed on Remove, released elsewhere: nothing.
        assert!(grid.press(strip.remove.center()));
        grid.move_to(Point::new(250.0, 70.0));
        grid.release();
        // The name's part of the strip keeps its press from the visual.
        assert!(grid.press(Point::new(230.0, 10.0)));
        grid.release();
        assert_eq!(grid.drops(), [Test::Dropped(PANES[2], 0)]);
    }

    #[test]
    fn the_compact_strip_keeps_every_control_reachable() {
        let height = 24.0;
        assert!(height < COMPACT_BELOW);
        for width in [400.0, 120.0, 80.0] {
            let slot = Rectangle::new(Point::new(100.0, 0.0), Size::new(width, height));
            let strip = strip_layout(slot, height);
            let controls = strip.controls();
            for (control, rect) in controls {
                assert!(
                    rect.width >= 12.0 && rect.height >= 12.0,
                    "{control:?} {rect:?}"
                );
                let inside = rect.x >= slot.x
                    && rect.y >= slot.y
                    && rect.x + rect.width <= slot.x + slot.width
                    && rect.y + rect.height <= slot.y + slot.height;
                assert!(inside, "{control:?} {rect:?} outside {slot:?}");
                assert_eq!(strip.control_at(rect.center()), Some(control));
            }
            for (i, (a, ra)) in controls.iter().enumerate() {
                for (b, rb) in &controls[i + 1..] {
                    let apart = ra.intersection(rb).is_none_or(|r| r.width * r.height < EPS);
                    assert!(apart, "{a:?} overlaps {b:?}");
                }
            }
        }
        // A taller grid has the full strip along the block's top.
        let slot = Rectangle::new(Point::ORIGIN, Size::new(300.0, 120.0));
        let strip = strip_layout(slot, 120.0);
        assert_eq!(strip.band.height, STRIP_HEIGHT);
        assert!(strip.name.is_some());
    }

    #[test]
    fn resize_widths_takes_from_nearest_pane_first() {
        assert_eq!(
            resize_widths(&[200.0, 300.0, 500.0], &[100.0, 250.0, 100.0], 0, 200.0),
            [400.0, 250.0, 350.0],
        );
    }
}
