// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

// Release builds on Windows are GUI apps: no console window next to the meters.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod cli;
mod domain;
mod dsp;
mod infra;
mod macros;
mod meter;
mod persistence;
#[cfg(windows)]
mod single_instance;
mod ui;
mod util;
mod visuals;

use cli::LaunchCode;
use infra::capture::AudioBackend;
use persistence::layouts::LayoutStore;
use persistence::settings::SettingsHandle;
use std::{cell::RefCell, process::ExitCode, rc::Rc};
use tracing::{error, info};
use tracing_subscriber::{EnvFilter, fmt};
use ui::UiConfig;

fn main() -> ExitCode {
    // A bad command line ends the launch before anything else.
    let request = match cli::parse(std::env::args_os()) {
        Ok(request) => request,
        Err(message) => {
            eprintln!("{message}");
            return LaunchCode::BadUsage.into();
        }
    };
    let env_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("openmeters=info"));
    if let Err(err) = fmt()
        .with_env_filter(env_filter)
        .with_target(false)
        .compact()
        .try_init()
    {
        eprintln!("[telemetry] failed to initialise tracing subscriber: {err}");
    }
    info!("Sightline Meters (based on OpenMeters) starting up");
    // The layout is looked up before the instance is claimed: an unknown name opens no
    // window and contacts no running instance.
    let launch = match request.layout {
        Some(name) => {
            let layouts = LayoutStore::new(&persistence::config_dir());
            if layouts.find(&name).is_none() {
                eprintln!("{}", cli::unknown_layout_message(&name));
                return LaunchCode::UnknownLayout.into();
            }
            Some((name, layouts))
        }
        None => None,
    };
    // Held until the end, after the settings are saved. Another instance is brought to the
    // front by a plain launch; a layout asked for is handed over to it without the focus.
    #[cfg(windows)]
    let Some(_instance) = single_instance::claim(launch.is_none()) else {
        let Some((name, _)) = &launch else {
            return ExitCode::SUCCESS;
        };
        let code = single_instance::hand_over(name);
        // The layout's file went since it was looked up.
        if code == LaunchCode::UnknownLayout {
            eprintln!("{}", cli::unknown_layout_message(name));
        }
        return code.into();
    };

    let settings_handle = SettingsHandle::load_and_watch();
    let capture_config = settings_handle.borrow().data.capture_config();
    let (mut backend, capture, audio) = match AudioBackend::start(capture_config) {
        Ok(backend) => backend,
        Err(err) => {
            error!("[capture] failed to start audio capture backend: {err}");
            return LaunchCode::StartFailed.into();
        }
    };
    // A first launch: the layout is in the settings before the first frame.
    let mut start_note = None;
    if let Some((name, layouts)) = &launch {
        let connected = ui::connected_monitors();
        match cli::prepare_launch(&settings_handle, layouts, name, &connected) {
            Ok(note) => start_note = note,
            Err(code) => {
                // The layout's file went since it was looked up.
                if code == LaunchCode::UnknownLayout {
                    eprintln!("{}", cli::unknown_layout_message(name));
                }
                backend.shutdown();
                return code.into();
            }
        }
    }
    let ui_config = UiConfig {
        capture,
        audio: Rc::new(RefCell::new(Some(audio))),
        settings_handle: settings_handle.clone(),
        start_note,
    };
    let exit_code = match ui::run(ui_config) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            error!("[ui] failed: {err}");
            LaunchCode::StartFailed.into()
        }
    };
    tracing::debug!("[ui] closed; saving settings");
    settings_handle.flush();
    tracing::debug!("[settings] saved; stopping audio");
    backend.shutdown();
    exit_code
}
