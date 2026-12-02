// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

use super::lossy;
use crate::domain::visuals::{DEFAULT_ORDER, InstanceId, RowMode, VisualKind};
use crate::util::Finite;
use crate::util::audio::{Channel, FftSize, FrequencyScale, NegativeDb, Seconds, WindowKind};
use crate::visuals::options::{
    BarGap, CorrelationMeterMode, CorrelationMeterSide, DotRadius, EighthTurns, MeterMode,
    PianoRollOverlay, SpectrumDisplayMode, SpectrumWeightingMode, StereometerMode,
    StereometerScale, WaveformColorMode, WaveformHistoryMode,
};
use crate::visuals::{
    oscilloscope::processor::{OscilloscopeConfig, TriggerMode},
    spectrogram::processor::SpectrogramConfig,
    spectrum::processor::{AveragingMode, SpectrumConfig},
    stereometer::processor::{Bands as StereometerBands, StereometerConfig},
    waveform::processor::{
        Bands as WaveformBands, DEFAULT_BAND_DB_FLOOR, ScrollSpeed, WaveformConfig,
    },
};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::num::NonZeroUsize;
use tracing::warn;

crate::macros::bounded! {
    // A pane's share of the row when it resizes.
    pub struct WidthBasis(f32) in f32::MIN_POSITIVE..=f32::MAX;
}

lossy::settings_struct! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
    pub struct PopoutWindowSettings {
        pub width: u32 = 0,
        pub height: u32 = 0,
        #[serde(skip_serializing_if = "std::clone::Clone::clone")]
        pub popped_out: bool = true,
    }
}

/// Most instances one row keeps; the rest of an oversized file is cut.
pub const MAX_ROW_INSTANCES: usize = 16;
/// The most instances one row shows at once.
pub const MAX_SHOWN_INSTANCES: usize = 8;

/// One visual in a row: its own kind, settings, width and pop-out window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VisualInstance {
    pub id: InstanceId,
    pub kind: VisualKind,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<WidthBasis>,
    pub config: VisualConfig,
    #[serde(skip_serializing_if = "is_docked_default")]
    pub popout: PopoutWindowSettings,
}

impl VisualInstance {
    pub fn new(id: InstanceId, kind: VisualKind) -> Self {
        Self {
            id,
            kind,
            enabled: true,
            width: None,
            config: VisualConfig::default_for(kind),
            popout: docked_popout(),
        }
    }

    fn from_value_lossy(value: Value, scope: &str) -> Option<Self> {
        lossy::read(value, scope, None, |map, out, scope| {
            let Some(kind) = map.remove("kind") else {
                warn!("[settings] {scope} has no kind");
                return;
            };
            let Some(kind) = lossy::value(kind, &format!("{scope}.kind")) else {
                return;
            };
            // Id 0 marks an id still to be assigned.
            let mut instance = Self::new(InstanceId(0), kind);
            lossy::fields!(map, &mut instance, scope; id, enabled, width);
            if let Some(value) = map.remove("config") {
                let scope = format!("{scope}.config");
                instance.config = VisualConfig::from_value_lossy(kind, value, &scope);
            }
            if let Some(value) = map.remove("popout") {
                let scope = format!("{scope}.popout");
                let read = lossy::read(
                    value,
                    &scope,
                    PopoutWindowSettings::default(),
                    PopoutWindowSettings::read_fields,
                );
                instance.popout = read.unwrap_or(instance.popout);
            }
            *out = Some(instance);
        })
        .flatten()
    }
}

// A freshly made instance sits in its row, not in a pop-out window.
fn docked_popout() -> PopoutWindowSettings {
    PopoutWindowSettings {
        popped_out: false,
        ..PopoutWindowSettings::default()
    }
}

fn is_docked_default(popout: &PopoutWindowSettings) -> bool {
    *popout == docked_popout()
}

/// The visuals of one mode, in display order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VisualRow {
    pub instances: Vec<VisualInstance>,
}

impl VisualRow {
    /// The six visual types once each, in their default order.
    pub fn default_row(ids: &mut impl FnMut() -> InstanceId) -> Self {
        Self {
            instances: DEFAULT_ORDER
                .iter()
                .map(|&kind| VisualInstance::new(ids(), kind))
                .collect(),
        }
    }

    pub fn instance(&self, id: InstanceId) -> Option<&VisualInstance> {
        self.instances.iter().find(|instance| instance.id == id)
    }

    pub fn instance_mut(&mut self, id: InstanceId) -> Option<&mut VisualInstance> {
        self.instances.iter_mut().find(|instance| instance.id == id)
    }

    /// The first instance of `kind`: the first shown one, else the first hidden one.
    pub fn first_of(&self, kind: VisualKind) -> Option<&VisualInstance> {
        let of_kind = || {
            self.instances
                .iter()
                .filter(move |instance| instance.kind == kind)
        };
        of_kind()
            .find(|instance| instance.enabled)
            .or_else(|| of_kind().next())
    }

    /// The enabled instances, in order.
    pub fn shown(&self) -> impl Iterator<Item = &VisualInstance> {
        self.instances.iter().filter(|instance| instance.enabled)
    }

    /// Whether one more shown instance fits in this row.
    fn check_room(&self) -> Result<(), RowRefusal> {
        if self.shown().count() >= MAX_SHOWN_INSTANCES {
            Err(RowRefusal::TooManyShown)
        } else if self.instances.len() >= MAX_ROW_INSTANCES {
            Err(RowRefusal::RowFull)
        } else {
            Ok(())
        }
    }

    /// Where in `instances` a block lands to be the `position`-th shown instance: just before
    /// the shown instance now there, or just after the last shown one when `position` is past
    /// the end.
    fn slot_among_shown(&self, position: usize) -> usize {
        let mut shown = self
            .instances
            .iter()
            .enumerate()
            .filter(|(_, instance)| instance.enabled);
        match shown.nth(position) {
            Some((index, _)) => index,
            None => self
                .instances
                .iter()
                .rposition(|instance| instance.enabled)
                .map_or(self.instances.len(), |last| last + 1),
        }
    }

    /// Moves the shown instance `id` so it ends up `to`th among the shown ones (counted as if
    /// it were taken out first; past the end means last). Hidden instances keep their order.
    /// An unknown or hidden `id` changes nothing.
    pub fn move_shown(&mut self, id: InstanceId, to: usize) {
        let Some(from) = self
            .instances
            .iter()
            .position(|instance| instance.id == id && instance.enabled)
        else {
            return;
        };
        let block = self.instances.remove(from);
        let slot = if self.shown().next().is_some() {
            self.slot_among_shown(to)
        } else {
            from
        };
        self.instances.insert(slot, block);
    }

    pub(crate) fn from_value_lossy(value: Value, scope: &str) -> Option<Self> {
        let empty = Self {
            instances: Vec::new(),
        };
        lossy::read(value, scope, empty, |map, out, scope| {
            let Some(value) = map.remove("instances") else {
                return;
            };
            let scope = format!("{scope}.instances");
            let Value::Array(items) = value else {
                warn!("[settings] {scope} must be an array");
                return;
            };
            let item = format!("{scope} item");
            out.instances = items
                .into_iter()
                .filter_map(|value| VisualInstance::from_value_lossy(value, &item))
                .collect();
            if out.instances.len() > MAX_ROW_INSTANCES {
                warn!("[settings] {scope} keeps its first {MAX_ROW_INSTANCES} instances");
                out.instances.truncate(MAX_ROW_INSTANCES);
            }
            let mut shown = 0;
            for instance in &mut out.instances {
                if instance.enabled {
                    shown += 1;
                    if shown > MAX_SHOWN_INSTANCES {
                        warn!("[settings] {scope} shows at most {MAX_SHOWN_INSTANCES} instances");
                        instance.enabled = false;
                    }
                }
            }
        })
    }
}

/// Why a row edit was refused; the row is left as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowRefusal {
    /// The row already shows [`MAX_SHOWN_INSTANCES`] instances.
    TooManyShown,
    /// The row already holds [`MAX_ROW_INSTANCES`] instances.
    RowFull,
    /// It would leave the row with nothing, or nothing shown.
    LastInstance,
    UnknownInstance,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VisualSettings {
    pub bar: VisualRow,
    pub window: VisualRow,
    pub next_id: u32,
    pub last_settings: BTreeMap<VisualKind, VisualConfig>,
}

impl Default for VisualSettings {
    fn default() -> Self {
        let mut next = 1;
        let mut ids = || {
            next += 1;
            InstanceId(next - 1)
        };
        let window = VisualRow::default_row(&mut ids);
        let bar = VisualRow::default_row(&mut ids);
        Self {
            bar,
            window,
            next_id: next,
            last_settings: BTreeMap::new(),
        }
    }
}

impl VisualSettings {
    pub(super) fn read_fields(map: &mut Map<String, Value>, out: &mut Self, scope: &str) {
        let read_row = |map: &mut Map<String, Value>, key: &str| {
            let value = map.remove(key)?;
            let scope = format!("{scope}.{key}");
            let row = VisualRow::from_value_lossy(value, &scope)?;
            // A row always keeps at least one instance; an empty one reads as the default row.
            if row.instances.is_empty() {
                warn!("[settings] {scope} has no instances, using the default row");
                return None;
            }
            Some(row)
        };
        let has_new_rows = map.contains_key("window") || map.contains_key("bar");
        let mut window = read_row(map, "window");
        let mut bar = read_row(map, "bar");
        let legacy = LegacyVisuals::take(map, scope);
        if !has_new_rows && let Some(row) = legacy.into_row() {
            // One row converted from the old per-type keys, copied for the other mode.
            bar = Some(row.clone());
            window = Some(row);
        }
        let mut next_id = 0;
        lossy::field(map, "next_id", &mut next_id, scope);
        let last =
            |kind, value, scope: &str| Some(VisualConfig::from_value_lossy(kind, value, scope));
        visual_map(map, scope, "last_settings", &mut out.last_settings, last);

        // Ids are unique across both rows; a missing or repeated one gets a fresh id, and an
        // instance that cannot get one (the counter ran out) is dropped.
        let rows = [window.as_ref(), bar.as_ref()];
        let ids = rows.into_iter().flatten().flat_map(|row| &row.instances);
        let highest = ids.map(|instance| instance.id.0).max().unwrap_or(0);
        let mut next = next_id.max(highest.saturating_add(1)).max(1);
        let mut seen = HashSet::new();
        for row in [&mut window, &mut bar].into_iter().flatten() {
            row.instances.retain_mut(|instance| {
                let usable = instance.id.0 != 0 && instance.id.0 != u32::MAX;
                if usable && seen.insert(instance.id) {
                    return true;
                }
                let Some(id) = take_id(&mut next) else {
                    warn!("[settings] {scope} has no free instance id left, dropping an instance");
                    return false;
                };
                instance.id = id;
                seen.insert(id);
                true
            });
            if row.instances.is_empty() {
                warn!("[settings] {scope} lost every instance, using the default row");
            }
        }
        let mut exhausted = false;
        let mut fresh = || {
            take_id(&mut next).unwrap_or_else(|| {
                exhausted = true;
                InstanceId(0)
            })
        };
        let mut row_or_default = |row: Option<VisualRow>| {
            row.filter(|row| !row.instances.is_empty())
                .unwrap_or_else(|| VisualRow::default_row(&mut fresh))
        };
        out.window = row_or_default(window);
        out.bar = row_or_default(bar);
        out.next_id = next;
        if exhausted || next == u32::MAX {
            // Ids are only labels: start over rather than risk a reused one.
            warn!("[settings] {scope} ran out of instance ids, renumbering");
            let mut count = 0;
            let all = out
                .window
                .instances
                .iter_mut()
                .chain(&mut out.bar.instances);
            for instance in all {
                count += 1;
                instance.id = InstanceId(count);
            }
            out.next_id = count + 1;
        }
    }

    pub fn row(&self, mode: RowMode) -> &VisualRow {
        match mode {
            RowMode::Bar => &self.bar,
            RowMode::Window => &self.window,
        }
    }

    pub fn row_mut(&mut self, mode: RowMode) -> &mut VisualRow {
        match mode {
            RowMode::Bar => &mut self.bar,
            RowMode::Window => &mut self.window,
        }
    }

    pub fn new_id(&mut self) -> InstanceId {
        let id = InstanceId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    /// The settings a new instance of `kind` starts from: the first shown one in the row,
    /// else the first hidden one, else the last removed one, else the defaults.
    pub fn base_config(&self, mode: RowMode, kind: VisualKind) -> VisualConfig {
        self.row(mode)
            .first_of(kind)
            .map(|instance| instance.config)
            .or_else(|| self.last_settings.get(&kind).copied())
            .unwrap_or_else(|| VisualConfig::default_for(kind))
    }

    /// Copies `id` right after itself, shown and docked, with the same settings and width.
    pub fn duplicate(&mut self, mode: RowMode, id: InstanceId) -> Result<InstanceId, RowRefusal> {
        let row = self.row(mode);
        let index = row
            .instances
            .iter()
            .position(|instance| instance.id == id)
            .ok_or(RowRefusal::UnknownInstance)?;
        row.check_room()?;
        let new = self.new_id();
        let row = self.row_mut(mode);
        let copy = VisualInstance {
            id: new,
            enabled: true,
            popout: docked_popout(),
            ..row.instances[index].clone()
        };
        row.instances.insert(index + 1, copy);
        Ok(new)
    }

    /// Takes `id` out of the row and remembers its settings for the next one of its kind.
    /// The row keeps at least one instance, and at least one shown instance.
    pub fn remove(&mut self, mode: RowMode, id: InstanceId) -> Result<(), RowRefusal> {
        let row = self.row_mut(mode);
        let index = row
            .instances
            .iter()
            .position(|instance| instance.id == id)
            .ok_or(RowRefusal::UnknownInstance)?;
        let leaves_none_shown = row.instances[index].enabled && row.shown().count() == 1;
        if row.instances.len() == 1 || leaves_none_shown {
            return Err(RowRefusal::LastInstance);
        }
        let removed = row.instances.remove(index);
        self.last_settings.insert(removed.kind, removed.config);
        Ok(())
    }

    /// Adds a shown, docked instance of `kind`, started from [`Self::base_config`].
    /// `at` is its position among the shown instances; `None` or past the end puts it last.
    pub fn add(
        &mut self,
        mode: RowMode,
        kind: VisualKind,
        at: Option<usize>,
    ) -> Result<InstanceId, RowRefusal> {
        self.row(mode).check_room()?;
        let config = self.base_config(mode, kind);
        let id = self.new_id();
        let row = self.row_mut(mode);
        let index = row.slot_among_shown(at.unwrap_or(usize::MAX));
        row.instances.insert(
            index,
            VisualInstance {
                config,
                ..VisualInstance::new(id, kind)
            },
        );
        Ok(id)
    }

    /// Shows or hides `id`. Showing one more than [`MAX_SHOWN_INSTANCES`] is refused.
    pub fn set_enabled(
        &mut self,
        mode: RowMode,
        id: InstanceId,
        enabled: bool,
    ) -> Result<(), RowRefusal> {
        let row = self.row_mut(mode);
        let shown = row.shown().count();
        let instance = row.instance_mut(id).ok_or(RowRefusal::UnknownInstance)?;
        if enabled && !instance.enabled && shown >= MAX_SHOWN_INSTANCES {
            return Err(RowRefusal::TooManyShown);
        }
        instance.enabled = enabled;
        Ok(())
    }

    /// Replaces the row of `mode` with a copy of `row`, each instance with a fresh id and
    /// docked. The instances that leave remember their settings for the next one of their
    /// kind, as [`Self::remove`] does: per kind, the one [`Self::base_config`] used.
    /// `row` must not be empty: a row always keeps at least one instance.
    pub fn install_row(&mut self, mode: RowMode, row: &VisualRow) {
        debug_assert!(
            !row.instances.is_empty(),
            "a row always keeps at least one instance"
        );
        let old = std::mem::take(&mut self.row_mut(mode).instances);
        let old = VisualRow { instances: old };
        for &kind in VisualKind::ALL {
            if let Some(left) = old.first_of(kind) {
                self.last_settings.insert(kind, left.config);
            }
        }
        let instances = row
            .instances
            .iter()
            .map(|instance| VisualInstance {
                id: self.new_id(),
                popout: PopoutWindowSettings {
                    popped_out: false,
                    ..instance.popout
                },
                ..instance.clone()
            })
            .collect();
        self.row_mut(mode).instances = instances;
    }

    /// Back to the default layout: each type once, in default order and widths, docked.
    /// The first instance of each type stays, with its settings and pop-out size; copies go.
    /// A type the row lacks comes back from [`Self::base_config`].
    pub fn reset_row(&mut self, mode: RowMode) {
        let old = std::mem::take(&mut self.row_mut(mode).instances);
        let old = VisualRow { instances: old };
        let instances = DEFAULT_ORDER
            .iter()
            .map(|&kind| match old.first_of(kind) {
                Some(kept) => VisualInstance {
                    width: None,
                    popout: PopoutWindowSettings {
                        popped_out: false,
                        ..kept.popout
                    },
                    ..kept.clone()
                },
                // The row is empty meanwhile, so only a removed one's settings count.
                None => VisualInstance {
                    config: self.base_config(mode, kind),
                    ..VisualInstance::new(self.new_id(), kind)
                },
            })
            .collect();
        self.row_mut(mode).instances = instances;
    }
}

/// The next free id, or None when the counter has run out (`u32::MAX` is never handed out).
fn take_id(next: &mut u32) -> Option<InstanceId> {
    let id = *next;
    *next = id.checked_add(1)?;
    Some(InstanceId(id))
}

/// The per-type keys of the windows.6 settings: read forever, never written again.
struct LegacyVisuals {
    modules: Option<BTreeMap<VisualKind, (bool, VisualConfig)>>,
    order: Vec<VisualKind>,
    width_basis: BTreeMap<VisualKind, WidthBasis>,
    popouts: BTreeMap<VisualKind, PopoutWindowSettings>,
    present: bool,
}

impl LegacyVisuals {
    fn take(map: &mut Map<String, Value>, scope: &str) -> Self {
        let present = ["modules", "order", "width_basis", "popouts"]
            .iter()
            .any(|key| map.contains_key(*key));
        let mut modules = BTreeMap::new();
        let module = |kind: VisualKind, value, scope: &str| {
            let default = (false, VisualConfig::default_for(kind));
            lossy::read(value, scope, default, |map, out, scope| {
                lossy::field(map, "enabled", &mut out.0, scope);
                if let Some(value) = map.remove("config") {
                    let scope = format!("{scope}.config");
                    out.1 = VisualConfig::from_value_lossy(kind, value, &scope);
                }
            })
        };
        // Only an object counts as the old `modules`; anything else keeps every type shown.
        let has_modules = visual_map(map, scope, "modules", &mut modules, module);
        let order = match map.remove("order") {
            Some(value) => visual_order(value, &format!("{scope}.order")),
            None => Vec::new(),
        };
        let mut width_basis = BTreeMap::new();
        let basis = |_, value, scope: &str| lossy::value(value, scope);
        visual_map(map, scope, "width_basis", &mut width_basis, basis);
        let mut popouts = BTreeMap::new();
        let popout = |_, value, scope: &str| {
            let default = PopoutWindowSettings::default();
            lossy::read(value, scope, default, PopoutWindowSettings::read_fields)
        };
        visual_map(map, scope, "popouts", &mut popouts, popout);
        Self {
            modules: has_modules.then_some(modules),
            order,
            width_basis,
            popouts,
            present,
        }
    }

    /// The old order first, then the other types in default order. Without a `modules` key every
    /// type was shown; with one, the types it does not list were hidden.
    fn into_row(self) -> Option<VisualRow> {
        if !self.present {
            return None;
        }
        let mut kinds: Vec<VisualKind> = Vec::new();
        for &kind in self.order.iter().chain(DEFAULT_ORDER.iter()) {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        let instances = kinds
            .into_iter()
            .map(|kind| {
                let default = (false, VisualConfig::default_for(kind));
                let (enabled, config) = match &self.modules {
                    Some(modules) => modules.get(&kind).copied().unwrap_or(default),
                    None => (true, default.1),
                };
                VisualInstance {
                    id: InstanceId(0),
                    kind,
                    enabled,
                    width: self.width_basis.get(&kind).copied(),
                    config,
                    popout: (self.popouts.get(&kind).copied()).unwrap_or_else(docked_popout),
                }
            })
            .collect();
        Some(VisualRow { instances })
    }
}

fn visual_order(value: Value, scope: &str) -> Vec<VisualKind> {
    let Value::Array(items) = value else {
        warn!("[settings] {scope} must be an array");
        return Vec::new();
    };
    let item = format!("{scope} item");
    items
        .into_iter()
        .filter_map(|value| lossy::value(value, &item))
        .collect()
}

pub(super) fn visual_map<T>(
    map: &mut Map<String, Value>,
    scope: &str,
    key: &str,
    out: &mut BTreeMap<VisualKind, T>,
    mut parse: impl FnMut(VisualKind, Value, &str) -> Option<T>,
) -> bool {
    let Some(value) = map.remove(key) else {
        return false;
    };
    let scope = format!("{scope}.{key}");
    let Some(map) = lossy::object(value, &scope) else {
        return false;
    };
    *out = map
        .into_iter()
        .filter_map(|(key, value)| {
            let scope = format!("{scope}.{key}");
            let kind = lossy::value(Value::String(key), &scope)?;
            parse(kind, value, &scope).map(|value| (kind, value))
        })
        .collect();
    true
}

macro_rules! visual_configs {
    ($($variant:ident($settings:ident)),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Serialize)]
        #[serde(untagged)]
        pub enum VisualConfig {
            $($variant($settings)),*
        }

        impl VisualConfig {
            #[cfg(test)]
            pub(crate) fn kind(&self) -> VisualKind {
                match self { $(Self::$variant(_) => VisualKind::$variant),* }
            }

            pub(crate) fn default_for(kind: VisualKind) -> Self {
                match kind { $(VisualKind::$variant => Self::$variant($settings::default())),* }
            }

            fn from_value_lossy(kind: VisualKind, value: Value, scope: &str) -> Self {
                match kind {
                    $(VisualKind::$variant => {
                        Self::$variant(lossy::settings(value, scope, $settings::read_fields))
                    })*
                }
            }

        }
    };
}

visual_configs! {
    Loudness(LoudnessSettings),
    Oscilloscope(OscilloscopeSettings),
    Waveform(WaveformSettings),
    Spectrogram(SpectrogramSettings),
    Spectrum(SpectrumSettings),
    Stereometer(StereometerSettings),
}

macro_rules! visual_settings {
    ($name:ident from $config_ty:ty {
        $($field:ident: $ty:ty),* $(,)?
    } extra {
        $($extra:ident: $extra_ty:ty = $default:expr),* $(,)?
    }) => {
        visual_settings!($name {
            $($field: $ty = <$config_ty>::default().$field,)*
            $($extra: $extra_ty = $default,)*
        });
        impl $name {
            pub fn apply_to(&self, cfg: &mut $config_ty) { $(cfg.$field = self.$field;)* }
        }
    };
    ($name:ident { $($field:ident: $ty:ty = $default:expr),* $(,)? }) => {
        lossy::settings_struct! {
            #[derive(Debug, Clone, Copy, PartialEq, Serialize)]
            pub struct $name {
                $(pub $field: $ty = $default,)*
            }
        }
    };
}

visual_settings!(OscilloscopeSettings from OscilloscopeConfig {
    segment_duration: Finite, trigger_mode: TriggerMode, trigger_source: Channel,
    channel_1: Channel, channel_2: Channel,
} extra {
    persistence_time_constant: Seconds = Seconds::must(0.0),
    stacked: bool = false,
});

visual_settings!(WaveformSettings from WaveformConfig {
    scroll_speed: ScrollSpeed,
} extra {
    band_db_floor: NegativeDb = NegativeDb::must(DEFAULT_BAND_DB_FLOOR),
    channel_1: Channel = Channel::Mid,
    channel_2: Channel = Channel::None,
    color_mode: WaveformColorMode = WaveformColorMode::default(),
    history_mode: WaveformHistoryMode = WaveformHistoryMode::default(),
});

impl WaveformSettings {
    pub(crate) fn bands(&self) -> WaveformBands {
        if self.history_mode != WaveformHistoryMode::Off {
            WaveformBands::History
        } else if self.color_mode == WaveformColorMode::Frequency {
            WaveformBands::Colors
        } else {
            WaveformBands::Off
        }
    }
}

visual_settings!(SpectrumSettings from SpectrumConfig {
    fft_size: FftSize, hop_size: NonZeroUsize, window: WindowKind, averaging: AveragingMode,
    source: Channel, secondary_source: Channel, floor_db: NegativeDb,
} extra {
    frequency_scale: FrequencyScale = FrequencyScale::Logarithmic,
    reverse_frequency: bool = false, rotation: i8 = 0, show_grid: bool = true,
    show_peak_label: bool = false,
    display_mode: SpectrumDisplayMode = SpectrumDisplayMode::default(),
    weighting_mode: SpectrumWeightingMode = SpectrumWeightingMode::default(),
    secondary_weighting_mode: SpectrumWeightingMode = SpectrumWeightingMode::default(),
    bar_count: usize = 64,
    bar_gap: BarGap = BarGap::must(0.16),
});

visual_settings!(SpectrogramSettings from SpectrogramConfig {
    fft_size: FftSize, hop_size: NonZeroUsize, window: WindowKind, use_reassignment: bool,
    zero_padding_factor: usize, source: Channel,
} extra {
    frequency_scale: FrequencyScale = FrequencyScale::default(),
    floor_db: NegativeDb = NegativeDb::must(-120.0),
    tilt_db: Finite = Finite::must(4.5),
    piano_roll_overlay: PianoRollOverlay = PianoRollOverlay::default(),
    rotation: i8 = 0,
});

visual_settings!(StereometerSettings from StereometerConfig {
    segment_duration: Finite, target_sample_count: usize, correlation_window: Seconds,
} extra {
    dot_radius: DotRadius = DotRadius::must(1.0),
    // This fork opens on the goniometer: the classic diamond, mono as a vertical line.
    mode: StereometerMode = StereometerMode::Lissajous,
    scale: StereometerScale = StereometerScale::default(),
    rotation: EighthTurns = EighthTurns::must(-1), flip: bool = true, unipolar: bool = true,
    correlation_meter: CorrelationMeterMode = CorrelationMeterMode::default(),
    correlation_meter_side: CorrelationMeterSide = CorrelationMeterSide::default(),
});

impl StereometerSettings {
    pub(crate) fn bands(&self) -> StereometerBands {
        if self.mode == StereometerMode::DotCloudBands {
            StereometerBands::Points
        } else if self.correlation_meter == CorrelationMeterMode::MultiBand {
            StereometerBands::Correlations
        } else {
            StereometerBands::Off
        }
    }
}

visual_settings!(LoudnessSettings {
    left_mode: MeterMode = MeterMode::TruePeak,
    right_mode: MeterMode = MeterMode::LufsShortTerm,
});

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn load_visuals(value: Value) -> VisualSettings {
        lossy::settings(value, "visuals", VisualSettings::read_fields)
    }

    fn ids(row: &VisualRow) -> Vec<u32> {
        row.instances.iter().map(|i| i.id.0).collect()
    }

    #[test]
    fn default_has_both_rows_with_unique_ids() {
        let visuals = VisualSettings::default();
        assert_eq!(ids(&visuals.window), vec![1, 2, 3, 4, 5, 6]);
        assert_eq!(ids(&visuals.bar), vec![7, 8, 9, 10, 11, 12]);
        assert_eq!(visuals.next_id, 13);
        let kinds: Vec<_> = visuals.window.instances.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, DEFAULT_ORDER);
        assert_eq!(visuals.row(RowMode::Window).shown().count(), 6);
        assert_eq!(visuals.row(RowMode::Bar), &visuals.bar);
    }

    #[test]
    fn instance_rows_round_trip() {
        let mut visuals = VisualSettings::default();
        let id = visuals.new_id();
        visuals
            .window
            .instances
            .push(VisualInstance::new(id, VisualKind::Stereometer));
        let json = serde_json::to_value(&visuals).unwrap();
        let back = load_visuals(json);
        assert_eq!(back.window.instances.last().unwrap().id, id);
        assert_eq!(back.bar, visuals.bar);
        assert!(back.next_id > id.0);
    }

    #[test]
    fn two_instances_of_one_kind_keep_their_own_config() {
        let mut visuals = VisualSettings::default();
        visuals.window.instances.clear();
        let goniometer = StereometerSettings {
            mode: StereometerMode::Lissajous,
            ..Default::default()
        };
        let cloud = StereometerSettings {
            mode: StereometerMode::DotCloud,
            ..Default::default()
        };
        let spectrum = VisualConfig::default_for(VisualKind::Spectrum);
        for (kind, config) in [
            (
                VisualKind::Stereometer,
                VisualConfig::Stereometer(goniometer),
            ),
            (VisualKind::Stereometer, VisualConfig::Stereometer(cloud)),
            (VisualKind::Spectrum, spectrum),
        ] {
            let id = visuals.new_id();
            let mut instance = VisualInstance::new(id, kind);
            instance.config = config;
            instance.width = WidthBasis::new(240.0);
            instance.popout = PopoutWindowSettings {
                width: 300,
                height: 200,
                popped_out: true,
            };
            visuals.window.instances.push(instance);
        }
        let back = load_visuals(serde_json::to_value(&visuals).unwrap());
        assert_eq!(back, visuals);
        let configs: Vec<_> = back.window.instances.iter().map(|i| i.config).collect();
        assert_ne!(configs[0], configs[1]);
    }

    #[test]
    fn default_popout_and_width_are_not_written() {
        let value = serde_json::to_value(VisualSettings::default()).unwrap();
        let first = &value["window"]["instances"][0];
        assert!(first.get("width").is_none());
        assert!(first.get("popout").is_none());
        assert_eq!(first["id"], 1);
        assert_eq!(first["kind"], "spectrogram");
        assert_eq!(first["enabled"], true);
        assert!(value["last_settings"].as_object().unwrap().is_empty());
    }

    #[test]
    fn bad_instances_are_dropped_and_ids_stay_unique() {
        let visuals = load_visuals(json!({
            "window": {"instances": [
                {"id": 3, "kind": "spectrum"},
                {"id": 4, "kind": "made_up"},
                {"id": 3, "kind": "waveform"},
                {"kind": "loudness"},
                "nonsense",
                {"id": 9, "kind": "stereometer", "width": -1.0, "popout": 5}
            ]},
            "bar": {"instances": [{"id": 9, "kind": "spectrogram"}]},
            "next_id": 2
        }));
        let window = &visuals.window.instances;
        let kinds: Vec<_> = window.iter().map(|i| i.kind).collect();
        assert_eq!(
            kinds,
            [
                VisualKind::Spectrum,
                VisualKind::Waveform,
                VisualKind::Loudness,
                VisualKind::Stereometer
            ]
        );
        assert_eq!(window[0].id, InstanceId(3));
        assert_eq!(window[3].id, InstanceId(9));
        assert!(window[3].width.is_none());
        assert!(!window[3].popout.popped_out);
        let mut all: Vec<_> = window
            .iter()
            .chain(&visuals.bar.instances)
            .map(|i| i.id)
            .collect();
        let count = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), count);
        assert!(window[1].id.0 > 9 && window[2].id.0 > 9);
        assert!(visuals.bar.instances[0].id.0 > 9);
        assert!(all.iter().all(|id| id.0 < visuals.next_id));
    }

    #[test]
    fn a_row_longer_than_sixteen_is_cut() {
        let instances: Vec<_> = (1..=20)
            .map(|id| json!({"id": id, "kind": "spectrum"}))
            .collect();
        let visuals = load_visuals(json!({"window": {"instances": instances}}));
        assert_eq!(ids(&visuals.window), (1..=16).collect::<Vec<_>>());
        assert!(visuals.next_id > 16);
    }

    #[test]
    fn a_missing_row_falls_back_to_the_default_row() {
        let visuals =
            load_visuals(json!({"window": {"instances": [{"id": 5, "kind": "waveform"}]}}));
        assert_eq!(visuals.window.instances.len(), 1);
        assert_eq!(visuals.bar.instances.len(), VisualKind::ALL.len());
        assert!(visuals.bar.instances.iter().all(|i| i.id.0 > 5));
        assert_eq!(load_visuals(json!({})), VisualSettings::default());
    }

    #[test]
    fn last_settings_round_trip() {
        let mut visuals = VisualSettings::default();
        let config = WaveformSettings {
            scroll_speed: ScrollSpeed::must(72.0),
            ..Default::default()
        };
        visuals
            .last_settings
            .insert(VisualKind::Waveform, VisualConfig::Waveform(config));
        let back = load_visuals(serde_json::to_value(&visuals).unwrap());
        assert_eq!(back, visuals);
    }

    #[test]
    fn saving_writes_canonical_typed_settings() {
        let mut settings = load_visuals(json!({"window": {"instances": [
            {"id": 1, "kind": "spectrum", "enabled": true, "config": {
                "fft_size": 2048, "floor_db": "quiet", "future_option": 42
            }},
            {"id": 2, "kind": "waveform", "enabled": true, "config": false},
            {"id": 3, "kind": "spectrogram", "enabled": true, "config": {"source": "side"}}
        ]}}));
        let waveform = settings.window.first_of(VisualKind::Waveform).unwrap();
        assert_eq!(
            waveform.config,
            VisualConfig::Waveform(WaveformSettings::default())
        );
        assert!(waveform.enabled);
        let mut edit = |kind, edit: &dyn Fn(&mut VisualInstance)| {
            let at = settings
                .window
                .instances
                .iter()
                .position(|i| i.kind == kind);
            edit(&mut settings.window.instances[at.unwrap()]);
        };
        edit(VisualKind::Spectrum, &|i| i.enabled = false);
        edit(VisualKind::Waveform, &|i| {
            i.config = VisualConfig::Waveform(WaveformSettings {
                scroll_speed: ScrollSpeed::must(72.0),
                ..Default::default()
            });
        });
        let id = settings.new_id();
        let loudness = VisualInstance::new(id, VisualKind::Loudness);
        settings.window.instances.push(loudness);
        let saved = serde_json::to_value(&settings).unwrap();
        let by_kind = |kind: &str| {
            saved["window"]["instances"]
                .as_array()
                .unwrap()
                .iter()
                .find(|instance| instance["kind"] == kind)
                .unwrap()
                .clone()
        };
        let spectrum = by_kind("spectrum");
        assert_eq!(spectrum["enabled"], false);
        assert_eq!(spectrum["config"]["fft_size"], 2048);
        assert_eq!(
            spectrum["config"]["floor_db"],
            SpectrumSettings::default().floor_db.get()
        );
        assert!(spectrum["config"].get("future_option").is_none());
        assert_eq!(by_kind("spectrogram")["config"]["source"], "side");
        assert_eq!(by_kind("waveform")["enabled"], true);
        assert_eq!(by_kind("waveform")["config"]["scroll_speed"], 72.0);
        assert_eq!(by_kind("loudness")["enabled"], true);
        assert_eq!(by_kind("loudness")["config"]["left_mode"], "true_peak");
        assert_eq!(spectrum["config"]["rotation"], 0);
        let loaded = load_visuals(saved.clone());
        assert_eq!(serde_json::to_value(loaded).unwrap(), saved);

        for (rotation, expected) in [(json!(-2), -2), (json!(1.5), 0), (json!(300), 0)] {
            let settings = load_visuals(json!({"window": {"instances": [
                {"id": 1, "kind": "spectrum", "config": {"rotation": rotation, "fft_size": 2048}}
            ]}}));
            let spectrum = settings.window.first_of(VisualKind::Spectrum).unwrap();
            let VisualConfig::Spectrum(config) = spectrum.config else {
                panic!("expected spectrum settings");
            };
            assert_eq!((config.rotation, config.fft_size.get()), (expected, 2048));
        }
    }

    #[test]
    fn first_of_prefers_a_shown_instance() {
        let mut visuals = VisualSettings::default();
        let row = &mut visuals.window;
        row.instances[5].enabled = false;
        let copy = VisualInstance::new(InstanceId(40), VisualKind::Loudness);
        row.instances.push(copy);
        assert_eq!(
            row.first_of(VisualKind::Loudness).unwrap().id,
            InstanceId(40)
        );
        row.instances[6].enabled = false;
        assert_eq!(
            row.first_of(VisualKind::Loudness).unwrap().id,
            InstanceId(6)
        );
        row.instances.retain(|i| i.kind != VisualKind::Waveform);
        assert!(row.first_of(VisualKind::Waveform).is_none());
    }

    #[test]
    fn reset_row_keeps_each_type_once_with_its_settings() {
        let mut visuals = VisualSettings::default();
        let bar_before = visuals.bar.clone();
        let row = &mut visuals.window;
        row.instances.reverse();
        row.instances.retain(|i| i.kind != VisualKind::Waveform);
        let spectrum = row
            .instances
            .iter_mut()
            .find(|i| i.kind == VisualKind::Spectrum);
        let spectrum = spectrum.unwrap();
        spectrum.enabled = false;
        spectrum.width = WidthBasis::new(300.0);
        spectrum.popout = PopoutWindowSettings {
            width: 640,
            height: 360,
            popped_out: true,
        };
        let tuned = StereometerSettings {
            mode: StereometerMode::DotCloud,
            ..Default::default()
        };
        let copy = VisualInstance {
            config: VisualConfig::Stereometer(tuned),
            ..VisualInstance::new(InstanceId(50), VisualKind::Stereometer)
        };
        row.instances.insert(0, copy);
        let next = visuals.next_id;

        visuals.reset_row(RowMode::Window);
        let row = &visuals.window;
        let kinds: Vec<_> = row.instances.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, DEFAULT_ORDER);
        let spectrum = row.first_of(VisualKind::Spectrum).unwrap();
        assert_eq!(spectrum.id, InstanceId(2));
        assert!(!spectrum.enabled && spectrum.width.is_none());
        let popout = spectrum.popout;
        assert_eq!(
            (popout.width, popout.height, popout.popped_out),
            (640, 360, false)
        );
        // The copy was the first instance of its type, so it stays; the other goes.
        let stereometer = row.first_of(VisualKind::Stereometer).unwrap();
        assert_eq!(stereometer.id, InstanceId(50));
        assert_eq!(stereometer.config, VisualConfig::Stereometer(tuned));
        let waveform = row.first_of(VisualKind::Waveform).unwrap();
        assert_eq!(waveform.id, InstanceId(next));
        assert_eq!(visuals.next_id, next + 1);
        assert_eq!(visuals.bar, bar_before);
    }

    #[test]
    fn a_reset_after_a_removal_brings_the_type_back_with_its_settings() {
        let mut visuals = VisualSettings::default();
        let tuned = StereometerSettings {
            mode: StereometerMode::DotCloud,
            ..Default::default()
        };
        let stereometer = visuals
            .window
            .instances
            .iter_mut()
            .find(|i| i.kind == VisualKind::Stereometer)
            .unwrap();
        stereometer.config = VisualConfig::Stereometer(tuned);
        let id = stereometer.id;
        visuals.remove(RowMode::Window, id).unwrap();
        visuals.reset_row(RowMode::Window);
        let back = visuals.window.first_of(VisualKind::Stereometer).unwrap();
        assert_ne!(back.id, id);
        assert_eq!(back.config, VisualConfig::Stereometer(tuned));
        // A type never seen starts from the defaults.
        let mut fresh = VisualSettings::default();
        fresh
            .window
            .instances
            .retain(|i| i.kind != VisualKind::Loudness);
        fresh.reset_row(RowMode::Window);
        let loudness = fresh.window.first_of(VisualKind::Loudness).unwrap();
        assert_eq!(
            loudness.config,
            VisualConfig::default_for(VisualKind::Loudness)
        );
    }

    #[test]
    fn showing_past_eight_is_refused() {
        let mut visuals = VisualSettings::default();
        let row = &mut visuals.window;
        while row.instances.len() < MAX_SHOWN_INSTANCES + 1 {
            let copy = VisualInstance::new(
                InstanceId(100 + row.instances.len() as u32),
                VisualKind::Spectrum,
            );
            row.instances.push(copy);
        }
        let last = row.instances.last_mut().unwrap();
        last.enabled = false;
        let hidden = last.id;
        assert_eq!(visuals.window.shown().count(), MAX_SHOWN_INSTANCES);
        let mode = RowMode::Window;
        assert_eq!(
            visuals.set_enabled(mode, hidden, true),
            Err(RowRefusal::TooManyShown)
        );
        assert!(!visuals.window.instance(hidden).unwrap().enabled);
        // Showing one already shown, or hiding one, is always fine.
        let first = visuals.window.instances[0].id;
        assert_eq!(visuals.set_enabled(mode, first, true), Ok(()));
        assert_eq!(visuals.set_enabled(mode, first, false), Ok(()));
        assert_eq!(visuals.set_enabled(mode, hidden, true), Ok(()));
        assert_eq!(visuals.window.shown().count(), MAX_SHOWN_INSTANCES);
        assert_eq!(
            visuals.set_enabled(mode, InstanceId(999), true),
            Err(RowRefusal::UnknownInstance)
        );
    }

    fn load_settings(raw: &str) -> super::super::schema::UiSettings {
        use super::super::document::Stored;
        super::super::schema::UiSettings::from_json_lossy(raw.as_bytes()).unwrap()
    }

    const WINDOWS6: &str = include_str!("fixtures/windows6-settings.json");

    fn all_ids(visuals: &VisualSettings) -> Vec<InstanceId> {
        let both = visuals
            .window
            .instances
            .iter()
            .chain(&visuals.bar.instances);
        both.map(|i| i.id).collect()
    }

    #[test]
    fn windows6_settings_become_the_same_row_in_both_modes() {
        let settings = load_settings(WINDOWS6);
        let visuals = &settings.visuals;
        for mode in [RowMode::Bar, RowMode::Window] {
            let row = visuals.row(mode);
            let kinds: Vec<_> = row.instances.iter().map(|i| i.kind).collect();
            assert_eq!(
                kinds,
                [
                    VisualKind::Spectrum,
                    VisualKind::Spectrogram,
                    VisualKind::Oscilloscope,
                    VisualKind::Stereometer,
                    VisualKind::Waveform,
                    VisualKind::Loudness,
                ]
            );
            let by = |kind| row.instances.iter().find(|i| i.kind == kind).unwrap();
            assert!(!by(VisualKind::Loudness).enabled);
            assert!(by(VisualKind::Spectrum).enabled);
            let VisualConfig::Stereometer(stereometer) = by(VisualKind::Stereometer).config else {
                panic!("expected stereometer settings");
            };
            assert_eq!(stereometer.mode, StereometerMode::Lissajous);
            assert_eq!(by(VisualKind::Spectrum).width.unwrap().get(), 420.0);
            assert_eq!(by(VisualKind::Waveform).width.unwrap().get(), 260.0);
            assert!(by(VisualKind::Spectrogram).width.is_none());
            let popout = by(VisualKind::Spectrum).popout;
            assert_eq!((popout.width, popout.height), (640, 360));
            assert!(popout.popped_out);
            assert!(!by(VisualKind::Waveform).popout.popped_out);
        }
        let mut all = all_ids(visuals);
        let count = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), count);
        assert_eq!(count, 12);
        assert!(all.iter().all(|id| id.0 >= 1 && id.0 < visuals.next_id));
        // Everything outside `visuals` is read as before.
        assert_eq!(
            settings.last_device_name.as_deref(),
            Some("Speakers (Realtek Audio)")
        );
    }

    #[test]
    fn new_keys_win_over_old_ones() {
        let visuals = load_visuals(json!({
            "window": {"instances": [{"id": 1, "kind": "waveform"}]},
            "modules": {"spectrum": {"enabled": true}},
            "order": ["spectrum", "loudness"],
            "width_basis": {"spectrum": 300.0},
            "popouts": {"spectrum": {"width": 640, "height": 360}}
        }));
        let kinds: Vec<_> = visuals.window.instances.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, [VisualKind::Waveform]);
        // The bar row is missing, so it is the default row, not a converted one.
        assert_eq!(visuals.bar.instances.len(), VisualKind::ALL.len());
        assert!(visuals.bar.instances.iter().all(|i| i.enabled));
        assert!(visuals.bar.instances.iter().all(|i| i.width.is_none()));
    }

    #[test]
    fn converted_settings_are_saved_in_the_new_shape_only() {
        let settings = load_settings(WINDOWS6);
        let saved = serde_json::to_value(&settings).unwrap();
        let visuals = saved["visuals"].as_object().unwrap();
        for old in ["modules", "order", "width_basis", "popouts"] {
            assert!(!visuals.contains_key(old), "{old} was written");
        }
        assert!(visuals.contains_key("window") && visuals.contains_key("bar"));
        let back = load_settings(&saved.to_string());
        assert_eq!(back.visuals, settings.visuals);
    }

    #[test]
    fn old_keys_without_modules_show_every_type_and_ignore_junk() {
        let visuals = load_visuals(json!({
            "order": ["waveform", "made_up", "waveform", 4],
            "popouts": {"loudness": {"width": 10, "height": 20}}
        }));
        let kinds: Vec<_> = visuals.window.instances.iter().map(|i| i.kind).collect();
        assert_eq!(kinds[0], VisualKind::Waveform);
        assert_eq!(kinds.len(), VisualKind::ALL.len());
        assert!(visuals.window.instances.iter().all(|i| i.enabled));
        let loudness = visuals
            .window
            .instances
            .iter()
            .find(|i| i.kind == VisualKind::Loudness);
        assert!(loudness.unwrap().popout.popped_out);
    }

    #[test]
    fn modules_key_hides_the_types_it_does_not_list() {
        let visuals = load_visuals(json!({"modules": {"spectrum": {"enabled": true}}}));
        let shown: Vec<_> = visuals.window.shown().map(|i| i.kind).collect();
        assert_eq!(shown, [VisualKind::Spectrum]);
    }

    #[test]
    fn ids_at_the_top_of_the_range_never_overflow_or_repeat() {
        let visuals = load_visuals(json!({
            "window": {"instances": [
                {"id": u32::MAX, "kind": "spectrum"},
                {"id": u32::MAX - 1, "kind": "waveform"},
                {"kind": "loudness"}
            ]},
            "bar": {"instances": [{"id": u32::MAX, "kind": "spectrogram"}]},
            "next_id": u32::MAX
        }));
        let all = all_ids(&visuals);
        let mut unique = all.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), all.len());
        assert!(!all.is_empty());
        assert!(all.iter().all(|id| id.0 != 0 && id.0 < visuals.next_id));
        let mut visuals = visuals;
        let fresh = visuals.new_id();
        assert!(!all.contains(&fresh));
        let again = load_visuals(json!({"next_id": u32::MAX}));
        assert!(again.next_id < u32::MAX);
        assert_eq!(again.window.instances.len(), VisualKind::ALL.len());
    }

    #[test]
    fn an_empty_row_reads_as_the_default_row() {
        for value in [
            json!({"window": {}}),
            json!({"window": {"instances": []}}),
            json!({"window": {"instances": [{"kind": "made_up"}, "x"]}}),
        ] {
            let visuals = load_visuals(value);
            let kinds: Vec<_> = visuals.window.instances.iter().map(|i| i.kind).collect();
            assert_eq!(kinds, DEFAULT_ORDER);
            let mut all = all_ids(&visuals);
            all.sort();
            all.dedup();
            assert_eq!(all.len(), 12);
        }
    }

    const WINDOWS6_DEFAULT: &str = include_str!("fixtures/windows6-default-settings.json");

    fn kinds_of(row: &VisualRow) -> Vec<VisualKind> {
        row.instances.iter().map(|i| i.kind).collect()
    }

    #[test]
    fn untouched_windows6_settings_keep_the_old_default_order() {
        let visuals = load_settings(WINDOWS6_DEFAULT).visuals;
        for mode in [RowMode::Bar, RowMode::Window] {
            let row = visuals.row(mode);
            assert_eq!(kinds_of(row), DEFAULT_ORDER);
            assert!(row.instances.iter().all(|i| i.enabled && i.width.is_none()));
        }
    }

    #[test]
    fn old_files_without_an_order_or_visuals_use_the_old_default_order() {
        let empty = load_visuals(json!({"order": []}));
        assert_eq!(kinds_of(&empty.window), DEFAULT_ORDER);
        let none = load_settings("{}").visuals;
        assert_eq!(kinds_of(&none.window), DEFAULT_ORDER);
        assert_eq!(kinds_of(&none.bar), DEFAULT_ORDER);
    }

    #[test]
    fn reset_row_uses_the_old_default_order() {
        let mut visuals = VisualSettings::default();
        visuals.window.instances.reverse();
        visuals.reset_row(RowMode::Window);
        assert_eq!(kinds_of(&visuals.window), DEFAULT_ORDER);
    }

    #[test]
    fn a_corrupt_modules_key_keeps_every_type_shown() {
        let visuals = load_visuals(json!({"modules": 5}));
        assert_eq!(visuals.window.shown().count(), VisualKind::ALL.len());
    }

    #[test]
    fn a_hand_edited_row_shows_at_most_eight_instances() {
        let instances: Vec<_> = (1..=12)
            .map(|id| json!({"id": id, "kind": "spectrum"}))
            .collect();
        let visuals = load_visuals(json!({"window": {"instances": instances}}));
        let row = &visuals.window;
        assert_eq!(row.instances.len(), 12);
        assert_eq!(row.shown().count(), MAX_SHOWN_INSTANCES);
        let ids: Vec<_> = row.shown().map(|i| i.id.0).collect();
        assert_eq!(ids, (1..=8).collect::<Vec<_>>());
    }

    mod row_ops {
        use super::*;

        const MODE: RowMode = RowMode::Window;

        /// A settings value whose window row holds `kinds` in order, each shown.
        fn with_row(kinds: &[VisualKind]) -> VisualSettings {
            let mut visuals = VisualSettings::default();
            let instances = kinds
                .iter()
                .map(|&kind| VisualInstance::new(visuals.new_id(), kind))
                .collect();
            visuals.window = VisualRow { instances };
            visuals
        }

        fn waveform_config(speed: f32) -> VisualConfig {
            VisualConfig::Waveform(WaveformSettings {
                scroll_speed: ScrollSpeed::must(speed),
                ..Default::default()
            })
        }

        fn id_at(visuals: &VisualSettings, index: usize) -> InstanceId {
            visuals.window.instances[index].id
        }

        fn hide(visuals: &mut VisualSettings, index: usize) {
            visuals.window.instances[index].enabled = false;
        }

        #[test]
        fn duplicate_puts_a_shown_copy_right_after_the_original() {
            let mut visuals = with_row(&[VisualKind::Waveform, VisualKind::Spectrum]);
            let original = id_at(&visuals, 0);
            {
                let instance = visuals.window.instance_mut(original).unwrap();
                instance.config = waveform_config(72.0);
                instance.width = Some(WidthBasis::must(300.0));
                instance.popout.popped_out = true;
            }
            let copy = visuals.duplicate(MODE, original).unwrap();

            let row = &visuals.window;
            assert_eq!(row.instances.len(), 3);
            assert_eq!(row.instances[1].id, copy);
            assert!(ids(row).iter().collect::<HashSet<_>>().len() == 3);
            let (a, b) = (&row.instances[0], &row.instances[1]);
            assert_eq!(b.kind, a.kind);
            assert_eq!(b.config, a.config);
            assert_eq!(b.width, a.width);
            assert!(b.enabled);
            assert!(!b.popout.popped_out);
            assert_eq!(row.instances[2].kind, VisualKind::Spectrum);
        }

        #[test]
        fn duplicate_refuses_past_eight_shown() {
            let mut visuals = with_row(&[VisualKind::Spectrum; MAX_SHOWN_INSTANCES]);
            let before = visuals.clone();
            let id = id_at(&visuals, 3);
            assert_eq!(visuals.duplicate(MODE, id), Err(RowRefusal::TooManyShown));
            assert_eq!(visuals, before);
        }

        #[test]
        fn duplicate_refuses_a_full_row() {
            let mut visuals = with_row(&[VisualKind::Spectrum; MAX_ROW_INSTANCES]);
            for index in 4..MAX_ROW_INSTANCES {
                hide(&mut visuals, index);
            }
            let before = visuals.clone();
            let id = id_at(&visuals, 0);
            assert_eq!(visuals.duplicate(MODE, id), Err(RowRefusal::RowFull));
            assert_eq!(visuals, before);
        }

        #[test]
        fn duplicate_of_an_unknown_instance_is_refused() {
            let mut visuals = with_row(&[VisualKind::Spectrum]);
            assert_eq!(
                visuals.duplicate(MODE, InstanceId(9999)),
                Err(RowRefusal::UnknownInstance)
            );
        }

        #[test]
        fn remove_remembers_the_config_and_keeps_one_instance() {
            let mut visuals = with_row(&[VisualKind::Waveform, VisualKind::Spectrum]);
            let waveform = id_at(&visuals, 0);
            visuals.window.instance_mut(waveform).unwrap().config = waveform_config(72.0);

            assert_eq!(visuals.remove(MODE, waveform), Ok(()));
            assert_eq!(visuals.window.instances.len(), 1);
            assert_eq!(
                visuals.last_settings.get(&VisualKind::Waveform),
                Some(&waveform_config(72.0))
            );

            let last = id_at(&visuals, 0);
            let before = visuals.clone();
            assert_eq!(visuals.remove(MODE, last), Err(RowRefusal::LastInstance));
            assert_eq!(visuals, before);
        }

        #[test]
        fn remove_refuses_to_leave_no_shown_instance() {
            let mut visuals = with_row(&[VisualKind::Waveform, VisualKind::Spectrum]);
            hide(&mut visuals, 1);
            let before = visuals.clone();
            let shown = id_at(&visuals, 0);
            assert_eq!(visuals.remove(MODE, shown), Err(RowRefusal::LastInstance));
            assert_eq!(visuals, before);

            // A hidden instance can go while one is still shown.
            let hidden = id_at(&visuals, 1);
            assert_eq!(visuals.remove(MODE, hidden), Ok(()));
            assert_eq!(visuals.window.instances.len(), 1);
        }

        #[test]
        fn remove_of_an_unknown_instance_is_refused() {
            let mut visuals = with_row(&[VisualKind::Spectrum, VisualKind::Waveform]);
            assert_eq!(
                visuals.remove(MODE, InstanceId(9999)),
                Err(RowRefusal::UnknownInstance)
            );
        }

        #[test]
        fn add_starts_from_the_best_known_config() {
            // Default: nothing shown, hidden or remembered.
            let mut visuals = with_row(&[VisualKind::Spectrum]);
            let id = visuals.add(MODE, VisualKind::Waveform, None).unwrap();
            let added = visuals.window.instance(id).unwrap();
            assert_eq!(
                added.config,
                VisualConfig::default_for(VisualKind::Waveform)
            );
            assert!(added.enabled && added.width.is_none() && !added.popout.popped_out);

            // Remembered beats default.
            let mut visuals = with_row(&[VisualKind::Spectrum]);
            visuals
                .last_settings
                .insert(VisualKind::Waveform, waveform_config(30.0));
            let id = visuals.add(MODE, VisualKind::Waveform, None).unwrap();
            assert_eq!(
                visuals.window.instance(id).unwrap().config,
                waveform_config(30.0)
            );

            // Hidden beats remembered.
            let mut visuals = with_row(&[VisualKind::Waveform, VisualKind::Spectrum]);
            visuals.window.instances[0].config = waveform_config(50.0);
            hide(&mut visuals, 0);
            visuals
                .last_settings
                .insert(VisualKind::Waveform, waveform_config(30.0));
            let id = visuals.add(MODE, VisualKind::Waveform, None).unwrap();
            assert_eq!(
                visuals.window.instance(id).unwrap().config,
                waveform_config(50.0)
            );

            // Shown beats hidden.
            let mut visuals = with_row(&[
                VisualKind::Waveform,
                VisualKind::Waveform,
                VisualKind::Spectrum,
            ]);
            visuals.window.instances[0].config = waveform_config(50.0);
            visuals.window.instances[1].config = waveform_config(60.0);
            hide(&mut visuals, 0);
            let id = visuals.add(MODE, VisualKind::Waveform, None).unwrap();
            assert_eq!(
                visuals.window.instance(id).unwrap().config,
                waveform_config(60.0)
            );
        }

        #[test]
        fn add_inserts_among_shown_instances() {
            let kinds = [
                VisualKind::Spectrum,
                VisualKind::Loudness,
                VisualKind::Stereometer,
                VisualKind::Spectrogram,
            ];
            let build = || {
                let mut visuals = with_row(&kinds);
                hide(&mut visuals, 1);
                visuals
            };
            let order = |visuals: &VisualSettings| -> Vec<VisualKind> {
                visuals.window.instances.iter().map(|i| i.kind).collect()
            };

            // Before the 2nd shown instance (Stereometer), after the hidden Loudness.
            let mut visuals = build();
            visuals.add(MODE, VisualKind::Waveform, Some(1)).unwrap();
            assert_eq!(
                order(&visuals),
                [
                    VisualKind::Spectrum,
                    VisualKind::Loudness,
                    VisualKind::Waveform,
                    VisualKind::Stereometer,
                    VisualKind::Spectrogram
                ]
            );

            // Position 0 goes first.
            let mut visuals = build();
            visuals.add(MODE, VisualKind::Waveform, Some(0)).unwrap();
            assert_eq!(visuals.window.instances[0].kind, VisualKind::Waveform);

            // None and past-the-end go after the last shown instance.
            for at in [None, Some(3), Some(99)] {
                let mut visuals = build();
                visuals.add(MODE, VisualKind::Waveform, at).unwrap();
                assert_eq!(visuals.window.instances[4].kind, VisualKind::Waveform);
            }
        }

        #[test]
        fn add_checks_too_many_shown_before_row_full_and_leaves_the_row_alone() {
            let mut visuals = with_row(&[VisualKind::Spectrum; MAX_SHOWN_INSTANCES]);
            let before = visuals.clone();
            assert_eq!(
                visuals.add(MODE, VisualKind::Waveform, None),
                Err(RowRefusal::TooManyShown)
            );
            assert_eq!(visuals, before);

            let mut visuals = with_row(&[VisualKind::Spectrum; MAX_ROW_INSTANCES]);
            for index in 2..MAX_ROW_INSTANCES {
                hide(&mut visuals, index);
            }
            let before = visuals.clone();
            assert_eq!(
                visuals.add(MODE, VisualKind::Waveform, None),
                Err(RowRefusal::RowFull)
            );
            assert_eq!(visuals, before);
        }

        fn order_of(visuals: &VisualSettings) -> Vec<u32> {
            ids(&visuals.window)
        }

        #[test]
        fn move_shown_keeps_hidden_instances_in_place() {
            // Row: A B(hidden) C D, shown order A C D.
            let mut visuals = with_row(&[VisualKind::Spectrum; 4]);
            hide(&mut visuals, 1);
            let [a, b, c, d] = [0, 1, 2, 3].map(|i| id_at(&visuals, i).0);

            // A to the end: B keeps its slot next to the shown neighbour it followed.
            visuals.window.move_shown(InstanceId(a), 2);
            assert_eq!(order_of(&visuals), [b, c, d, a]);

            // Back to the front: ahead of the first shown instance, after the hidden B.
            visuals.window.move_shown(InstanceId(a), 0);
            assert_eq!(order_of(&visuals), [b, a, c, d]);

            // Middle: D to position 1 goes before C.
            visuals.window.move_shown(InstanceId(d), 1);
            assert_eq!(order_of(&visuals), [b, a, d, c]);

            // Past the end clamps to the last position.
            visuals.window.move_shown(InstanceId(a), 99);
            assert_eq!(order_of(&visuals), [b, d, c, a]);
        }

        #[test]
        fn move_shown_ignores_unknown_and_hidden_instances() {
            let mut visuals = with_row(&[VisualKind::Spectrum; 3]);
            hide(&mut visuals, 1);
            let before = visuals.clone();
            let hidden = id_at(&visuals, 1);
            visuals.window.move_shown(hidden, 0);
            visuals.window.move_shown(InstanceId(9999), 0);
            assert_eq!(visuals, before);
        }
    }
}
