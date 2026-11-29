// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

pub mod routing {
    use serde::{Deserialize, Serialize};
    use std::{collections::BTreeSet, sync::Arc};

    /// Shared stream key for persisted capture policy.
    #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
    #[serde(transparent)]
    pub struct StreamIdentity(pub(crate) Arc<str>);

    crate::macros::choice_enum!(#[derive(Default)] pub enum CaptureMode { #[default] Applications => "Applications", Device => "Devices" });

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct CaptureConfig {
        pub mode: CaptureMode,
        pub device: Option<Arc<str>>,
        pub disabled_streams: BTreeSet<StreamIdentity>,
    }
}

pub mod visuals {
    use serde::{Deserialize, Serialize};

    /// Identifies one visual instance for as long as the settings keep it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
    #[serde(transparent)]
    pub struct InstanceId(pub u32);

    /// The two places a row of visuals is shown: the bar and the window.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum RowMode {
        Bar,
        Window,
    }

    crate::macros::choice_enum!(
        #[derive(PartialOrd, Ord)]
        pub enum VisualKind {
            Loudness => "Loudness",
            Oscilloscope => "Oscilloscope",
            Waveform => "Waveform",
            Spectrogram => "Spectrogram",
            Spectrum => "Spectrum analyzer",
            Stereometer => "Stereometer",
        }
    );

    /// The order the visuals are shown in until the user rearranges them.
    pub const DEFAULT_ORDER: [VisualKind; 6] = [
        VisualKind::Spectrogram,
        VisualKind::Spectrum,
        VisualKind::Waveform,
        VisualKind::Oscilloscope,
        VisualKind::Stereometer,
        VisualKind::Loudness,
    ];
}
