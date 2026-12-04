// SPDX-License-Identifier: GPL-3.0-or-later

//! The layouts the program ships: JSON files embedded at build time, read once.

use super::{Layout, NamedFields};
use serde_json::{Map, Value};
use std::sync::LazyLock;
use tracing::warn;

/// The embedded files by name. Within a category, built-ins list in this order.
pub(super) const FILES: &[(&str, &str)] = &[
    ("default.json", include_str!("builtin/default.json")),
    (
        "default-mirrored.json",
        include_str!("builtin/default-mirrored.json"),
    ),
    (
        "stereo-width.json",
        include_str!("builtin/stereo-width.json"),
    ),
    (
        "phase-and-mono.json",
        include_str!("builtin/phase-and-mono.json"),
    ),
    ("loudness.json", include_str!("builtin/loudness.json")),
    (
        "master-check.json",
        include_str!("builtin/master-check.json"),
    ),
    (
        "resonance-hunt.json",
        include_str!("builtin/resonance-hunt.json"),
    ),
    ("noise-hunt.json", include_str!("builtin/noise-hunt.json")),
    (
        "notes-and-pitch.json",
        include_str!("builtin/notes-and-pitch.json"),
    ),
    (
        "transients-and-punch.json",
        include_str!("builtin/transients-and-punch.json"),
    ),
    (
        "spectrogram-solo.json",
        include_str!("builtin/spectrogram-solo.json"),
    ),
    (
        "spectrum-solo.json",
        include_str!("builtin/spectrum-solo.json"),
    ),
    (
        "waveform-solo.json",
        include_str!("builtin/waveform-solo.json"),
    ),
    (
        "listening-bars.json",
        include_str!("builtin/listening-bars.json"),
    ),
    (
        "listening-flow.json",
        include_str!("builtin/listening-flow.json"),
    ),
];

/// The built-ins that read, in `FILES` order. A file that does not is skipped.
pub(super) fn all() -> &'static [Layout] {
    static ALL: LazyLock<Vec<Layout>> = LazyLock::new(|| {
        let read = |&(file, raw): &(&str, &str)| {
            Layout::built_in_from_json(raw, file)
                .inspect_err(|reason| warn!("[layouts] built-in {file}: {reason}"))
                .ok()
        };
        FILES.iter().filter_map(read).collect()
    });
    &ALL
}

impl Layout {
    /// The built-in in `raw`. Each instance's `config` object is kept apart as the fields
    /// the built-in names; the rest reads as in an own file. A category is required, and
    /// every instance must read. A placement is dropped: built-ins never move the bar.
    pub(super) fn built_in_from_json(raw: &str, scope: &str) -> Result<Self, String> {
        let mut value: Value = serde_json::from_str(raw).map_err(|err| err.to_string())?;
        let category = value
            .as_object_mut()
            .and_then(|map| map.remove("category"))
            .ok_or("no category")?;
        let category =
            serde_json::from_value(category).map_err(|err| format!("category: {err}"))?;

        let configs = |value: &Value| -> Vec<Map<String, Value>> {
            let instances = value.pointer("/row/instances").and_then(Value::as_array);
            let config = |instance: &Value| match instance.get("config") {
                Some(Value::Object(config)) => config.clone(),
                _ => Map::new(),
            };
            instances.map_or_else(Vec::new, |list| list.iter().map(config).collect())
        };
        let named = configs(&value);

        let mut layout = Self::from_value_lossy(value, scope)?;
        if layout.row.instances.len() < named.len() {
            return Err("an instance does not read".to_owned());
        }
        if layout.placement.take().is_some() {
            warn!("[layouts] built-in {scope}: dropping its placement");
        }
        layout.category = Some(category);
        layout.named = Some(NamedFields(named));
        Ok(layout)
    }
}
