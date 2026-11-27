// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! Threaded WASAPI loopback capture with ordered audio delivery (Windows).
//!
//! Exposes the same interface as the PipeWire backend: the UI and meters only
//! see [`AudioBackend`], [`CaptureControl`] and the shared audio transport.

mod endpoints;
mod runtime;
mod source;

// The ordered audio transport is backend-agnostic and shared with PipeWire.
// Pause and fault reporting are PipeWire stream states with no WASAPI counterpart.
#[allow(dead_code)]
#[path = "pipewire/transport.rs"]
mod transport;

use crate::domain::routing::{CaptureConfig, StreamIdentity};
use crate::util::{Notifier, unpoison};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock, mpsc};
use std::thread;
use tracing::{error, info};

pub use transport::{AudioReader, CapturedSpan};

type DynError = Box<dyn std::error::Error + Send + Sync>;

#[cfg(test)]
pub(crate) fn test_audio_reader() -> AudioReader {
    transport::channel().1
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplicationView {
    pub identity: StreamIdentity,
    pub label: Arc<str>,
    pub active: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaptureView {
    pub applications: Vec<ApplicationView>,
    pub devices: Vec<Arc<str>>,
    pub default_sink: Option<Arc<str>>,
    pub selected_device: Option<Arc<str>>,
}

enum Command {
    Configure(CaptureConfig),
    Shutdown,
}

#[derive(Default)]
struct PublicState {
    alive: AtomicBool,
    view: RwLock<Arc<CaptureView>>,
    changes: Notifier,
}

impl PublicState {
    fn set_alive(&self, alive: bool) {
        if self.alive.swap(alive, Ordering::AcqRel) != alive {
            self.changes.notify();
        }
    }

    fn publish(&self, view: CaptureView) {
        let mut current = unpoison(self.view.write());
        if **current != view {
            *current = Arc::new(view);
            self.changes.notify();
        }
    }

    fn view(&self) -> Arc<CaptureView> {
        unpoison(self.view.read()).clone()
    }
}

#[derive(Clone)]
pub struct CaptureControl {
    commands: mpsc::Sender<Command>,
    public: Arc<PublicState>,
}

impl CaptureControl {
    // Used by the UI tests, which only run on Linux.
    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn for_test() -> Self {
        Self {
            commands: mpsc::channel().0,
            public: Arc::default(),
        }
    }

    pub fn configure(&self, config: CaptureConfig) -> bool {
        self.commands.send(Command::Configure(config)).is_ok()
    }

    pub fn view(&self) -> Arc<CaptureView> {
        self.public.view()
    }

    pub fn is_alive(&self) -> bool {
        self.public.alive.load(Ordering::Acquire)
    }

    pub fn changes(&self) -> Notifier {
        self.public.changes.clone()
    }
}

pub struct AudioBackend {
    commands: mpsc::Sender<Command>,
    thread: Option<thread::JoinHandle<()>>,
}

impl AudioBackend {
    pub fn start(config: CaptureConfig) -> io::Result<(Self, CaptureControl, AudioReader)> {
        let (writer, audio) = transport::channel();
        writer.publish_layout(crate::dsp::ChannelLayout::STEREO);
        let (commands, receiver) = mpsc::channel();
        let public = Arc::new(PublicState::default());
        let control = CaptureControl {
            commands: commands.clone(),
            public: Arc::clone(&public),
        };
        let thread = thread::Builder::new()
            .name("openmeters-wasapi".into())
            .spawn(move || runtime::run(receiver, config, writer, public))?;

        Ok((
            Self {
                commands,
                thread: Some(thread),
            },
            control,
            audio,
        ))
    }

    pub fn shutdown(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        let _ = self.commands.send(Command::Shutdown);
        if thread.join().is_err() {
            error!("[wasapi] backend thread panicked");
        }
        info!("[wasapi] backend stopped");
    }
}

impl Drop for AudioBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}
