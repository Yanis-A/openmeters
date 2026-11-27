// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! Theme recipes: a few colours a whole theme is generated from.
//!
//! Colours play different roles. Intensity ramps (spectrogram, spectrum),
//! bands (low / mid / high) and signals (loudness danger, correlation) carry
//! audio meaning; the rest is decor. The `audio` style keeps those meanings
//! in their conventional colours and dresses only the decor; the `design`
//! style uses the theme's own colours only (background, accents, and the
//! light or dark far end), keeping quiet / loud and the three bands apart.
//! The danger colour is the one exception: a warning must stand out.

use super::palette::{ColorSetting, PaletteSettings};
use crate::domain::visuals::VisualKind;
use crate::util::color::{lerp_color, to_hsv, with_alpha};
use crate::visuals::palettes::Palette;
use iced::Color;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

crate::macros::choice_enum!(
    #[derive(Default)]
    pub enum ThemeStyle {
        #[default]
        Audio => "Audio",
        Design => "Design",
    }
);

impl ThemeStyle {
    fn other(self) -> Self {
        match self {
            Self::Audio => Self::Design,
            Self::Design => Self::Audio,
        }
    }
}

/// One stop of a custom intensity ramp, from 0 (quiet) to 1 (loud).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RampStop {
    pub position: f32,
    pub color: ColorSetting,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeRecipe {
    pub background: ColorSetting,
    pub accent: ColorSetting,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent2: Option<ColorSetting>,
    #[serde(default)]
    pub style: ThemeStyle,
    /// Visuals that take the other style.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub exceptions: BTreeSet<VisualKind>,
    /// A ramp to use in the design style instead of the accent's, e.g. from FL Studio.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ramp: Vec<RampStop>,
}

// Conventional heat ramp for light backgrounds: loud gets darker, not whiter.
const HEAT_ON_LIGHT: [Color; 5] = [
    Color::TRANSPARENT,
    Color::from_rgb8(0xFF, 0xD0, 0x40),
    Color::from_rgb8(0xFF, 0x60, 0x20),
    Color::from_rgb8(0xC0, 0x10, 0x40),
    Color::from_rgb8(0x30, 0x00, 0x50),
];
const DANGER: Color = Color::from_rgb8(0xFF, 0x5C, 0x4F);
const DANGER_NEAR_RED: Color = Color::from_rgb8(0xFF, 0xD2, 0x3F);

/// Relative luminance, 0 (black) to 1 (white).
fn luminance(color: Color) -> f32 {
    let linear = |c: f32| {
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
}

fn is_light(color: Color) -> bool {
    luminance(color) > 0.4
}

// `to_hsv` gives hue in turns (0..1).
fn hue_degrees(color: Color) -> f32 {
    to_hsv(color, [0.0; 3])[0] * 360.0
}

fn hue_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

/// The colours a recipe resolves to, shared by every visual.
struct Ink {
    background: Color,
    accent: Color,
    accent2: Option<Color>,
    /// The far end from the background: near white on dark, near black on light.
    ink: Color,
    light: bool,
}

impl Ink {
    fn new(recipe: &ThemeRecipe) -> Self {
        let background: Color = recipe.background.into();
        let accent: Color = recipe.accent.into();
        let light = is_light(background);
        let extreme = if light { Color::BLACK } else { Color::WHITE };
        Self {
            background,
            accent,
            accent2: recipe.accent2.map(Into::into),
            ink: lerp_color(extreme, accent, 0.08),
            light,
        }
    }

    fn tint(&self, t: f32) -> Color {
        lerp_color(self.background, self.ink, t)
    }

    /// Whether `colors` keep moving away from the background, quiet to loud.
    fn rises(&self, colors: &[Color]) -> bool {
        const TOLERANCE: f32 = 0.02;
        colors.windows(2).all(|pair| {
            let (a, b) = (luminance(pair[0]), luminance(pair[1]));
            if self.light {
                b <= a + TOLERANCE
            } else {
                b >= a - TOLERANCE
            }
        })
    }

    /// Quiet to loud: background, then accents, then ink; lightness keeps rising.
    /// A custom ramp (FL Studio's waveform colours) is used only if it rises too:
    /// one that turns pale halfway hides the difference between quiet and loud.
    fn ramp(&self, recipe: &ThemeRecipe) -> [Color; 5] {
        if !recipe.ramp.is_empty() {
            let at = |t: f32| sample(&recipe.ramp, t);
            let positions = Palette::for_kind(VisualKind::Spectrogram).default_positions;
            let custom: [Color; 5] = std::array::from_fn(|i| match i {
                0 => Color::TRANSPARENT,
                _ => at(positions[i]),
            });
            if self.rises(&custom[1..]) {
                return custom;
            }
        }
        let second = self
            .accent2
            .unwrap_or_else(|| lerp_color(self.accent, self.ink, 0.55));
        // Whichever accent sits nearer the background comes first, so the ramp keeps rising.
        let (near, far) = if (luminance(self.accent) > luminance(second)) == self.light {
            (self.accent, second)
        } else {
            (second, self.accent)
        };
        [
            Color::TRANSPARENT,
            lerp_color(self.background, near, 0.4),
            near,
            far,
            self.ink,
        ]
    }

    /// Low, mid and high from the theme's own colours: the accents and the far end,
    /// or, with one accent, a deep and a full accent and the far end.
    fn bands(&self) -> [Color; 3] {
        let second = self
            .accent2
            .unwrap_or_else(|| lerp_color(self.background, self.accent, 0.55));
        [self.accent, second, self.ink]
    }

    /// A warning colour that never blends into the accent.
    fn danger(&self) -> Color {
        let saturation = to_hsv(self.accent, [0.0; 3])[1];
        if saturation > 0.2 && hue_distance(hue_degrees(self.accent), hue_degrees(DANGER)) < 30.0 {
            DANGER_NEAR_RED
        } else {
            DANGER
        }
    }
}

/// The colour of a custom ramp at `t`.
fn sample(stops: &[RampStop], t: f32) -> Color {
    let mut stops: Vec<RampStop> = stops.to_vec();
    stops.sort_by(|a, b| a.position.total_cmp(&b.position));
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
        return Color::TRANSPARENT;
    };
    if t <= first.position {
        return first.color.into();
    }
    stops
        .windows(2)
        .find(|pair| t <= pair[1].position)
        .map_or(last.color.into(), |pair| {
            let span = (pair[1].position - pair[0].position).max(f32::EPSILON);
            let local = (t - pair[0].position) / span;
            lerp_color(pair[0].color.into(), pair[1].color.into(), local)
        })
}

/// The colours of `kind` in `style`, in its palette's order; `None` keeps its defaults.
fn colors(
    recipe: &ThemeRecipe,
    ink: &Ink,
    kind: VisualKind,
    style: ThemeStyle,
) -> Option<Vec<Color>> {
    let design = style == ThemeStyle::Design;
    let ramp = if design {
        Some(ink.ramp(recipe))
    } else {
        ink.light.then_some(HEAT_ON_LIGHT)
    };
    let bands = design.then(|| ink.bands());
    let defaults = Palette::for_kind(kind).defaults;
    Some(match kind {
        VisualKind::Spectrogram => ramp?.to_vec(),
        VisualKind::Spectrum => {
            let ramp = ramp.unwrap_or_else(|| std::array::from_fn(|i| defaults[i]));
            let mut colors = ramp.to_vec();
            colors.push(ink.ink);
            colors
        }
        VisualKind::Waveform => bands?.to_vec(),
        VisualKind::Oscilloscope => {
            let second = ink.accent2.unwrap_or(ink.accent);
            vec![ink.accent, second]
        }
        VisualKind::Stereometer => {
            let [low, mid, high] = bands.unwrap_or_else(|| [defaults[5], defaults[6], defaults[7]]);
            let (positive, negative) = if design {
                (ink.accent, ink.danger())
            } else {
                (defaults[3], defaults[4])
            };
            vec![
                ink.accent,
                ink.tint(0.06),
                ink.tint(0.5),
                positive,
                negative,
                low,
                mid,
                high,
                with_alpha(ink.tint(0.5), 0.25),
            ]
        }
        VisualKind::Loudness => {
            let [low, mid, high] = if design {
                [
                    lerp_color(ink.background, ink.accent, 0.55),
                    ink.accent,
                    ink.bands()[2],
                ]
            } else {
                [defaults[1], defaults[2], defaults[3]]
            };
            vec![
                ink.tint(0.08),
                low,
                mid,
                high,
                if design { ink.danger() } else { DANGER },
                ink.ink,
                with_alpha(ink.tint(0.7), 0.88),
            ]
        }
    })
}

/// The background and per-visual palettes a recipe generates.
pub fn generate(recipe: &ThemeRecipe) -> (ColorSetting, BTreeMap<VisualKind, PaletteSettings>) {
    let ink = Ink::new(recipe);
    let palettes = VisualKind::ALL
        .iter()
        .filter_map(|&kind| {
            let style = if recipe.exceptions.contains(&kind) {
                recipe.style.other()
            } else {
                recipe.style
            };
            let colors = colors(recipe, &ink, kind, style)?;
            let palette = Palette::for_kind(kind);
            PaletteSettings::from_state(&palette, &colors, &[], &[]).map(|p| (kind, p))
        })
        .collect();
    (recipe.background, palettes)
}

fn recipe(background: u32, accent: u32, accent2: Option<u32>, style: ThemeStyle) -> ThemeRecipe {
    let color = |rgb: u32| {
        let [_, r, g, b] = rgb.to_be_bytes();
        ColorSetting::from(Color::from_rgb8(r, g, b))
    };
    ThemeRecipe {
        background: color(background),
        accent: color(accent),
        accent2: accent2.map(color),
        style,
        exceptions: BTreeSet::new(),
        ramp: Vec::new(),
    }
}

/// Ready-made themes, by name.
pub fn presets() -> Vec<(&'static str, ThemeRecipe)> {
    use ThemeStyle::{Audio, Design};
    vec![
        ("Light", recipe(0xF4F4F2, 0x2F6FDE, None, Audio)),
        (
            "Midnight blue",
            recipe(0x0B1220, 0x4DA3FF, Some(0x9B7BFF), Design),
        ),
        ("Mono", recipe(0x000000, 0xE6E6E6, None, Design)),
        ("Blush", recipe(0xFFF7FA, 0xFF4F9A, None, Design)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lightness(color: Color) -> f32 {
        luminance(color)
    }

    #[test]
    fn design_ramps_rise_in_lightness_on_dark_and_fall_on_light() {
        for (name, recipe) in presets()
            .into_iter()
            .filter(|(_, r)| r.style == ThemeStyle::Design)
        {
            let ink = Ink::new(&recipe);
            let ramp = ink.ramp(&recipe);
            let steps: Vec<f32> = ramp[1..].iter().copied().map(lightness).collect();
            let rising = steps.windows(2).all(|w| w[1] >= w[0] - 0.02);
            let falling = steps.windows(2).all(|w| w[1] <= w[0] + 0.02);
            assert!(
                if ink.light { falling } else { rising },
                "{name}: {steps:?}"
            );
        }
    }

    #[test]
    fn design_bands_use_only_the_theme_colours() {
        let ink = Ink::new(&presets()[1].1);
        let [low, mid, high] = ink.bands();
        assert_eq!((low, Some(mid), high), (ink.accent, ink.accent2, ink.ink));
        assert!(low != mid && mid != high && low != high);
    }

    #[test]
    fn a_custom_ramp_that_turns_pale_midway_gives_way() {
        let stop = |position, rgb: u32| {
            let [_, r, g, b] = rgb.to_be_bytes();
            RampStop {
                position,
                color: Color::from_rgb8(r, g, b).into(),
            }
        };
        // FL Studio's Sytrus waveform colours: near white at 47 %, then darker.
        let mut sytrus = recipe(0x2B3134, 0xFDA73F, Some(0x3FA7FD), ThemeStyle::Design);
        sytrus.ramp = vec![
            stop(0.0, 0x47207F),
            stop(0.15, 0x6774C9),
            stop(0.3, 0x8B8BE0),
            stop(0.475, 0xCAF1F1),
            stop(0.9, 0xA0B581),
            stop(1.0, 0x916069),
        ];
        let ink = Ink::new(&sytrus);
        let ramp = ink.ramp(&sytrus);
        assert!(ink.rises(&ramp[1..]));
        assert_eq!(ramp[4], ink.ink);
    }

    #[test]
    fn danger_moves_off_a_red_accent() {
        let red = recipe(0x000000, 0xFF3030, None, ThemeStyle::Design);
        assert_eq!(Ink::new(&red).danger(), DANGER_NEAR_RED);
        let blue = recipe(0x000000, 0x3060FF, None, ThemeStyle::Design);
        assert_eq!(Ink::new(&blue).danger(), DANGER);
    }

    #[test]
    fn audio_style_on_dark_keeps_conventional_ramps_and_bands() {
        let audio = recipe(0x101010, 0x40C0FF, None, ThemeStyle::Audio);
        let (_, palettes) = generate(&audio);
        assert!(!palettes.contains_key(&VisualKind::Spectrogram));
        assert!(!palettes.contains_key(&VisualKind::Waveform));
        assert!(palettes.contains_key(&VisualKind::Oscilloscope));
    }

    #[test]
    fn exceptions_take_the_other_style() {
        let mut design = recipe(0x101010, 0x40C0FF, None, ThemeStyle::Design);
        assert!(generate(&design).1.contains_key(&VisualKind::Spectrogram));
        design.exceptions.insert(VisualKind::Spectrogram);
        assert!(!generate(&design).1.contains_key(&VisualKind::Spectrogram));
    }

    #[test]
    fn every_generated_palette_fits_its_visual() {
        for (_, recipe) in presets() {
            for (kind, palette) in generate(&recipe).1 {
                let stops = palette.stops().count();
                assert!(
                    stops == 0 || stops == Palette::for_kind(kind).defaults.len(),
                    "{kind:?}"
                );
            }
        }
    }

    #[test]
    fn custom_ramps_are_sampled_between_stops() {
        let stop = |position, rgb: u32| {
            let [_, r, g, b] = rgb.to_be_bytes();
            RampStop {
                position,
                color: Color::from_rgb8(r, g, b).into(),
            }
        };
        let stops = [stop(0.0, 0x000000), stop(1.0, 0xFFFFFF)];
        let middle = sample(&stops, 0.5);
        assert!((middle.r - 0.5).abs() < 0.01);
        assert_eq!(sample(&stops, 2.0), Color::WHITE);
    }
}
