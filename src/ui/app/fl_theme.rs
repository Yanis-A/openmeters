// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! Follow FL Studio (Windows): watches FL Studio's active theme and whether FL
//! is open. While FL is open (not minimized, on any monitor), its theme shows
//! over the user's own; once FL is minimized or closed, the user's comes back.

use super::message::Message;
use crate::persistence::flstudio;
use std::time::Duration;

const POLL_INTERVAL: Duration = Duration::from_secs(2);
// FL writes its theme file before it repaints in the new colours.
const REPAINT_DELAY: Duration = Duration::from_millis(800);

pub(super) fn events(_: &()) -> async_channel::Receiver<Message> {
    let (sender, receiver) = async_channel::bounded(4);
    let spawned = std::thread::Builder::new()
        .name("openmeters-fl-theme".into())
        .spawn(move || {
            let mut last: Option<Vec<u8>> = None;
            let mut was_open: Option<bool> = None;
            while !sender.is_closed() {
                let open = super::fl_sample::fl_open();
                let active = flstudio::find().active;
                let text = active.as_ref().and_then(|path| std::fs::read(path).ok());
                // A new theme, or FL coming back up: read it, and FL's real top bar.
                let reopened = open && was_open == Some(false);
                if text.is_some() && (text != last || reopened || was_open.is_none()) {
                    let mut theme = active
                        .as_deref()
                        .and_then(|path| flstudio::load(path, super::FL_ACTIVE_THEME));
                    if open {
                        std::thread::sleep(REPAINT_DELAY);
                    }
                    if let (Some(theme), Some(color)) =
                        (theme.as_mut(), super::fl_sample::toolbar_color())
                    {
                        flstudio::set_background(theme, color);
                    }
                    if let Some(theme) = theme
                        && sender.send_blocking(Message::FlActiveTheme(theme)).is_err()
                    {
                        return;
                    }
                    last = text;
                }
                if was_open != Some(open) {
                    if sender.send_blocking(Message::FlPresence(open)).is_err() {
                        return;
                    }
                    was_open = Some(open);
                }
                std::thread::sleep(POLL_INTERVAL);
            }
        });
    if let Err(err) = spawned {
        tracing::error!("[ui] failed to start the FL Studio theme watcher: {err}");
    }
    receiver
}
