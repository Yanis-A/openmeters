// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

#[cfg(target_os = "linux")]
pub mod pipewire;
#[cfg(target_os = "linux")]
pub use pipewire as capture;

#[cfg(windows)]
pub mod wasapi;
#[cfg(windows)]
pub use self::wasapi as capture;
