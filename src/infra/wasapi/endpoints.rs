// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! Audio endpoints and application sessions, as seen by WASAPI.

use super::{ApplicationView, CaptureView, DynError};
use crate::domain::routing::StreamIdentity;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use wasapi::{Device, DeviceEnumerator, Direction, SessionState};

// Deep enough for browsers and launchers, short enough to stop on pid cycles.
const MAX_ANCESTRY: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Endpoint {
    pub id: String,
    pub name: Arc<str>,
    /// A render endpoint is captured through loopback; a capture endpoint directly.
    pub render: bool,
}

#[derive(Clone, Debug)]
pub(super) struct AppSession {
    pub pid: u32,
    pub identity: StreamIdentity,
    pub label: Arc<str>,
    pub active: bool,
}

#[derive(Default)]
pub(super) struct Snapshot {
    pub endpoints: Vec<Endpoint>,
    pub default_render: Option<Endpoint>,
    pub sessions: Vec<AppSession>,
}

impl Snapshot {
    pub(super) fn find_endpoint(&self, token: &str) -> Option<&Endpoint> {
        self.endpoints
            .iter()
            .find(|endpoint| endpoint.name.eq_ignore_ascii_case(token))
    }

    pub(super) fn view(&self, selected_device: Option<&str>) -> CaptureView {
        let mut applications: HashMap<StreamIdentity, ApplicationView> = HashMap::new();
        for session in &self.sessions {
            applications
                .entry(session.identity.clone())
                .and_modify(|app| app.active |= session.active)
                .or_insert_with(|| ApplicationView {
                    identity: session.identity.clone(),
                    label: Arc::clone(&session.label),
                    active: session.active,
                });
        }
        let mut applications: Vec<_> = applications.into_values().collect();
        applications.sort_by(|a, b| {
            caseless_cmp(&a.label, &b.label).then_with(|| a.identity.cmp(&b.identity))
        });

        let mut devices: Vec<_> = self
            .endpoints
            .iter()
            .map(|endpoint| Arc::clone(&endpoint.name))
            .collect();
        devices.sort_by(|a, b| caseless_cmp(a, b));
        devices.dedup_by(|a, b| a.eq_ignore_ascii_case(b));

        CaptureView {
            applications,
            devices,
            default_sink: self
                .default_render
                .as_ref()
                .map(|endpoint| Arc::clone(&endpoint.name)),
            selected_device: selected_device
                .and_then(|token| self.find_endpoint(token))
                .map(|endpoint| Arc::clone(&endpoint.name)),
        }
    }
}

fn caseless_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

pub(super) struct Scanner {
    pub enumerator: DeviceEnumerator,
    processes: System,
    own_pid: u32,
}

impl Scanner {
    pub(super) fn new() -> Result<Self, DynError> {
        Ok(Self {
            enumerator: DeviceEnumerator::new()?,
            processes: System::new()?,
            own_pid: std::process::id(),
        })
    }

    pub(super) fn scan(&mut self) -> Result<Snapshot, DynError> {
        let mut snapshot = Snapshot {
            default_render: self
                .enumerator
                .get_default_device(Direction::Render)
                .ok()
                .and_then(|device| endpoint(&device, true)),
            ..Snapshot::default()
        };
        let mut session_pids = Vec::new();
        for direction in [Direction::Render, Direction::Capture] {
            let render = direction == Direction::Render;
            let collection = self.enumerator.get_device_collection(direction)?;
            for index in 0..collection.get_nbr_devices()? {
                let Ok(device) = collection.get_device_at_index(index) else {
                    continue;
                };
                let Some(endpoint) = endpoint(&device, render) else {
                    continue;
                };
                if render {
                    session_pids.extend(active_sessions(&device));
                }
                snapshot.endpoints.push(endpoint);
            }
        }

        // One process can hold sessions on several endpoints.
        let mut by_pid: HashMap<u32, (Option<String>, bool)> = HashMap::new();
        for (pid, display_name, active) in session_pids {
            if pid == 0 || pid == self.own_pid {
                continue;
            }
            let entry = by_pid.entry(pid).or_default();
            entry.0 = entry.0.take().or(display_name);
            entry.1 |= active;
        }
        let pids: Vec<_> = by_pid.keys().map(|pid| Pid::from_u32(*pid)).collect();
        self.refresh(&pids);
        for (pid, (display_name, active)) in by_pid {
            let Some(process) = self.processes.process(Pid::from_u32(pid)) else {
                continue;
            };
            let exe = process.name().to_string_lossy().into_owned();
            snapshot.sessions.push(AppSession {
                pid,
                identity: StreamIdentity(Arc::from(exe.to_lowercase())),
                label: Arc::from(app_label(display_name.as_deref(), &exe)),
                active,
            });
        }
        Ok(snapshot)
    }

    fn refresh(&mut self, pids: &[Pid]) {
        if !pids.is_empty() {
            self.processes.refresh_processes_specifics(
                ProcessesToUpdate::Some(pids),
                true,
                ProcessRefreshKind::nothing(),
            );
        }
    }

    /// The given processes without those whose ancestor is also given: a process
    /// loopback includes its whole tree, so a nested one would be counted twice.
    pub(super) fn tree_roots(&mut self, pids: &[u32]) -> Vec<u32> {
        let set: HashSet<u32> = pids.iter().copied().collect();
        let mut roots: Vec<u32> = set
            .iter()
            .copied()
            .filter(|pid| !self.has_ancestor_in(*pid, &set))
            .collect();
        roots.sort_unstable();
        roots
    }

    fn has_ancestor_in(&mut self, pid: u32, set: &HashSet<u32>) -> bool {
        let mut current = Pid::from_u32(pid);
        for _ in 0..MAX_ANCESTRY {
            if self.processes.process(current).is_none() {
                self.refresh(&[current]);
            }
            let Some(parent) = self.processes.process(current).and_then(|p| p.parent()) else {
                return false;
            };
            if parent.as_u32() == pid {
                return false;
            }
            if set.contains(&parent.as_u32()) {
                return true;
            }
            current = parent;
        }
        false
    }
}

fn endpoint(device: &Device, render: bool) -> Option<Endpoint> {
    Some(Endpoint {
        id: device.get_id().ok()?,
        name: Arc::from(device.get_friendlyname().ok()?),
        render,
    })
}

// Sessions that are playing or ready to play: (pid, display name, playing).
fn active_sessions(device: &Device) -> Vec<(u32, Option<String>, bool)> {
    let Ok(sessions) = device
        .get_iaudiosessionmanager()
        .and_then(|manager| manager.get_audiosessionenumerator())
    else {
        return Vec::new();
    };
    let count = sessions.get_count().unwrap_or(0);
    (0..count)
        .filter_map(|index| {
            let control = sessions.get_session(index).ok()?;
            let state = control.get_state().ok()?;
            if state == SessionState::Expired {
                return None;
            }
            let pid = control.get_process_id().ok()?;
            let name = control.get_display_name().ok().filter(|name| {
                // Empty, or an unresolved "@%SystemRoot%\..." resource reference.
                !name.trim().is_empty() && !name.starts_with('@')
            });
            Some((pid, name, state == SessionState::Active))
        })
        .collect()
}

// "firefox.exe" -> "Firefox", unless the session names itself.
fn app_label(display_name: Option<&str>, exe: &str) -> String {
    if let Some(name) = display_name {
        return name.to_owned();
    }
    let stem = exe
        .rsplit_once('.')
        .filter(|(_, ext)| ext.eq_ignore_ascii_case("exe"))
        .map_or(exe, |(stem, _)| stem);
    let mut chars = stem.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_prefer_session_names_then_executable_stems() {
        assert_eq!(
            app_label(Some("Spotify Premium"), "spotify.exe"),
            "Spotify Premium"
        );
        assert_eq!(app_label(None, "firefox.exe"), "Firefox");
        assert_eq!(app_label(None, "FL64.EXE"), "FL64");
        assert_eq!(app_label(None, "reaper"), "Reaper");
    }

    #[test]
    fn view_merges_sessions_of_one_application() {
        let session = |pid, active| AppSession {
            pid,
            identity: StreamIdentity(Arc::from("chrome.exe")),
            label: Arc::from("Chrome"),
            active,
        };
        let speakers = Endpoint {
            id: "{speakers}".into(),
            name: Arc::from("Speakers"),
            render: true,
        };
        let snapshot = Snapshot {
            endpoints: vec![speakers.clone()],
            default_render: Some(speakers),
            sessions: vec![session(10, false), session(11, true)],
        };
        let view = snapshot.view(Some("speakers"));
        assert_eq!(view.applications.len(), 1);
        assert!(view.applications[0].active);
        assert_eq!(view.default_sink.as_deref(), Some("Speakers"));
        assert_eq!(view.selected_device.as_deref(), Some("Speakers"));
    }
}
