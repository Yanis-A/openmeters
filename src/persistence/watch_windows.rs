// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! Settings live reload on Windows, through ReadDirectoryChangesW (`notify`).
//!
//! Mirrors the inotify watcher: watch each directory, or its nearest existing
//! ancestor while it does not exist yet, then re-arm after every relevant change.

use crate::util::Notifier;
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

// so that several steps can finish before a reload
const SETTLE: Duration = Duration::from_millis(100);
// A watcher that cannot be armed is retried this often.
const RETRY: Duration = Duration::from_secs(5);

pub(super) fn start(dirs: [PathBuf; 2], changes: Notifier) {
    if let Err(err) = thread::Builder::new()
        .name("openmeters-settings-watch".into())
        .spawn(move || watch_loop(&dirs, &changes))
    {
        tracing::warn!("[settings] failed to start watcher: {err}");
    }
}

fn watch_loop(dirs: &[PathBuf], changes: &Notifier) {
    let mut warned = false;
    loop {
        let (sender, events) = mpsc::channel();
        let mut watcher = match notify::recommended_watcher(sender) {
            Ok(watcher) => watcher,
            Err(err) => {
                tracing::warn!("[settings] live reload unavailable: {err}");
                return;
            }
        };
        for dir in dirs {
            // Missing directories are watched through their nearest existing ancestor, so
            // their creation re-arms the watcher on the directory itself.
            let target = dir.ancestors().find(|path| path.is_dir());
            let result = target.map(|path| {
                let mode = if path == dir.as_path() {
                    RecursiveMode::Recursive
                } else {
                    RecursiveMode::NonRecursive
                };
                watcher.watch(path, mode)
            });
            if let Some(Err(err)) = result
                && !std::mem::replace(&mut warned, true)
            {
                tracing::warn!("[settings] cannot watch {dir:?}: {err}");
            }
        }
        changes.notify();
        loop {
            match events.recv_timeout(RETRY) {
                Ok(Ok(event)) if concerns(dirs, &event) => break,
                Ok(Ok(_)) => {}
                Ok(Err(err)) => tracing::debug!("[settings] watch error: {err}"),
                // Re-arm periodically only while some directory could not be watched.
                Err(mpsc::RecvTimeoutError::Timeout) if warned => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
        drop(watcher);
        thread::sleep(SETTLE);
    }
}

// Writes and renames inside a watched directory, or a watched directory (or one of its
// missing ancestors) appearing. Unrelated siblings in an ancestor are ignored.
fn concerns(dirs: &[PathBuf], event: &Event) -> bool {
    if matches!(event.kind, EventKind::Access(_) | EventKind::Other) {
        return false;
    }
    event.paths.iter().any(|path| {
        dirs.iter()
            .any(|dir| path.starts_with(dir) || dir.starts_with(path))
    })
}
