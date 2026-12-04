// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

use super::{loudness, oscilloscope, spectrogram, spectrum, stereometer, waveform};
use crate::domain::visuals::{InstanceId, VisualKind};
use crate::{
    dsp::{AudioBlock, AudioFormat},
    persistence::settings::{PaletteSettings, ThemeFile, VisualConfig, VisualRow, WidthBasis},
    util::set_if_changed,
};
use iced::Element;
use std::{cell::RefCell, rc::Rc};

type Shared<T> = Rc<RefCell<T>>;

macro_rules! visuals {
    (@apply $state:ident, $settings:ident) => {
        $state.borrow_mut().update_view_settings($settings);
    };
    (@apply $state:ident, $settings:ident, $body:block) => { $body };
    ($($variant:ident($default_width_basis:expr, $min_w:expr) =>
       $module:ident :: $processor:ident, $state:ident;
       $(discard($discard:ident);)?
       $(ignores_audio($ignores:ident);)?
       $(buffered_signal($buffered_signal:ident);)?
       $(pre_ingest($pip:ident, $pis:ident) $pre_ingest_body:block;)?
       $(config($cfg:ident) $($configure:block)?;)?
       apply($ap:ident, $as:ident, $aset:ident) $($apply_body:block)?;
    )*) => {
        #[derive(Clone)]
        pub(crate) enum VisualContent {
            $($variant(Shared<$module::state::$state>)),*
        }

        impl VisualContent {
            pub(crate) fn kind(&self) -> VisualKind {
                match self {
                    $(Self::$variant(_) => VisualKind::$variant),*
                }
            }

            pub(crate) fn render<M: 'static>(&self) -> Element<'_, M> {
                match self {
                    $(Self::$variant(s) => $module::state::widget(s)),*
                }
            }
        }

        pub(crate) fn default_width_basis(kind: VisualKind) -> WidthBasis {
            match kind {
                $(VisualKind::$variant => WidthBasis::must($default_width_basis),)*
            }
        }

        /// The narrowest a visual of `kind` is drawn.
        pub(crate) fn min_width(kind: VisualKind) -> f32 {
            match kind {
                $(VisualKind::$variant => $min_w,)*
            }
        }

        fn entry(kind: VisualKind, id: InstanceId) -> Entry {
            match kind {
                $(VisualKind::$variant => {
                    let state = Rc::new(RefCell::new($module::state::$state::default()));
                    Entry {
                        slot: VisualSlot {
                            id,
                            enabled: false,
                            width_basis: default_width_basis(VisualKind::$variant),
                            min_width: min_width(VisualKind::$variant),
                            content: VisualContent::$variant(Rc::clone(&state)),
                        },
                        module: Box::new(Visual {
                            processor: $module::processor::$processor::new(Default::default()),
                            state,
                            pending_audio: false,
                        }),
                        fresh: true,
                        applied: None,
                    }
                })*
            }
        }

        $(impl VisualModule for Visual<$module::processor::$processor, Shared<$module::state::$state>> {
            fn ingest(&mut self, block: &AudioBlock<'_>, signal: bool) {
                $({
                    let ($pip, $pis) = (&mut self.processor, &self.state);
                    $pre_ingest_body
                })?
                self.pending_audio |= signal;
                if let Some(snap) = self.processor.process_block(block).into() {
                    self.state.borrow_mut().apply_snapshot(snap);
                    if !signal $(&& !self.processor.$buffered_signal())? {
                        self.pending_audio = false;
                    }
                }
            }

            fn reset_audio(&mut self) {
                self.processor.reset_audio();
                self.state.borrow_mut().reset_audio();
                self.pending_audio = true;
            }

            fn discard_audio(&mut self) {
                self.reset_audio();
                $(self.state.borrow_mut().$discard();)?
            }

            fn is_quiescent(&self) -> bool {
                let state = self.state.borrow();
                (!self.pending_audio $(|| state.$ignores())?) && state.is_quiescent()
            }

            fn apply(&mut self, config: &VisualConfig) {
                let VisualConfig::$variant($aset) = config else {
                    unreachable!("config routed to the wrong visual");
                };
                let ($ap, $as) = (&mut self.processor, &self.state);
                $({
                    let mut $cfg = $ap.config();
                    $aset.apply_to(&mut $cfg);
                    $($configure)?
                    $ap.update_config($cfg);
                })?
                visuals!(@apply $as, $aset $(, $apply_body)?);
                self.pending_audio = true;
            }

            fn apply_palette(&mut self, palette: Option<&PaletteSettings>) {
                self.state.borrow_mut().set_palette(palette);
            }
        })*
    };
}

visuals! {
    Spectrogram(320.0, 300.0) =>
        spectrogram::SpectrogramProcessor, SpectrogramState;
        buffered_signal(has_buffered_signal);
        pre_ingest(p, s) {
            let (mut cfg, width) = (p.config(), s.borrow().view_width as usize);
            if width > 0 && set_if_changed(&mut cfg.history_length, width) {
                p.update_config(cfg);
            }
        };
        config(cfg);
        apply(p, s, set);

    Spectrum(400.0, 100.0) =>
        spectrum::SpectrumProcessor, SpectrumState;
        ignores_audio(ignores_audio);
        buffered_signal(has_buffered_signal);
        config(cfg);
        apply(p, s, set) {
            s.borrow_mut().update_view_settings(set, p.snapshot());
        };

    Waveform(220.0, 220.0) =>
        waveform::WaveformProcessor, WaveformState;
        pre_ingest(p, s) {
            let mut cfg = p.config();
            if set_if_changed(&mut cfg.max_columns, s.borrow().view_columns) {
                p.update_config(cfg);
            }
        };
        config(cfg) {
            cfg.bands = set.bands();
        };
        apply(p, s, set);

    Oscilloscope(150.0, 100.0) =>
        oscilloscope::OscilloscopeProcessor, OscilloscopeState;
        ignores_audio(ignores_audio);
        config(cfg);
        apply(p, s, set);

    Stereometer(150.0, 100.0) =>
        stereometer::StereometerProcessor, StereometerState;
        config(cfg) {
            cfg.bands = set.bands();
        };
        apply(p, s, set);

    Loudness(140.0, 140.0) =>
        loudness::LoudnessProcessor, LoudnessState;
        discard(reset_measurement);
        pre_ingest(p, s) {
            if std::mem::take(&mut s.borrow_mut().reset_requested) {
                p.reset_measurement();
            }
        };
        apply(_p, s, set);
}

struct Visual<P, S> {
    processor: P,
    state: S,
    pending_audio: bool,
}

trait VisualModule {
    fn ingest(&mut self, block: &AudioBlock<'_>, signal: bool);
    // A timeline reset; measurements meant to outlive one survive it.
    fn reset_audio(&mut self);
    fn discard_audio(&mut self);
    fn is_quiescent(&self) -> bool;
    fn apply(&mut self, config: &VisualConfig);
    fn apply_palette(&mut self, palette: Option<&PaletteSettings>);
}

struct Entry {
    slot: VisualSlot,
    module: Box<dyn VisualModule>,
    // Built since the last palette pass, so it still wears the default palette.
    fresh: bool,
    // The config last applied to the module; None while it still runs its defaults.
    applied: Option<VisualConfig>,
}
impl Entry {
    // Disabled visuals hold no audio, nor the GPU history tied to it.
    fn set_enabled(&mut self, enabled: bool) {
        if set_if_changed(&mut self.slot.enabled, enabled) {
            self.module.discard_audio();
        }
    }
}

#[derive(Clone)]
pub struct VisualSlot {
    pub id: InstanceId,
    pub enabled: bool,
    pub width_basis: WidthBasis,
    pub min_width: f32,
    pub content: VisualContent,
}

impl VisualSlot {
    pub fn kind(&self) -> VisualKind {
        self.content.kind()
    }
}

crate::macros::default_struct! {
    pub(crate) struct VisualManager {
        entries: Vec<Entry> = Vec::new(),
        format_generation: Option<u64> = None,
    }
}
impl VisualManager {
    #[cfg(test)]
    fn position(&self, id: InstanceId) -> usize {
        self.entries
            .iter()
            .position(|entry| entry.slot.id == id)
            .expect("instance missing from manager")
    }
    pub fn slots(&self) -> impl Iterator<Item = &VisualSlot> {
        self.entries.iter().map(|entry| &entry.slot)
    }
    #[cfg(test)]
    pub fn order(&self) -> Vec<InstanceId> {
        self.entries.iter().map(|entry| entry.slot.id).collect()
    }
    // Outside tests, settings drive visuals through `apply_row`.
    #[cfg(test)]
    pub fn apply_config(&mut self, id: InstanceId, config: VisualConfig) {
        let index = self.position(id);
        let entry = &mut self.entries[index];
        entry.module.apply(&config);
        entry.applied = Some(config);
    }
    #[cfg(test)]
    pub fn set_enabled(&mut self, id: InstanceId, enabled: bool) {
        let index = self.position(id);
        self.entries[index].set_enabled(enabled);
    }
    /// Shows `palette` on every instance of `kind`.
    pub fn apply_palette(&mut self, kind: VisualKind, palette: Option<&PaletteSettings>) {
        for entry in &mut self.entries {
            if entry.slot.kind() == kind {
                entry.module.apply_palette(palette);
            }
        }
    }
    pub fn has_enabled(&self) -> bool {
        self.entries.iter().any(|entry| entry.slot.enabled)
    }
    pub fn is_quiescent(&self) -> bool {
        self.entries
            .iter()
            .all(|entry| !entry.slot.enabled || entry.module.is_quiescent())
    }
    pub fn reset_audio(&mut self) {
        self.format_generation = None;
        for entry in &mut self.entries {
            entry.module.reset_audio();
        }
    }
    /// Entries follow `row`: absent ids are dropped. A new id takes over a spare entry of the
    /// same kind and config (the other row after a mode switch), keeping its history; only
    /// when none fits is one built. Configs equal in `previous` are kept, since applying one
    /// restarts its processing.
    pub fn apply_row(&mut self, row: &VisualRow, previous: Option<&VisualRow>) {
        let mut old = std::mem::take(&mut self.entries);
        for instance in &row.instances {
            let same_id = old.iter().position(|entry| {
                entry.slot.id == instance.id && entry.slot.kind() == instance.kind
            });
            let (mut current, unchanged) = if let Some(index) = same_id {
                let unchanged = previous
                    .and_then(|previous| previous.instance(instance.id))
                    .is_some_and(|before| before.config == instance.config);
                (old.remove(index), unchanged)
            } else if let Some(index) = old.iter().position(|entry| {
                entry.slot.kind() == instance.kind
                    && entry.applied.as_ref() == Some(&instance.config)
                    && !row.instances.iter().any(|other| other.id == entry.slot.id)
            }) {
                let mut taken = old.remove(index);
                taken.slot.id = instance.id;
                (taken, true)
            } else {
                (entry(instance.kind, instance.id), false)
            };
            if !unchanged {
                current.module.apply(&instance.config);
                current.applied = Some(instance.config);
            }
            current.set_enabled(instance.enabled);
            current.slot.width_basis = instance
                .width
                .unwrap_or_else(|| default_width_basis(instance.kind));
            self.entries.push(current);
        }
    }
    /// Palettes equal in `previous` are kept, so a drag previewed elsewhere stays shown.
    pub fn apply_palettes(&mut self, theme: &ThemeFile, previous: Option<&ThemeFile>) {
        for entry in &mut self.entries {
            let kind = entry.slot.kind();
            let palette = theme.palettes.get(&kind);
            let changed = previous.is_none_or(|previous| previous.palettes.get(&kind) != palette);
            if std::mem::take(&mut entry.fresh) || changed {
                entry.module.apply_palette(palette);
            }
        }
    }
    pub fn ingest_samples(&mut self, samples: &[f32], format: AudioFormat) {
        if self
            .format_generation
            .is_some_and(|generation| generation != format.generation)
        {
            self.reset_audio();
        }
        self.format_generation = Some(format.generation);
        let signal = samples.iter().any(|&sample| sample != 0.0);
        let block = AudioBlock::new(samples, format);
        for entry in &mut self.entries {
            if entry.slot.enabled {
                entry.module.ingest(&block, signal);
            }
        }
    }
}

pub(crate) type VisualManagerHandle = Shared<VisualManager>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::settings::{self as settings_cfg, VisualInstance, VisualRow};
    use crate::visuals::options::StereometerMode;
    use crate::visuals::options::WaveformHistoryMode;

    fn row(kinds: &[(u32, VisualKind)]) -> VisualRow {
        VisualRow {
            instances: kinds
                .iter()
                .map(|&(id, kind)| VisualInstance::new(InstanceId(id), kind))
                .collect(),
        }
    }

    fn default_row() -> VisualRow {
        let mut next = 0;
        VisualRow::default_row(&mut || {
            next += 1;
            InstanceId(next)
        })
    }

    fn quiescent(manager: &VisualManager, id: InstanceId) -> bool {
        let index = manager.position(id);
        manager.entries[index].module.is_quiescent()
    }

    fn stereometer_mode(manager: &VisualManager, id: InstanceId) -> Option<StereometerMode> {
        let slot = manager.slots().find(|slot| slot.id == id)?;
        let VisualContent::Stereometer(state) = &slot.content else {
            return None;
        };
        let params = state
            .borrow()
            .visual_params(iced::Rectangle::with_size(iced::Size::new(100.0, 100.0)));
        params.map(|params| params.mode)
    }

    #[test]
    fn two_stereometers_process_and_restart_independently() {
        use settings_cfg::StereometerSettings;
        let (a, b) = (InstanceId(1), InstanceId(2));
        let mut row = row(&[(1, VisualKind::Stereometer), (2, VisualKind::Stereometer)]);
        row.instances[0].config = VisualConfig::Stereometer(StereometerSettings {
            mode: StereometerMode::Lissajous,
            ..Default::default()
        });
        row.instances[1].config = VisualConfig::Stereometer(StereometerSettings {
            mode: StereometerMode::DotCloud,
            ..Default::default()
        });
        let mut manager = VisualManager::default();
        manager.apply_row(&row, None);
        assert_eq!(manager.order(), [a, b]);
        let format = AudioFormat::fallback(2, crate::dsp::SampleRate::DEFAULT);
        let tone: Vec<f32> = crate::util::audio::sine_wave(440.0, 48_000.0, 4_096, 0.5)
            .into_iter()
            .flat_map(|sample| [sample, sample * 0.5])
            .collect();
        for chunk in tone
            .chunks(1_024)
            .chain(std::iter::repeat_n(&[0.0; 1_024][..], 400))
        {
            manager.ingest_samples(chunk, format);
        }
        assert_eq!(
            stereometer_mode(&manager, a),
            Some(StereometerMode::Lissajous)
        );
        assert_eq!(
            stereometer_mode(&manager, b),
            Some(StereometerMode::DotCloud)
        );
        assert!(quiescent(&manager, a) && quiescent(&manager, b));

        let previous = row.clone();
        row.instances[1].config = VisualConfig::Stereometer(StereometerSettings {
            mode: StereometerMode::DotCloud,
            flip: false,
            ..Default::default()
        });
        manager.apply_row(&row, Some(&previous));
        assert!(
            quiescent(&manager, a),
            "unchanged instance is not restarted"
        );
        assert!(!quiescent(&manager, b), "changed instance is restarted");
        assert!(stereometer_mode(&manager, a).is_some(), "history kept");
    }

    #[test]
    fn switching_rows_keeps_entries_with_the_same_kind_and_config() {
        use settings_cfg::StereometerSettings;
        let lissajous = VisualConfig::Stereometer(StereometerSettings {
            mode: StereometerMode::Lissajous,
            ..Default::default()
        });
        let dots = VisualConfig::Stereometer(StereometerSettings {
            mode: StereometerMode::DotCloud,
            ..Default::default()
        });
        let mut window = row(&[(1, VisualKind::Stereometer), (2, VisualKind::Stereometer)]);
        window.instances[0].config = lissajous;
        window.instances[1].config = dots;
        // The bar holds the same visuals under other ids, in the other order.
        let mut bar = row(&[(11, VisualKind::Stereometer), (12, VisualKind::Stereometer)]);
        bar.instances[0].config = dots;
        bar.instances[1].config = lissajous;
        let mut manager = VisualManager::default();
        manager.apply_row(&window, None);
        let format = AudioFormat::fallback(2, crate::dsp::SampleRate::DEFAULT);
        let tone: Vec<f32> = crate::util::audio::sine_wave(440.0, 48_000.0, 4_096, 0.5)
            .into_iter()
            .flat_map(|sample| [sample, sample * 0.5])
            .collect();
        for chunk in tone
            .chunks(1_024)
            .chain(std::iter::repeat_n(&[0.0; 1_024][..], 400))
        {
            manager.ingest_samples(chunk, format);
        }
        assert!(quiescent(&manager, InstanceId(1)) && quiescent(&manager, InstanceId(2)));

        manager.apply_row(&bar, None);
        let (a, b) = (InstanceId(11), InstanceId(12));
        assert_eq!(manager.order(), [a, b]);
        assert!(
            quiescent(&manager, a) && quiescent(&manager, b),
            "not restarted"
        );
        assert_eq!(
            stereometer_mode(&manager, a),
            Some(StereometerMode::DotCloud)
        );
        assert_eq!(
            stereometer_mode(&manager, b),
            Some(StereometerMode::Lissajous)
        );
    }

    #[test]
    fn new_instances_get_the_theme_palette_even_when_the_theme_is_unchanged() {
        use crate::visuals::palettes::Palette;
        let kind = VisualKind::Stereometer;
        let colors =
            vec![iced::Color::from_rgb(1.0, 0.0, 1.0); Palette::for_kind(kind).defaults.len()];
        let mut theme = ThemeFile::default();
        theme.palettes.insert(
            kind,
            PaletteSettings::from_state(&Palette::for_kind(kind), &colors, &[], &[]).unwrap(),
        );
        let params = |manager: &VisualManager, id| {
            let slot = manager.slots().find(|slot| slot.id == id).unwrap();
            let VisualContent::Stereometer(state) = &slot.content else {
                unreachable!()
            };
            let bounds = iced::Rectangle::with_size(iced::Size::new(100.0, 100.0));
            state.borrow().visual_params(bounds).unwrap().palette
        };
        let first = row(&[(1, kind)]);
        let mut manager = VisualManager::default();
        manager.apply_row(&first, None);
        manager.apply_palettes(&theme, None);
        let second = row(&[(1, kind), (2, kind)]);
        manager.apply_row(&second, Some(&first));
        manager.apply_palettes(&theme, Some(&theme));
        let format = AudioFormat::fallback(2, crate::dsp::SampleRate::DEFAULT);
        manager.ingest_samples(&[0.5; 2_048], format);
        let themed = params(&manager, InstanceId(1));
        assert_eq!(params(&manager, InstanceId(2)), themed);
        let mut plain = VisualManager::default();
        plain.apply_row(&first, None);
        plain.ingest_samples(&[0.5; 2_048], format);
        assert_ne!(params(&plain, InstanceId(1)), themed);
    }

    #[test]
    fn instances_leaving_the_row_are_dropped_and_new_ones_built() {
        let mut manager = VisualManager::default();
        let first = row(&[(1, VisualKind::Loudness), (2, VisualKind::Spectrum)]);
        manager.apply_row(&first, None);
        let second = row(&[(2, VisualKind::Spectrum), (3, VisualKind::Loudness)]);
        manager.apply_row(&second, Some(&first));
        assert_eq!(manager.order(), [InstanceId(2), InstanceId(3)]);
        let kinds: Vec<_> = manager.slots().map(VisualSlot::kind).collect();
        assert_eq!(kinds, [VisualKind::Spectrum, VisualKind::Loudness]);
    }

    #[test]
    fn entries_follow_the_row_order() {
        let mut manager = VisualManager::default();
        let first = row(&[
            (1, VisualKind::Loudness),
            (2, VisualKind::Spectrum),
            (3, VisualKind::Waveform),
        ]);
        manager.apply_row(&first, None);
        let mut second = first.clone();
        second.instances.reverse();
        second.instances[1].enabled = false;
        second.instances[0].width = Some(WidthBasis::must(123.0));
        manager.apply_row(&second, Some(&first));
        assert_eq!(
            manager.order(),
            [InstanceId(3), InstanceId(2), InstanceId(1)]
        );
        let slots: Vec<_> = manager.slots().collect();
        assert_eq!(slots[0].width_basis, WidthBasis::must(123.0));
        assert!(slots[0].enabled && !slots[1].enabled && slots[2].enabled);
    }

    #[test]
    fn typed_updates_follow_the_variant_after_reordering_and_keep_enablement() {
        use settings_cfg::*;
        let mut manager = VisualManager::default();
        let mut row = default_row();
        row.instances.reverse();
        for instance in &mut row.instances {
            instance.enabled = instance.kind == VisualKind::Spectrum;
        }
        manager.apply_row(&row, None);
        let order = manager.order();
        let id = |kind| {
            manager
                .slots()
                .find(|slot| slot.kind() == kind)
                .map(|slot| slot.id)
                .unwrap()
        };
        let configs = [
            VisualConfig::Loudness(LoudnessSettings {
                left_mode: crate::visuals::options::MeterMode::RmsFast,
                ..Default::default()
            }),
            VisualConfig::Oscilloscope(OscilloscopeSettings {
                stacked: true,
                persistence_time_constant: crate::util::audio::Seconds::must(0.25),
                ..Default::default()
            }),
            VisualConfig::Waveform(WaveformSettings {
                scroll_speed: waveform::processor::ScrollSpeed::must(72.0),
                history_mode: WaveformHistoryMode::RmsFast,
                ..Default::default()
            }),
            VisualConfig::Spectrogram(SpectrogramSettings {
                fft_size: crate::util::audio::FftSize::must(2048),
                source: crate::util::audio::Channel::Right,
                rotation: -1,
                ..Default::default()
            }),
            VisualConfig::Spectrum(SpectrumSettings {
                fft_size: crate::util::audio::FftSize::must(4096),
                show_grid: false,
                ..Default::default()
            }),
            VisualConfig::Stereometer(StereometerSettings {
                target_sample_count: 800,
                flip: false,
                ..Default::default()
            }),
        ];
        let ids: Vec<_> = configs.iter().map(|config| id(config.kind())).collect();
        for (id, config) in ids.into_iter().zip(configs) {
            manager.apply_config(id, config);
        }
        assert_eq!(manager.order(), order);
        assert!(
            manager
                .entries
                .iter()
                .all(|entry| entry.slot.enabled == (entry.slot.kind() == VisualKind::Spectrum))
        );
    }

    #[test]
    fn visuals_go_quiet_after_signal_and_wake_on_buffered_signal() {
        let format = AudioFormat::fallback(2, crate::dsp::SampleRate::DEFAULT);
        let tone = crate::util::audio::sine_wave(440.0, 48_000.0, 96_000, 0.5);
        for &kind in VisualKind::ALL {
            let mut manager = VisualManager::default();
            manager.apply_row(&default_row(), None);
            let ids: Vec<_> = manager.slots().map(|slot| (slot.id, slot.kind())).collect();
            for (id, other) in ids {
                manager.set_enabled(id, other == kind);
            }
            for slot in manager.slots() {
                if let VisualContent::Spectrogram(state) = &slot.content {
                    state.borrow_mut().view_width = 400;
                }
            }
            for chunk in tone
                .chunks(512)
                .chain(std::iter::repeat_n(&[0.0; 512][..], 2_000))
            {
                manager.ingest_samples(chunk, format);
            }
            assert!(manager.is_quiescent(), "{kind:?}");
            manager.ingest_samples(&[0.25; 2], format);
            assert!(!manager.is_quiescent(), "{kind:?}");
        }
    }
}
