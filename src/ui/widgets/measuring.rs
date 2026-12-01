// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! A renderer for tests that lays widgets out without a GPU.

use iced::advanced::text::Renderer as TextRenderer;

/// A renderer that draws nothing but lays text out as the app's renderer does, with the
/// same paragraphs and fonts, so widgets can be laid out without a GPU.
pub(in crate::ui) struct Measuring;

impl iced::advanced::Renderer for Measuring {
    fn start_layer(&mut self, _bounds: iced::Rectangle) {}
    fn end_layer(&mut self) {}
    fn start_transformation(&mut self, _transformation: iced::Transformation) {}
    fn end_transformation(&mut self) {}
    fn reset(&mut self, _new_bounds: iced::Rectangle) {}
    fn fill_quad(
        &mut self,
        _quad: iced::advanced::renderer::Quad,
        _background: impl Into<iced::Background>,
    ) {
    }
    fn allocate_image(
        &mut self,
        _handle: &iced::advanced::image::Handle,
        callback: impl FnOnce(Result<iced::advanced::image::Allocation, iced::advanced::image::Error>)
        + Send
        + 'static,
    ) {
        callback(Err(iced::advanced::image::Error::Unsupported));
    }
}

impl TextRenderer for Measuring {
    type Font = iced::Font;
    type Paragraph = <iced::Renderer as TextRenderer>::Paragraph;
    type Editor = <iced::Renderer as TextRenderer>::Editor;

    const ICON_FONT: iced::Font = iced::Font::DEFAULT;
    const CHECKMARK_ICON: char = '0';
    const ARROW_DOWN_ICON: char = '0';
    const SCROLL_UP_ICON: char = '0';
    const SCROLL_DOWN_ICON: char = '0';
    const SCROLL_LEFT_ICON: char = '0';
    const SCROLL_RIGHT_ICON: char = '0';
    const ICED_LOGO: char = '0';

    fn default_font(&self) -> iced::Font {
        iced::Font::default()
    }

    fn default_size(&self) -> iced::Pixels {
        iced::Pixels(16.0)
    }

    fn fill_paragraph(
        &mut self,
        _: &Self::Paragraph,
        _: iced::Point,
        _: iced::Color,
        _: iced::Rectangle,
    ) {
    }

    fn fill_editor(
        &mut self,
        _: &Self::Editor,
        _: iced::Point,
        _: iced::Color,
        _: iced::Rectangle,
    ) {
    }

    fn fill_text(
        &mut self,
        _: iced::advanced::Text,
        _: iced::Point,
        _: iced::Color,
        _: iced::Rectangle,
    ) {
    }
}
