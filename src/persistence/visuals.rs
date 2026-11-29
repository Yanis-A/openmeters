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

    fn from_value_lossy(value: Value, scope: &str) -> Option<Self> {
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

    /// Back to the default layout: each type once, in default order and widths, docked.
    /// The first instance of each type stays, with its settings and pop-out size; copies go.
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
                None => VisualInstance::new(self.new_id(), kind),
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
}
