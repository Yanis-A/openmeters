// SPDX-License-Identifier: GPL-3.0-or-later

//! The command line, and what a launch with `--layout` does before the app starts.

use crate::persistence::layouts::{
    Applied, ApplyTarget, LayoutStore, apply_layout, monitor_absent_note,
};
use crate::persistence::settings::SettingsHandle;
use std::ffi::OsString;
use std::process::ExitCode;

/// What the command line asks of this launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRequest {
    pub layout: Option<String>,
}

/// The exit codes a launch with `--layout` ends with, documented for callers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum LaunchCode {
    Applied = 0,
    BadUsage = 1,
    UnknownLayout = 2,
    NoAnswer = 3,
    MonitorAbsent = 4,
    /// The app failed to start: the audio backend or the UI.
    StartFailed = 5,
}

impl From<LaunchCode> for ExitCode {
    fn from(code: LaunchCode) -> Self {
        ExitCode::from(code as u8)
    }
}

const LAYOUT_FLAG: &str = "--layout";

/// Reads `--layout NAME` and `--layout=NAME` from `args`, the program's name first. Any
/// other argument is ignored; when `--layout` comes more than once, the last one counts.
/// `--layout` without a name, or with an empty one, is an error.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<LaunchRequest, String> {
    let prefix = format!("{LAYOUT_FLAG}=");
    let mut args = args.into_iter().skip(1);
    let mut layout = None;
    while let Some(arg) = args.next() {
        let name = if arg == LAYOUT_FLAG {
            layout_name(args.next().unwrap_or_default())?
        } else if let Some(value) = arg.to_str().and_then(|arg| arg.strip_prefix(&prefix)) {
            layout_name(OsString::from(value))?
        } else {
            continue;
        };
        layout = Some(name);
    }
    Ok(LaunchRequest { layout })
}

/// The layout name `value` gives `--layout`, or why it gives none.
fn layout_name(value: OsString) -> Result<String, String> {
    let name = (value.into_string())
        .map_err(|_| format!("{LAYOUT_FLAG}: the layout name is not valid Unicode"))?;
    if name.trim().is_empty() {
        return Err(format!("{LAYOUT_FLAG} needs a layout name"));
    }
    Ok(name)
}

/// What a launch prints on stderr when no layout is called `name`.
pub fn unknown_layout_message(name: &str) -> String {
    format!("unknown layout: \"{name}\"")
}

/// Applies the layout called `name` to the settings in one edit, before the app starts:
/// a layout made for one mode starts the app in that mode. Returns the note the app shows
/// at start, if any: a saved monitor not among `connected`, in which case the bar stays on
/// the settings' monitor and the app runs on (no code 4 on a first launch).
pub fn prepare_launch(
    settings: &SettingsHandle,
    store: &LayoutStore,
    name: &str,
    connected: &[String],
) -> Result<Option<String>, LaunchCode> {
    let entry = store.find(name).ok_or(LaunchCode::UnknownLayout)?;
    let mut applied = Applied::Done;
    settings.edit(|s| {
        (_, applied) = apply_layout(s, &entry.layout, ApplyTarget::Launch, connected);
    });
    // The app has shown nothing yet and opens from these settings: the edit is no change
    // for it to apply, which would rebuild the bar it just opened.
    let _ = settings.take_change();
    let absent = applied == Applied::MonitorAbsent;
    Ok(absent.then(|| monitor_absent_note(&settings.borrow().data)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::visuals::{InstanceId, RowMode, VisualKind};
    use crate::persistence::layouts::{BarPlacement, Fits, Layout, LayoutName};
    use crate::persistence::settings::{
        BarAlignment, BarHeight, VisualInstance, VisualRow, WidthBasis,
    };

    fn parse_strs(args: &[&str]) -> Result<LaunchRequest, String> {
        parse(args.iter().map(OsString::from))
    }

    fn layout_of(args: &[&str]) -> Option<String> {
        parse_strs(args).unwrap().layout
    }

    #[test]
    fn parse_reads_both_forms() {
        let name = Some("Reel EDM".to_owned());
        assert_eq!(layout_of(&["exe", "--layout", "Reel EDM"]), name);
        assert_eq!(layout_of(&["exe", "--layout=Reel EDM"]), name);
        assert_eq!(layout_of(&["exe"]), None);
        assert_eq!(layout_of(&[]), None);
    }

    #[test]
    fn a_missing_value_is_bad_usage() {
        assert!(parse_strs(&["exe", "--layout"]).is_err());
        // An empty name names no layout either.
        assert!(parse_strs(&["exe", "--layout="]).is_err());
        assert!(parse_strs(&["exe", "--layout", "  "]).is_err());
    }

    #[test]
    fn other_arguments_are_ignored() {
        assert_eq!(
            layout_of(&["exe", "--foo", "--layout", "A"]),
            Some("A".to_owned())
        );
        assert_eq!(layout_of(&["exe", "--foo", "bar"]), None);
        // The program's own name is never read as an argument.
        assert_eq!(layout_of(&["--layout"]), None);
    }

    #[test]
    fn the_last_layout_given_wins() {
        assert_eq!(
            layout_of(&["exe", "--layout", "A", "--layout=B"]),
            Some("B".to_owned())
        );
    }

    #[test]
    fn codes_are_the_documented_numbers() {
        let codes = [
            (LaunchCode::Applied, 0),
            (LaunchCode::BadUsage, 1),
            (LaunchCode::UnknownLayout, 2),
            (LaunchCode::NoAnswer, 3),
            (LaunchCode::MonitorAbsent, 4),
            (LaunchCode::StartFailed, 5),
        ];
        for (code, number) in codes {
            assert_eq!(code as u8, number);
            assert_eq!(ExitCode::from(code), ExitCode::from(number));
        }
    }

    fn bar_layout(name: &str, monitor: &str) -> Layout {
        let mut spectrum = VisualInstance::new(InstanceId(40), VisualKind::Spectrum);
        spectrum.width = WidthBasis::new(960.0);
        let mut loudness = VisualInstance::new(InstanceId(41), VisualKind::Loudness);
        loudness.width = WidthBasis::new(960.0);
        Layout {
            name: LayoutName::new(name).unwrap(),
            fits: Fits::Bar,
            placement: Some(BarPlacement {
                height: BarHeight::must(80),
                alignment: BarAlignment::Top,
                monitor: Some(monitor.to_owned()),
            }),
            category: None,
            named: None,
            row: VisualRow {
                instances: vec![spectrum, loudness],
            },
        }
    }

    /// The row without its instance ids, which installing a row hands out anew.
    fn without_ids(row: &VisualRow) -> Vec<VisualInstance> {
        let unnumbered = |instance: &VisualInstance| VisualInstance {
            id: InstanceId(0),
            ..instance.clone()
        };
        row.instances.iter().map(unnumbered).collect()
    }

    fn window_mode_settings(dir: &std::path::Path) -> SettingsHandle {
        let settings = serde_json::json!({"bar": {"enabled": false}});
        std::fs::write(dir.join("settings.json"), settings.to_string()).unwrap();
        SettingsHandle::load_from(dir)
    }

    #[test]
    fn a_first_launch_with_a_bar_layout_starts_in_the_bar() {
        let dir = tempfile::tempdir().unwrap();
        let settings = window_mode_settings(dir.path());
        let store = LayoutStore::new(dir.path());
        let layout = bar_layout("Reel EDM", "Desk");
        store.save(&layout).unwrap();
        assert_eq!(settings.borrow().data.row_mode(), RowMode::Window);

        let connected = ["Desk".to_owned()];
        let result = prepare_launch(&settings, &store, "reel edm", &connected);

        assert_eq!(result, Ok(None));
        assert_eq!(settings.writes(), 1, "one edit");
        let data = settings.borrow().data.clone();
        assert_eq!(data.row_mode(), RowMode::Bar);
        assert_eq!(
            without_ids(data.visuals.row(RowMode::Bar)),
            without_ids(&layout.row)
        );
        let bar = &data.bar;
        assert_eq!((bar.height.get(), bar.alignment), (80, BarAlignment::Top));
        assert_eq!(bar.monitor.as_deref(), Some("Desk"));
        // The app starts from these settings: nothing is left for it to switch.
        assert!(settings.take_change().is_none());
    }

    #[test]
    fn an_absent_monitor_is_told_at_start() {
        let dir = tempfile::tempdir().unwrap();
        let settings = window_mode_settings(dir.path());
        let store = LayoutStore::new(dir.path());
        store.save(&bar_layout("Away", "Desk")).unwrap();

        let result = prepare_launch(&settings, &store, "Away", &[]);

        assert_eq!(
            result,
            Ok(Some(
                "saved monitor not connected; using the default monitor".to_owned()
            ))
        );
        let data = settings.borrow().data.clone();
        assert_eq!(data.row_mode(), RowMode::Bar);
        assert_eq!(data.bar.monitor, None);
    }

    #[test]
    fn an_unknown_layout_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let settings = window_mode_settings(dir.path());
        let store = LayoutStore::new(dir.path());

        let result = prepare_launch(&settings, &store, "Nowhere", &[]);

        assert_eq!(result, Err(LaunchCode::UnknownLayout));
        assert_eq!(
            unknown_layout_message("Nowhere"),
            r#"unknown layout: "Nowhere""#
        );
        assert_eq!(settings.writes(), 0);
        assert_eq!(settings.borrow().data.row_mode(), RowMode::Window);
    }
}
