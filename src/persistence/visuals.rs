// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

use super::lossy;
use crate::domain::visuals::{InstanceId, RowMode, VisualKind};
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
            instances: VisualKind::ALL
                .iter()
                .map(|&kind| VisualInstance::new(ids(), kind))
                .collect(),
        }
    }

    #[allow(dead_code, reason = "used once the UI is keyed by instance")]
    pub fn instance(&self, id: InstanceId) -> Option<&VisualInstance> {
        self.instances.iter().find(|instance| instance.id == id)
    }

    #[allow(dead_code, reason = "used once the UI is keyed by instance")]
    pub fn instance_mut(&mut self, id: InstanceId) -> Option<&mut VisualInstance> {
        self.instances.iter_mut().find(|instance| instance.id == id)
    }

    /// The enabled instances, in order.
    #[allow(dead_code, reason = "used once the UI is keyed by instance")]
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
            VisualRow::from_value_lossy(value, &format!("{scope}.{key}"))
        };
        let mut window = read_row(map, "window");
        let mut bar = read_row(map, "bar");
        let mut next_id = 0;
        lossy::field(map, "next_id", &mut next_id, scope);
        let last =
            |kind, value, scope: &str| Some(VisualConfig::from_value_lossy(kind, value, scope));
        visual_map(map, scope, "last_settings", &mut out.last_settings, last);

        // Ids are unique across both rows; a missing or repeated one gets a fresh id.
        let rows = [window.as_ref(), bar.as_ref()];
        let ids = rows.into_iter().flatten().flat_map(|row| &row.instances);
        let highest = ids.map(|instance| instance.id.0).max().unwrap_or(0);
        let mut next = next_id.max(highest.saturating_add(1)).max(1);
        let mut seen = HashSet::new();
        for row in [&mut window, &mut bar].into_iter().flatten() {
            for instance in &mut row.instances {
                if instance.id.0 == 0 || !seen.insert(instance.id) {
                    instance.id = InstanceId(next);
                    next += 1;
                    seen.insert(instance.id);
                }
            }
        }
        let mut fresh = || {
            next += 1;
            InstanceId(next - 1)
        };
        out.window = window.unwrap_or_else(|| VisualRow::default_row(&mut fresh));
        out.bar = bar.unwrap_or_else(|| VisualRow::default_row(&mut fresh));
        out.next_id = next;
    }

    #[allow(dead_code, reason = "used once the UI is keyed by instance")]
    pub fn row(&self, mode: RowMode) -> &VisualRow {
        match mode {
            RowMode::Bar => &self.bar,
            RowMode::Window => &self.window,
        }
    }

    #[allow(dead_code, reason = "used once the UI is keyed by instance")]
    pub fn row_mut(&mut self, mode: RowMode) -> &mut VisualRow {
        match mode {
            RowMode::Bar => &mut self.bar,
            RowMode::Window => &mut self.window,
        }
    }

    pub fn new_id(&mut self) -> InstanceId {
        let id = InstanceId(self.next_id);
        self.next_id += 1;
        id
    }

    // Stage-1 bridge: per-kind access to the window row, removed when the UI is keyed by instance.
    fn window_instance(&self, kind: VisualKind) -> Option<&VisualInstance> {
        self.window.instances.iter().find(|i| i.kind == kind)
    }

    fn window_instance_mut(&mut self, kind: VisualKind) -> &mut VisualInstance {
        let at = match self.window.instances.iter().position(|i| i.kind == kind) {
            Some(at) => at,
            None => {
                let id = self.new_id();
                let hidden = VisualInstance {
                    enabled: false,
                    ..VisualInstance::new(id, kind)
                };
                self.window.instances.push(hidden);
                self.window.instances.len() - 1
            }
        };
        &mut self.window.instances[at]
    }

    pub(crate) fn config(&self, kind: VisualKind) -> VisualConfig {
        self.window_instance(kind)
            .map_or_else(|| VisualConfig::default_for(kind), |i| i.config)
    }

    pub(crate) fn is_enabled(&self, kind: VisualKind) -> bool {
        self.window_instance(kind).is_some_and(|i| i.enabled)
    }

    pub(crate) fn set_enabled(&mut self, kind: VisualKind, enabled: bool) {
        self.window_instance_mut(kind).enabled = enabled;
    }

    pub(crate) fn set_config(&mut self, config: VisualConfig) {
        self.window_instance_mut(config.kind()).config = config;
    }

    pub(crate) fn popped_out(&self, kind: VisualKind) -> bool {
        self.window_instance(kind)
            .is_some_and(|i| i.popout.popped_out)
    }

    pub(crate) fn popout(&self, kind: VisualKind) -> Option<PopoutWindowSettings> {
        self.window_instance(kind).map(|i| i.popout)
    }

    pub(crate) fn popout_mut(&mut self, kind: VisualKind) -> &mut PopoutWindowSettings {
        &mut self.window_instance_mut(kind).popout
    }

    pub(crate) fn width_basis(&self, kind: VisualKind) -> Option<WidthBasis> {
        self.window_instance(kind).and_then(|i| i.width)
    }

    pub(crate) fn set_width_basis(&mut self, kind: VisualKind, basis: WidthBasis) {
        self.window_instance_mut(kind).width = Some(basis);
    }

    pub(crate) fn order(&self) -> Vec<VisualKind> {
        self.window.instances.iter().map(|i| i.kind).collect()
    }

    /// Listed kinds come first, in that order; the others keep their relative order after them.
    pub(crate) fn set_order(&mut self, order: Vec<VisualKind>) {
        let rank = |kind| order.iter().position(|&k| k == kind).unwrap_or(order.len());
        self.window.instances.sort_by_key(|i| rank(i.kind));
    }

    /// Back to the default order and widths, every visual docked; pop-out sizes stay.
    pub(crate) fn reset_layout(&mut self) {
        self.set_order(VisualKind::ALL.to_vec());
        for instance in &mut self.window.instances {
            instance.width = None;
            instance.popout.popped_out = false;
        }
    }
}

pub(super) fn visual_map<T>(
    map: &mut Map<String, Value>,
    scope: &str,
    key: &str,
    out: &mut BTreeMap<VisualKind, T>,
    mut parse: impl FnMut(VisualKind, Value, &str) -> Option<T>,
) {
    let Some(value) = map.remove(key) else {
        return;
    };
    let scope = format!("{scope}.{key}");
    let Some(map) = lossy::object(value, &scope) else {
        return;
    };
    *out = map
        .into_iter()
        .filter_map(|(key, value)| {
            let scope = format!("{scope}.{key}");
            let kind = lossy::value(Value::String(key), &scope)?;
            parse(kind, value, &scope).map(|value| (kind, value))
        })
        .collect();
}

macro_rules! visual_configs {
    ($($variant:ident($settings:ident)),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Serialize)]
        #[serde(untagged)]
        pub enum VisualConfig {
            $($variant($settings)),*
        }

        impl VisualConfig {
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
        assert_eq!(kinds, VisualKind::ALL);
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
        assert_eq!(first["kind"], "loudness");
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
        assert_eq!(
            settings.config(VisualKind::Waveform),
            VisualConfig::Waveform(WaveformSettings::default())
        );
        assert!(settings.is_enabled(VisualKind::Waveform));
        settings.set_enabled(VisualKind::Spectrum, false);
        settings.set_enabled(VisualKind::Loudness, true);
        settings.set_config(VisualConfig::Waveform(WaveformSettings {
            scroll_speed: ScrollSpeed::must(72.0),
            ..Default::default()
        }));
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
            let VisualConfig::Spectrum(config) = settings.config(VisualKind::Spectrum) else {
                panic!("expected spectrum settings");
            };
            assert_eq!((config.rotation, config.fft_size.get()), (expected, 2048));
        }
    }

    #[test]
    fn bridge_acts_on_the_first_window_instance() {
        let mut visuals = VisualSettings::default();
        visuals
            .window
            .instances
            .retain(|i| i.kind != VisualKind::Waveform);
        assert!(!visuals.is_enabled(VisualKind::Waveform));
        assert!(visuals.popout(VisualKind::Waveform).is_none());
        visuals.set_width_basis(VisualKind::Waveform, WidthBasis::must(300.0));
        let last = visuals.window.instances.last().unwrap();
        assert_eq!((last.kind, last.enabled), (VisualKind::Waveform, false));
        assert_eq!(
            visuals.width_basis(VisualKind::Waveform).unwrap().get(),
            300.0
        );

        visuals.set_order(vec![VisualKind::Spectrum, VisualKind::Loudness]);
        assert_eq!(
            visuals.order()[..2],
            [VisualKind::Spectrum, VisualKind::Loudness]
        );
        visuals.popout_mut(VisualKind::Spectrum).popped_out = true;
        assert!(visuals.popped_out(VisualKind::Spectrum));
        visuals.reset_layout();
        assert_eq!(visuals.order(), VisualKind::ALL);
        assert!(!visuals.popped_out(VisualKind::Spectrum));
        assert!(visuals.width_basis(VisualKind::Waveform).is_none());
    }
}
