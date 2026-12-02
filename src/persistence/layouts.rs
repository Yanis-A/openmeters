// SPDX-License-Identifier: GPL-3.0-or-later

//! Layouts: a named row of visuals, saved as one JSON file each.

use super::PendingWrite;
use super::lossy;
use super::schema::{BarAlignment, BarHeight, BarSettings};
use super::visuals::VisualRow;
use crate::domain::visuals::InstanceId;
use serde::Serialize;
use serde_json::Value;
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::SystemTime,
};
use tracing::warn;

const LAYOUTS_DIR: &str = "layouts";
/// The built-in layout; its name is reserved in any case.
pub const DEFAULT_LAYOUT: &str = "Default";
/// Longest file stem made from a name, in characters; a longer name is cut.
const MAX_FILE_STEM: usize = 100;
/// Characters a Windows file name cannot hold, besides control characters.
const UNSAFE_CHARS: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
/// Names Windows keeps for devices, whatever the extension.
const DEVICE_NAMES: &[&str] = &["CON", "PRN", "AUX", "NUL"];

/// A layout's name as shown: trimmed, never empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct LayoutName(String);

impl LayoutName {
    pub fn new(name: &str) -> Option<Self> {
        let name = name.trim();
        (!name.is_empty()).then(|| Self(name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The form names are matched by: two names with the same key are one layout.
    pub fn key(&self) -> String {
        self.0.to_lowercase()
    }
}

impl std::fmt::Display for LayoutName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether `name` is a built-in layout's, which the user's layouts cannot take.
pub fn is_reserved(name: &LayoutName) -> bool {
    name.key() == DEFAULT_LAYOUT.to_lowercase()
}

crate::macros::choice_enum!(
    /// The modes a layout was made for.
    pub enum Fits { Bar => "Bar", Window => "Window", Both => "Both" }
);

lossy::settings_struct! {
    /// Where the bar sits, as a layout saved from the bar holds it.
    #[derive(Debug, Clone, PartialEq, Serialize)]
    pub struct BarPlacement {
        pub height: BarHeight = BarSettings::default().height,
        pub alignment: BarAlignment = BarAlignment::default(),
        #[serde(skip_serializing_if = "Option::is_none")]
        pub monitor: Option<String> = None,
    }
}

/// A named row of visuals, with the bar's placement when it was saved from the bar.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Layout {
    pub name: LayoutName,
    pub fits: Fits,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement: Option<BarPlacement>,
    /// In the shape `settings.json` keeps a row in.
    pub row: VisualRow,
}

impl Layout {
    /// The layout in a file's bytes, or why there is none. Fields that do not read
    /// keep their defaults, as in `settings.json`; a name and a row are required.
    fn from_json_lossy(raw: &[u8], scope: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_slice(raw).map_err(|err| err.to_string())?;
        if !value.is_object() {
            return Err("not a JSON object".to_owned());
        }
        let missing = Err("no name".to_owned());
        lossy::read(value, scope, missing, |map, out, scope| {
            let name = map
                .remove("name")
                .and_then(|value| lossy::value::<String>(value, &format!("{scope}.name")));
            let Some(name) = name.as_deref().and_then(LayoutName::new) else {
                map.clear();
                return;
            };
            let row = map
                .remove("row")
                .and_then(|value| VisualRow::from_value_lossy(value, &format!("{scope}.row")));
            let Some(row) = row.filter(|row| !row.instances.is_empty()) else {
                *out = Err("no visuals".to_owned());
                map.clear();
                return;
            };
            let mut fits = Fits::Both;
            if !map.contains_key("fits") {
                warn!("[layouts] {scope} has no fits, using both");
            }
            lossy::field(map, "fits", &mut fits, scope);
            let placement = map.remove("placement").and_then(|value| {
                let scope = format!("{scope}.placement");
                let read = BarPlacement::read_fields;
                let mut placement = lossy::read(value, &scope, BarPlacement::default(), read)?;
                placement.monitor.take_if(|name| name.is_empty());
                Some(placement)
            });
            *out = Ok(Self {
                name,
                fits,
                placement,
                row,
            });
        })
        .expect("checked to be an object")
    }

    /// The built-in Default layout: each visual type once, in the default order.
    fn default_layout() -> Self {
        let mut next = 0;
        let row = VisualRow::default_row(&mut || {
            next += 1;
            InstanceId(next)
        });
        Self {
            name: LayoutName(DEFAULT_LAYOUT.to_owned()),
            fits: Fits::Both,
            placement: None,
            row,
        }
    }
}

/// Where a layout comes from: the program, or one of the user's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutSource {
    BuiltIn,
    Own(PathBuf),
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutEntry {
    pub layout: Layout,
    pub source: LayoutSource,
}

impl LayoutEntry {
    fn built_in() -> Self {
        Self {
            layout: Layout::default_layout(),
            source: LayoutSource::BuiltIn,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    Created,
    /// One of the user's layouts had that name; the caller asked before saving.
    Replaced,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutError {
    /// The name is a built-in layout's.
    Reserved,
    NotFound,
    Io(String),
}

/// One of the user's layout files that reads.
struct OwnFile {
    layout: Layout,
    key: String,
    path: PathBuf,
    modified: SystemTime,
}

impl OwnFile {
    fn into_entry(self) -> LayoutEntry {
        LayoutEntry {
            layout: self.layout,
            source: LayoutSource::Own(self.path),
        }
    }
}

/// The user's layouts, read from their folder whenever they are asked for.
pub struct LayoutStore {
    dir: PathBuf,
}

impl LayoutStore {
    pub fn new(config_dir: &Path) -> Self {
        Self {
            dir: config_dir.join(LAYOUTS_DIR),
        }
    }

    /// Default first, then the user's layouts by name.
    pub fn list(&self) -> Vec<LayoutEntry> {
        let own = self.own().into_iter().map(OwnFile::into_entry);
        std::iter::once(LayoutEntry::built_in())
            .chain(own)
            .collect()
    }

    /// The layout called `name`, ignoring case and surrounding spaces.
    pub fn find(&self, name: &str) -> Option<LayoutEntry> {
        let name = LayoutName::new(name)?;
        if is_reserved(&name) {
            return Some(LayoutEntry::built_in());
        }
        let key = name.key();
        let mut own = self.own().into_iter();
        own.find(|file| file.key == key).map(OwnFile::into_entry)
    }

    /// Writes `layout` to its file: the one already holding its name, else a new one.
    pub fn save(&self, layout: &Layout) -> Result<SaveOutcome, LayoutError> {
        if is_reserved(&layout.name) {
            return Err(LayoutError::Reserved);
        }
        let key = layout.name.key();
        let existing = self.own().into_iter().find(|file| file.key == key);
        let (path, outcome) = match existing {
            Some(file) => (file.path, SaveOutcome::Replaced),
            None => (self.free_path(&layout.name)?, SaveOutcome::Created),
        };
        let json =
            serde_json::to_string_pretty(layout).map_err(|err| LayoutError::Io(err.to_string()))?;
        PendingWrite::new(&path, &json)
            .and_then(PendingWrite::commit)
            .map_err(|err| LayoutError::Io(err.to_string()))?;
        Ok(outcome)
    }

    /// Deletes every file holding `name`, so no older copy takes its place. Every file
    /// is tried; the first error is returned.
    pub fn delete(&self, name: &LayoutName) -> Result<(), LayoutError> {
        if is_reserved(name) {
            return Err(LayoutError::Reserved);
        }
        let key = name.key();
        let mut files = self.read_own();
        files.retain(|file| file.key == key);
        if files.is_empty() {
            return Err(LayoutError::NotFound);
        }
        let mut result = Ok(());
        for file in files {
            if let Err(err) = fs::remove_file(&file.path) {
                warn!("[layouts] cannot delete {}: {err}", file.path.display());
                result = result.and(Err(LayoutError::Io(err.to_string())));
            }
        }
        result
    }

    /// The user's layouts sorted by key, one per name: the newest file wins.
    fn own(&self) -> Vec<OwnFile> {
        let mut files = self.read_own();
        files.sort_by(|a, b| {
            let newest_first = b.modified.cmp(&a.modified);
            a.key
                .cmp(&b.key)
                .then(newest_first)
                .then(a.path.cmp(&b.path))
        });
        files.dedup_by(|older, newer| {
            let same = older.key == newer.key;
            if same {
                warn!(
                    "[layouts] {} and {} both hold \"{}\", using the newer {}",
                    older.path.display(),
                    newer.path.display(),
                    newer.layout.name,
                    newer.path.display()
                );
            }
            same
        });
        files
    }

    /// Every `*.json` file in the folder that reads as a layout; the rest is skipped
    /// with a warning and left as it is.
    fn read_own(&self) -> Vec<OwnFile> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => return Vec::new(),
            Err(err) => {
                warn!("[layouts] cannot read {}: {err}", self.dir.display());
                return Vec::new();
            }
        };
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let json = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"));
            let Some(metadata) = fs::metadata(&path).ok().filter(|m| json && m.is_file()) else {
                continue;
            };
            let scope = format!("{LAYOUTS_DIR}/{}", entry.file_name().to_string_lossy());
            let read = fs::read(&path).map_err(|err| err.to_string());
            match read.and_then(|raw| Layout::from_json_lossy(&raw, &scope)) {
                // Would list a second Default that can be neither applied nor deleted.
                Ok(layout) if is_reserved(&layout.name) => {
                    warn!("[layouts] skipping {}: reserved name", path.display());
                }
                Ok(layout) => files.push(OwnFile {
                    key: layout.name.key(),
                    layout,
                    path,
                    modified: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                }),
                Err(reason) => warn!("[layouts] skipping {scope}: {reason}"),
            }
        }
        files
    }

    /// A path for a new layout called `name` that no file takes yet. Only a path known
    /// to be missing is free: any other error may hide a file, so it is returned.
    fn free_path(&self, name: &LayoutName) -> Result<PathBuf, LayoutError> {
        let stem = file_stem(name);
        let candidates = std::iter::once(stem.clone())
            .chain((2_u64..).map(|n| format!("{stem} ({n})")))
            .map(|stem| self.dir.join(format!("{stem}.json")));
        for path in candidates {
            match fs::symlink_metadata(&path) {
                Ok(_) => {}
                Err(err) if err.kind() == ErrorKind::NotFound => return Ok(path),
                Err(err) => return Err(LayoutError::Io(err.to_string())),
            }
        }
        unreachable!("numbered file names are unbounded")
    }
}

/// `name` made into a file stem Windows accepts.
fn file_stem(name: &LayoutName) -> String {
    let safe = |c: char| {
        if c.is_control() || UNSAFE_CHARS.contains(&c) {
            '_'
        } else {
            c
        }
    };
    let mut stem: String = name
        .as_str()
        .chars()
        .take(MAX_FILE_STEM)
        .map(safe)
        .collect();
    let base = stem.split('.').next().unwrap_or_default().trim_end();
    let base = base.to_ascii_uppercase();
    let numbered = |prefix: &str| {
        base.strip_prefix(prefix)
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    };
    if DEVICE_NAMES.contains(&base.as_str()) || numbered("COM") || numbered("LPT") {
        stem.insert(0, '_');
    }
    stem
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::visuals::VisualKind;
    use crate::persistence::visuals::{
        MAX_ROW_INSTANCES, MAX_SHOWN_INSTANCES, StereometerSettings, VisualConfig, VisualInstance,
        WidthBasis,
    };
    use crate::visuals::options::StereometerMode;
    use serde_json::{Value, json};
    use std::time::Duration;

    fn bar_layout(name: &str) -> Layout {
        let mut spectrum = VisualInstance::new(InstanceId(4), VisualKind::Spectrum);
        spectrum.width = WidthBasis::new(320.0);
        let mut stereometer = VisualInstance::new(InstanceId(5), VisualKind::Stereometer);
        stereometer.width = WidthBasis::new(140.0);
        stereometer.config = VisualConfig::Stereometer(StereometerSettings {
            mode: StereometerMode::DotCloud,
            ..Default::default()
        });
        let mut loudness = VisualInstance::new(InstanceId(6), VisualKind::Loudness);
        loudness.enabled = false;
        Layout {
            name: LayoutName::new(name).unwrap(),
            fits: Fits::Bar,
            placement: Some(BarPlacement {
                height: BarHeight::must(100),
                alignment: BarAlignment::Top,
                monitor: Some("F24G3xTF".to_owned()),
            }),
            row: VisualRow {
                instances: vec![spectrum, stereometer, loudness],
            },
        }
    }

    fn files_in(dir: &Path) -> Vec<PathBuf> {
        let mut files: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        files.sort();
        files
    }

    fn write_layout(store: &LayoutStore, file: &str, value: &Value) -> PathBuf {
        fs::create_dir_all(&store.dir).unwrap();
        let path = store.dir.join(file);
        fs::write(&path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
        path
    }

    fn set_modified(path: &Path, time: SystemTime) {
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    #[test]
    fn a_saved_layout_reads_back_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        let layout = bar_layout("Reel EDM");
        assert_ne!(
            layout.row.instances[1].config,
            VisualConfig::default_for(VisualKind::Stereometer)
        );

        assert_eq!(store.save(&layout), Ok(SaveOutcome::Created));
        let found = store.find("Reel EDM").unwrap();
        assert_eq!(found.layout, layout);
        let [path] = files_in(&dir.path().join("layouts")).try_into().unwrap();
        assert_eq!(found.source, LayoutSource::Own(path.clone()));

        // The file keeps the row in the shape settings.json does.
        let file: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(file["name"], "Reel EDM");
        assert_eq!(file["fits"], "bar");
        assert_eq!(
            file["placement"],
            json!({"height": 100, "alignment": "top", "monitor": "F24G3xTF"})
        );
        // Through text, as f32 settings are written.
        let row = serde_json::to_string(&layout.row).unwrap();
        assert_eq!(file["row"], serde_json::from_str::<Value>(&row).unwrap());
    }

    #[test]
    fn names_match_ignoring_case_and_spaces() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        store.save(&bar_layout("Reel EDM")).unwrap();

        let found = store.find(" reel edm ").unwrap();
        assert_eq!(found.layout.name.to_string(), "Reel EDM");
        assert_eq!(found.layout.name.key(), "reel edm");

        let mut again = bar_layout("reel edm");
        again.fits = Fits::Both;
        assert_eq!(store.save(&again), Ok(SaveOutcome::Replaced));
        assert_eq!(files_in(&store.dir).len(), 1);
        assert_eq!(store.find("REEL EDM").unwrap().layout, again);
    }

    #[test]
    fn default_is_reserved_in_any_case() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        for name in ["default", " DEFAULT "] {
            assert_eq!(store.save(&bar_layout(name)), Err(LayoutError::Reserved));
            assert!(is_reserved(&LayoutName::new(name).unwrap()));
        }
        assert!(!dir.path().join("layouts").exists());

        let list = store.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].layout.name.to_string(), DEFAULT_LAYOUT);
        assert_eq!(list[0].source, LayoutSource::BuiltIn);
        assert_eq!(list[0].layout.fits, Fits::Both);
        assert_eq!(list[0].layout.placement, None);
        let mut next = 0;
        let default_row = VisualRow::default_row(&mut || {
            next += 1;
            InstanceId(next)
        });
        assert_eq!(list[0].layout.row, default_row);
        assert_eq!(store.find("dEfAuLt").unwrap(), list[0]);
    }

    #[test]
    fn names_are_trimmed_and_never_empty() {
        assert_eq!(
            LayoutName::new("  Reel EDM ").unwrap().to_string(),
            "Reel EDM"
        );
        for empty in ["", "   ", "\t\n"] {
            assert_eq!(LayoutName::new(empty), None, "{empty:?}");
        }
    }

    #[test]
    fn a_broken_file_is_skipped_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        fs::create_dir_all(&store.dir).unwrap();
        let bad = store.dir.join("bad.json");
        fs::write(&bad, "{not json").unwrap();
        // Parses, but is not a layout.
        write_layout(&store, "nameless.json", &json!({"fits": "bar"}));

        let list = store.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].source, LayoutSource::BuiltIn);
        assert_eq!(fs::read(&bad).unwrap(), b"{not json");
    }

    #[test]
    fn an_own_file_named_default_is_skipped_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        let row = json!({"instances": [{"id": 1, "kind": "spectrum", "enabled": true}]});
        let path = write_layout(
            &store,
            "mine.json",
            &json!({"name": " DEFAULT ", "fits": "bar", "row": row}),
        );
        let bytes = fs::read(&path).unwrap();

        let list = store.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].source, LayoutSource::BuiltIn);
        assert_eq!(store.find("default").unwrap().source, LayoutSource::BuiltIn);
        let default = LayoutName::new("Default").unwrap();
        assert_eq!(store.delete(&default), Err(LayoutError::Reserved));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn an_oversized_row_is_capped_like_settings() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        let instances: Vec<_> = (1..=20)
            .map(|id| json!({"id": id, "kind": "spectrum", "enabled": id <= 10}))
            .collect();
        let row = json!({ "instances": instances });
        write_layout(
            &store,
            "big.json",
            &json!({"name": "Big", "fits": "window", "row": row}),
        );

        let layout = store.find("big").unwrap().layout;
        assert_eq!(layout.row.instances.len(), MAX_ROW_INSTANCES);
        assert_eq!(layout.row.shown().count(), MAX_SHOWN_INSTANCES);
        assert_eq!(layout.row, VisualRow::from_value_lossy(row, "row").unwrap());
    }

    #[test]
    fn the_newer_of_two_same_name_files_wins() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        let row = json!({"instances": [{"id": 1, "kind": "spectrum", "enabled": true}]});
        let first = write_layout(
            &store,
            "first.json",
            &json!({"name": "A", "fits": "bar", "row": row}),
        );
        let second = write_layout(
            &store,
            "second.json",
            &json!({"name": "a", "fits": "window", "row": row}),
        );
        let earlier = SystemTime::now() - Duration::from_secs(3600);
        let later = SystemTime::now() - Duration::from_secs(60);

        set_modified(&first, earlier);
        set_modified(&second, later);
        let found = store.find("A").unwrap();
        assert_eq!(found.layout.fits, Fits::Window);
        assert_eq!(found.source, LayoutSource::Own(second.clone()));
        assert_eq!(store.list().len(), 2);

        set_modified(&first, later);
        set_modified(&second, earlier);
        assert_eq!(store.find("A").unwrap().layout.fits, Fits::Bar);
    }

    #[test]
    fn own_layouts_are_listed_after_default_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        for name in ["zebra", "Alpha", "mid"] {
            store.save(&bar_layout(name)).unwrap();
        }
        let names: Vec<_> = store
            .list()
            .into_iter()
            .map(|entry| entry.layout.name.to_string())
            .collect();
        assert_eq!(names, ["Default", "Alpha", "mid", "zebra"]);
    }

    #[test]
    fn delete_removes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        let layout = bar_layout("Reel EDM");
        store.save(&layout).unwrap();

        assert_eq!(store.delete(&LayoutName::new("reel edm").unwrap()), Ok(()));
        assert_eq!(store.find("Reel EDM"), None);
        assert!(files_in(&store.dir).is_empty());

        let default = LayoutName::new("Default").unwrap();
        assert_eq!(store.delete(&default), Err(LayoutError::Reserved));
        let unknown = LayoutName::new("Nope").unwrap();
        assert_eq!(store.delete(&unknown), Err(LayoutError::NotFound));
    }

    #[test]
    fn file_names_are_safe() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        let name = r#"a/b:c*?"<>|"#;
        assert_eq!(store.save(&bar_layout(name)), Ok(SaveOutcome::Created));

        let [file] = files_in(&store.dir).try_into().unwrap();
        assert!(file.is_file());
        assert_eq!(file.parent(), Some(store.dir.as_path()));
        assert_eq!(file.extension().unwrap(), "json");
        assert_eq!(files_in(dir.path()), std::slice::from_ref(&store.dir));
        assert_eq!(store.find(name).unwrap().layout.name.to_string(), name);
    }

    #[test]
    fn a_new_name_never_takes_another_layouts_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        fs::create_dir_all(&store.dir).unwrap();
        // Both make the same file name, and a broken file sits on a third.
        fs::write(store.dir.join("a_b (3).json"), "{not json").unwrap();
        for name in ["a/b", "a:b", "a*b"] {
            assert_eq!(store.save(&bar_layout(name)), Ok(SaveOutcome::Created));
        }
        assert_eq!(files_in(&store.dir).len(), 4);
        for name in ["a/b", "a:b", "a*b"] {
            assert_eq!(store.find(name).unwrap().layout.name.to_string(), name);
        }
        assert_eq!(
            fs::read(store.dir.join("a_b (3).json")).unwrap(),
            b"{not json"
        );
    }

    #[test]
    fn device_names_get_a_usable_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        for name in ["Aux", "con", "COM1"] {
            assert_eq!(store.save(&bar_layout(name)), Ok(SaveOutcome::Created));
            assert_eq!(store.find(name).unwrap().layout.name.to_string(), name);
        }
        assert_eq!(files_in(&store.dir).len(), 3);

        let stem = |name: &str| file_stem(&LayoutName::new(name).unwrap());
        assert_eq!(stem("Aux"), "_Aux");
        assert_eq!(stem("con.edm"), "_con.edm");
        assert_eq!(stem("COM1"), "_COM1");
        assert_eq!(stem("lpt9 "), "_lpt9");
        assert_eq!(stem("COM10"), "COM10");
        assert_eq!(stem("Auxiliary"), "Auxiliary");
    }
}
