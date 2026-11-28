// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! The colour of FL Studio's top bar, read off the screen.
//!
//! Theme files only shift FL's skin, so the colour FL actually paints is
//! known once FL shows it. The commonest colour of the top strip of FL's
//! window, the empty part of its toolbar, is the background a matching theme
//! needs. FL paints that bar in child windows, which a capture of its main
//! window misses (it comes out near black), so the pixels are read off the
//! screen, once FL is checked to be what shows there.
#![allow(unsafe_code)]

use iced::Color;
use std::collections::HashMap;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GA_ROOT, GetAncestor, GetWindowRect, IsIconic, IsWindowVisible, WindowFromPoint,
};
use windows::core::{PCWSTR, w};

/// FL's top bar, in logical pixels.
const STRIP_HEIGHT: u32 = 36;

/// The commonest colour among 32-bit `0x__RRGGBB` pixels.
fn dominant(pixels: &[u32]) -> Option<Color> {
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for pixel in pixels {
        *counts.entry(pixel & 0x00FF_FFFF).or_default() += 1;
    }
    let (rgb, _) = counts
        .into_iter()
        .max_by_key(|&(rgb, count)| (count, rgb))?;
    let [_, r, g, b] = rgb.to_be_bytes();
    Some(Color::from_rgb8(r, g, b))
}

/// Whether FL's window is what shows at a few points of its top strip.
fn shows_at(window: HWND, rect: RECT, strip: i32) -> bool {
    let y = rect.top + strip / 2;
    let width = rect.right - rect.left;
    [1, 2, 3].into_iter().all(|quarter| {
        let point = POINT {
            x: rect.left + width * quarter / 4,
            y,
        };
        // SAFETY: plain queries; a stale handle only fails the comparison.
        unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) == window }
    })
}

/// Whether FL Studio's main window is open and not minimized, on any monitor.
pub(super) fn fl_open() -> bool {
    // SAFETY: plain queries; a missing window is just not open.
    unsafe {
        FindWindowW(w!("TFruityLoopsMainForm"), PCWSTR::null())
            .is_ok_and(|window| IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool())
    }
}

/// The empty toolbar colour of the running FL Studio, if its top bar is on screen.
pub(super) fn toolbar_color() -> Option<Color> {
    // SAFETY: every GDI object made here is released before returning; the
    // buffer holds the scan lines asked for.
    unsafe {
        let window = FindWindowW(w!("TFruityLoopsMainForm"), PCWSTR::null()).ok()?;
        if IsIconic(window).as_bool() {
            return None;
        }
        let mut rect = RECT::default();
        GetWindowRect(window, &mut rect).ok()?;
        let width = rect.right - rect.left;
        if width < 64 || rect.bottom - rect.top < 64 {
            return None;
        }
        let dpi = GetDpiForWindow(window).max(96);
        let strip = (STRIP_HEIGHT * dpi / 96) as i32;
        if !shows_at(window, rect, strip) {
            return None;
        }

        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, strip);
        let previous = SelectObject(memory, bitmap.into());
        let copied = BitBlt(
            memory,
            0,
            0,
            width,
            strip,
            Some(screen),
            rect.left,
            rect.top,
            SRCCOPY,
        );
        SelectObject(memory, previous);

        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: top-down rows.
                biHeight: -strip,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u32; (width * strip) as usize];
        let lines = GetDIBits(
            memory,
            bitmap,
            0,
            strip as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        if copied.is_err() || lines <= 0 {
            return None;
        }
        dominant(&pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::dominant;
    use iced::Color;

    #[test]
    fn the_commonest_colour_wins_and_alpha_is_ignored() {
        let pixels = [
            0xFF2B_3134,
            0x002B_3134,
            0xFF20_2629,
            0xFFFF_FFFF,
            0x802B_3134,
        ];
        assert_eq!(dominant(&pixels), Some(Color::from_rgb8(0x2B, 0x31, 0x34)));
        assert_eq!(dominant(&[]), None);
    }
}
