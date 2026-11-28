// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! FL Studio themes (Windows): finding them and turning one into a recipe.
//!
//! A `.flstheme` file is `key=value` lines. Colours are 32-bit integers read as
//! `0xAARRGGBB` ("Dark orange" decodes to orange, "Light cherry" to pink). The
//! file shifts FL's own skin rather than naming its panel colour, so the
//! background is FL's own blue-grey, dark or light from its `Lightness`.
//! (Tinting it with the accent turned an orange theme brown.)

use super::palette::ColorSetting;
use super::recipe::{RampStop, ThemeRecipe, ThemeStyle};
use super::theme::ThemeFile;
use iced::Color;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

const EXTENSION: &str = "flstheme";
/// The file FL Studio keeps the active theme in.
const CURRENT_STEM: &str = "__current";
const RAMP_STOPS: usize = 6;
// FL Studio's top bar when it cannot be read off FL's window: its dark
// themes' blue-grey, or its light themes' off-white.
const DARK_BASE: Color = Color::from_rgb8(0x2B, 0x31, 0x34);
const LIGHT_BASE: Color = Color::from_rgb8(0xF0, 0xF0, 0xF0);

fn parse(text: &str) -> HashMap<&str, &str> {
    text.lines()
        .filter_map(|line| line.trim_start_matches('\u{feff}').split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect()
}

fn color(values: &HashMap<&str, &str>, key: &str) -> Option<Color> {
    let value: i64 = values.get(key)?.parse().ok()?;
    let [_, r, g, b] = (value as u32).to_be_bytes();
    Some(Color::from_rgb8(r, g, b))
}

/// The intensity ramp: FL's waveform gradient when the theme has one, else its meter.
fn ramp(values: &HashMap<&str, &str>) -> Vec<RampStop> {
    let stop = |color: Color, position: f32| RampStop {
        position,
        color: color.into(),
    };
    let wave: Option<Vec<RampStop>> = (0..RAMP_STOPS)
        .map(|i| {
            let position: f32 = values.get(format!("WaveSpc{i}").as_str())?.parse().ok()?;
            Some(stop(color(values, &format!("WaveClr{i}"))?, position))
        })
        .collect();
    wave.unwrap_or_else(|| {
        (0..RAMP_STOPS)
            .filter_map(|i| {
                let position = i as f32 / (RAMP_STOPS - 1) as f32;
                Some(stop(color(values, &format!("Meter{i}"))?, position))
            })
            .collect()
    })
}

/// A theme generated from an FL Studio theme file's text.
pub fn theme_from(text: &str, name: &str) -> Option<ThemeFile> {
    let values = parse(text);
    let accent = color(&values, "Selected")?;
    let light = values
        .get("Lightness")
        .and_then(|value| value.parse::<i32>().ok())
        .is_some_and(|lightness| lightness > 0);
    let background: ColorSetting = if light { LIGHT_BASE } else { DARK_BASE }.into();
    Some(ThemeFile {
        name: Some(name.to_owned()),
        author: Some("Imported from FL Studio".to_owned()),
        recipe: Some(ThemeRecipe {
            background,
            accent: accent.into(),
            accent2: color(&values, "Highlight").map(Into::into),
            style: ThemeStyle::Design,
            exceptions: Default::default(),
            ramp: ramp(&values),
        }),
        ..Default::default()
    })
}

/// FL Studio's themes on this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlThemes {
    /// The theme FL Studio uses now, from its newest version that names one.
    pub active: Option<PathBuf>,
    /// Saved, downloaded and shipped themes by name, first found first.
    pub saved: BTreeMap<String, PathBuf>,
}

struct Paths {
    shared: PathBuf,
    install: Option<PathBuf>,
}

fn paths(image_line: &RegKey) -> Paths {
    let shared_paths = image_line.open_subkey(r"Shared\Paths").ok();
    let value = |name: &str| -> Option<PathBuf> {
        let value: String = shared_paths.as_ref()?.get_value(name).ok()?;
        (!value.is_empty()).then(|| PathBuf::from(value))
    };
    let documents = std::env::var_os("USERPROFILE")
        .map(|home| PathBuf::from(home).join("Documents").join("Image-Line"));
    Paths {
        shared: value("Shared data")
            .or(documents)
            .unwrap_or_else(|| PathBuf::from("Image-Line")),
        install: value("Install path"),
    }
}

fn active_theme(image_line: &RegKey, shared: &Path) -> Option<PathBuf> {
    let mut versions: Vec<(u32, String)> = image_line
        .enum_keys()
        .flatten()
        .filter_map(|key| {
            let version = key.strip_prefix("FL Studio ")?.parse().ok()?;
            Some((version, key))
        })
        .collect();
    versions.sort_by_key(|(version, _)| std::cmp::Reverse(*version));
    versions.iter().find_map(|(_, key)| {
        let theme = image_line
            .open_subkey(format!(r"{key}\General\Theme"))
            .ok()?;
        let file: String = theme.get_value("ThemeFilename").ok()?;
        let path = shared.join(r"FL Studio\Settings\Themes").join(file);
        path.is_file().then_some(path)
    })
}

fn collect(dir: &Path, depth: usize, out: &mut BTreeMap<String, PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.is_dir() {
            if depth > 0 {
                collect(&path, depth - 1, out);
            }
            continue;
        }
        let stem = path.file_stem().and_then(|s| s.to_str());
        let is_theme = path.extension().is_some_and(|e| e == EXTENSION);
        if let Some(stem) = stem.filter(|stem| is_theme && *stem != CURRENT_STEM) {
            out.entry(stem.to_owned()).or_insert(path);
        }
    }
}

fn image_line() -> Option<RegKey> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Image-Line")
        .ok()
}

/// The theme FL Studio uses now: registry reads only, cheap enough to poll.
pub fn active() -> Option<PathBuf> {
    let image_line = image_line()?;
    active_theme(&image_line, &paths(&image_line).shared)
}

/// Looks for FL Studio's themes, in the folders its registry entries name.
pub fn find() -> FlThemes {
    let Some(image_line) = image_line() else {
        return FlThemes::default();
    };
    let Paths { shared, install } = paths(&image_line);
    let mut saved = BTreeMap::new();
    collect(&shared.join(r"FL Studio\Settings\Themes"), 2, &mut saved);
    collect(&shared.join(r"Downloads\Themes"), 2, &mut saved);
    if let Some(install) = install {
        collect(&install.join(r"Artwork\Themes"), 2, &mut saved);
    }
    FlThemes {
        active: active_theme(&image_line, &shared),
        saved,
    }
}

/// Sets the background of an imported theme, e.g. to the colour FL Studio shows.
pub fn set_background(theme: &mut ThemeFile, color: Color) {
    if let Some(recipe) = &mut theme.recipe {
        recipe.background = color.into();
    }
}

/// Reads and converts one theme file.
pub fn load(path: &Path, name: &str) -> Option<ThemeFile> {
    let bytes = std::fs::read(path).ok()?;
    theme_from(&String::from_utf8_lossy(&bytes), name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK_ORANGE: &str = "\u{feff}Hue=0\nLightness=-150\nSelected=-488906\nHighlight=-11962378\nMeter0=-16041558\nMeter1=-1\nMeter2=-1\nMeter3=-1\nMeter4=-1\nMeter5=-1\n";

    #[test]
    fn colors_read_as_argb() {
        let values = parse(DARK_ORANGE);
        assert_eq!(
            color(&values, "Selected"),
            Some(Color::from_rgb8(0xF8, 0x8A, 0x36))
        );
    }

    #[test]
    fn a_dark_theme_becomes_a_dark_design_recipe() {
        let theme = theme_from(DARK_ORANGE, "Dark orange").unwrap();
        let recipe = theme.recipe.unwrap();
        assert_eq!(recipe.style, ThemeStyle::Design);
        assert!(Color::from(recipe.background).r < 0.2);
        assert_eq!(recipe.ramp.len(), RAMP_STOPS);
        assert_eq!(recipe.ramp[5].position, 1.0);
    }

    #[test]
    fn the_waveform_gradient_wins_over_the_meter() {
        let mut text = String::from("Selected=-1\nLightness=152\n");
        for i in 0..RAMP_STOPS {
            text.push_str(&format!(
                "WaveClr{i}=-16777216\nWaveSpc{i}={}\n",
                i as f32 * 0.2
            ));
            text.push_str(&format!("Meter{i}=-1\n"));
        }
        let recipe = theme_from(&text, "x").unwrap().recipe.unwrap();
        assert!(Color::from(recipe.background).r > 0.8);
        assert_eq!(Color::from(recipe.ramp[0].color), Color::BLACK);
        assert!((recipe.ramp[4].position - 0.8).abs() < 1e-6);
    }

    #[test]
    fn a_file_without_a_selection_colour_is_no_theme() {
        assert!(theme_from("Hue=0\n", "x").is_none());
    }
}
