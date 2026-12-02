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
use std::time::{Duration, Instant};

use crate::domain::visuals::InstanceId;
use crate::util::color::with_alpha;
use crate::visuals::render::common::{fill_bordered_rect, fill_rect};

pub type Pane = InstanceId;

const DIVIDER_HIT_WIDTH: f32 = 8.0;
/// A divider with less room than this to move is inert.
const MIN_DIVIDER_TRAVEL: f32 = 0.5;
const EPS: f32 = 0.001;
/// The title strip laid over the top of each block in layout mode.
const STRIP_HEIGHT: f32 = 20.0;
/// Below this grid height the strip shrinks to a row of icons in the block's top-left corner.
const COMPACT_BELOW: f32 = 48.0;
const COMPACT_ICON: f32 = 16.0;
/// The least a compact control shrinks to, still easy to click.
const COMPACT_MIN_ICON: f32 = 12.0;
const COMPACT_INSET: f32 = 2.0;
const COMPACT_GAP: f32 = 2.0;
// Controls keep clear of the dividers' hit zones, so a press is never ambiguous.
const SIDE_INSET: f32 = DIVIDER_HIT_WIDTH / 2.0;
const INSERTION_BAR_WIDTH: f32 = 4.0;
// A press on the grip becomes a drag once the pointer has moved this far.
const DRAG_THRESHOLD: f32 = 4.0;
const NAME_TEXT_SIZE: f32 = 11.0;
const GHOST_TEXT_SIZE: f32 = 13.0;
/// The ghost's title keeps this far from the ghost's sides.
const GHOST_TEXT_INSET: f32 = 4.0;
/// A divider within this many px of a clean split lands on it, unless Shift is held.
const SNAP_DISTANCE: f32 = 8.0;
/// Two presses on one divider this close together make a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// The fractions of the two resized blocks' combined width a divider snaps to.
const SNAP_FRACTIONS: [f32; 5] = [1.0 / 2.0, 1.0 / 3.0, 2.0 / 3.0, 1.0 / 4.0, 3.0 / 4.0];
/// The pill drawn on each divider in layout mode.
const HANDLE_WIDTH: f32 = 3.0;
const HANDLE_HEIGHT: f32 = 24.0;
const HANDLE_INSET: f32 = 4.0;
/// The two resized blocks' shares, shown while a divider is dragged.
const SHARE_TEXT_SIZE: f32 = 11.0;
const SHARE_HEIGHT: f32 = 18.0;
const SHARE_INSET: f32 = 4.0;

struct ResizeState {
    divider: usize,
    // The two blocks the divider resizes: see `resized_pair`.
    pair: (usize, usize),
    origin_x: f32,
    start: Vec<f32>,
    // The widths the pair's left block may take, from both blocks' minimums and maximums.
    range: (f32, f32),
    current: Vec<f32>,
    // The pointer's last x, so a change of Shift re-snaps where it stands.
    x: f32,
    // Moved past the drag threshold: this press is no half of a double click.
    dragged: bool,
}

impl ResizeState {
    /// Follows the pointer at `x`, snapping unless `free`; whether the widths changed.
    /// Until the pointer has moved past the drag threshold nothing moves, so a click with a
    /// little jitter neither snaps the divider nor publishes.
    fn follow(&mut self, x: f32, free: bool) -> bool {
        self.x = x;
        self.dragged |= (x - self.origin_x).abs() > DRAG_THRESHOLD;
        if !self.dragged {
            return false;
        }
        let (l, r) = self.pair;
        let (Some(&left), Some(&right)) = (self.start.get(l), self.start.get(r)) else {
            return false;
        };
        let proposed = left + (x - self.origin_x);
        let next_left = snap_split(left, right, proposed, &self.start, free, self.range);
        let next = with_split(&self.start, self.pair, next_left);
        if widths_equal(&next, &self.current) {
            return false;
        }
        self.current = next;
        true
    }

    /// The resized pair's shares, shown while the divider is dragged.
    fn share(&self) -> Option<String> {
        let (l, r) = self.pair;
        let (&left, &right) = (self.current.get(l)?, self.current.get(r)?);
        Some(share_label(left, right, self.current.iter().sum()))
    }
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
    // Shift held drags a divider freely.
    modifiers: keyboard::Modifiers,
    // The divider last pressed without a drag, and when: the first half of a double click.
    last_click: Option<(usize, Instant)>,
    hovered_divider: Option<usize>,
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
    /// In a bar, the row it becomes once layout mode ends: the divider label then also
    /// shows where the edge will be there. In a window, none.
    pub full_row: Option<FullRow>,
}

/// The row a bar shows once layout mode ends, from the narrower one being arranged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FullRow {
    /// How much wider it is: the room layout mode's chips take at its right end.
    pub reserve: f32,
    /// Physical pixels per logical pixel on the bar's monitor.
    pub scale: f32,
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
    // Plain glyphs centred on the maths axis like "+", so they line up. "*" sits up near
    // the cap height, and a gear comes from the emoji font, in colour. Segoe UI lacks the
    // asterisk operator: shaping takes it from Segoe UI Symbol (elsewhere, from fonts such
    // as DejaVu Sans).
    fn glyph(self) -> &'static str {
        match self {
            Self::Grip => "\u{2261}",
            Self::Duplicate => "+",
            Self::Settings => "\u{2217}",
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

/// The strip of the block in `slot`, in a grid `grid_height` tall, `top` px below the
/// block's top edge (clear of what lies over that edge): a band across the block with
/// the grip and name on the left and the buttons on the right, or, in a grid lower than
/// [`COMPACT_BELOW`], the same four controls as small squares near the block's top-left
/// corner, shrunk to fit under `top` but never below [`COMPACT_MIN_ICON`]. Every control
/// stays inside the block.
fn strip_layout(slot: Rectangle, grid_height: f32, top: f32) -> Strip {
    let square =
        |x: f32, y: f32, size: f32| Rectangle::new(Point::new(x, y), Size::new(size, size));
    let top = top.clamp(0.0, slot.height.max(0.0));
    let room = (slot.width - 2.0 * SIDE_INSET).max(0.0);
    let left = slot.x + SIDE_INSET;
    if grid_height < COMPACT_BELOW {
        let size = (grid_height - top - 2.0 * COMPACT_INSET)
            .clamp(COMPACT_MIN_ICON, COMPACT_ICON)
            .min((room - 3.0 * COMPACT_GAP) / 4.0)
            .max(0.0);
        let y = slot.y + top + COMPACT_INSET;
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
    let height = STRIP_HEIGHT.min(slot.height - top);
    let size = height.min(room / 4.0);
    let band_y = slot.y + top;
    let y = band_y + (height - size) / 2.0;
    let right = slot.x + slot.width - SIDE_INSET;
    let grip = square(left, y, size);
    let duplicate = square(right - 3.0 * size, y, size);
    let name_x = grip.x + grip.width + 2.0;
    let name_width = duplicate.x - 2.0 - name_x;
    Strip {
        band: Rectangle::new(Point::new(slot.x, band_y), Size::new(slot.width, height)),
        grip,
        duplicate,
        settings: square(right - 2.0 * size, y, size),
        remove: square(right - size, y, size),
        name: Some(Rectangle::new(
            Point::new(name_x, band_y),
            Size::new(name_width.max(0.0), height),
        )),
    }
}

/// Where a block dragged from position `dragged` lands for a pointer at `cursor_x`: its
/// final position, counted as if it were taken out of the row first. The pointer picks
/// the nearest gap between blocks, so passing a block's middle moves past it. A block
/// carried in from outside the row (`None`) takes the gap itself.
fn insertion_index(cursor_x: f32, bounds: &[Rectangle], dragged: Option<usize>) -> usize {
    let gap = bounds
        .iter()
        .filter(|slot| slot.center_x() < cursor_x)
        .count();
    match dragged {
        Some(dragged) if gap > dragged => gap - 1,
        _ => gap,
    }
}

/// The x of the gap a block dragged from `from` (`None`: carried in) lands in at final
/// position `to`; none when it would not move.
fn insertion_x(bounds: &[Rectangle], from: Option<usize>, to: usize) -> Option<f32> {
    let Some(from) = from else {
        return (bounds.get(to).map(|slot| slot.x))
            .or_else(|| bounds.last().map(|slot| slot.x + slot.width));
    };
    let slot = bounds.get(to)?;
    match to.cmp(&from) {
        std::cmp::Ordering::Less => Some(slot.x),
        std::cmp::Ordering::Greater => Some(slot.x + slot.width),
        std::cmp::Ordering::Equal => None,
    }
}

/// The widths the left of two resized blocks sharing `pair` px may take, each given as
/// `(min, max)` with no maximum meaning unbounded. When the limits cannot all hold, the
/// middle of the empty range, kept within the pair.
fn split_range(left: (f32, Option<f32>), right: (f32, Option<f32>), pair: f32) -> (f32, f32) {
    let (min_left, max_left) = (left.0, left.1.unwrap_or(f32::INFINITY));
    let (min_right, max_right) = (right.0, right.1.unwrap_or(f32::INFINITY));
    let low = min_left.max(pair - max_right);
    let high = max_left.min(pair - min_right);
    if low <= high {
        return (low, high);
    }
    let middle = ((low + high) / 2.0).clamp(0.0, pair.max(0.0));
    (middle, middle)
}

/// Where the divider between blocks `left` and `right` px wide goes when the pointer
/// asks for `proposed_left`: onto the nearest clean split within [`SNAP_DISTANCE`] (a
/// half, third or quarter of the pair, or the width every block in `all` would have if
/// equal), unless `free`. Only splits inside `range` count, and the result stays in it.
fn snap_split(
    left: f32,
    right: f32,
    proposed_left: f32,
    all: &[f32],
    free: bool,
    range: (f32, f32),
) -> f32 {
    let clamp = |width: f32| width.max(range.0).min(range.1);
    if free {
        return clamp(proposed_left);
    }
    let pair = left + right;
    let equal = (!all.is_empty()).then(|| all.iter().sum::<f32>() / all.len() as f32);
    let targets = SNAP_FRACTIONS.iter().map(|f| f * pair).chain(equal);
    targets
        .filter(|&target| target >= range.0 - EPS && target <= range.1 + EPS)
        .map(|target| (target, (target - proposed_left).abs()))
        .filter(|&(_, distance)| distance <= SNAP_DISTANCE)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or_else(|| clamp(proposed_left), |(target, _)| clamp(target))
}

/// `widths` with the left block of `pair` made `left` wide and the right one taking the
/// rest of their combined width; every other block keeps its width.
fn with_split(widths: &[f32], pair: (usize, usize), left: f32) -> Vec<f32> {
    let mut next = widths.to_vec();
    if let (Some(&a), Some(&b)) = (widths.get(pair.0), widths.get(pair.1)) {
        next[pair.0] = left;
        next[pair.1] = a + b - left;
    }
    next
}

/// The two blocks `divider` resizes, given each block's `(min, max)`: the nearest block
/// on each side that is not frozen. A frozen block, whose own range is too narrow to move
/// in, keeps its width and slides along between them; any other block counts, even one
/// at its minimum or its largest useful width. None when a side has only frozen blocks.
fn resized_pair(limits: &[(f32, Option<f32>)], divider: usize) -> Option<(usize, usize)> {
    let free = |&i: &usize| {
        let (min, max) = limits[i];
        max.is_none_or(|max| max - min >= MIN_DIVIDER_TRAVEL)
    };
    // Found first, so `divider` is known to be inside the row.
    let right = (divider + 1..limits.len()).find(free)?;
    let left = (0..=divider).rev().find(free)?;
    Some((left, right))
}

/// Whether a press on `divider` at `now` completes a double click begun by `last`.
fn is_double_click(last: Option<(usize, Instant)>, divider: usize, now: Instant) -> bool {
    last.is_some_and(|(last, at)| {
        last == divider && now.saturating_duration_since(at) <= DOUBLE_CLICK
    })
}

/// Two resized blocks' widths as whole percentages of a row `total` px wide.
fn share_label(left: f32, right: f32, total: f32) -> String {
    let percent = |width: f32| {
        if total > EPS {
            (width / total * 100.0).round().max(0.0) as u32
        } else {
            0
        }
    };
    format!("{} % · {} %", percent(left), percent(right))
}

/// Where the share label `text` sits for a divider at `x`: centred on it at the top of
/// `grid`, and inside it.
fn share_label_rect(grid: Rectangle, x: f32, text: &str) -> Rectangle {
    let width = (text.chars().count() as f32 * SHARE_TEXT_SIZE * 0.6 + 12.0).min(grid.width);
    let height = SHARE_HEIGHT.min(grid.height);
    let left = (x - width / 2.0).clamp(grid.x, grid.x + grid.width - width);
    let top = grid.y + SHARE_INSET.min((grid.height - height) / 2.0).max(0.0);
    Rectangle::new(Point::new(left, top), Size::new(width, height))
}

/// The pill on a divider at `x`, centred on it; it shrinks in a low grid.
fn handle_rect(grid: Rectangle, x: f32) -> Rectangle {
    let height = HANDLE_HEIGHT.min(grid.height - 2.0 * HANDLE_INSET).max(0.0);
    Rectangle::new(
        Point::new(x - HANDLE_WIDTH / 2.0, grid.center_y() - height / 2.0),
        Size::new(HANDLE_WIDTH, height),
    )
}

pub struct PaneGrid<'a, Message> {
    entries: Vec<(Pane, Content<'a, Message>)>,
    editing: Option<Editing<Message>>,
    on_hover: fn(Option<Pane>) -> Message,
    // A right press anywhere in a block's slot, in and out of layout mode.
    on_context: Option<fn(Pane) -> Message>,
    // A new block carried in from outside while the button is held.
    incoming: Option<OnRelease<'a, Message>>,
    // How far below the blocks' top edge their strips start.
    strip_top: f32,
}

/// Where a block carried in was let go: its position in the row, or `None` off the row.
type OnRelease<'a, Message> = Box<dyn Fn(Option<usize>) -> Message + 'a>;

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
            incoming: None,
            strip_top: 0.0,
        }
    }

    pub fn on_context(mut self, on_context: fn(Pane) -> Message) -> Self {
        self.on_context = Some(on_context);
        self
    }

    /// Starts the blocks' strips `top` px below their top edge, clear of what lies over it.
    pub fn strip_top(mut self, top: f32) -> Self {
        self.strip_top = top;
        self
    }

    /// A new block is being carried in from outside the row, its button held: the row
    /// shows the gap it would land in, and says on release where that was, if anywhere.
    /// The pointer leaving the window lets it go off the row.
    pub fn incoming(mut self, on_release: impl Fn(Option<usize>) -> Message + 'a) -> Self {
        self.incoming = Some(Box::new(on_release));
        self
    }

    fn pane_at(&self, layout: Layout<'_>, cursor: Point) -> Option<Pane> {
        self.entries
            .iter()
            .zip(layout.children())
            .find_map(|((pane, _), child)| child.bounds().contains(cursor).then_some(*pane))
    }

    /// The divider under `cursor`, if it can move.
    fn divider_at(&self, layout: Layout<'_>, cursor: Point) -> Option<usize> {
        self.editing.as_ref()?;
        if !layout.bounds().contains(cursor) {
            return None;
        }
        let half = DIVIDER_HIT_WIDTH / 2.0;
        self.live_dividers(layout)
            .find(|&(_, x)| (cursor.x - x).abs() <= half)
            .map(|(i, _)| i)
    }

    /// The dividers that can move, with their x. One with no block to resize on a side
    /// (only frozen blocks there), or whose resized pair leaves it no room, is inert: no
    /// handle, no cursor, no gesture.
    fn live_dividers<'b>(&'b self, layout: Layout<'b>) -> impl Iterator<Item = (usize, f32)> + 'b {
        let widths: Vec<_> = layout
            .children()
            .map(|c| c.bounds().width.max(0.0))
            .collect();
        let height = layout.bounds().height;
        layout
            .children()
            .take(self.entries.len().saturating_sub(1))
            .enumerate()
            .filter(move |&(i, _)| self.divider_split(&widths, height, i).is_some())
            .map(|(i, child)| (i, child.bounds().x + child.bounds().width))
    }

    /// The block whose strip is under `position`, with that strip; only in layout mode.
    fn strip_at(&self, layout: Layout<'_>, position: Point) -> Option<(usize, Strip)> {
        self.editing.as_ref()?;
        let height = layout.bounds().height;
        layout.children().enumerate().find_map(|(i, child)| {
            let strip = strip_layout(child.bounds(), height, self.strip_top);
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

    /// The handles drawn on the dividers that can move, by divider.
    fn divider_handles(&self, layout: Layout<'_>) -> Vec<(usize, Rectangle)> {
        let grid = layout.bounds();
        self.live_dividers(layout)
            .map(|(i, x)| (i, handle_rect(grid, x)))
            .filter(|(_, handle)| handle.height > 0.0)
            .collect()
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

    /// Each block's own `(min, max)` in a row of `widths`, `height` tall: its minimum,
    /// shrunk with the others' when they overflow the row, and its largest useful width,
    /// floored at that minimum (none: unbounded).
    fn block_limits(&self, widths: &[f32], height: f32) -> Vec<(f32, Option<f32>)> {
        let mins = fit_mins(self.min_widths(), widths.iter().sum());
        self.entries
            .iter()
            .zip(mins)
            .map(|((_, content), min)| {
                let max = content
                    .max_width
                    .map(|cap| finite_nonnegative(cap.resolve(height)).max(min));
                (min, max)
            })
            .collect()
    }

    /// The pair `divider` resizes in a row of `widths`, `height` tall (see
    /// [`resized_pair`]), and the widths its left block may take: neither block below its
    /// minimum nor past its largest useful width. None when the divider is inert: no
    /// pair, or less room than [`MIN_DIVIDER_TRAVEL`].
    fn divider_split(
        &self,
        widths: &[f32],
        height: f32,
        divider: usize,
    ) -> Option<((usize, usize), (f32, f32))> {
        let limits = self.block_limits(widths, height);
        let (l, r) = resized_pair(&limits, divider)?;
        let pair = widths.get(l)? + widths.get(r)?;
        let range = split_range(limits[l], limits[r], pair);
        (range.1 - range.0 >= MIN_DIVIDER_TRAVEL).then_some(((l, r), range))
    }

    /// The label shown while `resizing` a row `row` px wide and tall. In a bar, it ends with
    /// where the divider will be once layout mode ends, in physical pixels from the bar's
    /// left: the widths, taken as bases, solved at the full row's width.
    fn share_label(&self, resizing: &ResizeState, row: Size) -> Option<String> {
        let share = resizing.share()?;
        let Some(full_row) = self.editing.as_ref().and_then(|editing| editing.full_row) else {
            return Some(share);
        };
        let specs = (self.width_specs(row.height))
            .zip(&resizing.current)
            .map(|((min, _, max), &width)| (min, width, max));
        let widths = solve_widths(specs, row.width + full_row.reserve);
        let edge: f32 = widths.iter().take(resizing.divider + 1).sum();
        let x = (edge * full_row.scale).round().max(0.0) as u32;
        Some(format!("{share} · x {x}"))
    }

    fn resize_message(&self, widths: &[f32]) -> Option<Message> {
        let editing = self.editing.as_ref()?;
        let widths = self
            .entries
            .iter()
            .map(|(pane, _)| *pane)
            .zip(widths.iter().copied())
            .collect();
        Some((editing.on_resize)(widths))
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
            interaction.last_click = None;
        }
        // Leaving layout mode ends any gesture; nothing is published.
        if self.editing.is_none() {
            interaction.gesture = Gesture::Idle;
            interaction.last_click = None;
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
        Self::track_modifiers(interaction, event, shell);
        this.cancel_on_unfocus(interaction, event, shell);
        if this.handle_keys(interaction, event, shell) {
            return;
        }
        if let Event::Mouse(event) = event
            && (this.update_incoming(event, layout, cursor, shell)
                || this.update_resize(interaction, event, shell)
                || this.update_interaction(interaction, event, layout, cursor, Instant::now(), shell))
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
        if self.incoming.is_some() && cursor.is_over(layout.bounds()) {
            return mouse::Interaction::Grabbing;
        }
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
            _ if this.incoming.is_some() => mouse::Cursor::Unavailable,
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

/// One of the grid's own labels in `rect`, left-aligned or `centred`, and centred
/// vertically: the text and where it is drawn from. It stays on one line; whatever does
/// not fit is cut at `rect`'s edges, the clip `fill_label` draws it with.
///
/// `fill_text` ignores `Wrapping`: the renderers shape it through the graphics text cache,
/// whose key leaves wrapping out, so cosmic-text wraps at the bounds' width. Unbounded in
/// width, the text has nowhere to wrap.
fn label(content: &str, size: f32, rect: Rectangle, centred: bool) -> (core_text::Text, Point) {
    let (align_x, x) = if centred {
        (core_text::Alignment::Center, rect.center_x())
    } else {
        (core_text::Alignment::Left, rect.x)
    };
    let text = core_text::Text {
        content: content.to_owned(),
        bounds: Size::new(f32::INFINITY, rect.height),
        size: iced::Pixels(size),
        line_height: core_text::LineHeight::default(),
        font: iced::Font::default(),
        align_x,
        align_y: iced::alignment::Vertical::Center,
        shaping: core_text::Shaping::Auto,
        wrapping: core_text::Wrapping::None,
    };
    (text, Point::new(x, rect.center_y()))
}

/// How wide `content` is on one line at `size` in the grid's font.
fn label_width(content: &str, size: f32) -> f32 {
    use core_text::Paragraph as _;
    let (text, _) = label(content, size, Rectangle::with_size(Size::INFINITE), false);
    <iced::Renderer as core_text::Renderer>::Paragraph::with_text(text.with_content(content))
        .min_bounds()
        .width
}

/// Where a carried block's ghost shows a title `title_width` px wide: centred in the
/// ghost, inside its inset, when it fits; otherwise from the inset's left edge, cut at its
/// right like a strip's name. The rect to draw it in, and whether it is centred.
fn ghost_title(ghost: Rectangle, title_width: f32) -> (Rectangle, bool) {
    let inset = GHOST_TEXT_INSET.min(ghost.width / 2.0);
    let rect = Rectangle::new(
        Point::new(ghost.x + inset, ghost.y),
        Size::new(ghost.width - 2.0 * inset, ghost.height),
    );
    (rect, title_width <= rect.width)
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
    let (text, position) = label(content, size, rect, centred);
    renderer.fill_text(text, position, color, rect);
}

impl<'a, Message: 'a> PaneGrid<'a, Message> {
    fn hover(&self, state: &mut Interaction, pane: Option<Pane>, shell: &mut Shell<'_, Message>) {
        if state.cursor_over != pane {
            state.cursor_over = pane;
            shell.publish((self.on_hover)(pane));
        }
    }

    /// Ends a running gesture without publishing it, the row back as it was; whether one
    /// was running.
    fn end_gesture(interaction: &mut Interaction, shell: &mut Shell<'_, Message>) -> bool {
        match std::mem::take(&mut interaction.gesture) {
            Gesture::Idle => return false,
            Gesture::Resizing(resizing) => {
                interaction.last_click = None;
                if !widths_equal(&resizing.current, &resizing.start) {
                    shell.invalidate_layout();
                }
            }
            Gesture::Pressing { .. } | Gesture::Dragging(_) => {}
        }
        shell.request_redraw();
        true
    }

    /// The keys the grid keeps while a gesture runs: Escape ends it, so it does not also
    /// leave layout mode, and Ctrl+Z waits, so an undo cannot land under a resize that
    /// would then write over it. With nothing running, the keys are the app's.
    fn handle_keys(
        &self,
        interaction: &mut Interaction,
        event: &Event,
        shell: &mut Shell<'_, Message>,
    ) -> bool {
        let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event else {
            return false;
        };
        let kept = match key {
            keyboard::Key::Named(keyboard::key::Named::Escape) => {
                Self::end_gesture(interaction, shell)
            }
            keyboard::Key::Character(ch)
                if modifiers.control() && !modifiers.shift() && ch.eq_ignore_ascii_case("z") =>
            {
                !matches!(interaction.gesture, Gesture::Idle) || self.incoming.is_some()
            }
            _ => false,
        };
        if kept {
            shell.capture_event();
        }
        kept
    }

    /// The window losing focus ends any gesture, publishing no edit: the release may never
    /// come. A block carried in is let go off the row.
    fn cancel_on_unfocus(
        &self,
        interaction: &mut Interaction,
        event: &Event,
        shell: &mut Shell<'_, Message>,
    ) {
        if !matches!(event, Event::Window(iced::window::Event::Unfocused)) {
            return;
        }
        Self::end_gesture(interaction, shell);
        interaction.hovered_divider = None;
        if let Some(on_release) = &self.incoming {
            shell.publish(on_release(None));
            shell.request_redraw();
        }
    }

    /// Keeps track of Shift; a divider being dragged re-snaps where it stands when it
    /// changes. The event stays everyone's.
    fn track_modifiers(
        interaction: &mut Interaction,
        event: &Event,
        shell: &mut Shell<'_, Message>,
    ) {
        let Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) = event else {
            return;
        };
        interaction.modifiers = *modifiers;
        if let Gesture::Resizing(resizing) = &mut interaction.gesture
            && resizing.follow(resizing.x, modifiers.shift())
        {
            shell.invalidate_layout();
            shell.request_redraw();
        }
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
        let to = insertion_index(drag.x, &bounds, Some(from));
        (to != from).then_some((drag.pane, to))
    }

    /// Where a block carried in would land for the pointer at `cursor`: over the row and
    /// not over a layer above it.
    fn incoming_target(&self, layout: Layout<'_>, cursor: mouse::Cursor) -> Option<usize> {
        let position = cursor.position_over(layout.bounds())?;
        let bounds: Vec<_> = layout.children().map(|child| child.bounds()).collect();
        Some(insertion_index(position.x, &bounds, None))
    }

    /// A block carried in: the bar follows the pointer, the release says where it landed
    /// and the pointer leaving the window lets it go off the row. Only the release is
    /// kept from the rest of the row.
    fn update_incoming(
        &self,
        event: &mouse::Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        shell: &mut Shell<'_, Message>,
    ) -> bool {
        let Some(on_release) = &self.incoming else {
            return false;
        };
        match event {
            mouse::Event::CursorMoved { .. } => shell.request_redraw(),
            mouse::Event::ButtonReleased(mouse::Button::Left) => {
                shell.publish(on_release(self.incoming_target(layout, cursor)));
                shell.request_redraw();
                shell.capture_event();
                return true;
            }
            mouse::Event::CursorLeft => {
                shell.publish(on_release(None));
                shell.request_redraw();
            }
            _ => {}
        }
        false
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
        now: Instant,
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
                interaction.hovered_divider = None;
                self.hover(interaction, None, shell);
                return false;
            }
            mouse::Event::CursorMoved { position } => {
                // A divider's handle brightens under the pointer.
                let divider = self.divider_at(layout, *position);
                if interaction.hovered_divider != divider {
                    interaction.hovered_divider = divider;
                    shell.request_redraw();
                }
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
            let Some((pair, range)) = self.divider_split(&start, layout.bounds().height, divider)
            else {
                return false;
            };
            if is_double_click(interaction.last_click, divider, now) {
                // The two resized blocks become equal, at once; this press starts no resize.
                interaction.last_click = None;
                let both: f32 = [pair.0, pair.1].iter().filter_map(|&i| start.get(i)).sum();
                let left = (both / 2.0).max(range.0).min(range.1);
                let equal = with_split(&start, pair, left);
                if !widths_equal(&equal, &start)
                    && let Some(message) = self.resize_message(&equal)
                {
                    shell.publish(message);
                    shell.invalidate_layout();
                }
            } else {
                interaction.last_click = Some((divider, now));
                interaction.gesture = Gesture::Resizing(ResizeState {
                    divider,
                    pair,
                    origin_x: position.x,
                    range,
                    current: start.clone(),
                    start,
                    x: position.x,
                    dragged: false,
                });
            }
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
                if resizing.follow(position.x, interaction.modifiers.shift()) {
                    shell.invalidate_layout();
                    shell.request_redraw();
                }
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) => {
                // Settings are written once, here, and only for a real change.
                if !widths_equal(&resizing.current, &resizing.start)
                    && let Some(message) = self.resize_message(&resizing.current)
                {
                    shell.publish(message);
                    shell.invalidate_layout();
                }
                if resizing.dragged {
                    interaction.last_click = None;
                }
                interaction.gesture = Gesture::Idle;
                shell.request_redraw();
            }
            mouse::Event::CursorLeft => {
                if !widths_equal(&resizing.current, &resizing.start) {
                    shell.invalidate_layout();
                }
                interaction.last_click = None;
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
            let strip = strip_layout(slot, grid.height, self.strip_top);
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

        let resizing = interaction.resizing();
        if let Some(r) = resizing
            && let Some(child) = bounds.get(r.divider)
        {
            let x = child.x + child.width - 1.0;
            let divider = Rectangle::new(Point::new(x, grid.y), Size::new(2.0, grid.height));
            fill_rect(renderer, divider, with_alpha(accent, 0.75));
        }
        // A handle on every divider that can move; the one under the pointer or held is lit.
        let hot = match interaction.gesture {
            Gesture::Resizing(ref r) => Some(r.divider),
            Gesture::Idle => interaction.hovered_divider,
            Gesture::Pressing { .. } | Gesture::Dragging(_) => None,
        };
        for (i, handle) in self.divider_handles(layout) {
            let color = if hot == Some(i) {
                with_alpha(accent, 0.95)
            } else {
                with_alpha(text, 0.4)
            };
            let radius = iced::border::rounded(HANDLE_WIDTH / 2.0);
            fill_bordered_rect(renderer, handle, color, radius, false);
        }
        if let Some(r) = resizing
            && let Some(share) = self.share_label(r, grid.size())
            && let Some(child) = bounds.get(r.divider)
        {
            // Above the strips' labels.
            renderer.with_layer(grid, |renderer| {
                let rect = share_label_rect(grid, child.x + child.width, &share);
                let border = iced::border::color(with_alpha(accent, 0.85))
                    .width(1.0)
                    .rounded(3.0);
                fill_bordered_rect(renderer, rect, with_alpha(background, 0.92), border, true);
                fill_label(renderer, &share, SHARE_TEXT_SIZE, rect, true, text);
            });
        }

        // A block carried in shows only where it would land.
        if let Some(to) =
            (self.incoming.as_ref()).and_then(|_| self.incoming_target(layout, cursor))
            && let Some(gap) = insertion_x(&bounds, None, to)
        {
            renderer.with_layer(grid, |renderer| {
                fill_rect(renderer, insertion_bar(grid, gap), accent);
            });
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
            let (rect, centred) = ghost_title(ghost, label_width(title, GHOST_TEXT_SIZE));
            fill_label(renderer, title, GHOST_TEXT_SIZE, rect, centred, text);

            let to = insertion_index(drag.x, &bounds, Some(from));
            if let Some(gap) = insertion_x(&bounds, Some(from), to) {
                fill_rect(renderer, insertion_bar(grid, gap), accent);
            }
        });
    }
}

/// The insertion bar over the gap at `gap`, full height and kept inside the grid.
fn insertion_bar(grid: Rectangle, gap: f32) -> Rectangle {
    let max_x = grid.x + grid.width - INSERTION_BAR_WIDTH;
    let x = (gap - INSERTION_BAR_WIDTH / 2.0).clamp(grid.x, max_x.max(grid.x));
    Rectangle::new(
        Point::new(x, grid.y),
        Size::new(INSERTION_BAR_WIDTH, grid.height),
    )
}

/// Drives a grid's gestures without a window or a renderer.
#[cfg(test)]
pub(crate) struct GridDriver<Message: 'static> {
    grid: PaneGrid<'static, Message>,
    node: layout::Node,
    interaction: Interaction,
    messages: Vec<Message>,
    cursor: Point,
    // The clock the driver hands the grid; tests move it on.
    now: Instant,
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
                incoming: None,
                strip_top: 0.0,
            },
            node: layout::Node::with_children(Size::new(x, height), slots),
            interaction: Interaction {
                panes: panes.to_vec(),
                ..Interaction::default()
            },
            messages: Vec::new(),
            cursor: Point::ORIGIN,
            now: Instant::now(),
        }
    }

    /// The middle of block `slot`'s grip.
    pub(crate) fn grip(&self, slot: usize) -> Point {
        let layout = Layout::new(&self.node);
        let bounds = layout.children().nth(slot).expect("a block").bounds();
        let top = self.grid.strip_top;
        strip_layout(bounds, layout.bounds().height, top)
            .grip
            .center()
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
            .update_incoming(&event, layout, cursor, &mut shell)
            || self
                .grid
                .update_resize(&mut self.interaction, &event, &mut shell)
            || self.grid.update_interaction(
                &mut self.interaction,
                &event,
                layout,
                cursor,
                self.now,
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

    /// A key pressed; whether the grid kept it.
    fn key(
        &mut self,
        key: keyboard::Key,
        code: keyboard::key::Code,
        modifiers: keyboard::Modifiers,
    ) -> bool {
        let event = Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Code(code),
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        });
        let mut shell = Shell::new(&mut self.messages);
        self.grid
            .handle_keys(&mut self.interaction, &event, &mut shell)
    }

    pub(crate) fn escape(&mut self) -> bool {
        let key = keyboard::Key::Named(keyboard::key::Named::Escape);
        self.key(
            key,
            keyboard::key::Code::Escape,
            keyboard::Modifiers::empty(),
        )
    }

    pub(crate) fn ctrl_z(&mut self) -> bool {
        let key = keyboard::Key::Character("z".into());
        self.key(key, keyboard::key::Code::KeyZ, keyboard::Modifiers::CTRL)
    }

    /// The window loses focus.
    pub(crate) fn unfocus(&mut self) {
        let event = Event::Window(iced::window::Event::Unfocused);
        let mut shell = Shell::new(&mut self.messages);
        self.grid
            .cancel_on_unfocus(&mut self.interaction, &event, &mut shell);
    }

    pub(crate) fn dragging(&self) -> bool {
        matches!(self.interaction.gesture, Gesture::Dragging(_))
    }

    /// A new block is carried in from outside the row, its button already held.
    pub(crate) fn with_incoming(
        mut self,
        on_release: impl Fn(Option<usize>) -> Message + 'static,
    ) -> Self {
        self.grid.incoming = Some(Box::new(on_release));
        self
    }

    pub(crate) fn carrying(&self) -> bool {
        self.grid.incoming.is_some()
    }

    /// Gives each block a minimum and a largest useful width.
    pub(crate) fn with_limits(mut self, limits: &[(f32, Option<WidthCap>)]) -> Self {
        for ((_, content), &(min, max)) in self.grid.entries.iter_mut().zip(limits) {
            content.min_width = min;
            content.max_width = max;
        }
        self
    }

    /// On divider `i`, below the strips.
    pub(crate) fn divider(&self, i: usize) -> Point {
        let layout = Layout::new(&self.node);
        let slot = layout.children().nth(i).expect("a block").bounds();
        Point::new(slot.x + slot.width, slot.y + slot.height * 0.6)
    }

    /// The dividers drawn with a handle.
    pub(crate) fn handles(&self) -> Vec<usize> {
        let layout = Layout::new(&self.node);
        let handles = self.grid.divider_handles(layout);
        handles.into_iter().map(|(i, _)| i).collect()
    }

    /// The divider whose resize cursor shows at `at`.
    pub(crate) fn divider_under(&self, at: Point) -> Option<usize> {
        self.grid.divider_at(Layout::new(&self.node), at)
    }

    pub(crate) fn wait(&mut self, time: Duration) {
        self.now += time;
    }

    /// Shift pressed or let go.
    pub(crate) fn shift(&mut self, held: bool) {
        let modifiers = if held {
            keyboard::Modifiers::SHIFT
        } else {
            keyboard::Modifiers::empty()
        };
        let event = Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers));
        let mut shell = Shell::new(&mut self.messages);
        PaneGrid::track_modifiers(&mut self.interaction, &event, &mut shell);
    }

    pub(crate) fn resizing(&self) -> bool {
        self.interaction.resizing().is_some()
    }

    /// The widths the row shows while a divider is dragged.
    pub(crate) fn resize_widths(&self) -> Option<&[f32]> {
        Some(&self.interaction.resizing()?.current)
    }

    /// The share label shown while a divider is dragged.
    pub(crate) fn share(&self) -> Option<String> {
        let row = Layout::new(&self.node).bounds().size();
        self.grid.share_label(self.interaction.resizing()?, row)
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
        assert_eq!(insertion_index(175.0, &bounds, Some(3)), 2);
        assert_eq!(insertion_index(125.0, &bounds, Some(3)), 1);
        assert_eq!(insertion_index(-50.0, &bounds, Some(3)), 0);
        // Over itself, or either gap beside it, nothing moves.
        assert_eq!(insertion_index(340.0, &bounds, Some(3)), 3);
        assert_eq!(insertion_index(260.0, &bounds, Some(3)), 3);
        // Counted as if the dragged block were taken out first.
        assert_eq!(insertion_index(390.0, &bounds, Some(0)), 3);
        assert_eq!(insertion_index(260.0, &bounds, Some(0)), 2);
        assert_eq!(insertion_index(160.0, &bounds, Some(0)), 1);
        assert_eq!(insertion_index(40.0, &bounds, Some(0)), 0);
        // A block carried in from outside takes every gap, the row's ends included.
        assert_eq!(insertion_index(-50.0, &bounds, None), 0);
        assert_eq!(insertion_index(40.0, &bounds, None), 0);
        assert_eq!(insertion_index(160.0, &bounds, None), 2);
        assert_eq!(insertion_index(390.0, &bounds, None), 4);
        assert_eq!(insertion_x(&bounds, None, 0), Some(0.0));
        assert_eq!(insertion_x(&bounds, None, 2), Some(200.0));
        assert_eq!(insertion_x(&bounds, None, 4), Some(400.0));
    }

    fn carried_in(at: Option<usize>) -> Test {
        Test::Dropped(InstanceId(0), at.unwrap_or(usize::MAX))
    }

    #[test]
    fn a_kind_carried_in_lands_in_the_nearest_gap() {
        let mut grid = GridDriver::new(&PANES, &[100.0; 4], 100.0, Some(editing()), |_| {
            Test::Hovered
        })
        .with_incoming(carried_in);
        assert!(grid.carrying());
        for x in [390.0, 260.0, 160.0] {
            grid.move_to(Point::new(x, 50.0));
        }
        assert_eq!(grid.drops(), [], "nothing is added while it moves");
        grid.release();
        assert_eq!(grid.drops(), [carried_in(Some(2))]);
    }

    #[test]
    fn a_kind_released_off_the_row_or_lost_adds_nothing() {
        let cancels: [fn(&mut GridDriver<Test>); 2] = [
            |grid| {
                grid.move_to(Point::new(150.0, 140.0));
                grid.release();
            },
            |grid| {
                grid.mouse(mouse::Event::CursorLeft);
            },
        ];
        for cancel in cancels {
            let mut grid = GridDriver::new(&PANES, &[100.0; 4], 100.0, Some(editing()), |_| {
                Test::Hovered
            })
            .with_incoming(carried_in);
            grid.move_to(Point::new(150.0, 50.0));
            cancel(&mut grid);
            let placed = grid.drops().iter().filter(|m| **m != Test::Hovered);
            assert_eq!(placed.collect::<Vec<_>>(), [&carried_in(None)]);
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Test {
        Dropped(Pane, usize),
        Resized(ResizeWidths),
        Hovered,
        Other,
    }

    fn editing() -> Editing<Test> {
        Editing {
            on_drop: Test::Dropped,
            on_resize: Test::Resized,
            on_duplicate: |_| Test::Other,
            on_settings: |_| Test::Other,
            on_remove: |_| Test::Other,
            full_row: None,
        }
    }

    const PANES: [Pane; 4] = [InstanceId(1), InstanceId(2), InstanceId(3), InstanceId(4)];

    fn grip_of(slot: usize) -> Point {
        let bounds = row_of(&[100.0; 4]);
        strip_layout(bounds[slot], 100.0, 0.0).grip.center()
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
        let strip = strip_layout(row_of(&[100.0; 4])[2], 100.0, 0.0);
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
            let strip = strip_layout(slot, height, 0.0);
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
        let strip = strip_layout(slot, 120.0, 0.0);
        assert_eq!(strip.band.height, STRIP_HEIGHT);
        assert!(strip.name.is_some());
    }

    #[test]
    fn in_a_bottom_bar_the_strip_sits_below_the_resize_handle() {
        // The handle runs along the top edge of a bar at the bottom of the screen.
        let handle = crate::ui::app::BAR_RESIZE_HANDLE_THICKNESS;
        let height = 24.0;
        for width in [400.0, 120.0, 80.0] {
            let slot = Rectangle::new(Point::new(100.0, 0.0), Size::new(width, height));
            let strip = strip_layout(slot, height, handle);
            assert!(strip.compact());
            for (control, rect) in strip.controls() {
                assert!(
                    rect.y >= slot.y + handle,
                    "{control:?} {rect:?} under the handle"
                );
                let inside = rect.x >= slot.x
                    && rect.x + rect.width <= slot.x + slot.width
                    && rect.y + rect.height <= slot.y + slot.height;
                assert!(inside, "{control:?} {rect:?} outside {slot:?}");
                assert!(rect.width >= COMPACT_MIN_ICON, "{control:?} {rect:?}");
                assert_eq!(strip.control_at(rect.center()), Some(control));
            }
            assert!(strip.band.y >= slot.y + handle);
        }
        // A taller bar has its full strip below the handle too.
        let slot = Rectangle::new(Point::ORIGIN, Size::new(300.0, 60.0));
        let strip = strip_layout(slot, 60.0, handle);
        assert!(!strip.compact());
        assert_eq!(strip.band.y, handle);
        assert!(strip.grip.y >= handle && strip.name.is_some_and(|name| name.y >= handle));
    }

    const OPEN: (f32, f32) = (0.0, f32::INFINITY);

    fn resized(widths: &[f32]) -> Test {
        Test::Resized(PANES.iter().copied().zip(widths.iter().copied()).collect())
    }

    fn three_blocks() -> GridDriver<Test> {
        GridDriver::new(
            &PANES[..3],
            &[100.0, 200.0, 300.0],
            100.0,
            Some(editing()),
            |_| Test::Hovered,
        )
    }

    #[test]
    fn splits_snap_to_halves_thirds_and_quarters() {
        let all = [300.0, 300.0];
        let range = (0.0, 600.0);
        assert_eq!(snap_split(300.0, 300.0, 297.0, &all, false, range), 300.0);
        assert_eq!(snap_split(300.0, 300.0, 203.0, &all, false, range), 200.0);
        assert_eq!(snap_split(300.0, 300.0, 152.0, &all, false, range), 150.0);
        assert_eq!(snap_split(300.0, 300.0, 445.0, &all, false, range), 450.0);
        // Too far from every target: the pointer wins.
        assert_eq!(snap_split(300.0, 300.0, 260.0, &all, false, range), 260.0);
        // Equal widths of every block shown: 400 of 1200 here.
        let all = [100.0, 400.0, 700.0];
        assert_eq!(snap_split(400.0, 700.0, 395.0, &all, false, OPEN), 400.0);

        // Through the grid: blocks of 100 and 200 share 300, so 146 snaps to the half.
        let mut grid = three_blocks();
        assert!(grid.press(grid.divider(0)));
        assert!(grid.resizing());
        grid.move_to(Point::new(146.0, 60.0));
        assert_eq!(grid.resize_widths(), Some(&[150.0, 150.0, 300.0][..]));
        assert_eq!(grid.drops(), [], "nothing is published while moving");
        grid.release();
        assert_eq!(grid.drops(), [resized(&[150.0, 150.0, 300.0])]);
    }

    #[test]
    fn shift_drags_freely() {
        let all = [300.0, 300.0];
        assert_eq!(
            snap_split(300.0, 300.0, 297.0, &all, true, (0.0, 600.0)),
            297.0
        );
        // Free, yet still held by the blocks' limits.
        assert_eq!(
            snap_split(300.0, 300.0, 590.0, &all, true, (50.0, 550.0)),
            550.0
        );

        let mut grid = three_blocks();
        grid.shift(true);
        grid.press(grid.divider(0));
        grid.move_to(Point::new(146.0, 60.0));
        assert_eq!(grid.resize_widths(), Some(&[146.0, 154.0, 300.0][..]));
        // Letting go of Shift snaps again without moving the pointer.
        grid.shift(false);
        assert_eq!(grid.resize_widths(), Some(&[150.0, 150.0, 300.0][..]));
        grid.shift(true);
        grid.release();
        assert_eq!(grid.drops(), [resized(&[146.0, 154.0, 300.0])]);
    }

    #[test]
    fn snapping_respects_minimums_and_useful_widths() {
        // A stereometer useful up to 150 next to a spectrogram, sharing 600.
        let range = split_range((60.0, Some(150.0)), (120.0, None), 600.0);
        assert_eq!(range, (60.0, 150.0));
        let all = [150.0, 450.0];
        assert_eq!(snap_split(150.0, 450.0, 300.0, &all, false, range), 150.0);
        assert_eq!(snap_split(150.0, 450.0, 300.0, &all, true, range), 150.0);
        // A target outside the range does not pull: 148 is 2 px from 150 = 1/4 of 600,
        // but nothing past 145 is allowed.
        let range = split_range((0.0, Some(145.0)), (0.0, None), 600.0);
        assert_eq!(snap_split(140.0, 460.0, 148.0, &all, false, range), 145.0);
        // The right block's minimum holds the left one back.
        let range = split_range((0.0, None), (400.0, None), 600.0);
        assert_eq!(snap_split(300.0, 300.0, 297.0, &all, false, range), 200.0);
    }

    #[test]
    fn the_split_range_holds_both_blocks_between_min_and_max() {
        assert_eq!(split_range((0.0, None), (0.0, None), 600.0), (0.0, 600.0));
        assert_eq!(
            split_range((100.0, None), (200.0, None), 600.0),
            (100.0, 400.0)
        );
        // The right block's maximum sets the left one's least width.
        assert_eq!(
            split_range((100.0, None), (50.0, Some(150.0)), 600.0),
            (450.0, 550.0)
        );
        // Two capped blocks that cannot fill the pair: the middle of the empty range.
        assert_eq!(
            split_range((0.0, Some(100.0)), (0.0, Some(200.0)), 600.0),
            (250.0, 250.0)
        );
        // Minimums that overflow the pair: the middle, within the pair.
        assert_eq!(
            split_range((400.0, None), (400.0, None), 600.0),
            (300.0, 300.0)
        );
        assert_eq!(
            split_range((900.0, None), (0.0, Some(0.0)), 600.0),
            (600.0, 600.0)
        );
    }

    #[test]
    fn a_resize_stops_at_a_capped_blocks_useful_width() {
        // A stereometer (1.5 × 100 px) left of a stretchy block.
        let mut grid =
            GridDriver::new(&PANES[..2], &[100.0, 500.0], 100.0, Some(editing()), |_| {
                Test::Hovered
            })
            .with_limits(&[(60.0, Some(WidthCap::PerHeight(1.5))), (120.0, None)]);
        assert!(grid.press(grid.divider(0)));
        for x in [140.0, 200.0, 320.0, 450.0] {
            grid.move_to(Point::new(x, 60.0));
            assert_eq!(grid.drops(), []);
        }
        assert_eq!(grid.resize_widths(), Some(&[150.0, 450.0][..]));
        grid.release();
        assert_eq!(grid.drops(), [resized(&[150.0, 450.0])]);

        // At its cap already, pushing further changes nothing and publishes nothing.
        let mut grid =
            GridDriver::new(&PANES[..2], &[150.0, 450.0], 100.0, Some(editing()), |_| {
                Test::Hovered
            })
            .with_limits(&[(60.0, Some(WidthCap::PerHeight(1.5))), (120.0, None)]);
        grid.press(grid.divider(0));
        grid.move_to(Point::new(400.0, 60.0));
        grid.release();
        assert_eq!(grid.drops(), []);
    }

    #[test]
    fn a_double_click_equalizes_the_two_neighbours() {
        let t0 = Instant::now();
        assert!(is_double_click(
            Some((1, t0)),
            1,
            t0 + Duration::from_millis(399)
        ));
        assert!(!is_double_click(
            Some((1, t0)),
            1,
            t0 + Duration::from_millis(401)
        ));
        assert!(!is_double_click(
            Some((0, t0)),
            1,
            t0 + Duration::from_millis(100)
        ));
        assert!(!is_double_click(None, 1, t0));

        let mut grid = three_blocks();
        let divider = grid.divider(0);
        assert!(grid.press(divider));
        grid.release();
        assert_eq!(grid.drops(), [], "a single click changes nothing");
        grid.wait(Duration::from_millis(200));
        assert!(grid.press(divider), "the second press is the grid's");
        assert!(!grid.resizing(), "and starts no resize of its own");
        grid.move_to(Point::new(divider.x + 30.0, 60.0));
        grid.release();
        assert_eq!(grid.drops(), [resized(&[150.0, 150.0, 300.0])]);

        // Too slow: two single clicks.
        let mut grid = three_blocks();
        grid.press(divider);
        grid.release();
        grid.wait(Duration::from_millis(500));
        grid.press(divider);
        grid.release();
        assert_eq!(grid.drops(), []);

        // A drag between the presses makes no double click.
        let mut grid = three_blocks();
        grid.press(divider);
        grid.move_to(Point::new(130.0, 60.0));
        grid.release();
        grid.wait(Duration::from_millis(100));
        grid.press(divider);
        grid.release();
        assert_eq!(grid.drops(), [resized(&[130.0, 170.0, 300.0])]);

        // Equal already: nothing to publish.
        let mut grid =
            GridDriver::new(&PANES[..2], &[300.0, 300.0], 100.0, Some(editing()), |_| {
                Test::Hovered
            });
        for _ in 0..2 {
            grid.press(grid.divider(0));
            grid.release();
        }
        assert_eq!(grid.drops(), []);
    }

    #[test]
    fn a_click_with_jitter_moves_no_divider() {
        // Blocks of 145 and 155 share 300: the divider is 5 px from the half.
        let jittery = || {
            GridDriver::new(
                &PANES[..3],
                &[145.0, 155.0, 300.0],
                100.0,
                Some(editing()),
                |_| Test::Hovered,
            )
        };
        let divider = Point::new(145.0, 60.0);
        let nudge = Point::new(146.0, 60.0);

        // A single click with 1 px of jitter publishes nothing.
        let mut grid = jittery();
        grid.press(divider);
        grid.move_to(nudge);
        assert_eq!(grid.resize_widths(), Some(&[145.0, 155.0, 300.0][..]));
        // Shift before the threshold moves nothing either.
        grid.shift(true);
        grid.shift(false);
        assert_eq!(grid.resize_widths(), Some(&[145.0, 155.0, 300.0][..]));
        grid.release();
        assert_eq!(grid.drops(), []);

        // A double click with 1 px of jitter between the presses publishes once.
        let mut grid = jittery();
        grid.press(divider);
        grid.move_to(nudge);
        grid.release();
        grid.wait(Duration::from_millis(150));
        grid.press(nudge);
        grid.release();
        assert_eq!(grid.drops(), [resized(&[150.0, 150.0, 300.0])]);

        // Past the threshold the drag follows, snaps and re-snaps with Shift as before.
        let mut grid = jittery();
        grid.press(divider);
        grid.move_to(Point::new(140.0, 60.0));
        assert_eq!(grid.resize_widths(), Some(&[140.0, 160.0, 300.0][..]));
        grid.move_to(Point::new(152.0, 60.0));
        assert_eq!(grid.resize_widths(), Some(&[150.0, 150.0, 300.0][..]));
        grid.shift(true);
        assert_eq!(grid.resize_widths(), Some(&[152.0, 148.0, 300.0][..]));
        grid.shift(false);
        assert_eq!(grid.resize_widths(), Some(&[150.0, 150.0, 300.0][..]));
        grid.release();
        assert_eq!(grid.drops(), [resized(&[150.0, 150.0, 300.0])]);
    }

    #[test]
    fn escape_cancels_a_resize() {
        let mut grid = three_blocks();
        grid.press(grid.divider(0));
        grid.move_to(Point::new(170.0, 60.0));
        assert_eq!(grid.resize_widths(), Some(&[170.0, 130.0, 300.0][..]));
        assert!(grid.escape(), "Escape is the grid's while it resizes");
        assert!(!grid.resizing());
        assert_eq!(
            grid.resize_widths(),
            None,
            "the row goes back to its widths"
        );
        grid.move_to(Point::new(200.0, 60.0));
        grid.release();
        assert_eq!(grid.drops(), []);
        assert!(!grid.escape(), "with nothing running, Escape is the app's");
        // A cancelled press is not half of a double click either.
        grid.press(grid.divider(0));
        grid.release();
        assert_eq!(grid.drops(), []);
    }

    #[test]
    fn losing_focus_ends_any_gesture_and_publishes_no_edit() {
        let editing = Editing {
            on_duplicate: |pane| Test::Dropped(pane, 0),
            ..editing()
        };
        let mut grid =
            GridDriver::new(&PANES, &[100.0; 4], 100.0, Some(editing), |_| Test::Hovered);
        // A block carried by its grip.
        grid.press(grip_of(0));
        grid.move_to(Point::new(350.0, 50.0));
        assert!(grid.dragging());
        grid.unfocus();
        assert!(!grid.dragging());
        grid.release();
        // A strip button held down.
        let duplicate = strip_layout(row_of(&[100.0; 4])[2], 100.0, 0.0)
            .duplicate
            .center();
        assert!(grid.press(duplicate));
        grid.unfocus();
        grid.release();
        assert_eq!(grid.drops(), []);

        // A divider dragged.
        let mut grid = three_blocks();
        grid.press(grid.divider(0));
        grid.move_to(Point::new(170.0, 60.0));
        grid.unfocus();
        assert!(!grid.resizing());
        assert_eq!(
            grid.resize_widths(),
            None,
            "the row goes back to its widths"
        );
        grid.move_to(Point::new(200.0, 60.0));
        grid.release();
        assert_eq!(grid.drops(), []);

        // A kind carried in is let go off the row.
        let mut grid =
            GridDriver::new(&PANES, &[100.0; 4], 100.0, Some(editing), |_| Test::Hovered)
                .with_incoming(|at| Test::Dropped(InstanceId(0), at.unwrap_or(usize::MAX)));
        grid.move_to(Point::new(150.0, 50.0));
        grid.unfocus();
        assert_eq!(grid.drops(), [Test::Dropped(InstanceId(0), usize::MAX)]);
    }

    #[test]
    fn ctrl_z_waits_while_a_gesture_runs() {
        let mut grid = three_blocks();
        assert!(!grid.ctrl_z(), "with nothing running, Ctrl+Z is the app's");
        grid.press(grid.divider(0));
        grid.move_to(Point::new(170.0, 60.0));
        assert!(
            grid.ctrl_z(),
            "the grid keeps it while a divider is dragged"
        );
        assert!(grid.resizing(), "and the resize goes on");
        grid.release();
        assert_eq!(grid.drops(), [resized(&[170.0, 130.0, 300.0])]);

        let mut grid = GridDriver::new(&PANES, &[100.0; 4], 100.0, Some(editing()), |_| {
            Test::Hovered
        });
        grid.press(grip_of(0));
        grid.move_to(Point::new(350.0, 50.0));
        assert!(grid.ctrl_z());
        assert!(grid.dragging());

        let mut grid = GridDriver::new(&PANES, &[100.0; 4], 100.0, Some(editing()), |_| {
            Test::Hovered
        })
        .with_incoming(|_| Test::Other);
        assert!(grid.ctrl_z(), "and while a kind is carried in");
    }

    const STRETCHY: (f32, Option<WidthCap>) = (0.0, None);
    // A loudness meter is 140 px at its minimum and at its largest useful width.
    const LOUDNESS: (f32, Option<WidthCap>) = (140.0, Some(WidthCap::Fixed(140.0)));
    const STEREOMETER: (f32, Option<WidthCap>) = (100.0, Some(WidthCap::PerHeight(1.5)));

    fn row(widths: &[f32], height: f32, limits: &[(f32, Option<WidthCap>)]) -> GridDriver<Test> {
        GridDriver::new(
            &PANES[..widths.len()],
            widths,
            height,
            Some(editing()),
            |_| Test::Hovered,
        )
        .with_limits(limits)
    }

    /// Drags divider `divider` of a fresh `row` by `dx` and lets go.
    fn drag_divider(
        widths: &[f32],
        height: f32,
        limits: &[(f32, Option<WidthCap>)],
        divider: usize,
        dx: f32,
    ) -> Vec<Test> {
        let mut grid = row(widths, height, limits);
        let at = grid.divider(divider);
        assert_eq!(grid.divider_under(at), Some(divider), "a resize cursor");
        assert!(grid.press(at), "the divider takes the press");
        grid.move_to(Point::new(at.x + dx, at.y));
        grid.release();
        grid.into_messages()
    }

    #[test]
    fn a_divider_passes_width_through_a_frozen_block() {
        // Spectrum | Loudness | Spectrogram, and a stereometer frozen in a 40 px bar
        // (its 60 px useful width floored at its 100 px minimum) between stretchy blocks.
        let cases = [
            ([200.0, 140.0, 300.0], 100.0, [STRETCHY, LOUDNESS, STRETCHY]),
            (
                [200.0, 100.0, 300.0],
                40.0,
                [STRETCHY, STEREOMETER, STRETCHY],
            ),
        ];
        for (widths, height, limits) in cases {
            let frozen = widths[1];
            assert_eq!(row(&widths, height, &limits).handles(), [0, 1]);
            for divider in [0, 1] {
                // The left block grows by the pointer's travel; the frozen one slides along.
                assert_eq!(
                    drag_divider(&widths, height, &limits, divider, 30.0),
                    [resized(&[230.0, frozen, 270.0])],
                    "divider {divider} at {height} px"
                );
            }
        }

        // Two frozen blocks side by side are both passed through.
        let widths = [200.0, 140.0, 140.0, 300.0];
        let limits = [STRETCHY, LOUDNESS, LOUDNESS, STRETCHY];
        assert_eq!(row(&widths, 100.0, &limits).handles(), [0, 1, 2]);
        for divider in [0, 1, 2] {
            assert_eq!(
                drag_divider(&widths, 100.0, &limits, divider, 30.0),
                [resized(&[230.0, 140.0, 140.0, 270.0])],
                "divider {divider}"
            );
        }

        // A divider between two stretchy blocks resizes just those two, as before.
        let widths = [200.0, 140.0, 200.0, 260.0];
        let limits = [STRETCHY, LOUDNESS, STRETCHY, STRETCHY];
        assert_eq!(
            drag_divider(&widths, 100.0, &limits, 2, 20.0),
            [resized(&[200.0, 140.0, 220.0, 240.0])]
        );
        assert_eq!(
            drag_divider(&widths, 100.0, &limits, 0, 30.0),
            [resized(&[230.0, 140.0, 170.0, 260.0])]
        );
    }

    #[test]
    fn a_drag_through_a_frozen_block_snaps_and_clamps_on_the_resized_pair() {
        let widths = [200.0, 140.0, 300.0];
        // 245 px is 5 px from the half of the 500 px pair, so it snaps there.
        assert_eq!(
            drag_divider(&widths, 100.0, &[STRETCHY, LOUDNESS, STRETCHY], 1, 45.0),
            [resized(&[250.0, 140.0, 250.0])]
        );
        // Dragged far past the right block's 200 px minimum: it stops right there.
        assert_eq!(
            drag_divider(
                &widths,
                100.0,
                &[STRETCHY, LOUDNESS, (200.0, None)],
                1,
                300.0
            ),
            [resized(&[300.0, 140.0, 200.0])]
        );
    }

    #[test]
    fn escape_cancels_a_drag_through_a_frozen_block() {
        let widths = [200.0, 140.0, 300.0];
        let mut grid = row(&widths, 100.0, &[STRETCHY, LOUDNESS, STRETCHY]);
        let at = grid.divider(1);
        grid.press(at);
        grid.move_to(Point::new(at.x + 30.0, at.y));
        assert_eq!(grid.resize_widths(), Some(&[230.0, 140.0, 270.0][..]));
        assert!(grid.escape());
        assert!(!grid.resizing());
        assert_eq!(
            grid.resize_widths(),
            None,
            "the row goes back to its widths"
        );
        grid.move_to(Point::new(at.x + 60.0, at.y));
        grid.release();
        assert_eq!(grid.drops(), []);
    }

    #[test]
    fn only_a_frozen_block_is_passed_through() {
        // A stereometer at its 150 px useful width can still shrink: it is resized, not
        // skipped.
        let mut grid = row(
            &[200.0, 150.0, 250.0],
            100.0,
            &[STRETCHY, (60.0, Some(WidthCap::PerHeight(1.5))), STRETCHY],
        );
        grid.shift(true);
        let at = grid.divider(0);
        grid.press(at);
        grid.move_to(Point::new(at.x + 30.0, at.y));
        grid.release();
        assert_eq!(grid.drops(), [resized(&[230.0, 120.0, 250.0])]);
    }

    #[test]
    fn a_divider_with_only_frozen_blocks_on_one_side_is_inert() {
        let open_side = [
            // Loudness | Spectrum, Spectrum | Loudness, Spectrum | Loudness | Loudness.
            (vec![140.0, 460.0], 100.0, vec![LOUDNESS, STRETCHY], vec![0]),
            (vec![460.0, 140.0], 100.0, vec![STRETCHY, LOUDNESS], vec![0]),
            (
                vec![320.0, 140.0, 140.0],
                100.0,
                vec![STRETCHY, LOUDNESS, LOUDNESS],
                vec![0, 1],
            ),
            // A stereometer in a bar too low for its 100 px minimum is frozen too.
            (
                vec![100.0, 500.0],
                60.0,
                vec![STEREOMETER, STRETCHY],
                vec![0],
            ),
        ];
        for (widths, height, limits, inert) in open_side {
            let mut grid = row(&widths, height, &limits);
            assert!(grid.handles().is_empty(), "no handle in {widths:?}");
            for divider in inert {
                let at = grid.divider(divider);
                assert_eq!(grid.divider_under(at), None, "no resize cursor");
                assert!(!grid.press(at), "the press is the visual's");
                assert!(!grid.resizing());
                grid.move_to(Point::new(at.x + 40.0, at.y));
                grid.release();
                // Nor half of a double click.
                grid.press(at);
                grid.release();
            }
            assert_eq!(grid.drops(), [], "nothing moves, nothing is written");
        }
    }

    #[test]
    fn a_double_click_beside_a_frozen_block_equalizes_the_resized_pair() {
        for divider in [0, 1] {
            let mut grid = row(
                &[200.0, 140.0, 300.0],
                100.0,
                &[STRETCHY, LOUDNESS, STRETCHY],
            );
            let at = grid.divider(divider);
            for _ in 0..2 {
                assert!(grid.press(at));
                grid.release();
            }
            assert_eq!(
                grid.drops(),
                [resized(&[250.0, 140.0, 250.0])],
                "divider {divider}"
            );
        }
    }

    #[test]
    fn the_share_label_beside_a_frozen_block_shows_the_resized_pair() {
        for divider in [0, 1] {
            let mut grid = row(
                &[200.0, 140.0, 300.0],
                100.0,
                &[STRETCHY, LOUDNESS, STRETCHY],
            );
            let at = grid.divider(divider);
            grid.press(at);
            grid.move_to(Point::new(at.x + 30.0, at.y));
            // 230 and 270 of 640 px; the loudness meter's 22 % is not shown.
            assert_eq!(grid.share().as_deref(), Some("36 % · 42 %"));
        }
        // Between two stretchy blocks: their own shares.
        let mut grid = three_blocks();
        grid.press(grid.divider(0));
        grid.move_to(Point::new(146.0, 60.0));
        assert_eq!(grid.share().as_deref(), Some("25 % · 25 %"));
    }

    #[test]
    fn the_bar_label_shows_the_final_edge_in_pixels() {
        // Spectrum, loudness, spectrogram: the loudness meter keeps its 140 px, so the edge
        // after it does not move in proportion to the row once the chips' room comes back.
        let limits = [STRETCHY, LOUDNESS, STRETCHY];
        let reserve = 99.0;
        let drag = |widths: &[f32], full_row: Option<FullRow>, left: f32| {
            let mut grid = GridDriver::new(
                &PANES[..3],
                widths,
                100.0,
                Some(Editing {
                    full_row,
                    ..editing()
                }),
                |_| Test::Hovered,
            )
            .with_limits(&limits);
            grid.shift(true);
            let at = grid.divider(1);
            grid.press(at);
            grid.move_to(Point::new(at.x + left - widths[0], at.y));
            grid.share().expect("a share label")
        };

        // 1920 px at 100 %, 1821 px while arranging: 774.4 px and 140 px of 1821 are
        // 820 px and 140 px of 1920, an edge at 960 (in proportion it would be at 964).
        let full_row = FullRow {
            reserve,
            scale: 1.0,
        };
        let row = [700.0, 140.0, 981.0];
        assert_eq!(drag(&row, Some(full_row), 774.4), "43 % · 50 % · x 960");

        // 1920 px at 125 % are 1536 logical px, 1437 px while arranging: 583.47 px of the
        // 1297 px the stretchy blocks share are 628 px of 1396, an edge at 768 px, 960
        // physical.
        let full_row = FullRow {
            reserve,
            scale: 1.25,
        };
        let row = [500.0, 140.0, 797.0];
        assert_eq!(drag(&row, Some(full_row), 583.47), "41 % · 50 % · x 960");

        // In a window, the label is unchanged.
        let row = [700.0, 140.0, 981.0];
        assert_eq!(drag(&row, None, 774.4), "43 % · 50 %");
    }

    #[test]
    fn the_share_label_shows_whole_percentages_of_the_row() {
        assert_eq!(share_label(300.0, 300.0, 600.0), "50 % · 50 %");
        assert_eq!(share_label(100.0, 200.0, 600.0), "17 % · 33 %");
        assert_eq!(share_label(0.0, 0.0, 0.0), "0 % · 0 %");
        // Near either edge of the grid, the label stays inside it.
        let grid = Rectangle::new(Point::new(10.0, 0.0), Size::new(600.0, 100.0));
        for x in [10.0, 300.0, 610.0] {
            let rect = share_label_rect(grid, x, &share_label(1.0, 1.0, 2.0));
            assert!(rect.x >= grid.x && rect.x + rect.width <= grid.x + grid.width + EPS);
            assert!(rect.y >= grid.y && rect.y + rect.height <= grid.y + grid.height);
        }
        let low = Rectangle::new(Point::ORIGIN, Size::new(600.0, 12.0));
        let rect = share_label_rect(low, 300.0, "50 % · 50 %");
        assert!(rect.y >= 0.0 && rect.y + rect.height <= 12.0);
        // The handle fits a low bar too.
        assert!(handle_rect(low, 300.0).height <= 12.0);
        assert_eq!(handle_rect(grid, 300.0).height, HANDLE_HEIGHT);
    }

    /// The bounds `fill_text` lays `text` out in. iced_wgpu and iced_tiny_skia both shape
    /// it through the graphics text cache, keyed as here.
    fn filled_text_bounds(text: &core_text::Text) -> Size {
        use iced_wgpu::graphics::text::{self as graphics_text, cache};
        let mut cache = cache::Cache::new();
        let mut font_system = graphics_text::font_system().write().expect("font system");
        let key = cache::Key {
            content: &text.content,
            size: text.size.0,
            line_height: text.line_height.to_absolute(text.size).0,
            font: text.font,
            bounds: text.bounds,
            shaping: text.shaping,
            align_x: text.align_x,
        };
        cache.allocate(font_system.raw(), key).1.min_bounds
    }

    #[test]
    fn a_name_too_long_for_its_strip_stays_on_one_line() {
        let strip =
            |width: f32| Rectangle::new(Point::new(30.0, 0.0), Size::new(width, STRIP_HEIGHT));
        let (wide, _) = label("Oscilloscope", NAME_TEXT_SIZE, strip(1000.0), false);
        let one_line = filled_text_bounds(&wide);
        assert!(one_line.height < 1.5 * NAME_TEXT_SIZE, "{one_line:?}");
        for width in [20.0, 34.0, 60.0] {
            let (narrow, at) = label("Oscilloscope", NAME_TEXT_SIZE, strip(width), false);
            assert_eq!(filled_text_bounds(&narrow), one_line, "{width} px wide");
            // Drawn from the name's left edge; `fill_label` clips it to the name's rect.
            assert_eq!(at, Point::new(30.0, STRIP_HEIGHT / 2.0));
        }
        // A centred label is drawn from the rect's centre.
        let (_, at) = label("+", 12.0, strip(16.0), true);
        assert_eq!(at, Point::new(38.0, STRIP_HEIGHT / 2.0));
    }

    /// How far below the top of its line `glyph`'s ink is centred when drawn at `size` in
    /// the grid's font, as the system's fonts shape it, and whether it is a plain
    /// (single-colour, not emoji) glyph the fonts have.
    #[cfg(windows)]
    fn ink_middle(glyph: &str, size: f32) -> (f32, bool) {
        use iced_wgpu::graphics::text::{self as graphics_text, cosmic_text};
        let mut font_system = graphics_text::font_system().write().expect("font system");
        let font_system = font_system.raw();
        let line_height = core_text::LineHeight::default().to_absolute(iced::Pixels(size));
        let metrics = cosmic_text::Metrics::new(size, line_height.0);
        let mut buffer = cosmic_text::Buffer::new(font_system, metrics);
        let attrs = graphics_text::to_attributes(iced::Font::default());
        let shaping = graphics_text::to_shaping(core_text::Shaping::Auto, glyph);
        buffer.set_text(font_system, glyph, &attrs, shaping, None);
        let run = buffer.layout_runs().next().expect("a line");
        let shaped = run.glyphs.first().expect("a glyph");
        let key = shaped.physical((0.0, 0.0), 1.0).cache_key;
        let image = cosmic_text::SwashCache::new()
            .get_image_uncached(font_system, key)
            .expect("ink");
        let top = run.line_y - run.line_top - image.placement.top as f32;
        let plain = shaped.glyph_id != 0
            && matches!(image.content, cosmic_text::SwashContent::Mask)
            && image.placement.height > 0;
        (top + image.placement.height as f32 / 2.0, plain)
    }

    #[cfg(windows)]
    #[test]
    fn the_settings_glyph_sits_level_with_its_neighbours() {
        for size in [9.0, 12.0, 15.0] {
            let middle = |control: Control| ink_middle(control.glyph(), size);
            let (duplicate, _) = middle(Control::Duplicate);
            for control in [Control::Grip, Control::Settings, Control::Remove] {
                let (at, plain) = middle(control);
                assert!(plain, "{control:?} renders as a plain glyph");
                assert!(
                    (at - duplicate).abs() <= 1.0,
                    "{control:?} at {size} px: ink centred {at}, beside {duplicate}"
                );
            }
        }
    }

    #[test]
    fn a_ghost_title_too_wide_is_cut_on_the_right_only() {
        let ghost = Rectangle::new(Point::new(100.0, 0.0), Size::new(60.0, 80.0));
        let inside = Rectangle::new(Point::new(104.0, 0.0), Size::new(52.0, 80.0));
        assert_eq!(ghost_title(ghost, 40.0), (inside, true), "fits: centred");
        assert_eq!(ghost_title(ghost, 52.0), (inside, true));
        assert_eq!(
            ghost_title(ghost, 90.0),
            (inside, false),
            "too wide: from the left"
        );
        // A sliver of a ghost keeps a rect inside it.
        let sliver = Rectangle::new(Point::new(0.0, 0.0), Size::new(6.0, 80.0));
        let (rect, centred) = ghost_title(sliver, 20.0);
        assert!(!centred && rect.x >= 0.0 && rect.width >= 0.0);
        assert!(rect.x + rect.width <= 6.0);
        // Measured as drawn: a long name is wider than a narrow ghost, a short one is not.
        let long = label_width("Oscilloscope", GHOST_TEXT_SIZE);
        assert!(long > 52.0 && long < 200.0, "{long}");
        assert!(label_width("Osc", GHOST_TEXT_SIZE) < long);
        let wide = Rectangle::new(Point::ORIGIN, Size::new(400.0, 80.0));
        assert!(ghost_title(wide, long).1);
        assert!(!ghost_title(ghost, long).1);
    }

    mod exactness {
        use super::*;
        use crate::domain::visuals::{InstanceId, RowMode, VisualKind};
        use crate::persistence::layouts::{BarPlacement, Fits, Layout, LayoutName, LayoutStore};
        use crate::persistence::settings::{
            BarAlignment, BarHeight, VisualInstance, VisualRow, VisualSettings, WidthBasis,
        };
        use crate::visuals::registry::VisualManager;

        const HEIGHT: f32 = 100.0;
        const SCREEN: f32 = 1920.0;
        /// What a bar in layout mode leaves at its right end for its chips.
        const CHIPS: f32 = 99.0;

        /// The row's shown blocks as the bar lays them out, `height` tall.
        fn specs(row: &VisualRow, height: f32) -> Vec<(f32, f32, Option<f32>)> {
            let mut manager = VisualManager::default();
            manager.apply_row(row, None);
            manager
                .slots()
                .filter(|slot| slot.enabled)
                .map(|slot| {
                    let cap = crate::ui::visuals::width_cap(slot.kind());
                    let max = cap.map(|cap| cap.resolve(height));
                    (slot.min_width, slot.width_basis.get(), max)
                })
                .collect()
        }

        fn solve(row: &VisualRow, available: f32) -> Vec<f32> {
            solve_widths(specs(row, HEIGHT), available)
        }

        /// Spectrum, loudness (fixed width), spectrogram, stereometer (capped by height).
        fn bar_row(bases: &[f32]) -> VisualRow {
            let kinds = [
                VisualKind::Spectrum,
                VisualKind::Loudness,
                VisualKind::Spectrogram,
                VisualKind::Stereometer,
            ];
            let instances = kinds
                .into_iter()
                .zip(bases)
                .zip(1..)
                .map(|((kind, &basis), id)| VisualInstance {
                    width: WidthBasis::new(basis),
                    ..VisualInstance::new(InstanceId(id), kind)
                })
                .collect();
            VisualRow { instances }
        }

        /// `row` saved as a layout, read back and installed in the bar.
        fn round_trip(store: &LayoutStore, row: &VisualRow) -> VisualRow {
            let layout = Layout {
                name: LayoutName::new("Exact").unwrap(),
                fits: Fits::Bar,
                placement: Some(BarPlacement {
                    height: BarHeight::must(HEIGHT as u32),
                    alignment: BarAlignment::Bottom,
                    monitor: None,
                }),
                row: row.clone(),
            };
            store.save(&layout).unwrap();
            let loaded = store.find("Exact").unwrap().layout;
            let mut visuals = VisualSettings::default();
            visuals.install_row(RowMode::Bar, &loaded.row);
            visuals.bar
        }

        /// Each block's right edge in physical pixels at `scale`.
        fn physical_edges(widths: &[f32], scale: f32) -> Vec<i64> {
            let edges = widths.iter().scan(0.0, |x, width| {
                *x += width;
                Some((*x * scale).round() as i64)
            });
            edges.collect()
        }

        #[test]
        fn a_saved_bar_row_reapplies_to_the_pixel() {
            let dir = tempfile::tempdir().unwrap();
            let store = LayoutStore::new(dir.path());
            let middle = |widths: &[f32]| widths[0] + widths[1];

            // Arranged with the edge between the second and third blocks at 960.
            let row = bar_row(&[820.0, 140.0, 810.0, 150.0]);
            let widths = solve(&row, SCREEN);
            assert!((middle(&widths) - 960.0).abs() <= 0.01, "{widths:?}");
            let installed = round_trip(&store, &row);
            assert_ne!(installed, row, "installed with fresh ids");
            let again = solve(&installed, SCREEN);
            assert_eq!(again, widths);
            assert!((middle(&again) - 960.0).abs() <= 0.01, "{again:?}");

            // Bases published by a drag in layout mode, where the row is short of the screen.
            let dragged = bar_row(&solve(&row, SCREEN - CHIPS));
            let installed = round_trip(&store, &dragged);
            assert_eq!(solve(&installed, SCREEN), solve(&dragged, SCREEN));

            // At 125 %, the same screen is 1536 logical pixels wide.
            for row in [&row, &dragged] {
                let before = physical_edges(&solve(row, 1536.0), 1.25);
                let installed = round_trip(&store, row);
                assert_eq!(physical_edges(&solve(&installed, 1536.0), 1.25), before);
                assert_eq!(before.last(), Some(&1920));
            }
        }
    }
}
