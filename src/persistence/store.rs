// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

use super::{
    document::Document,
    schema::UiSettings,
    theme::{ThemeChoice, ThemeFile, ThemeName, ThemeStore},
    watch,
};
use crate::util::{Notifier, set_if_changed};
use std::{
    cell::{Ref, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};
use tracing::warn;

#[cfg(windows)]
pub(crate) fn config_dir() -> PathBuf {
    // %APPDATA%\Sightline Meters, the roaming per-user settings folder.
    let roaming = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::home_dir().map(|home| home.join("AppData").join("Roaming")))
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = roaming.join("Sightline Meters");
    // Builds named OpenMeters kept their settings in %APPDATA%\openmeters.
    if let Err(err) = adopt_settings(&roaming.join("openmeters"), &dir) {
        warn!("[settings] could not copy the OpenMeters settings: {err}");
    }
    dir
}

/// Copies the settings folder `old` (its files and folders, such as themes)
/// to `new` when `new` does not exist yet. `old` stays as it was.
#[cfg_attr(not(windows), allow(dead_code))]
fn adopt_settings(old: &std::path::Path, new: &std::path::Path) -> std::io::Result<()> {
    if new.exists() || !old.is_dir() {
        return Ok(());
    }
    // Copied aside first, so an interrupted copy never looks like settings.
    let staging = new.with_extension("partial");
    let _ = std::fs::remove_dir_all(&staging);
    copy_dir(old, &staging)?;
    std::fs::rename(&staging, new)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn config_dir() -> PathBuf {
    // XDG: an empty or relative value is invalid and means unset.
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::home_dir().map(|home| home.join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("openmeters")
}

#[derive(Clone)]
pub struct Snapshot {
    pub settings: UiSettings,
    pub theme: ThemeFile,
}

pub struct SettingsManager {
    pub data: UiSettings,
    theme: ThemeFile,
    // What the running app shows; edits and reloads move `data` and `theme` ahead of it.
    applied: Snapshot,
    changed: bool,
    // Edits that changed the settings, for tests that count writes.
    #[cfg(test)]
    writes: usize,
    document: Document<UiSettings>,
    theme_document: Option<Document<ThemeFile>>,
    // A theme shown over the user's own without replacing it, e.g. FL Studio's
    // while FL is open. Never saved.
    overlay: Option<ThemeFile>,
    theme_store: ThemeStore,
    file_changes: Notifier,
    // The folder `settings.json` is in, which holds the themes and layouts too.
    config_dir: PathBuf,
}

fn open_theme(
    store: &ThemeStore,
    changes: &Notifier,
    name: Option<&ThemeName>,
) -> (Option<Document<ThemeFile>>, ThemeFile) {
    let Some(name) = name else {
        return (None, ThemeFile::default());
    };
    let path = store.path(name);
    let (document, theme) = Document::open(path.clone(), changes);
    // A ready-made theme has no file until it is edited, which saves a copy.
    if theme.is_none()
        && std::fs::symlink_metadata(&path).is_err()
        && let Some(preset) = ThemeFile::preset(name)
    {
        return (None, preset);
    }
    if theme.is_none() {
        warn!(
            "[settings] showing built-in colors for theme {:?}",
            name.as_str()
        );
    }
    (Some(document), theme.unwrap_or_default())
}

impl SettingsManager {
    fn load_from_dir(dir: &Path) -> Self {
        let theme_store = ThemeStore::new(dir);
        let file_changes = Notifier::default();
        let (document, data) = Document::open(dir.join("settings.json"), &file_changes);
        let data: UiSettings = data.unwrap_or_default();
        let (theme_document, theme) = open_theme(&theme_store, &file_changes, data.theme.as_ref());
        Self {
            applied: Snapshot {
                settings: data.clone(),
                theme: theme.resolved(),
            },
            data,
            theme,
            changed: false,
            #[cfg(test)]
            writes: 0,
            document,
            theme_document,
            overlay: None,
            theme_store,
            file_changes,
            config_dir: dir.to_owned(),
        }
    }

    /// The folder the settings are read from and saved to.
    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    pub fn themes(&self) -> Vec<ThemeChoice> {
        self.theme_store.list()
    }
    /// `None` while the theme is built in.
    pub fn active_theme(&self) -> Option<&ThemeName> {
        self.data.theme.as_ref()
    }
    pub fn theme(&self) -> &ThemeFile {
        &self.theme
    }
    /// The theme as the visuals show it, with its recipe's palettes generated.
    pub fn resolved_theme(&self) -> ThemeFile {
        self.shown_theme().resolved()
    }
    /// Whether a theme shows over the user's own (FL Studio's, while FL is open).
    pub fn overlay_active(&self) -> bool {
        self.overlay.is_some()
    }
    fn shown_theme(&self) -> &ThemeFile {
        self.overlay.as_ref().unwrap_or(&self.theme)
    }

    fn edit(&mut self, edit: impl FnOnce(&mut UiSettings)) {
        let before = self.data.clone();
        edit(&mut self.data);
        if self.data != before {
            self.changed = true;
            self.document.save(&self.data, true);
            #[cfg(test)]
            {
                self.writes += 1;
            }
            self.follow_theme();
        }
    }

    fn observe(&mut self, observe: impl Fn(&mut UiSettings)) {
        observe(&mut self.applied.settings);
        let before = self.data.clone();
        observe(&mut self.data);
        if self.data != before {
            self.document.save(&self.data, false);
        }
    }

    fn edit_theme(&mut self, edit: impl Fn(&mut ThemeFile)) {
        self.change_theme(edit, true);
    }

    /// `shown`: the app already shows the edit, so it is no change to apply.
    fn change_theme(&mut self, edit: impl Fn(&mut ThemeFile), shown: bool) {
        let mut theme = self.theme.clone();
        edit(&mut theme);
        if theme == self.theme {
            return;
        }
        // Under an overlay, the user's theme changes out of sight: nothing shown moves.
        if shown && self.overlay.is_none() {
            edit(&mut self.applied.theme);
        } else {
            self.changed = true;
        }
        if let Some(document) = &mut self.theme_document {
            // An edit is not consent to replace a theme file that failed to load.
            document.save(&theme, false);
            self.theme = theme;
            return;
        }
        // Edits to the built-in theme start a new one once it is saved.
        let name = self.theme_store.next_auto_name();
        let (mut document, _) = Document::open(self.theme_store.path(&name), &self.file_changes);
        theme.name = Some(name.to_string());
        if !document.write(&theme, false) {
            theme.name = None;
            self.theme = theme;
            return;
        }
        self.applied.theme.name.clone_from(&theme.name);
        self.theme_document = Some(document);
        self.theme = theme;
        self.edit(|data| data.theme = Some(name));
    }

    fn save_theme_as(&mut self, name: ThemeName) {
        let path = self.theme_store.path(&name);
        let mut opened = None;
        // The active file may hold outside edits not reloaded yet; they must not become the base.
        let (document, replaced) = match &mut self.theme_document {
            Some(active) if active.path() == path => (active, None),
            _ => {
                let (document, stored) = Document::open(path, &self.file_changes);
                (opened.insert(document), Some(stored.unwrap_or_default()))
            }
        };
        let mut theme = self.theme.clone();
        if let Some(replaced) = replaced {
            (theme.name, theme.author) = (replaced.name, replaced.author);
        }
        theme.name.get_or_insert_with(|| name.to_string());
        // Naming the file is consent to replace contents that failed to load.
        if !document.write(&theme, true) {
            return;
        }
        if let Some(document) = opened {
            self.theme_document = Some(document);
        }
        self.changed |= set_if_changed(&mut self.theme, theme);
        self.edit(|data| data.theme = Some(name));
    }

    /// Writes `theme` as theme `name`, unless that file already holds it, and makes it active.
    fn import_theme(&mut self, name: ThemeName, mut theme: ThemeFile) {
        let path = self.theme_store.path(&name);
        let (mut document, stored) = Document::open(path, &self.file_changes);
        theme.name = Some(name.to_string());
        // Naming the file is consent to replace it, as when saving a theme under a name.
        if stored.as_ref() != Some(&theme) && !document.write(&theme, true) {
            return;
        }
        self.theme_document = Some(document);
        self.changed |= set_if_changed(&mut self.theme, theme);
        self.edit(|data| data.theme = Some(name));
    }

    fn follow_theme(&mut self) {
        let name = self.data.theme.as_ref();
        let path = name.map(|name| self.theme_store.path(name));
        if self.theme_document.as_ref().map(Document::path) == path.as_deref() {
            return;
        }
        let (document, theme) = open_theme(&self.theme_store, &self.file_changes, name);
        self.theme_document = document;
        self.changed |= set_if_changed(&mut self.theme, theme);
    }

    /// Whether the settings changed on disk (not the theme).
    fn reload(&mut self) -> bool {
        let mut settings_changed = false;
        if let Some(settings) = self.document.reload() {
            settings_changed = set_if_changed(&mut self.data, settings);
            self.changed |= settings_changed;
            self.follow_theme();
        }
        if let Some(theme) = self.theme_document.as_mut().and_then(Document::reload) {
            self.changed |= set_if_changed(&mut self.theme, theme);
        }
        settings_changed
    }

    fn take_change(&mut self) -> Option<(Snapshot, Snapshot)> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        let current = Snapshot {
            settings: self.data.clone(),
            theme: self.shown_theme().resolved(),
        };
        Some((
            std::mem::replace(&mut self.applied, current.clone()),
            current,
        ))
    }
}

#[derive(Clone)]
pub struct SettingsHandle(Rc<RefCell<SettingsManager>>);

impl SettingsHandle {
    pub fn load_and_watch() -> Self {
        let dir = config_dir();
        let handle = Self::load_from(&dir);
        let themes = handle.0.borrow().theme_store.dir().to_owned();
        watch::start([dir, themes], handle.file_changes());
        handle
    }

    pub(crate) fn load_from(dir: &Path) -> Self {
        Self(Rc::new(RefCell::new(SettingsManager::load_from_dir(dir))))
    }

    pub fn borrow(&self) -> Ref<'_, SettingsManager> {
        self.0.borrow()
    }

    pub fn edit(&self, edit: impl FnOnce(&mut UiSettings)) {
        self.0.borrow_mut().edit(edit);
    }

    /// How many edits have changed the settings so far.
    #[cfg(test)]
    pub fn writes(&self) -> usize {
        self.0.borrow().writes
    }

    /// Records what the running app already shows, like a window's size. Runs twice.
    pub fn observe(&self, observe: impl Fn(&mut UiSettings)) {
        self.0.borrow_mut().observe(observe);
    }

    /// Saves an edit the app already shows to the active theme, starting a new theme if it
    /// is built in. Runs twice.
    pub fn edit_theme(&self, edit: impl Fn(&mut ThemeFile)) {
        self.0.borrow_mut().edit_theme(edit);
    }

    /// Changes the active theme's recipe, which the app then regenerates and shows.
    /// Starts a new theme if the active one is built in. Runs twice.
    pub fn edit_recipe(&self, edit: impl Fn(&mut ThemeFile)) {
        self.0.borrow_mut().change_theme(edit, false);
    }

    /// Saves the active theme's colors as theme `name`, keeping that file's name and author,
    /// and makes it active.
    pub fn save_theme_as(&self, name: ThemeName) {
        self.0.borrow_mut().save_theme_as(name);
    }

    /// Shows `theme` over the user's own, or the user's own again with `None`.
    pub fn set_overlay(&self, theme: Option<ThemeFile>) {
        let mut manager = self.0.borrow_mut();
        if manager.overlay != theme {
            manager.overlay = theme;
            manager.changed = true;
        }
    }

    /// Saves `theme` as theme `name` and makes it active, as an import does.
    pub fn import_theme(&self, name: ThemeName, theme: ThemeFile) {
        self.0.borrow_mut().import_theme(name, theme);
    }

    /// Adopts edits made outside since the last reload or save; whether the settings
    /// (not the theme) changed by it.
    pub fn reload(&self) -> bool {
        self.0.borrow_mut().reload()
    }

    /// What the app last applied and what it should show now, after any change.
    pub fn take_change(&self) -> Option<(Snapshot, Snapshot)> {
        self.0.borrow_mut().take_change()
    }

    pub fn file_changes(&self) -> Notifier {
        self.0.borrow().file_changes.clone()
    }

    pub fn flush(&self) {
        let mut manager = self.0.borrow_mut();
        manager.document.flush();
        manager.theme_document.iter_mut().for_each(Document::flush);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn settings_from_an_openmeters_build_are_copied_once() {
        let root = tempfile::tempdir().unwrap();
        let (old, new) = (
            root.path().join("openmeters"),
            root.path().join("Sightline Meters"),
        );
        std::fs::create_dir_all(old.join("themes")).unwrap();
        std::fs::write(old.join("settings.json"), "{}").unwrap();
        std::fs::write(old.join("themes").join("Mine.json"), "{}").unwrap();

        super::adopt_settings(&old, &new).unwrap();
        assert!(new.join("settings.json").is_file());
        assert!(new.join("themes").join("Mine.json").is_file());
        assert!(old.join("settings.json").is_file(), "the old folder stays");
        assert!(!new.with_extension("partial").exists());

        // Once the new folder exists, its settings win.
        std::fs::write(new.join("settings.json"), "{\"kept\": true}").unwrap();
        super::adopt_settings(&old, &new).unwrap();
        assert!(
            std::fs::read_to_string(new.join("settings.json"))
                .unwrap()
                .contains("kept")
        );

        // Nothing to adopt: nothing is created.
        let fresh = root.path().join("fresh");
        super::adopt_settings(&root.path().join("missing"), &fresh).unwrap();
        assert!(!fresh.exists());
    }

    use super::*;
    use crate::persistence::{document::Stored, schema::VisualFrameRate};
    use std::fs;

    fn json(path: &Path) -> serde_json::Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    fn theme_file(path: &Path) -> ThemeFile {
        ThemeFile::from_json_lossy(&fs::read(path).unwrap()).unwrap()
    }

    fn active(manager: &SettingsManager) -> Option<&str> {
        manager.active_theme().map(ThemeName::as_str)
    }

    fn theme_changed(manager: &mut SettingsManager) -> bool {
        manager.reload();
        let change = manager.take_change();
        change.is_some_and(|(old, new)| old.theme != new.theme)
    }

    #[test]
    fn theme_edits_start_auto_themes_and_outside_edits_win() {
        let dir = tempfile::tempdir().unwrap();
        let themes = dir.path().join("themes");
        let path = themes.join("default-custom-2.json");
        let mut manager = SettingsManager::load_from_dir(dir.path());

        // A theme that cannot be saved does not become active.
        fs::write(&themes, "").unwrap();
        manager.edit_theme(|theme| theme.author = Some("Unsaved".into()));
        assert_eq!(active(&manager), None);
        fs::remove_file(&themes).unwrap();
        fs::create_dir(&themes).unwrap();
        fs::write(themes.join("default-custom.json"), "{}").unwrap();

        // An edit that changes nothing starts no theme.
        manager.edit_theme(|theme| theme.background = None);
        assert_eq!(active(&manager), None);
        manager.edit_theme(|theme| theme.author = Some("OpenMeters".into()));
        assert_eq!(active(&manager), Some("default-custom-2"));
        assert_eq!(&theme_file(&path), manager.theme());
        assert!(!theme_changed(&mut manager));

        // An outside edit wins over an app edit saved before the reload.
        let mut outside = json(&path);
        outside["name"] = "External".into();
        fs::write(&path, outside.to_string()).unwrap();
        manager.edit_theme(|theme| theme.author = Some("Edited".into()));
        manager.theme_document.as_mut().unwrap().flush();
        assert_eq!(json(&path), outside);
        // The refused save asks for a reload, even without a file watcher.
        assert!(manager.file_changes.receiver().try_recv().is_ok());
        assert!(theme_changed(&mut manager));
        assert_eq!(manager.theme().name.as_deref(), Some("External"));
        assert_eq!(manager.theme().author.as_deref(), Some("OpenMeters"));
        assert!(!theme_changed(&mut manager));

        // Edits never replace invalid contents; they stay until fixed or removed.
        fs::write(&path, "{ \"name\": ").unwrap();
        assert!(!theme_changed(&mut manager));
        assert_eq!(manager.theme().name.as_deref(), Some("External"));
        manager.edit_theme(|theme| theme.author = Some("Unsaved".into()));
        assert_eq!(fs::read(&path).unwrap(), b"{ \"name\": ");

        fs::remove_file(&path).unwrap();
        assert!(!theme_changed(&mut manager));
        manager.edit_theme(|theme| theme.author = Some("Recreated".into()));
        manager.theme_document.as_mut().unwrap().flush();
        assert_eq!(&theme_file(&path), manager.theme());
        assert_eq!(manager.theme().name.as_deref(), Some("External"));
    }

    #[test]
    fn broken_themes_show_built_in_colors_and_save_as_keeps_the_target_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let themes = dir.path().join("themes");
        fs::create_dir_all(&themes).unwrap();
        fs::write(themes.join("broken.json"), "{").unwrap();
        fs::create_dir(themes.join("unwritable.json")).unwrap();
        let kept = themes.join("kept.json");
        fs::write(&kept, r#"{"name":"Kept","author":"Someone"}"#).unwrap();
        let mut manager = SettingsManager::load_from_dir(dir.path());

        manager.edit(|s| s.theme = ThemeName::new("broken"));
        assert_eq!(manager.theme(), &ThemeFile::default());
        manager.edit_theme(|theme| theme.background = Some(iced::Color::WHITE.into()));
        assert_eq!(fs::read(themes.join("broken.json")).unwrap(), b"{");
        manager.save_theme_as(ThemeName::new("unwritable").unwrap());
        assert_eq!(active(&manager), Some("broken"));
        manager.save_theme_as(ThemeName::new(" kept ").unwrap());
        assert_eq!(active(&manager), Some("kept"));
        let saved = theme_file(&kept);
        assert_eq!(saved.name.as_deref(), Some("Kept"));
        assert_eq!(saved.author.as_deref(), Some("Someone"));
        assert_eq!(saved.background, Some(iced::Color::WHITE.into()));
        assert_eq!(&saved, manager.theme());
    }

    #[test]
    fn saving_requires_a_valid_load_or_explicit_change() {
        let window = serde_json::json!({"width":949,"height":514});
        for (original, can_save, decorations) in [
            (None, true, false),
            (Some(br#"{"decorations":true}"#.as_slice()), true, true),
            (Some(b"{ malformed settings"), false, false),
            (Some(b"\xff\xfe"), false, false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            if let Some(original) = original {
                fs::write(&path, original).unwrap();
            }
            let handle = SettingsHandle::load_from(dir.path());
            handle.edit(|s| s.decorations = decorations);
            assert!(handle.take_change().is_none());
            handle.observe(|s| s.main_window.width = 949);
            handle.observe(|s| s.main_window.height = 514);
            handle.flush();
            if can_save {
                assert_eq!(json(&path)["main_window"], window);
            } else {
                assert_eq!(fs::read(&path).unwrap(), original.unwrap());
            }

            handle.edit(|s| s.decorations = !decorations);
            handle.flush();
            assert_eq!(json(&path)["decorations"], !decorations);
            assert_eq!(json(&path)["main_window"], window);

            handle.observe(|s| s.main_window.height = 515);
            handle.flush();
            assert_eq!(json(&path)["main_window"]["height"], 515);
        }
    }

    #[test]
    fn outside_edits_win_over_unsaved_changes_and_pending_saves() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut manager = SettingsManager::load_from_dir(dir.path());
        manager.edit(|s| s.decorations = true);
        assert!(manager.take_change().is_some());
        manager.document.flush();
        manager.reload();
        assert!(manager.take_change().is_none());

        let theme = ThemeFile {
            author: Some("Elsewhere".into()),
            ..Default::default()
        };
        fs::create_dir_all(dir.path().join("themes")).unwrap();
        let theme_json = serde_json::to_string(&theme).unwrap();
        fs::write(dir.path().join("themes/elsewhere.json"), theme_json).unwrap();
        let mut outside = json(&path);
        outside["visual_frame_rate"] = "fps30".into();
        outside["theme"] = "elsewhere".into();
        manager.edit(|s| s.bar.enabled = false);
        fs::write(&path, outside.to_string()).unwrap();
        manager.document.flush();
        assert_eq!(json(&path), outside);
        assert!(theme_changed(&mut manager));
        assert_eq!(manager.theme(), &theme);
        assert_eq!(manager.data.visual_frame_rate, VisualFrameRate::Fps30);
        assert!(manager.data.bar.enabled);

        outside["visual_frame_rate"] = "fps120".into();
        manager.edit(|s| s.visual_frame_rate = VisualFrameRate::Fps60);
        fs::write(&path, outside.to_string()).unwrap();
        manager.reload();
        manager.document.flush();
        assert_eq!(manager.data.visual_frame_rate, VisualFrameRate::Fps120);
        assert_eq!(json(&path), outside);

        // Saves requested before invalid contents arrived must not replace them either.
        manager.observe(|s| s.main_window.height = 300);
        fs::write(&path, "{").unwrap();
        manager.reload();
        manager.document.flush();
        assert_eq!(fs::read(&path).unwrap(), b"{");
        assert_eq!(manager.data.visual_frame_rate, VisualFrameRate::Fps120);
        manager.observe(|s| s.main_window.width = 640);
        manager.document.flush();
        assert_eq!(fs::read(&path).unwrap(), b"{");
        manager.edit(|s| s.decorations = false);
        manager.document.flush();
        assert_eq!(json(&path)["main_window"]["width"], 640);

        manager.edit(|s| s.decorations = true);
        fs::remove_file(&path).unwrap();
        manager.document.flush();
        assert_eq!(json(&path)["decorations"], true);
    }
}

#[cfg(test)]
mod overlay_tests {
    use super::*;

    #[test]
    fn an_overlay_shows_over_the_theme_without_replacing_it() {
        let dir = tempfile::tempdir().unwrap();
        let handle = SettingsHandle::load_from(dir.path());
        let overlay = ThemeFile {
            background: Some(iced::Color::WHITE.into()),
            ..Default::default()
        };

        handle.set_overlay(Some(overlay.clone()));
        let (_, shown) = handle.take_change().unwrap();
        assert_eq!(shown.theme.background, overlay.background);
        assert!(handle.borrow().data.theme.is_none());
        assert!(handle.borrow().theme().background.is_none());

        handle.set_overlay(None);
        let (_, shown) = handle.take_change().unwrap();
        assert_eq!(shown.theme.background, None);
        assert!(handle.take_change().is_none());
    }
}
