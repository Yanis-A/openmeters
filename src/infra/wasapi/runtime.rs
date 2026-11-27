// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! The capture thread: rescans endpoints and sessions, keeps the planned streams
//! open, and feeds their audio to the transport.
//!
//! Policy, mirroring the PipeWire tap:
//! - Devices: one stream from the chosen endpoint (render endpoints by loopback),
//!   or from the default render endpoint.
//! - Applications: loopback of the default render endpoint while no running
//!   application is disabled; otherwise one process loopback per enabled
//!   application, summed.

use super::endpoints::{Scanner, Snapshot};
use super::source::{Source, StreamFormat, Target};
use super::transport::{CaptureWriter, StreamStatus, pcm_chunk};
use super::{Command, DynError, PublicState};
use crate::domain::routing::{CaptureConfig, CaptureMode};
use crate::dsp::{ChannelLayout, SampleRate};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use tracing::{debug, error, info, warn};

// New applications and device changes are picked up this often.
const SCAN_INTERVAL: Duration = Duration::from_secs(1);
// Longest wait for a packet, so commands and other streams stay responsive.
const PACKET_WAIT_MS: u32 = 10;
const IDLE_WAIT: Duration = Duration::from_millis(20);
const RETRY_MIN: Duration = Duration::from_millis(500);
const RETRY_MAX: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Plan {
    targets: Vec<Target>,
    format: StreamFormat,
}

pub(super) fn run(
    commands: mpsc::Receiver<Command>,
    mut config: CaptureConfig,
    mut writer: CaptureWriter,
    public: Arc<PublicState>,
) {
    if let Err(err) = wasapi::initialize_mta().ok() {
        error!("[wasapi] COM initialization failed: {err}");
        writer.disconnect();
        return;
    }
    let mut runtime = Runtime {
        scanner: None,
        capture: None,
        plan: None,
        next_scan: Instant::now(),
        retry_at: None,
        retry_delay: RETRY_MIN,
    };
    'run: loop {
        for command in queued(&commands) {
            match command {
                Command::Configure(next) => {
                    config = next;
                    runtime.next_scan = Instant::now();
                    runtime.retry_at = None;
                }
                Command::Shutdown => break 'run,
            }
        }
        let now = Instant::now();
        if now >= runtime.next_scan {
            runtime.next_scan = now + SCAN_INTERVAL;
            runtime.refresh(&mut config, &mut writer, &public, now);
        }
        if !runtime.pump(&mut writer) {
            match commands.recv_timeout(IDLE_WAIT) {
                Ok(Command::Configure(next)) => {
                    config = next;
                    runtime.next_scan = Instant::now();
                    runtime.retry_at = None;
                }
                Ok(Command::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
    debug!("[wasapi] stopping capture");
    runtime.capture = None;
    writer.set_status(StreamStatus::Stopped);
    public.set_alive(false);
    drop(runtime);
    debug!("[wasapi] releasing COM");
    wasapi::deinitialize();
    debug!("[wasapi] capture thread done");
}

// A sender that is gone reads as a shutdown.
fn queued(commands: &mpsc::Receiver<Command>) -> impl Iterator<Item = Command> {
    std::iter::from_fn(|| match commands.try_recv() {
        Ok(command) => Some(command),
        Err(mpsc::TryRecvError::Disconnected) => Some(Command::Shutdown),
        Err(mpsc::TryRecvError::Empty) => None,
    })
}

struct Runtime {
    scanner: Option<Scanner>,
    capture: Option<Capture>,
    plan: Option<Plan>,
    next_scan: Instant,
    retry_at: Option<Instant>,
    retry_delay: Duration,
}

impl Runtime {
    fn refresh(
        &mut self,
        config: &mut CaptureConfig,
        writer: &mut CaptureWriter,
        public: &PublicState,
        now: Instant,
    ) {
        let snapshot = match self.scan() {
            Ok(snapshot) => snapshot,
            Err(err) => {
                warn!("[wasapi] audio endpoints unavailable: {err}");
                self.scanner = None;
                self.stop(writer);
                public.publish(Default::default());
                public.set_alive(false);
                return;
            }
        };
        public.set_alive(true);
        let view = snapshot.view(config.device.as_deref());
        if let Some(selected) = &view.selected_device
            && config.device.as_deref() != Some(selected)
        {
            config.device = Some(Arc::clone(selected));
        }
        public.publish(view);

        let Some(scanner) = self.scanner.as_mut() else {
            return;
        };
        let plan = match plan(scanner, &snapshot, config) {
            Ok(plan) => plan,
            Err(err) => {
                self.fail(writer, now, &format!("cannot plan capture: {err}"));
                return;
            }
        };
        if self.capture.is_some() && self.plan.as_ref() == Some(&plan) {
            return;
        }
        if self.retry_at.is_some_and(|at| now < at) && self.plan.as_ref() == Some(&plan) {
            return;
        }
        debug!(
            "[wasapi] sessions: {:?}",
            snapshot
                .sessions
                .iter()
                .map(|session| (session.pid, &*session.identity.0, session.active))
                .collect::<Vec<_>>()
        );
        debug!("[wasapi] opening {:?}", plan.targets);
        self.capture = None;
        writer.clear_format();
        writer.publish_layout(layout_of(&plan.format));
        writer.set_status(StreamStatus::Starting);
        match Capture::open(&scanner.enumerator, &plan) {
            Ok(capture) => {
                if self.plan.is_some() {
                    writer.mark_reconnect();
                }
                let format = writer.set_format(plan.format.format);
                writer.set_status(StreamStatus::Streaming);
                info!(
                    "[capture] F32 {} Hz, {} channel(s), {} stream(s), generation {}",
                    format.sample_rate().get(),
                    format.channels(),
                    capture.sources.len(),
                    format.generation
                );
                self.capture = Some(capture);
                self.retry_at = None;
                self.retry_delay = RETRY_MIN;
                self.plan = Some(plan);
            }
            Err(err) => {
                self.plan = Some(plan);
                self.fail(writer, now, &format!("cannot open capture: {err}"));
            }
        }
    }

    fn scan(&mut self) -> Result<Snapshot, DynError> {
        if self.scanner.is_none() {
            self.scanner = Some(Scanner::new()?);
        }
        self.scanner.as_mut().expect("scanner").scan()
    }

    fn fail(&mut self, writer: &mut CaptureWriter, now: Instant, message: &str) {
        error!("[wasapi] {message}");
        self.capture = None;
        writer.disconnect();
        self.retry_at = Some(now + self.retry_delay);
        self.retry_delay = self.retry_delay.saturating_mul(2).min(RETRY_MAX);
    }

    fn stop(&mut self, writer: &mut CaptureWriter) {
        if self.capture.take().is_some() || writer.status() != StreamStatus::Failed {
            writer.disconnect();
        }
        self.plan = None;
    }

    /// Moves queued audio to the transport; false when there is nothing to wait on.
    fn pump(&mut self, writer: &mut CaptureWriter) -> bool {
        let Some(capture) = &mut self.capture else {
            return false;
        };
        if capture.sources.is_empty() {
            return false;
        }
        match capture.pump(writer) {
            Ok(()) => true,
            Err(err) => {
                // Usually a device removed or reconfigured: rescan at once.
                warn!("[wasapi] capture interrupted: {err}");
                self.capture = None;
                self.plan = None;
                writer.disconnect();
                self.next_scan = Instant::now();
                false
            }
        }
    }
}

fn layout_of(format: &StreamFormat) -> ChannelLayout {
    if format.format.channels() == 2 {
        ChannelLayout::STEREO
    } else {
        ChannelLayout::SURROUND
    }
}

fn plan(
    scanner: &mut Scanner,
    snapshot: &Snapshot,
    config: &CaptureConfig,
) -> Result<Plan, DynError> {
    let default_render = snapshot.default_render.clone();
    let endpoint_plan = |scanner: &Scanner, endpoint: super::endpoints::Endpoint| {
        StreamFormat::of_endpoint(&scanner.enumerator, &endpoint).map(|format| Plan {
            targets: vec![Target::Endpoint(endpoint)],
            format,
        })
    };
    match config.mode {
        CaptureMode::Device => {
            let endpoint = match config.device.as_deref() {
                Some(token) => snapshot.find_endpoint(token).cloned(),
                None => default_render,
            };
            match endpoint {
                Some(endpoint) => endpoint_plan(scanner, endpoint),
                // A remembered device that is gone: stay silent until it returns.
                None => Ok(Plan {
                    targets: Vec::new(),
                    format: StreamFormat::stereo(SampleRate::DEFAULT),
                }),
            }
        }
        CaptureMode::Applications => {
            let disabled = |session: &&super::endpoints::AppSession| {
                config.disabled_streams.contains(&session.identity)
            };
            let any_disabled = snapshot.sessions.iter().any(|s| disabled(&s));
            if !any_disabled && let Some(endpoint) = default_render.clone() {
                return endpoint_plan(scanner, endpoint);
            }
            let rate = match &default_render {
                Some(endpoint) => StreamFormat::of_endpoint(&scanner.enumerator, endpoint)
                    .map_or(SampleRate::DEFAULT, |format| format.format.sample_rate()),
                None => SampleRate::DEFAULT,
            };
            let enabled: Vec<u32> = snapshot
                .sessions
                .iter()
                .filter(|session| !disabled(session))
                .map(|session| session.pid)
                .collect();
            Ok(Plan {
                targets: scanner
                    .tree_roots(&enabled)
                    .into_iter()
                    .map(Target::Process)
                    .collect(),
                format: StreamFormat::stereo(rate),
            })
        }
    }
}

struct Capture {
    sources: Vec<Source>,
    frame_bytes: usize,
    // Per-source samples of this pump, when several streams are summed.
    pending: Vec<Vec<f32>>,
    mix: Vec<f32>,
}

impl Capture {
    fn open(enumerator: &wasapi::DeviceEnumerator, plan: &Plan) -> Result<Self, DynError> {
        let mut sources = Vec::with_capacity(plan.targets.len());
        for target in &plan.targets {
            match Source::open(enumerator, target, plan.format) {
                Ok(source) => sources.push(source),
                // One application failing (it may just have exited) does not stop the others.
                Err(err) if plan.targets.len() > 1 => {
                    warn!("[wasapi] skipping {target:?}: {err}");
                }
                Err(err) => return Err(err),
            }
        }
        Ok(Self {
            pending: vec![Vec::new(); sources.len()],
            sources,
            frame_bytes: plan.format.format.channels() * size_of::<f32>(),
            mix: Vec::new(),
        })
    }

    fn pump(&mut self, writer: &mut CaptureWriter) -> Result<(), DynError> {
        self.sources[0].wait(PACKET_WAIT_MS);
        if let [source] = self.sources.as_mut_slice() {
            let frame_bytes = self.frame_bytes;
            return source.drain(|bytes, silent| push(writer, bytes, silent, frame_bytes));
        }

        for (source, pending) in self.sources.iter_mut().zip(&mut self.pending) {
            pending.clear();
            source.drain(|bytes, silent| {
                let start = pending.len();
                pending.resize(start + bytes.len() / size_of::<f32>(), 0.0);
                if !silent {
                    bytemuck::cast_slice_mut::<f32, u8>(&mut pending[start..])
                        .copy_from_slice(bytes);
                }
            })?;
        }
        let longest = self.pending.iter().map(Vec::len).max().unwrap_or(0);
        if longest == 0 {
            return Ok(());
        }
        self.mix.clear();
        self.mix.resize(longest, 0.0);
        for pending in &self.pending {
            for (sum, sample) in self.mix.iter_mut().zip(pending) {
                *sum += sample;
            }
        }
        push(
            writer,
            bytemuck::cast_slice(&self.mix),
            false,
            self.frame_bytes,
        );
        Ok(())
    }
}

fn push(writer: &mut CaptureWriter, bytes: &[u8], silent: bool, frame_bytes: usize) {
    let Some(chunk) = pcm_chunk(bytes.len(), 0, bytes.len() as u32, frame_bytes) else {
        return;
    };
    if silent {
        writer.push_silence(chunk.frames);
    } else {
        writer.push_pcm(bytes, &chunk);
    }
}
