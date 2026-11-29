// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

use super::{Message, UiApp};
use crate::persistence::settings::{Snapshot, UiSettings};
use crate::ui::config::ConfigTab;
use crate::ui::settings::ActiveSettings;
use iced::Task;
use std::collections::BTreeSet;

impl UiApp {
    pub(super) fn apply_settings_changes(&mut self) -> Option<Task<Message>> {
        let mut tasks = Vec::new();
        // Committing a closing panel's palette can start a theme: a change applied in turn.
        while let Some((old, new)) = self.settings_handle.take_change() {
            tasks.push(self.apply_settings(&old, &new));
        }
        (!tasks.is_empty()).then(|| Task::batch(tasks))
    }

    fn apply_settings(&mut self, old: &Snapshot, new: &Snapshot) -> Task<Message> {
        let (was, now) = (&old.settings, &new.settings);
        if was.capture_config() != now.capture_config() {
            self.config_page.dispatch_capture_config();
        }
        if was.visual_frame_rate != now.visual_frame_rate {
            self.frames.borrow_mut().set_rate(now.visual_frame_rate);
        }
        if was.theme != now.theme {
            self.config_page.refresh_theme_choices();
        }
        #[cfg(windows)]
        if was.follow_fl_theme != now.follow_fl_theme {
            self.sync_fl_overlay();
        }
        if old.theme.background != new.theme.background || old.theme.recipe != new.theme.recipe {
            self.config_page.show_background();
        }
        // The other mode's row shares no instances with this one.
        let same_row = was.row_mode() == now.row_mode();
        let mut manager = self.visual_manager.borrow_mut();
        manager.apply_row(now.current_row(), same_row.then(|| was.current_row()));
        manager.apply_palettes(&new.theme, Some(&old.theme));
        drop(manager);
        let shown = |settings: &UiSettings| -> BTreeSet<_> {
            settings.current_row().shown().map(|i| i.id).collect()
        };
        if shown(was) != shown(now) {
            self.frames.borrow_mut().set_active(self.visuals_active());
        }
        Task::batch([
            self.sync_main_window(was, now),
            self.sync_visual_windows(was, now),
            self.sync_window_levels(was, now),
            self.sync_settings_panel(old, new),
        ])
    }

    fn sync_settings_panel(&mut self, old: &Snapshot, new: &Snapshot) -> Task<Message> {
        let row = new.settings.current_row();
        // A page whose instance left the row shown (the mode changed) moves to the first
        // instance of its type there.
        if let ConfigTab::Visual(id) = self.config_page.tab()
            && row.instance(id).is_none()
        {
            let kind = old.settings.current_row().instance(id).map(|i| i.kind);
            let moved = kind.and_then(|kind| row.first_of(kind));
            let tab = moved.map_or(ConfigTab::General, |instance| {
                ConfigTab::Visual(instance.id)
            });
            self.config_page.set_tab(tab);
            if let Some(config) = self.config_window {
                self.sync_visual_page(config);
            }
            return Task::none();
        }
        // A visual switched off keeps its page, where it can be switched back on.
        let Some((_, panel)) = &mut self.settings_window else {
            return Task::none();
        };
        let (id, kind) = (panel.id(), panel.kind());
        let config = row.instance(id).map(|instance| instance.config);
        // Outside palette changes win over unfinished panel edits
        if old.theme.palettes.get(&kind) == new.theme.palettes.get(&kind) {
            if Some(panel.config()) == config {
                return Task::none();
            }
            panel.commit_edits(&self.visual_manager, &self.settings_handle);
        }
        if let Some(reopened) = ActiveSettings::open(id, &self.settings_handle) {
            *panel = reopened;
        }
        Task::none()
    }
}
