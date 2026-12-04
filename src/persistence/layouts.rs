// SPDX-License-Identifier: GPL-3.0-or-later

//! Layouts: a named row of visuals, saved as one JSON file each.

use super::PendingWrite;
use super::lossy;
use super::schema::{BarAlignment, BarHeight, BarSettings, UiSettings};
use super::visuals::VisualRow;
use crate::domain::visuals::RowMode;
use serde::Serialize;
use serde_json::{Map, Value};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::SystemTime,
};
use tracing::warn;

mod builtin;

const LAYOUTS_DIR: &str = "layouts";
/// The key of the built-in layout `default_layout` hands out, which a reset applies.
const DEFAULT_KEY: &str = "default";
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
    let key = name.key();
    builtin::all().iter().any(|layout| layout.name.key() == key)
}

/// The built-in Default layout.
pub fn default_layout() -> Layout {
    let default = builtin::all().iter().find(|l| l.name.key() == DEFAULT_KEY);
    default.expect("the embedded Default layout reads").clone()
}

// In a module of its own, so the allow covers only what `choice_enum` adds.
mod fits {
    #![allow(dead_code, reason = "choice_enum's ALL: nothing lists every fit")]
    crate::macros::choice_enum!(
        /// The modes a layout was made for.
        pub enum Fits { Bar => "Bar", Window => "Window", Both => "Both" }
    );
}
pub use fits::Fits;

impl Fits {
    /// Whether a layout made for `self` suits the row of `mode`.
    pub fn suits(self, mode: RowMode) -> bool {
        matches!(
            (self, mode),
            (Self::Both, _) | (Self::Bar, RowMode::Bar) | (Self::Window, RowMode::Window)
        )
    }
}

mod category {
    crate::macros::choice_enum!(
        /// The group a built-in layout is listed under.
        pub enum Category {
            Overview => "Overview",
            Stereo => "Stereo",
            Loudness => "Loudness",
            Frequencies => "Frequencies",
            Dynamics => "Dynamics",
            Solo => "Solo",
            Listening => "Listening",
        }
    );
}
pub use category::Category;

/// Per instance of a built-in's row, the `config` fields the built-in names.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NamedFields(pub Vec<Map<String, Value>>);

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
    /// The group a built-in is listed under; own layouts have none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<Category>,
    /// For a built-in, the fields each instance of its row names; `None` for own layouts.
    #[serde(skip)]
    pub named: Option<NamedFields>,
    /// In the shape `settings.json` keeps a row in.
    pub row: VisualRow,
}

impl Layout {
    /// The layout in a file's bytes, or why there is none. Fields that do not read
    /// keep their defaults, as in `settings.json`; a name and a row are required.
    fn from_json_lossy(raw: &[u8], scope: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_slice(raw).map_err(|err| err.to_string())?;
        Self::from_value_lossy(value, scope)
    }

    /// As [`Self::from_json_lossy`], from a parsed value. A `category` is ignored.
    fn from_value_lossy(value: Value, scope: &str) -> Result<Self, String> {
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
                category: None,
                named: None,
                row,
            });
        })
        .expect("checked to be an object")
    }
}

/// Where a layout is applied from, which decides the row it replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyTarget {
    /// From the Layouts page: the row of the mode in use.
    InUse,
    /// From `--layout`: a layout made for one mode switches to it first.
    Launch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    Done,
    /// Everything applied but the saved monitor, which is not connected: the bar stays
    /// on the settings' monitor.
    MonitorAbsent,
}

/// What the user is told when a layout's saved monitor is not connected: the bar stayed on
/// the monitor `settings` name.
pub fn monitor_absent_note(settings: &UiSettings) -> String {
    let monitor = settings.bar.monitor.as_deref();
    let monitor = monitor.unwrap_or("the default monitor");
    format!("saved monitor not connected; using {monitor}")
}

/// What [`apply_layout`] does with `layout` from `target`, `bar_in_use` telling whether
/// the bar is the mode in use: the mode whose row it replaces, and whether the saved
/// monitor is not connected. From a launch, a layout made for one mode switches to it;
/// only in the bar does a saved monitor count. A handover answers the launch from this,
/// so the code it exits with is what applying does.
pub fn apply_outcome(
    layout: &Layout,
    bar_in_use: bool,
    target: ApplyTarget,
    connected: &[String],
) -> (RowMode, Applied) {
    let in_bar = match (target, layout.fits) {
        (ApplyTarget::Launch, Fits::Bar) => true,
        (ApplyTarget::Launch, Fits::Window) => false,
        (ApplyTarget::Launch, Fits::Both) | (ApplyTarget::InUse, _) => bar_in_use,
    };
    let placement = layout.placement.as_ref();
    let absent = in_bar && placement.is_some_and(|placement| monitor_absent(placement, connected));
    let mode = if in_bar {
        RowMode::Bar
    } else {
        RowMode::Window
    };
    let applied = if absent {
        Applied::MonitorAbsent
    } else {
        Applied::Done
    };
    (mode, applied)
}

/// Applies `layout` to `settings` and returns the mode whose row it replaced. In the bar,
/// a placement also sets the bar's height, edge and monitor; `connected` names the
/// monitors there are, as `bar.monitor` does. Writes no file.
pub fn apply_layout(
    settings: &mut UiSettings,
    layout: &Layout,
    target: ApplyTarget,
    connected: &[String],
) -> (RowMode, Applied) {
    let (mode, applied) = apply_outcome(layout, settings.bar.enabled, target, connected);
    settings.bar.enabled = mode == RowMode::Bar;
    // Worked out before `install_row` empties the row it inherits from.
    let row = match &layout.named {
        Some(named) => settings.visuals.inherit_row(mode, &layout.row, &named.0),
        None => layout.row.clone(),
    };
    settings.visuals.install_row(mode, &row);
    if mode == RowMode::Bar
        && let Some(placement) = &layout.placement
    {
        let placed = place_bar(&mut settings.bar, placement, connected);
        debug_assert_eq!(placed, applied, "apply_outcome foretells the placing");
    }
    (mode, applied)
}

/// Whether `placement` names a monitor that is not connected.
fn monitor_absent(placement: &BarPlacement, connected: &[String]) -> bool {
    (placement.monitor.as_ref()).is_some_and(|name| !connected.contains(name))
}

/// Gives the bar `placement`'s height and edge, and its monitor when that one is
/// connected: an absent monitor leaves the bar on the settings' own.
fn place_bar(bar: &mut BarSettings, placement: &BarPlacement, connected: &[String]) -> Applied {
    bar.height = placement.height;
    bar.alignment = placement.alignment;
    if monitor_absent(placement, connected) {
        return Applied::MonitorAbsent;
    }
    bar.monitor.clone_from(&placement.monitor);
    Applied::Done
}

/// The row of one mode as it was, with the bar's placement for the bar: what a layout
/// replaced, which "Restore previous layout" puts back.
#[derive(Debug, Clone, PartialEq)]
pub struct RowSnapshot {
    pub mode: RowMode,
    pub row: VisualRow,
    pub placement: Option<BarPlacement>,
}

impl RowSnapshot {
    /// The row of `mode` in `settings`, with the bar's height, edge and monitor when `mode`
    /// is the bar.
    pub fn take(settings: &UiSettings, mode: RowMode) -> Self {
        let placement = (mode == RowMode::Bar).then(|| {
            let bar = &settings.bar;
            BarPlacement {
                height: bar.height,
                alignment: bar.alignment,
                monitor: bar.monitor.clone(),
            }
        });
        Self {
            mode,
            row: settings.visuals.row(mode).clone(),
            placement,
        }
    }

    /// Puts the row back as a layout is applied: fresh ids, docked, and the instances that
    /// leave feed `last_settings`. For the bar, its placement too, a monitor that is not
    /// in `connected` left as [`apply_layout`] leaves it. Whether the bar is on stays as it
    /// is: a restore never switches modes.
    pub fn restore(&self, settings: &mut UiSettings, connected: &[String]) -> Applied {
        settings.visuals.install_row(self.mode, &self.row);
        match (self.mode, &self.placement) {
            (RowMode::Bar, Some(placement)) => place_bar(&mut settings.bar, placement, connected),
            _ => Applied::Done,
        }
    }
}

/// The dice's pick among `entries` for the row of `mode`: a built-in that suits `mode`,
/// other than the one `shown` names unless it is the only one; the user's own layouts
/// never. `roll` chooses among them, in list order. `None` when no built-in suits `mode`.
pub fn dice<'a>(
    entries: &'a [LayoutEntry],
    mode: RowMode,
    shown: Option<&LayoutName>,
    roll: u64,
) -> Option<&'a LayoutEntry> {
    let fitting: Vec<_> = (entries.iter())
        .filter(|entry| entry.source == LayoutSource::BuiltIn && entry.layout.fits.suits(mode))
        .collect();
    let shown = shown.map(LayoutName::key);
    let others: Vec<_> = (fitting.iter().copied())
        .filter(|entry| Some(entry.layout.name.key()) != shown)
        .collect();
    let candidates = if others.is_empty() { fitting } else { others };
    if candidates.is_empty() {
        return None;
    }
    // Less than the count, so it fits a usize.
    let at = (roll % candidates.len() as u64) as usize;
    Some(candidates[at])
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

/// A heading the menu lists layouts under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutGroup {
    /// The user's own layouts.
    Mine,
    Category(Category),
}

impl LayoutGroup {
    pub fn label(self) -> &'static str {
        match self {
            Self::Mine => "My layouts",
            Self::Category(category) => category.label(),
        }
    }
}

/// `entries` under their headings: the user's own first, then the categories in order,
/// empty groups left out. In a group, the layouts that suit `mode` come first, then by name.
pub fn grouped(entries: &[LayoutEntry], mode: RowMode) -> Vec<(LayoutGroup, Vec<&LayoutEntry>)> {
    let group_of = |entry: &LayoutEntry| match (&entry.source, entry.layout.category) {
        (LayoutSource::Own(_), _) => LayoutGroup::Mine,
        (LayoutSource::BuiltIn, Some(category)) => LayoutGroup::Category(category),
        (LayoutSource::BuiltIn, None) => {
            warn!(
                "[layouts] built-in \"{}\" has no category, listing it under Overview",
                entry.layout.name
            );
            LayoutGroup::Category(Category::Overview)
        }
    };
    let headings = std::iter::once(LayoutGroup::Mine).chain(
        Category::ALL
            .iter()
            .map(|&category| LayoutGroup::Category(category)),
    );
    headings
        .filter_map(|group| {
            let mut members: Vec<_> = entries.iter().filter(|e| group_of(e) == group).collect();
            members.sort_by_cached_key(|e| (!e.layout.fits.suits(mode), e.layout.name.key()));
            (!members.is_empty()).then_some((group, members))
        })
        .collect()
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
    /// Another of the user's layouts has that name.
    Taken,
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

    /// The built-ins in their order, then the user's layouts by name. A built-in whose
    /// name an own layout holds is hidden: the own layout wins.
    pub fn list(&self) -> Vec<LayoutEntry> {
        let own = self.own();
        let built_in = |layout: &&Layout| {
            let key = layout.name.key();
            let Some(file) = own.iter().find(|file| file.key == key) else {
                return true;
            };
            let path = file.path.display();
            warn!(
                "[layouts] {path} holds \"{}\"; hiding the built-in of that name",
                layout.name
            );
            false
        };
        let built_ins = builtin::all()
            .iter()
            .filter(built_in)
            .map(|layout| LayoutEntry {
                layout: layout.clone(),
                source: LayoutSource::BuiltIn,
            });
        let built_ins: Vec<_> = built_ins.collect();
        let own = own.into_iter().map(OwnFile::into_entry);
        built_ins.into_iter().chain(own).collect()
    }

    /// The layout called `name`, ignoring case and surrounding spaces: an own layout
    /// first, else a built-in.
    pub fn find(&self, name: &str) -> Option<LayoutEntry> {
        let key = LayoutName::new(name)?.key();
        let own = self.own().into_iter().find(|file| file.key == key);
        if let Some(file) = own {
            return Some(file.into_entry());
        }
        let layout = builtin::all().iter().find(|l| l.name.key() == key)?;
        Some(LayoutEntry {
            layout: layout.clone(),
            source: LayoutSource::BuiltIn,
        })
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

    /// Deletes every file holding `name`, so no older copy takes its place; `NotFound`
    /// when none does, whether `name` is a built-in's or not. Every file is tried; the
    /// first error is returned.
    pub fn delete(&self, name: &LayoutName) -> Result<(), LayoutError> {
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

    /// Renames the user's layout `from` to `to`: the newest file holding `from` is written
    /// again with the new name, then every file holding `from` is removed. Only the name
    /// changes, and no other layout is replaced. A name differing only in case is `from`
    /// itself, so it is allowed.
    pub fn rename(&self, from: &LayoutName, to: &LayoutName) -> Result<(), LayoutError> {
        if is_reserved(to) {
            return Err(LayoutError::Reserved);
        }
        if from == to {
            return Ok(());
        }
        let (from_key, to_key) = (from.key(), to.key());
        let own = self.own();
        let Some(file) = own.iter().find(|file| file.key == from_key) else {
            return Err(LayoutError::NotFound);
        };
        if to_key != from_key && own.iter().any(|other| other.key == to_key) {
            return Err(LayoutError::Taken);
        }
        let mut layout = file.layout.clone();
        layout.name = to.clone();
        let json = serde_json::to_string_pretty(&layout)
            .map_err(|err| LayoutError::Io(err.to_string()))?;
        if from_key == to_key {
            return self.respell(file, &json, to, &from_key);
        }
        let path = self.free_path(to)?;
        PendingWrite::new(&path, &json)
            .and_then(PendingWrite::commit)
            .map_err(|err| LayoutError::Io(err.to_string()))?;
        let mut result = Ok(());
        for old in self.read_own() {
            if old.key != from_key || old.path == path {
                continue;
            }
            if let Err(err) = fs::remove_file(&old.path) {
                warn!("[layouts] cannot remove {}: {err}", old.path.display());
                result = result.and(Err(LayoutError::Io(err.to_string())));
            }
        }
        result
    }

    /// Renames a layout to another spelling of its own name. Its own file would make
    /// `free_path` pick " (2)", so the newest file holding the key is first rewritten in
    /// place (an atomic replace), then moved to the plain name, then the duplicates go.
    /// No step removes a layout's only readable file: if the move fails, the layout is
    /// still intact under its old file name.
    fn respell(
        &self,
        file: &OwnFile,
        json: &str,
        to: &LayoutName,
        key: &str,
    ) -> Result<(), LayoutError> {
        let io = |err: std::io::Error| LayoutError::Io(err.to_string());
        PendingWrite::new(&file.path, json)
            .and_then(PendingWrite::commit)
            .map_err(io)?;

        let plain = self.dir.join(format!("{}.json", file_stem(to)));
        let holds_key = |path: &Path| {
            self.read_own()
                .iter()
                .any(|other| other.key == key && other.path == path)
        };
        let target = match fs::symlink_metadata(&plain) {
            // Free, or the file itself under another case (Windows).
            Err(err) if err.kind() == ErrorKind::NotFound => plain,
            Ok(_) if same_file(&plain, &file.path) || holds_key(&plain) => plain,
            // A file that is not this layout's is never overwritten.
            _ => self.free_path(to)?,
        };
        if target != file.path {
            fs::rename(&file.path, &target).map_err(io)?;
        }

        let mut result = Ok(());
        for other in self.read_own() {
            if other.key != key || other.path == target {
                continue;
            }
            if let Err(err) = fs::remove_file(&other.path) {
                warn!("[layouts] cannot remove {}: {err}", other.path.display());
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

/// Whether two paths name one file: on Windows, file names ignore case.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || (cfg!(windows)
            && a.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy()))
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
    use crate::domain::visuals::{DEFAULT_ORDER, InstanceId, VisualKind};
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
            category: None,
            named: None,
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
        assert_eq!(list[0].layout.name.to_string(), "Default");
        assert_eq!(list[0].source, LayoutSource::BuiltIn);
        assert_eq!(list[0].layout.fits, Fits::Both);
        assert_eq!(list[0].layout.placement, None);
        let kinds = |layout: &Layout| -> Vec<VisualKind> {
            layout.row.instances.iter().map(|i| i.kind).collect()
        };
        let mut next = 0;
        let default_row = VisualRow::default_row(&mut || {
            next += 1;
            InstanceId(next)
        });
        assert_eq!(
            kinds(&list[0].layout),
            kinds(&Layout {
                row: default_row,
                ..bar_layout("x")
            })
        );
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
        assert_eq!(list.len(), builtin::all().len());
        assert!(list.iter().all(|e| e.source == LayoutSource::BuiltIn));
        assert_eq!(fs::read(&bad).unwrap(), b"{not json");
    }

    #[test]
    fn an_own_layout_named_like_a_built_in_wins() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        let row = json!({"instances": [{"id": 1, "kind": "spectrum", "enabled": true}]});
        let path = write_layout(
            &store,
            "mine.json",
            &json!({"name": " DEFAULT MIRRORED ", "fits": "window", "row": row}),
        );

        let list = store.list();
        let mirrored: Vec<_> = list
            .iter()
            .filter(|e| e.layout.name.key() == "default mirrored")
            .collect();
        assert_eq!(mirrored.len(), 1);
        assert_eq!(mirrored[0].source, LayoutSource::Own(path.clone()));
        assert_eq!(list[0].layout.name.to_string(), "Default");
        assert_eq!(list[0].source, LayoutSource::BuiltIn);
        let at = |key: &str| list.iter().position(|e| e.layout.name.key() == key);
        assert!(at("default mirrored") > at("default"));
        let found = store.find("default mirrored").unwrap();
        assert_eq!(found.source, LayoutSource::Own(path.clone()));
        assert_eq!(found.layout.fits, Fits::Window);

        let name = LayoutName::new("Default mirrored").unwrap();
        assert_eq!(store.delete(&name), Ok(()));
        assert!(!path.exists());
        let back = store.find("default mirrored").unwrap();
        assert_eq!(back.source, LayoutSource::BuiltIn);
    }

    fn default_json() -> Value {
        serde_json::from_str(builtin::FILES[0].1).unwrap()
    }

    #[test]
    fn every_built_in_reads_with_a_category_and_no_placement() {
        for &(file, raw) in builtin::FILES {
            let layout = Layout::built_in_from_json(raw, file).unwrap();
            assert!(layout.category.is_some(), "{file}");
            assert_eq!(layout.placement, None, "{file}");
            let named = layout.named.unwrap();
            assert_eq!(named.0.len(), layout.row.instances.len(), "{file}");
        }
        let all = builtin::all();
        assert_eq!(all.len(), builtin::FILES.len());
        let mut keys: Vec<_> = all.iter().map(|l| l.name.key()).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), all.len());
    }

    #[test]
    fn the_starter_built_ins_are_default_and_default_mirrored() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        let reversed: Vec<_> = DEFAULT_ORDER.iter().rev().copied().collect();
        for (name, kinds) in [
            ("default", DEFAULT_ORDER.to_vec()),
            (" DEFAULT MIRRORED ", reversed),
        ] {
            let entry = store.find(name).unwrap();
            assert_eq!(entry.source, LayoutSource::BuiltIn, "{name}");
            let layout = entry.layout;
            let got: Vec<_> = layout.row.instances.iter().map(|i| i.kind).collect();
            assert_eq!(got, kinds, "{name}");
            assert!(
                layout
                    .row
                    .instances
                    .iter()
                    .all(|i| i.enabled && i.width.is_none())
            );
            assert!(layout.named.unwrap().0.iter().all(Map::is_empty));
            assert_eq!(layout.fits, Fits::Both);
            assert_eq!(layout.category, Some(Category::Overview));
        }
    }

    #[test]
    fn categories_are_in_the_spec_order() {
        let labels: Vec<_> = Category::ALL.iter().map(|c| c.label()).collect();
        let spec = [
            "Overview",
            "Stereo",
            "Loudness",
            "Frequencies",
            "Dynamics",
            "Solo",
            "Listening",
        ];
        assert_eq!(labels, spec);
    }

    #[test]
    fn a_built_in_without_a_category_or_with_a_bad_instance_is_refused() {
        let mut value = default_json();
        value.as_object_mut().unwrap().remove("category");
        let raw = value.to_string();
        assert!(Layout::built_in_from_json(&raw, "x").is_err());

        let mut value = default_json();
        value["row"]["instances"][0]["kind"] = json!("nope");
        let raw = value.to_string();
        assert!(Layout::built_in_from_json(&raw, "x").is_err());
    }

    #[test]
    fn every_built_in_name_is_reserved() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        let result = store.save(&bar_layout("default mirrored"));
        assert_eq!(result, Err(LayoutError::Reserved));
        assert!(!store.dir.exists());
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
        assert_eq!(store.list().len(), 1 + builtin::all().len());

        set_modified(&first, later);
        set_modified(&second, earlier);
        assert_eq!(store.find("A").unwrap().layout.fits, Fits::Bar);
    }

    #[test]
    fn own_layouts_are_listed_after_the_built_ins_by_name() {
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
        let built_ins: Vec<_> = (builtin::all().iter())
            .map(|layout| layout.name.to_string())
            .collect();
        let (first, own) = names.split_at(built_ins.len());
        assert_eq!(first, built_ins);
        assert_eq!(&first[..2], ["Default", "Default mirrored"]);
        assert_eq!(own, ["Alpha", "mid", "zebra"]);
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
        assert_eq!(store.delete(&default), Err(LayoutError::NotFound));
        let unknown = LayoutName::new("Nope").unwrap();
        assert_eq!(store.delete(&unknown), Err(LayoutError::NotFound));
    }

    #[test]
    fn rename_moves_the_file_and_keeps_the_content() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        let layout = bar_layout("Reel EDM");
        store.save(&layout).unwrap();

        let from = LayoutName::new("Reel EDM").unwrap();
        let to = LayoutName::new("Reel 2").unwrap();
        assert_eq!(store.rename(&from, &to), Ok(()));

        assert_eq!(files_in(&store.dir).len(), 1);
        let mut expected = layout;
        expected.name = to;
        assert_eq!(store.find("Reel 2").unwrap().layout, expected);
        assert_eq!(store.find("Reel EDM"), None);
    }

    #[test]
    fn rename_refuses_reserved_and_taken_names() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        store.save(&bar_layout("A")).unwrap();
        store.save(&bar_layout("B")).unwrap();
        let snapshot = || -> Vec<_> {
            files_in(&store.dir)
                .into_iter()
                .map(|path| (fs::read(&path).unwrap(), path))
                .collect()
        };
        let before = snapshot();

        let name = |name: &str| LayoutName::new(name).unwrap();
        let reserved = store.rename(&name("A"), &name("default mirrored"));
        assert_eq!(reserved, Err(LayoutError::Reserved));
        assert_eq!(
            store.rename(&name("A"), &name("B")),
            Err(LayoutError::Taken)
        );
        let missing = store.rename(&name("Nope"), &name("C"));
        assert_eq!(missing, Err(LayoutError::NotFound));
        assert_eq!(snapshot(), before);
    }

    #[test]
    fn renaming_to_another_case_is_allowed() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        store.save(&bar_layout("reel edm")).unwrap();

        let from = LayoutName::new("reel edm").unwrap();
        let to = LayoutName::new("Reel EDM").unwrap();
        assert_eq!(store.rename(&from, &to), Ok(()));

        let files = files_in(&store.dir);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file_name().unwrap(), "Reel EDM.json");
        let found = store.find("reel edm").unwrap();
        assert_eq!(found.layout.name.as_str(), "Reel EDM");
    }

    #[test]
    fn respelling_a_layout_with_duplicate_files_leaves_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        let value = serde_json::to_value(bar_layout("reel edm")).unwrap();
        write_layout(&store, "reel edm.json", &value);
        write_layout(&store, "reel edm (2).json", &value);
        write_layout(&store, "Reel EDM.json", &value);

        let from = LayoutName::new("reel edm").unwrap();
        let to = LayoutName::new("Reel EDM").unwrap();
        assert_eq!(store.rename(&from, &to), Ok(()));

        let files = files_in(&store.dir);
        assert_eq!(files.len(), 1, "{files:?}");
        assert_eq!(files[0].file_name().unwrap(), "Reel EDM.json");
        let found = store.find("reel edm").unwrap();
        assert_eq!(found.layout.name.as_str(), "Reel EDM");
    }

    #[test]
    fn renaming_to_the_same_name_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        store.save(&bar_layout("Reel EDM")).unwrap();
        let before: Vec<_> = files_in(&store.dir)
            .into_iter()
            .map(|path| (fs::read(&path).unwrap(), path))
            .collect();

        let name = LayoutName::new("Reel EDM").unwrap();
        assert_eq!(store.rename(&name, &name), Ok(()));

        let after: Vec<_> = files_in(&store.dir)
            .into_iter()
            .map(|path| (fs::read(&path).unwrap(), path))
            .collect();
        assert_eq!(after, before);
    }

    #[test]
    fn an_own_layout_with_a_built_in_name_can_be_renamed() {
        let dir = tempfile::tempdir().unwrap();
        let store = LayoutStore::new(dir.path());
        let own = serde_json::to_value(bar_layout("Default mirrored")).unwrap();
        write_layout(&store, "Default mirrored.json", &own);
        assert!(matches!(
            store.find("default mirrored").unwrap().source,
            LayoutSource::Own(_)
        ));

        let from = LayoutName::new("Default mirrored").unwrap();
        let to = LayoutName::new("Mine").unwrap();
        assert_eq!(store.rename(&from, &to), Ok(()));

        let built_in = store.find("default mirrored").unwrap();
        assert_eq!(built_in.source, LayoutSource::BuiltIn);
        assert!(matches!(
            store.find("Mine").unwrap().source,
            LayoutSource::Own(_)
        ));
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

    mod apply {
        use super::*;
        use crate::persistence::visuals::{PopoutWindowSettings, SpectrumSettings};
        use crate::visuals::options::StereometerScale;
        use std::collections::HashSet;

        /// Bar mode, with a bar height no layout here uses, so a copied one shows.
        fn bar_mode() -> UiSettings {
            let mut settings = UiSettings::default();
            settings.bar.height = BarHeight::must(60);
            assert_ne!(
                settings.bar.height,
                bar_layout("any").placement.unwrap().height
            );
            settings
        }

        fn window_mode() -> UiSettings {
            let mut settings = bar_mode();
            settings.bar.enabled = false;
            settings
        }

        fn connected(names: &[&str]) -> Vec<String> {
            names.iter().map(|&name| name.to_owned()).collect()
        }

        /// What a row keeps of a layout: everything but the ids and whether a pop-out
        /// window is open.
        fn shape(row: &VisualRow) -> Vec<VisualInstance> {
            let mut row = row.clone();
            for instance in &mut row.instances {
                instance.id = InstanceId(0);
                instance.popout.popped_out = false;
            }
            row.instances
        }

        fn all_ids(settings: &UiSettings) -> Vec<InstanceId> {
            let visuals = &settings.visuals;
            let both = visuals
                .window
                .instances
                .iter()
                .chain(&visuals.bar.instances);
            both.map(|instance| instance.id).collect()
        }

        #[test]
        fn launch_switches_to_the_bar_for_a_bar_layout() {
            let mut settings = window_mode();
            let mut layout = bar_layout("Reel EDM");
            layout.placement.as_mut().unwrap().monitor = Some("A".to_owned());
            let window_before = settings.visuals.window.clone();

            let result = apply_layout(
                &mut settings,
                &layout,
                ApplyTarget::Launch,
                &connected(&["A"]),
            );

            assert_eq!(result, (RowMode::Bar, Applied::Done));
            let bar = &settings.bar;
            assert!(bar.enabled);
            assert_eq!(bar.height, BarHeight::must(100));
            assert_eq!(bar.alignment, BarAlignment::Top);
            assert_eq!(bar.monitor.as_deref(), Some("A"));
            assert_eq!(shape(&settings.visuals.bar), shape(&layout.row));
            assert_eq!(settings.visuals.window, window_before);
        }

        #[test]
        fn in_use_never_switches_modes() {
            let mut settings = window_mode();
            let mut layout = bar_layout("Reel EDM");
            layout.placement.as_mut().unwrap().monitor = Some("A".to_owned());
            let bar_before = settings.bar.clone();
            let bar_row_before = settings.visuals.bar.clone();

            let result = apply_layout(
                &mut settings,
                &layout,
                ApplyTarget::InUse,
                &connected(&["A"]),
            );

            assert_eq!(result, (RowMode::Window, Applied::Done));
            assert_eq!(settings.row_mode(), RowMode::Window);
            assert_eq!(shape(&settings.visuals.window), shape(&layout.row));
            assert_eq!(settings.bar, bar_before);
            assert_eq!(settings.visuals.bar, bar_row_before);
        }

        #[test]
        fn launch_follows_fits_and_the_window_ignores_the_placement() {
            // Fits only the window: the bar goes away and its placement stays as it was.
            let mut settings = bar_mode();
            let bar_before = BarSettings {
                enabled: false,
                ..settings.bar.clone()
            };
            let mut layout = bar_layout("Reel EDM");
            layout.fits = Fits::Window;
            // Its monitor is connected, so only the mode keeps the placement out.
            let monitors = connected(&["F24G3xTF"]);
            let result = apply_layout(&mut settings, &layout, ApplyTarget::Launch, &monitors);
            assert_eq!(result, (RowMode::Window, Applied::Done));
            assert_eq!(settings.bar.height, BarHeight::must(60));
            assert_eq!(settings.bar, bar_before);
            assert_eq!(shape(&settings.visuals.window), shape(&layout.row));

            // Fits both: the mode in use stays, whichever it is.
            layout.fits = Fits::Both;
            let result = apply_layout(&mut settings, &layout, ApplyTarget::Launch, &[]);
            assert_eq!(result, (RowMode::Window, Applied::Done));
            assert_eq!(settings.bar, bar_before);
            let mut settings = bar_mode();
            let result = apply_layout(
                &mut settings,
                &layout,
                ApplyTarget::Launch,
                &connected(&["F24G3xTF"]),
            );
            assert_eq!(result, (RowMode::Bar, Applied::Done));
            assert_eq!(settings.bar.height, BarHeight::must(100));
            assert_eq!(settings.bar.monitor.as_deref(), Some("F24G3xTF"));
        }

        #[test]
        fn an_absent_monitor_keeps_the_settings_monitor() {
            let mut settings = bar_mode();
            settings.bar.monitor = Some("B".to_owned());
            let mut layout = bar_layout("Reel EDM");
            layout.placement.as_mut().unwrap().monitor = Some("A".to_owned());

            let result = apply_layout(
                &mut settings,
                &layout,
                ApplyTarget::Launch,
                &connected(&["B"]),
            );

            assert_eq!(result, (RowMode::Bar, Applied::MonitorAbsent));
            assert_eq!(settings.bar.monitor.as_deref(), Some("B"));
            assert_eq!(settings.bar.height, BarHeight::must(100));
            assert_eq!(settings.bar.alignment, BarAlignment::Top);
            assert_eq!(shape(&settings.visuals.bar), shape(&layout.row));

            // A placement without a monitor puts the bar on the default one.
            layout.placement.as_mut().unwrap().monitor = None;
            let result = apply_layout(&mut settings, &layout, ApplyTarget::InUse, &[]);
            assert_eq!(result, (RowMode::Bar, Applied::Done));
            assert_eq!(settings.bar.monitor, None);
        }

        #[test]
        fn the_outcome_foretells_what_applying_does() {
            use ApplyTarget::{InUse, Launch};
            let monitors = connected(&["A"]);
            let mut placed = bar_layout("Reel EDM");
            placed.placement.as_mut().unwrap().monitor = Some("A".to_owned());
            let mut away = bar_layout("Reel EDM");
            away.placement.as_mut().unwrap().monitor = Some("Away".to_owned());
            let mut unplaced = bar_layout("Reel EDM");
            unplaced.placement = None;
            for mut layout in [placed, away, unplaced] {
                for fits in [Fits::Bar, Fits::Window, Fits::Both] {
                    layout.fits = fits;
                    for target in [InUse, Launch] {
                        for start in [bar_mode(), window_mode()] {
                            let foretold =
                                apply_outcome(&layout, start.bar.enabled, target, &monitors);
                            let mut settings = start;
                            let applied = apply_layout(&mut settings, &layout, target, &monitors);
                            assert_eq!(foretold, applied, "{fits:?} {target:?}");
                        }
                    }
                }
            }

            // Only in the bar does a monitor that is not connected count.
            let mut away = bar_layout("Reel EDM");
            away.placement.as_mut().unwrap().monitor = Some("Away".to_owned());
            let absent = (RowMode::Bar, Applied::MonitorAbsent);
            assert_eq!(apply_outcome(&away, false, Launch, &monitors), absent);
            away.fits = Fits::Both;
            let in_window = (RowMode::Window, Applied::Done);
            assert_eq!(apply_outcome(&away, false, Launch, &monitors), in_window);
            assert_eq!(apply_outcome(&away, true, Launch, &monitors), absent);
            away.fits = Fits::Window;
            assert_eq!(apply_outcome(&away, true, Launch, &monitors), in_window);
            assert_eq!(apply_outcome(&away, true, InUse, &monitors), absent);
        }

        #[test]
        fn ids_are_fresh_and_popouts_docked() {
            let mut settings = UiSettings::default();
            let old_next = settings.visuals.next_id;
            let mut layout = bar_layout("Reel EDM");
            // Ids the settings already use, and one twice, as a hand edit may leave.
            for (instance, id) in layout.row.instances.iter_mut().zip([1, 7, 7]) {
                instance.id = InstanceId(id);
                instance.popout = PopoutWindowSettings {
                    width: 640,
                    height: 360,
                    popped_out: true,
                };
            }

            apply_layout(&mut settings, &layout, ApplyTarget::InUse, &[]);

            let ids = all_ids(&settings);
            assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
            let bar = &settings.visuals.bar.instances;
            assert_eq!(bar.len(), layout.row.instances.len());
            for instance in bar {
                assert!(instance.id.0 >= old_next, "{:?}", instance.id);
                assert!(instance.id.0 < settings.visuals.next_id);
                assert!(!instance.popout.popped_out);
                assert_eq!((instance.popout.width, instance.popout.height), (640, 360));
            }
        }

        #[test]
        fn instances_that_leave_feed_last_settings() {
            let mut settings = UiSettings::default();
            let tuned = VisualConfig::Spectrum(SpectrumSettings {
                bar_count: 32,
                ..Default::default()
            });
            assert_ne!(tuned, VisualConfig::default_for(VisualKind::Spectrum));
            let spectrum = settings
                .visuals
                .bar
                .instances
                .iter_mut()
                .find(|instance| instance.kind == VisualKind::Spectrum)
                .unwrap();
            spectrum.config = tuned;
            let mut layout = bar_layout("Reel EDM");
            layout
                .row
                .instances
                .retain(|instance| instance.kind != VisualKind::Spectrum);

            apply_layout(&mut settings, &layout, ApplyTarget::InUse, &[]);

            assert!(
                (settings.visuals.bar.instances.iter())
                    .all(|instance| instance.kind != VisualKind::Spectrum)
            );
            let last = settings.visuals.last_settings.get(&VisualKind::Spectrum);
            assert_eq!(last, Some(&tuned));
            let base = settings
                .visuals
                .base_config(RowMode::Bar, VisualKind::Spectrum);
            assert_eq!(base, tuned);
        }

        /// The window row of `settings` as `apply_layout` leaves it for `layout`.
        fn applied_window(settings: &mut UiSettings, layout: &Layout) -> VisualRow {
            let result = apply_layout(settings, layout, ApplyTarget::InUse, &[]);
            assert_eq!(result, (RowMode::Window, Applied::Done));
            settings.visuals.window.clone()
        }

        fn config_of(row: &VisualRow, kind: VisualKind) -> VisualConfig {
            row.first_of(kind).unwrap().config
        }

        #[test]
        fn default_keeps_each_type_once_with_its_settings() {
            let mut settings = window_mode();
            let bar_before = settings.visuals.bar.clone();
            let row = &mut settings.visuals.window;
            row.instances.reverse();
            row.instances.retain(|i| i.kind != VisualKind::Waveform);
            let spectrum = row
                .instances
                .iter_mut()
                .find(|i| i.kind == VisualKind::Spectrum)
                .unwrap();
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
            let next = settings.visuals.next_id;

            let row = applied_window(&mut settings, &default_layout());

            let kinds: Vec<_> = row.instances.iter().map(|i| i.kind).collect();
            assert_eq!(kinds, DEFAULT_ORDER);
            assert!(row.instances.iter().all(|i| i.enabled && i.width.is_none()));
            let spectrum = row.first_of(VisualKind::Spectrum).unwrap();
            let popout = spectrum.popout;
            assert_eq!(
                (popout.width, popout.height, popout.popped_out),
                (640, 360, false)
            );
            // The copy was the first instance of its type, so its settings carry over.
            let stereometer = config_of(&row, VisualKind::Stereometer);
            assert_eq!(stereometer, VisualConfig::Stereometer(tuned));
            let waveform = config_of(&row, VisualKind::Waveform);
            assert_eq!(waveform, VisualConfig::default_for(VisualKind::Waveform));
            assert!(row.instances.iter().all(|i| i.id.0 >= next));
            assert_eq!(settings.visuals.bar, bar_before);
        }

        #[test]
        fn default_brings_a_removed_type_back_with_its_settings() {
            let mut settings = window_mode();
            let tuned = StereometerSettings {
                mode: StereometerMode::DotCloud,
                ..Default::default()
            };
            let visuals = &mut settings.visuals;
            let stereometer = (visuals.window.instances.iter_mut())
                .find(|i| i.kind == VisualKind::Stereometer)
                .unwrap();
            stereometer.config = VisualConfig::Stereometer(tuned);
            let id = stereometer.id;
            visuals.remove(RowMode::Window, id).unwrap();

            let row = applied_window(&mut settings, &default_layout());

            let back = row.first_of(VisualKind::Stereometer).unwrap();
            assert_ne!(back.id, id);
            assert_eq!(back.config, VisualConfig::Stereometer(tuned));
            // A type never seen starts from the defaults.
            let mut fresh = window_mode();
            let instances = &mut fresh.visuals.window.instances;
            instances.retain(|i| i.kind != VisualKind::Loudness);
            let row = applied_window(&mut fresh, &default_layout());
            let loudness = config_of(&row, VisualKind::Loudness);
            assert_eq!(loudness, VisualConfig::default_for(VisualKind::Loudness));
        }

        #[test]
        fn default_mirrored_is_default_reversed() {
            let mirrored = (builtin::all().iter())
                .find(|layout| layout.name.key() == "default mirrored")
                .unwrap();
            let tuned = |settings: &mut UiSettings| {
                let row = &mut settings.visuals.window;
                row.instances.reverse();
                let first = row.instances.first_mut().unwrap();
                first.config = VisualConfig::Stereometer(StereometerSettings {
                    mode: StereometerMode::DotCloud,
                    ..Default::default()
                });
                first.kind = VisualKind::Stereometer;
            };
            let (mut one, mut two) = (window_mode(), window_mode());
            tuned(&mut one);
            tuned(&mut two);

            let plain = applied_window(&mut one, &default_layout());
            let reversed = applied_window(&mut two, mirrored);

            let kinds = |row: &VisualRow| row.instances.iter().map(|i| i.kind).collect::<Vec<_>>();
            let mut backwards = kinds(&reversed);
            backwards.reverse();
            assert_eq!(kinds(&plain), backwards);
            for &kind in VisualKind::ALL {
                assert_eq!(config_of(&plain, kind), config_of(&reversed, kind));
            }
        }

        #[test]
        fn a_partial_built_in_inherits_from_one_source_per_type() {
            let template_popout = PopoutWindowSettings {
                width: 500,
                height: 300,
                popped_out: true,
            };
            let source_popout = PopoutWindowSettings {
                width: 640,
                height: 360,
                popped_out: true,
            };
            let instance = |id, kind, enabled, config| VisualInstance {
                enabled,
                config,
                popout: source_popout,
                ..VisualInstance::new(InstanceId(id), kind)
            };
            let template_instance = |kind| VisualInstance {
                popout: template_popout,
                ..VisualInstance::new(InstanceId(0), kind)
            };
            let template = VisualRow {
                instances: vec![
                    template_instance(VisualKind::Stereometer),
                    template_instance(VisualKind::Stereometer),
                    template_instance(VisualKind::Spectrum),
                ],
            };
            let named = |value: Value| value.as_object().unwrap().clone();
            let layout = Layout {
                name: LayoutName::new("Partial").unwrap(),
                fits: Fits::Both,
                placement: None,
                category: Some(Category::Overview),
                named: Some(NamedFields(vec![
                    named(json!({"mode": "dot_cloud"})),
                    named(json!({})),
                    named(json!({"bar_count": 32})),
                ])),
                row: template,
            };
            let stereo = |flip, scale, mode| StereometerSettings {
                flip,
                scale,
                mode,
                ..Default::default()
            };
            let source = stereo(
                false,
                StereometerScale::Scaled,
                StereometerMode::DotCloudBands,
            );
            let tuned_spectrum = SpectrumSettings {
                show_grid: false,
                bar_count: 48,
                ..Default::default()
            };
            let spectrum = |enabled| {
                let config = VisualConfig::Spectrum(tuned_spectrum);
                instance(9, VisualKind::Spectrum, enabled, config)
            };
            let stereometer = |id, enabled, settings| {
                let config = VisualConfig::Stereometer(settings);
                instance(id, VisualKind::Stereometer, enabled, config)
            };

            // The expected stereometer settings and pop-out size for each source.
            let linear = stereo(
                true,
                StereometerScale::Linear,
                StereometerMode::DotCloudBands,
            );
            let cases: [(&str, Vec<VisualInstance>, Option<_>, _, _); 4] = [
                (
                    "the first shown one",
                    vec![
                        stereometer(20, false, linear),
                        stereometer(21, true, source),
                        spectrum(true),
                    ],
                    None,
                    source,
                    source_popout,
                ),
                (
                    "only a hidden one",
                    vec![
                        stereometer(20, false, linear),
                        instance(
                            8,
                            VisualKind::Loudness,
                            true,
                            VisualConfig::default_for(VisualKind::Loudness),
                        ),
                        spectrum(true),
                    ],
                    None,
                    linear,
                    source_popout,
                ),
                (
                    "a removed one",
                    vec![
                        instance(
                            8,
                            VisualKind::Loudness,
                            true,
                            VisualConfig::default_for(VisualKind::Loudness),
                        ),
                        spectrum(true),
                    ],
                    Some(VisualConfig::Stereometer(source)),
                    source,
                    template_popout,
                ),
                (
                    "nothing known",
                    vec![instance(
                        8,
                        VisualKind::Loudness,
                        true,
                        VisualConfig::default_for(VisualKind::Loudness),
                    )],
                    None,
                    StereometerSettings::default(),
                    template_popout,
                ),
            ];
            for (case, instances, last, inherited, popout) in cases {
                let mut settings = window_mode();
                settings.visuals.window.instances = instances;
                settings.visuals.last_settings.clear();
                if let Some(last) = last {
                    settings
                        .visuals
                        .last_settings
                        .insert(VisualKind::Stereometer, last);
                }
                let has_spectrum = settings.visuals.window.first_of(VisualKind::Spectrum);
                let inherited_spectrum = match has_spectrum {
                    Some(_) => tuned_spectrum,
                    None => SpectrumSettings::default(),
                };

                let row = applied_window(&mut settings, &layout);

                assert_eq!(row.instances.len(), 3, "{case}");
                let [zero, one, two] = &row.instances[..] else {
                    unreachable!()
                };
                let dot_cloud = StereometerSettings {
                    mode: StereometerMode::DotCloud,
                    ..inherited
                };
                assert_eq!(zero.config, VisualConfig::Stereometer(dot_cloud), "{case}");
                assert_eq!(one.config, VisualConfig::Stereometer(inherited), "{case}");
                let spectrum = SpectrumSettings {
                    bar_count: 32,
                    ..inherited_spectrum
                };
                assert_eq!(two.config, VisualConfig::Spectrum(spectrum), "{case}");
                for shown in [zero, one] {
                    let size = (shown.popout.width, shown.popout.height);
                    assert_eq!(size, (popout.width, popout.height), "{case}");
                    assert!(!shown.popout.popped_out, "{case}");
                }
            }
        }

        #[test]
        fn an_invalid_named_field_keeps_the_inherited_value() {
            let mut settings = window_mode();
            let tuned = SpectrumSettings {
                bar_count: 48,
                ..Default::default()
            };
            let spectrum = (settings.visuals.window.instances.iter_mut())
                .find(|i| i.kind == VisualKind::Spectrum)
                .unwrap();
            spectrum.config = VisualConfig::Spectrum(tuned);
            let layout = Layout {
                name: LayoutName::new("Partial").unwrap(),
                fits: Fits::Both,
                placement: None,
                category: Some(Category::Overview),
                named: Some(NamedFields(vec![
                    json!({"bar_count": "lots"}).as_object().unwrap().clone(),
                ])),
                row: VisualRow {
                    instances: vec![VisualInstance::new(InstanceId(0), VisualKind::Spectrum)],
                },
            };

            let row = applied_window(&mut settings, &layout);

            assert_eq!(
                config_of(&row, VisualKind::Spectrum),
                VisualConfig::Spectrum(tuned)
            );
        }

        #[test]
        fn every_named_field_of_a_built_in_takes_effect() {
            for layout in builtin::all() {
                let named = layout.named.as_ref().expect("a built-in names its fields");
                assert_eq!(named.0.len(), layout.row.instances.len(), "{}", layout.name);
                for (instance, fields) in layout.row.instances.iter().zip(&named.0) {
                    let base = VisualConfig::default_for(instance.kind);
                    let config = base.with_fields(fields, "test");
                    let value = serde_json::to_value(config).unwrap();
                    for (key, expected) in fields {
                        assert_eq!(&value[key], expected, "{} {key}", layout.name);
                    }
                }
            }
        }

        #[test]
        fn applying_writes_no_layout_file() {
            let dir = tempfile::tempdir().unwrap();
            let store = LayoutStore::new(dir.path());
            store.save(&bar_layout("Reel EDM")).unwrap();
            store.save(&bar_layout("Other")).unwrap();
            let snapshot = || {
                let files = files_in(&store.dir);
                let times: Vec<_> = files
                    .iter()
                    .map(|path| fs::metadata(path).unwrap().modified().unwrap())
                    .collect();
                (files, times)
            };
            let before = snapshot();

            let layout = store.find("reel edm").unwrap().layout;
            let mut settings = window_mode();
            for target in [ApplyTarget::InUse, ApplyTarget::Launch] {
                apply_layout(&mut settings, &layout, target, &connected(&["F24G3xTF"]));
            }

            assert_eq!(snapshot(), before);
            assert_eq!(files_in(dir.path()), std::slice::from_ref(&store.dir));
        }

        fn placement_of(settings: &UiSettings) -> (BarHeight, BarAlignment, Option<String>) {
            let bar = &settings.bar;
            (bar.height, bar.alignment, bar.monitor.clone())
        }

        #[test]
        fn a_snapshot_restores_row_and_placement() {
            let mut settings = bar_mode();
            settings.bar.monitor = Some("A".to_owned());
            let row = &mut settings.visuals.bar;
            row.instances.reverse();
            row.instances[0].width = WidthBasis::new(250.0);
            row.instances[1].enabled = false;
            let row_before = shape(&settings.visuals.bar);
            let placed_before = placement_of(&settings);
            let snapshot = RowSnapshot::take(&settings, RowMode::Bar);
            assert_eq!(snapshot.mode, RowMode::Bar);
            let window = RowSnapshot::take(&settings, RowMode::Window);
            assert_eq!(window.placement, None);

            let layout = bar_layout("Reel EDM");
            let monitors = connected(&["A", "F24G3xTF"]);
            apply_layout(&mut settings, &layout, ApplyTarget::InUse, &monitors);
            assert_ne!(placement_of(&settings), placed_before);
            assert_ne!(shape(&settings.visuals.bar), row_before);
            settings.bar.enabled = false;
            let window_row = settings.visuals.window.clone();

            let restored = snapshot.restore(&mut settings, &monitors);

            assert_eq!(restored, Applied::Done);
            assert_eq!(shape(&settings.visuals.bar), row_before);
            assert_eq!(placement_of(&settings), placed_before);
            assert!(!settings.bar.enabled, "the switch is not the snapshot's");
            assert_eq!(settings.visuals.window, window_row);

            // The saved monitor gone: the bar stays on the settings' own.
            settings.bar.enabled = true;
            apply_layout(&mut settings, &layout, ApplyTarget::InUse, &monitors);
            let elsewhere = connected(&["F24G3xTF"]);
            let restored = snapshot.restore(&mut settings, &elsewhere);
            assert_eq!(restored, Applied::MonitorAbsent);
            assert_eq!(settings.bar.monitor.as_deref(), Some("F24G3xTF"));
            let (height, alignment, _) = placed_before;
            assert_eq!(settings.bar.height, height);
            assert_eq!(settings.bar.alignment, alignment);
            assert_eq!(shape(&settings.visuals.bar), row_before);
            assert!(settings.bar.enabled);
        }
    }

    mod grouping {
        use super::*;

        #[test]
        fn grouping_puts_mine_first_then_categories_fitting_first() {
            let own = |name: &str, fits| LayoutEntry {
                layout: Layout {
                    fits,
                    ..bar_layout(name)
                },
                source: LayoutSource::Own(PathBuf::from(format!("{name}.json"))),
            };
            let built_ins: Vec<_> = (builtin::all().iter())
                .map(|layout| LayoutEntry {
                    layout: layout.clone(),
                    source: LayoutSource::BuiltIn,
                })
                .collect();
            let names = |groups: &[(LayoutGroup, Vec<&LayoutEntry>)]| {
                (groups.iter())
                    .map(|(group, members)| {
                        let names: Vec<_> =
                            members.iter().map(|e| e.layout.name.as_str()).collect();
                        (*group, names.join("|"))
                    })
                    .collect::<Vec<_>>()
            };
            let mut entries = built_ins.clone();
            entries.push(own("zeta", Fits::Window));
            entries.push(own("Alpha", Fits::Both));
            let groups = grouped(&entries, RowMode::Bar);
            let overview = LayoutGroup::Category(Category::Overview);
            let listed = names(&groups);
            assert_eq!(
                listed[..2],
                [
                    (LayoutGroup::Mine, "Alpha|zeta".to_owned()),
                    (overview, "Default|Default mirrored".to_owned()),
                ]
            );
            // Then the other categories, in their order, none of them empty.
            let categories: Vec<_> = groups[1..].iter().map(|(group, _)| *group).collect();
            let in_order: Vec<_> = (Category::ALL.iter())
                .map(|c| LayoutGroup::Category(*c))
                .filter(|g| categories.contains(g))
                .collect();
            assert_eq!(categories, in_order);
            assert!(groups.iter().all(|(_, members)| !members.is_empty()));
            assert_eq!(LayoutGroup::Mine.label(), "My layouts");
            assert_eq!(overview.label(), "Overview");
            let groups = grouped(&built_ins, RowMode::Bar);
            assert!(groups.iter().all(|(group, _)| *group != LayoutGroup::Mine));
            // In the window, the one made for it comes first.
            let groups = grouped(&entries, RowMode::Window);
            assert_eq!(groups[0].1[0].layout.name.as_str(), "Alpha");
            assert_eq!(groups[0].1[1].layout.name.as_str(), "zeta");
            let mut entries = vec![own("a", Fits::Bar), own("b", Fits::Window)];
            entries.reverse();
            let groups = grouped(&entries, RowMode::Window);
            assert_eq!(names(&groups), [(LayoutGroup::Mine, "b|a".to_owned())]);
        }
    }

    mod dice {
        use super::*;

        fn entry(name: &str, fits: Fits, source: LayoutSource) -> LayoutEntry {
            let layout = Layout {
                fits,
                ..bar_layout(name)
            };
            LayoutEntry { layout, source }
        }

        fn built_in(name: &str, fits: Fits) -> LayoutEntry {
            entry(name, fits, LayoutSource::BuiltIn)
        }

        fn picked(
            entries: &[LayoutEntry],
            mode: RowMode,
            shown: Option<&str>,
            roll: u64,
        ) -> Option<String> {
            let shown = shown.map(|name| LayoutName::new(name).unwrap());
            let entry = super::super::dice(entries, mode, shown.as_ref(), roll)?;
            Some(entry.layout.name.to_string())
        }

        #[test]
        fn the_dice_picks_a_fitting_built_in_never_the_one_shown() {
            let own = LayoutSource::Own(PathBuf::from("d.json"));
            let entries = [
                built_in("A", Fits::Both),
                built_in("B", Fits::Bar),
                built_in("C", Fits::Window),
                entry("D", Fits::Both, own),
            ];
            for roll in 0..10 {
                let got = picked(&entries, RowMode::Bar, Some(" a "), roll);
                assert_eq!(got.as_deref(), Some("B"), "{roll}");
            }
            let first = picked(&entries, RowMode::Bar, None, 0);
            let second = picked(&entries, RowMode::Bar, None, 1);
            assert_eq!(first.as_deref(), Some("A"));
            assert_eq!(second.as_deref(), Some("B"));
            for roll in 0..10 {
                for shown in [None, Some("A"), Some("B"), Some("D")] {
                    for mode in [RowMode::Bar, RowMode::Window] {
                        let got = picked(&entries, mode, shown, roll);
                        assert_ne!(got.as_deref(), Some("D"));
                    }
                }
            }
        }

        #[test]
        fn the_dice_with_one_fitting_built_in_applies_it() {
            let entries = [built_in("A", Fits::Bar), built_in("C", Fits::Window)];
            let got = picked(&entries, RowMode::Bar, Some("A"), 7);
            assert_eq!(got.as_deref(), Some("A"));

            let own = LayoutSource::Own(PathBuf::from("d.json"));
            let entries = [built_in("C", Fits::Window), entry("D", Fits::Both, own)];
            assert_eq!(picked(&entries, RowMode::Bar, None, 0), None);
            assert_eq!(picked(&[], RowMode::Window, None, 3), None);
        }
    }
}
