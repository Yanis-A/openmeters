// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

use iced::border::Border;
use iced::theme::palette::{self, Extended};
use iced::widget::{button, container, slider, text};
use iced::{Background, Color, Theme};

use crate::util::color::{lerp_color, with_alpha};
use crate::visuals::render::common::border_color;

pub use crate::visuals::palettes::{BG_BASE, Palette, background};

pub const SMALL_TEXT_SIZE: f32 = 11.0;
pub const BODY_TEXT_SIZE: f32 = 13.0;
pub const TITLE_TEXT_SIZE: f32 = 15.0;
pub const CONTROL_GAP: f32 = 8.0;
pub const SECTION_GAP: f32 = 12.0;

const TEXT_PRIMARY: Color = Color::from_rgba(0.902, 0.910, 0.925, 1.0);
const TEXT_DARK: Color = Color::from_rgba(0.10, 0.10, 0.10, 1.0);

const ACCENT_PRIMARY: Color = Color::from_rgba(0.157, 0.157, 0.157, 1.0);
const ACCENT_SUCCESS: Color = Color::from_rgba(0.478, 0.557, 0.502, 1.0);
const ACCENT_DANGER: Color = Color::from_rgba(0.557, 0.478, 0.478, 1.0);

// The settings window: soft charcoal, lighter cards, off-white text, a muted
// grey for secondary text and a light neutral grey to mark what is selected or
// on, rather than pure black and white, which tired the eye.
const TOOL_THEME: &str = "OpenMeters Settings";
const TOOL_BACKGROUND: Color = Color::from_rgb8(0x1C, 0x1D, 0x21);
const TOOL_SURFACE: Color = Color::from_rgb8(0x26, 0x28, 0x2D);
const TOOL_TEXT: Color = Color::from_rgb8(0xE4, 0xE6, 0xEB);
const TOOL_MUTED: Color = Color::from_rgb8(0x9A, 0xA0, 0xA8);
const TOOL_ACCENT: Color = Color::from_rgb8(0xC4, 0xC8, 0xCE);
const TOOL_RADIUS: f32 = 6.0;

/// Fallback, visual and tool window themes. The settings window keeps its own
/// neutral look whatever the theme, so it always reads clearly.
pub fn window_themes(background: Color) -> [Theme; 3] {
    [theme(BG_BASE), theme(background), tool_theme()]
}

fn tool_theme() -> Theme {
    let palette = palette::Palette {
        background: TOOL_BACKGROUND,
        text: TOOL_TEXT,
        primary: TOOL_ACCENT,
        success: ACCENT_SUCCESS,
        warning: ACCENT_SUCCESS,
        danger: ACCENT_DANGER,
    };
    Theme::custom_with_fn(TOOL_THEME, palette, |base| {
        let mut extended = Extended::generate(base);
        extended.background.weak.color = TOOL_SURFACE;
        extended.background.weak.text = TOOL_TEXT;
        // Notes, headings and chips read in this; generated, it was near the background.
        extended.secondary.weak.text = TOOL_MUTED;
        extended
    })
}

/// Rounded corners in the settings window; the meters keep square ones.
fn radius(theme: &Theme) -> f32 {
    if theme.to_string() == TOOL_THEME {
        TOOL_RADIUS
    } else {
        0.0
    }
}

/// The window behind the cards.
pub fn page_container(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style::default()
        .background(palette.background.base.color)
        .color(palette.background.base.text)
}

fn theme(background: Color) -> Theme {
    Theme::custom_with_fn("OpenMeters Monochrome", palette(background), |base| {
        let mut extended = Extended::generate(base);
        extended.background.weak = extended.background.neutral;
        extended
    })
}

fn readable_text(background: Color) -> Color {
    if palette::is_dark(background) {
        TEXT_PRIMARY
    } else {
        TEXT_DARK
    }
}

fn palette(background: Color) -> palette::Palette {
    palette::Palette {
        background,
        text: readable_text(background),
        primary: ACCENT_PRIMARY,
        success: ACCENT_SUCCESS,
        warning: ACCENT_SUCCESS,
        danger: ACCENT_DANGER,
    }
}

pub fn border(theme: &Theme, emphasized: bool) -> Border {
    let width = if radius(theme) > 0.0 && !emphasized {
        0
    } else {
        1
    };
    Border::default()
        .color(border_color(theme, emphasized))
        .width(width)
        .rounded(radius(theme))
}

pub fn button_style(theme: &Theme, selected: bool, status: button::Status) -> button::Style {
    use button::Status::{Hovered, Pressed};
    let palette = theme.extended_palette();
    let base = if selected {
        palette.primary.base.color
    } else if radius(theme) > 0.0 {
        // Raised off the card, so a button reads as one without a border.
        lerp_color(
            palette.background.weak.color,
            palette.background.base.text,
            0.08,
        )
    } else {
        palette.background.weak.color
    };
    let background = if status == Hovered {
        palette::deviate(base, 0.05)
    } else {
        base
    };
    button::Style {
        text_color: readable_text(background),
        border: border(theme, status == Pressed),
        ..button::Style::default().with_background(background)
    }
}

pub fn weak_container(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style::default()
        .background(palette.background.weak.color)
        .color(palette.background.base.text)
        .border(border(theme, false))
}

/// An entry of the right-click menu: flat until hovered.
pub fn menu_item_style(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let highlight = |amount| {
        lerp_color(
            palette.background.weak.color,
            palette.background.base.text,
            amount,
        )
    };
    let background = match status {
        button::Status::Hovered => Some(highlight(0.10)),
        button::Status::Pressed => Some(highlight(0.16)),
        _ => None,
    };
    button::Style {
        background: background.map(Background::Color),
        text_color: palette.background.base.text,
        border: Border::default().rounded(radius(theme)),
        ..button::Style::default()
    }
}

pub const PAGE_TITLE_SIZE: f32 = 22.0;

/// The settings window's sidebar: a full-height panel a shade darker than the page.
pub fn sidebar_panel(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style::default()
        .background(lerp_color(
            palette.background.base.color,
            Color::BLACK,
            0.22,
        ))
        .color(palette.background.base.text)
}

/// A sidebar entry: plain text, a soft fill when hovered or selected.
pub fn sidebar_item(theme: &Theme, selected: bool, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let panel = lerp_color(palette.background.base.color, Color::BLACK, 0.22);
    let lift = |amount| lerp_color(panel, palette.background.base.text, amount);
    let background = match (selected, status) {
        (true, _) => Some(lift(0.09)),
        (false, button::Status::Hovered) => Some(lift(0.05)),
        (false, button::Status::Pressed) => Some(lift(0.07)),
        _ => None,
    };
    let text_color = if selected {
        palette.background.base.text
    } else {
        palette.secondary.weak.text
    };
    button::Style {
        background: background.map(Background::Color),
        text_color,
        border: Border::default().rounded(radius(theme)),
        ..button::Style::default()
    }
}

/// The thin bar marking the selected sidebar entry: a hairline, softer than the text.
pub fn sidebar_marker(theme: &Theme, selected: bool) -> container::Style {
    let style = container::Style::default().border(Border::default().rounded(1));
    if selected {
        style.background(with_alpha(
            theme.extended_palette().primary.base.color,
            0.75,
        ))
    } else {
        style
    }
}

/// One row of a list: every other one slightly lighter, to follow a line across.
pub fn stripe(theme: &Theme, lit: bool) -> container::Style {
    let palette = theme.extended_palette();
    let style = container::Style::default().border(Border::default().rounded(radius(theme)));
    if lit {
        style.background(lerp_color(
            palette.background.weak.color,
            palette.background.base.text,
            0.04,
        ))
    } else {
        style
    }
}

/// A key or gesture, like a key on a keyboard.
pub fn keycap(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style::default()
        .background(palette.background.base.color)
        .color(palette.background.base.text)
        .border(
            Border::default()
                .color(border_color(theme, true))
                .width(1)
                .rounded(radius(theme)),
        )
}

/// The right-click menu's frame.
pub fn menu_container(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style::default()
        .background(palette.background.weak.color)
        .color(palette.background.base.text)
        .border(
            Border::default()
                .color(border_color(theme, true))
                .width(1)
                .rounded(radius(theme)),
        )
}

pub fn section_header_style(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let background = match status {
        button::Status::Hovered => Some(palette::deviate(palette.background.weak.color, 0.04)),
        button::Status::Pressed => Some(palette::deviate(palette.background.weak.color, 0.08)),
        _ => None,
    };
    button::Style {
        background: background.map(Background::Color),
        text_color: palette.background.base.text,
        ..button::Style::default()
    }
}

pub fn section_mark(theme: &Theme, expanded: bool) -> container::Style {
    let color = if expanded {
        theme.extended_palette().background.base.text
    } else {
        border_color(theme, true)
    };
    container::Style::default().background(color)
}

pub fn divider(theme: &Theme) -> container::Style {
    container::Style::default().background(border_color(theme, false))
}

pub fn chip(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style::default()
        .background(palette.background.base.color)
        .color(palette.secondary.weak.text)
        .border(border(theme, false))
}

pub fn weak_text_style(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.extended_palette().secondary.weak.text),
    }
}

pub fn resize_overlay(theme: &Theme) -> container::Style {
    let background = theme.extended_palette().background.base;
    container::Style::default()
        .background(with_alpha(background.color, 0.7))
        .color(background.text)
}

pub fn slider_style(theme: &Theme, status: slider::Status) -> slider::Style {
    let palette = theme.extended_palette();

    let track = lerp_color(palette.background.base.color, Color::WHITE, 0.16);
    let filled = lerp_color(palette.primary.base.color, Color::WHITE, 0.10);

    slider::Style {
        rail: slider::Rail {
            backgrounds: (Background::Color(filled), Background::Color(track)),
            border: border(theme, false),
            width: 2.0,
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 7.0 },
            background: Background::Color(filled),
            border_color: border_color(theme, status != slider::Status::Active),
            border_width: 1.0,
        },
    }
}
