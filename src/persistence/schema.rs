// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo
use super::visuals::{VisualRow, VisualSettings};
use super::{document::Stored, lossy, theme::ThemeName};
use crate::domain::routing::{CaptureConfig, CaptureMode, StreamIdentity};
use crate::domain::visuals::RowMode;
use serde::Serialize;
use serde_json::{Map, Value};
use std::{collections::BTreeSet, sync::Arc, time::Duration};

const MAIN_WINDOW_DEFAULT_WIDTH: u32 = 1200;
const MAIN_WINDOW_DEFAULT_HEIGHT: u32 = 520;

const BAR_DEFAULT_HEIGHT: u32 = 100;

crate::macros::bounded! {
    pub struct BarHeight(u32) in 24..=800;
}

pub fn clamp_bar_height(height: u32) -> BarHeight {
    BarHeight::must(height.clamp(BarHeight::MIN, BarHeight::MAX))
}

crate::macros::choice_enum!(#[derive(Default)] pub enum BarAlignment { Top => "Top", #[default] Bottom => "Bottom" });
// This fork starts at 60 FPS: smooth for meters, and on a 144 Hz monitor it
// takes less than half the CPU that matching the display does.
crate::macros::choice_enum!(#[derive(Default)] pub enum VisualFrameRate {
    Fps30 => "30 FPS",
    #[default] Fps60 => "60 FPS",
    Fps120 => "120 FPS",
    Display => "Match main display",
});

impl VisualFrameRate {
    pub const fn interval(self) -> Option<Duration> {
        let fps = match self {
            Self::Fps30 => 30,
            Self::Fps60 => 60,
            Self::Fps120 => 120,
            Self::Display => return None,
        };
        Some(Duration::from_nanos(1_000_000_000_u64.div_ceil(fps)))
    }
}

lossy::settings_struct! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
    pub struct MainWindowSettings {
        pub width: u32 = MAIN_WINDOW_DEFAULT_WIDTH,
        pub height: u32 = MAIN_WINDOW_DEFAULT_HEIGHT,
    }
}

lossy::settings_struct! {
    #[derive(Debug, Clone, PartialEq, Serialize)]
    pub struct BarSettings {
        pub enabled: bool = true,
        pub alignment: BarAlignment = BarAlignment::default(),
        pub height: BarHeight = BarHeight::must(BAR_DEFAULT_HEIGHT),
        #[serde(skip_serializing_if = "Option::is_none")]
        pub monitor: Option<String> = None,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct UiSettings {
    pub visuals: VisualSettings,
    pub visual_frame_rate: VisualFrameRate,
    pub decorations: bool,
    pub always_on_top: bool,
    /// Keep the theme in step with FL Studio's active theme (Windows).
    pub follow_fl_theme: bool,
    pub main_window: MainWindowSettings,
    pub bar: BarSettings,
    pub capture_mode: CaptureMode,
    pub last_device_name: Option<Arc<str>>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub disabled_streams: BTreeSet<StreamIdentity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<ThemeName>,
}

impl UiSettings {
    pub(crate) fn capture_config(&self) -> CaptureConfig {
        CaptureConfig {
            mode: self.capture_mode,
            device: self.last_device_name.clone(),
            disabled_streams: self.disabled_streams.clone(),
        }
    }

    /// The row the mode in use shows: the bar's while bar mode is on.
    pub(crate) fn row_mode(&self) -> RowMode {
        if self.bar.enabled {
            RowMode::Bar
        } else {
            RowMode::Window
        }
    }

    pub(crate) fn current_row(&self) -> &VisualRow {
        self.visuals.row(self.row_mode())
    }

    pub(crate) fn current_row_mut(&mut self) -> &mut VisualRow {
        let mode = self.row_mode();
        self.visuals.row_mut(mode)
    }
}

impl Stored for UiSettings {
    const SCOPE: &'static str = "settings";

    fn read_fields(map: &mut Map<String, Value>, out: &mut Self, scope: &str) {
        let (window, bar) = (&mut out.main_window, &mut out.bar);
        lossy::nested(
            map,
            "visuals",
            &mut out.visuals,
            scope,
            VisualSettings::read_fields,
        );
        lossy::nested(
            map,
            "main_window",
            window,
            scope,
            MainWindowSettings::read_fields,
        );
        lossy::nested(map, "bar", bar, scope, BarSettings::read_fields);
        out.bar.monitor.take_if(|name| name.is_empty());
        lossy::fields!(map, out, scope;
            visual_frame_rate, decorations, always_on_top, follow_fl_theme, capture_mode,
            last_device_name,
            disabled_streams
        );
        out.last_device_name.take_if(|name| name.is_empty());
        let mut theme: Option<String> = None;
        lossy::field(map, "theme", &mut theme, scope);
        out.theme = theme.as_deref().and_then(ThemeName::new);
    }
}

#[cfg(test)]
mod tests {
    use super::super::visuals::{
        PopoutWindowSettings, SpectrumSettings, VisualConfig, VisualInstance,
    };
    use super::*;
    use crate::{domain::visuals::VisualKind, visuals::spectrum::processor::AveragingMode};
    use std::assert_matches;

    fn load(value: Value) -> UiSettings {
        lossy::settings(value, UiSettings::SCOPE, UiSettings::read_fields)
    }

    #[test]
    fn visual_frame_rate_defaults_to_60_fps_and_preserves_saved_rates() {
        let default = UiSettings::from_json_lossy(b"{}")
            .unwrap()
            .visual_frame_rate;
        assert_eq!(default, VisualFrameRate::Fps60);
        assert_eq!(
            load(serde_json::json!({"visual_frame_rate": "display"})).visual_frame_rate,
            VisualFrameRate::Display
        );
        assert_eq!(VisualFrameRate::Display.interval(), None);
        for (saved, expected, nanos) in [
            ("fps30", VisualFrameRate::Fps30, 33_333_334),
            ("fps60", VisualFrameRate::Fps60, 16_666_667),
            ("fps120", VisualFrameRate::Fps120, 8_333_334),
        ] {
            let settings = load(serde_json::json!({
                "visual_frame_rate": saved,
            }));
            assert_eq!(settings.visual_frame_rate, expected);
            assert_eq!(expected.interval(), Some(Duration::from_nanos(nanos)));
        }
    }

    #[test]
    fn the_current_row_follows_bar_mode() {
        let mut settings = UiSettings::default();
        assert_eq!(settings.row_mode(), RowMode::Bar);
        let id = settings.visuals.new_id();
        let copy = VisualInstance::new(id, VisualKind::Spectrum);
        settings.current_row_mut().instances.push(copy);
        assert_eq!(settings.current_row(), &settings.visuals.bar);
        assert_eq!(settings.visuals.bar.instances.len(), 7);
        settings.bar.enabled = false;
        assert_eq!(settings.row_mode(), RowMode::Window);
        assert_eq!(settings.current_row(), &settings.visuals.window);
        assert!(settings.current_row().instance(id).is_none());
    }

    #[test]
    fn always_on_top_defaults_off_and_round_trips() {
        assert!(!UiSettings::default().always_on_top);
        assert!(load(serde_json::json!({ "always_on_top": true })).always_on_top);
    }

    #[test]
    fn persisted_json_formats_are_stable() {
        let mut settings = UiSettings::default();
        let mut popout = |kind, popout| {
            let instances = &mut settings.visuals.window.instances;
            instances
                .iter_mut()
                .find(|i| i.kind == kind)
                .unwrap()
                .popout = popout;
        };
        popout(
            VisualKind::Spectrum,
            PopoutWindowSettings {
                width: 640,
                height: 360,
                popped_out: true,
            },
        );
        popout(
            VisualKind::Waveform,
            PopoutWindowSettings {
                width: 320,
                height: 200,
                popped_out: false,
            },
        );
        settings
            .disabled_streams
            .insert(StreamIdentity("app.id".into()));
        settings.last_device_name = Some("device.name".into());

        let value = serde_json::to_value(&settings).unwrap();
        assert!(value["bar"].get("monitor").is_none());
        let popout = |kind: &str| {
            let instances = value["visuals"]["window"]["instances"].as_array().unwrap();
            instances.iter().find(|i| i["kind"] == kind).unwrap()["popout"].clone()
        };
        assert!(popout("spectrum").get("popped_out").is_none());
        assert_eq!(popout("spectrum")["width"], 640);
        assert_eq!(popout("waveform")["popped_out"], false);
        assert_eq!(value["disabled_streams"], serde_json::json!(["app.id"]));
        assert_eq!(value["last_device_name"], "device.name");
        assert_eq!(
            settings.capture_config().device.as_deref(),
            Some("device.name")
        );
        let unnamed = load(serde_json::json!({ "last_device_name": "" }));
        assert!(unnamed.capture_config().device.is_none());
    }

    #[test]
    fn lossy_value_ignores_invalid_fields_at_their_scope() {
        assert_eq!(
            serde_json::to_value(UiSettings::from_json_lossy(b"{}").unwrap()).unwrap(),
            serde_json::to_value(UiSettings::default()).unwrap()
        );

        let settings = load(serde_json::json!({
            "decorations": true,
            "background_color": "#a\u{00e9}",
            "visual_frame_rate": "not_a_rate",
            "capture_mode": "not_a_mode",
            "main_window": {
                "width": 640,
                "height": "tall",
            },
            "bar": {
                "enabled": false,
                "alignment": "top",
                "height": 5000,
                "monitor": "HDMI-A-1",
            },
            "visuals": {
                "window": {"instances": [
                    {
                        "id": 1,
                        "kind": "spectrum",
                        "enabled": true,
                        "width": 320.0,
                        "popout": { "width": 640, "height": "tall" },
                        "config": {
                            "fft_size": 2048,
                            "hop_size": 0,
                            "floor_db": "quiet",
                            "show_grid": false,
                            "bar_gap": 1e100,
                            "averaging": {"mode": "peak_hold", "decay_per_second": 1e100},
                        },
                    },
                    { "id": 2, "kind": "made_up", "enabled": true },
                    {
                        "id": 3,
                        "kind": "oscilloscope",
                        "width": -1.0,
                        "popout": { "width": 300, "height": 200, "popped_out": false },
                    },
                    { "id": 4, "kind": "waveform", "width": "wide", "popout": "wide" },
                ]},
            },
        }));

        assert!(settings.decorations);
        assert_eq!(settings.visual_frame_rate, VisualFrameRate::Fps60);
        assert_eq!(settings.capture_mode, CaptureMode::default());
        assert_eq!(settings.main_window.width, 640);
        assert_eq!(settings.main_window.height, MAIN_WINDOW_DEFAULT_HEIGHT);
        assert!(!settings.bar.enabled);
        assert_eq!(settings.bar.alignment, BarAlignment::Top);
        assert_eq!(settings.bar.height.get(), BAR_DEFAULT_HEIGHT);
        assert_eq!(settings.bar.monitor.as_deref(), Some("HDMI-A-1"));
        let empty_monitor = UiSettings::from_json_lossy(br#"{"bar":{"monitor":""}}"#).unwrap();
        assert!(empty_monitor.bar.monitor.is_none());

        let row = settings.visuals.row(RowMode::Window);
        assert_eq!(
            row.instances.iter().map(|i| i.kind).collect::<Vec<_>>(),
            vec![
                VisualKind::Spectrum,
                VisualKind::Oscilloscope,
                VisualKind::Waveform
            ]
        );
        let instance = |kind| row.first_of(kind).unwrap();
        let basis = |kind| instance(kind).width.map(|basis| basis.get());
        assert_eq!(basis(VisualKind::Spectrum), Some(320.0));
        assert_eq!(basis(VisualKind::Oscilloscope), None);
        assert_eq!(basis(VisualKind::Waveform), None);
        let popout = |kind| instance(kind).popout;
        assert_eq!(popout(VisualKind::Spectrum).width, 640);
        assert_eq!(popout(VisualKind::Spectrum).height, 0);
        assert!(popout(VisualKind::Spectrum).popped_out);
        assert_eq!(popout(VisualKind::Oscilloscope).width, 300);
        assert!(!popout(VisualKind::Oscilloscope).popped_out);
        assert!(!popout(VisualKind::Waveform).popped_out);

        let saved = serde_json::to_value(&settings.visuals).unwrap();
        assert_eq!(saved["window"]["instances"].as_array().unwrap().len(), 3);
        assert!(instance(VisualKind::Spectrum).enabled);
        let VisualConfig::Spectrum(spectrum) = instance(VisualKind::Spectrum).config else {
            panic!("expected spectrum settings");
        };
        assert_eq!(
            (
                spectrum.fft_size.get(),
                spectrum.floor_db,
                spectrum.show_grid
            ),
            (2048, SpectrumSettings::default().floor_db, false)
        );
        assert_eq!(spectrum.hop_size, SpectrumSettings::default().hop_size);
        assert_eq!(spectrum.bar_gap, SpectrumSettings::default().bar_gap);
        assert_matches!(spectrum.averaging, AveragingMode::None);
    }

    #[test]
    fn old_visual_keys_are_read_through_the_window_row() {
        let settings = load(serde_json::json!({
            "visuals": {
                "modules": {
                    "spectrum": {
                        "enabled": true,
                        "config": {"fft_size": 2048, "hop_size": 0, "floor_db": "quiet", "show_grid": false},
                    },
                    "made_up": { "enabled": true },
                },
                "order": ["spectrum", "made_up", 4],
                "width_basis": {
                    "spectrum": 320.0,
                    "waveform": "wide",
                    "loudness": -1.0,
                    "made_up": 1.0,
                },
                "popouts": {
                    "spectrum": { "width": 640, "height": "tall" },
                    "oscilloscope": { "width": 300, "height": 200, "popped_out": false },
                    "waveform": "wide",
                    "made_up": { "width": 300, "height": 200 }
                },
            },
        }));
        let visuals = &settings.visuals;
        let row = visuals.row(RowMode::Window);
        // Only the listed module is shown; the order lists spectrum, the rest follow by default.
        assert_eq!(row.instances[0].kind, VisualKind::Spectrum);
        assert_eq!(row.instances.len(), VisualKind::ALL.len());
        assert_eq!(
            visuals.row(RowMode::Bar).instances.len(),
            VisualKind::ALL.len()
        );
        let shown: Vec<_> = row.shown().map(|i| i.kind).collect();
        assert_eq!(shown, [VisualKind::Spectrum]);
        let instance = |kind| row.first_of(kind).unwrap();
        let basis = |kind| instance(kind).width.map(|basis| basis.get());
        assert_eq!(basis(VisualKind::Spectrum), Some(320.0));
        assert_eq!(basis(VisualKind::Waveform), None);
        assert_eq!(basis(VisualKind::Loudness), None);
        let popout = |kind| instance(kind).popout;
        assert_eq!(popout(VisualKind::Spectrum).width, 640);
        assert_eq!(popout(VisualKind::Spectrum).height, 0);
        assert!(popout(VisualKind::Spectrum).popped_out);
        assert_eq!(popout(VisualKind::Oscilloscope).width, 300);
        assert!(!popout(VisualKind::Oscilloscope).popped_out);
        assert!(!popout(VisualKind::Waveform).popped_out);
        assert!(instance(VisualKind::Spectrum).enabled);
        let VisualConfig::Spectrum(spectrum) = instance(VisualKind::Spectrum).config else {
            panic!("expected spectrum settings");
        };
        assert_eq!(
            (
                spectrum.fft_size.get(),
                spectrum.floor_db,
                spectrum.show_grid
            ),
            (2048, SpectrumSettings::default().floor_db, false)
        );
        assert_eq!(spectrum.hop_size, SpectrumSettings::default().hop_size);
    }
}
