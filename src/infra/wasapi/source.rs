// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! One WASAPI capture stream: endpoint loopback, endpoint capture, or process loopback.

use super::DynError;
use super::endpoints::Endpoint;
use crate::dsp::{AudioFormat, ChannelPosition, MAX_AUDIO_CHANNELS, SampleRate};
use wasapi::{
    AudioCaptureClient, AudioClient, DeviceEnumerator, Direction, Handle, SampleType, StreamMode,
    WaveFormat,
};

// Shared-mode buffer; WASAPI rounds it to the engine period.
const BUFFER_HNS: i64 = 200_000;
// Process loopback has no mix format of its own.
const PROCESS_CHANNELS: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Endpoint(Endpoint),
    /// A process and its children, through process loopback.
    Process(u32),
}

pub(super) struct Source {
    client: AudioClient,
    capture: AudioCaptureClient,
    event: Handle,
    frame_bytes: usize,
    buffer: Vec<u8>,
}

/// An F32 capture format, with the WASAPI speaker mask that requests it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct StreamFormat {
    pub format: AudioFormat,
    mask: u32,
}

impl StreamFormat {
    /// An endpoint's own mix rate and layout, up to `MAX_AUDIO_CHANNELS` channels.
    pub(super) fn of_endpoint(
        enumerator: &DeviceEnumerator,
        endpoint: &Endpoint,
    ) -> Result<Self, DynError> {
        let device = enumerator.get_device(&endpoint.id)?;
        let mix = device.get_iaudioclient()?.get_mixformat()?;
        let channels = usize::from(mix.get_nchannels()).clamp(1, MAX_AUDIO_CHANNELS);
        let rate = SampleRate::new(mix.get_samplespersec()).ok_or("unsupported mix sample rate")?;
        let positions = positions_from_mask(mix.get_dwchannelmask(), channels);
        let format =
            AudioFormat::new(channels, rate, positions).ok_or("unsupported channel layout")?;
        Ok(Self {
            format,
            mask: mask_from_positions(&normalized(channels, positions)),
        })
    }

    /// Process loopback has no mix format of its own: stereo at the given rate.
    pub(super) fn stereo(rate: SampleRate) -> Self {
        Self {
            format: AudioFormat::fallback(PROCESS_CHANNELS, rate),
            mask: 0x3,
        }
    }
}

fn normalized(
    channels: usize,
    positions: [ChannelPosition; MAX_AUDIO_CHANNELS],
) -> Vec<ChannelPosition> {
    ChannelPosition::normalize(channels, positions)[..channels].to_vec()
}

impl Source {
    pub(super) fn open(
        enumerator: &DeviceEnumerator,
        target: &Target,
        stream: StreamFormat,
    ) -> Result<Self, DynError> {
        let format = stream.format;
        let wave = WaveFormat::new(
            32,
            32,
            SampleType::Float,
            format.rate() as usize,
            format.channels(),
            Some(stream.mask),
        );
        let mut client = match target {
            Target::Endpoint(endpoint) => {
                enumerator.get_device(&endpoint.id)?.get_iaudioclient()?
            }
            Target::Process(pid) => AudioClient::new_application_loopback_client(*pid, true)?,
        };
        let mode = StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: BUFFER_HNS,
        };
        // Capturing from a render endpoint's client sets up loopback.
        client.initialize_client(&wave, Direction::Capture, mode, None)?;
        let event = client.set_get_eventhandle()?;
        let capture = client.get_audiocaptureclient()?;
        client.start_stream()?;
        Ok(Self {
            client,
            capture,
            event,
            frame_bytes: format.channels() * size_of::<f32>(),
            buffer: Vec::new(),
        })
    }

    /// Waits up to `timeout_ms` for the next packet; false on timeout.
    pub(super) fn wait(&self, timeout_ms: u32) -> bool {
        self.event.wait_for_event(timeout_ms).is_ok()
    }

    /// Hands every queued packet to `consume` as (interleaved F32 bytes, silent).
    pub(super) fn drain(&mut self, mut consume: impl FnMut(&[u8], bool)) -> Result<(), DynError> {
        loop {
            let frames = self.capture.get_next_packet_size()?.unwrap_or(0) as usize;
            if frames == 0 {
                return Ok(());
            }
            let needed = frames * self.frame_bytes;
            if self.buffer.len() < needed {
                self.buffer.resize(needed, 0);
            }
            let (read, info) = self.capture.read_from_device(&mut self.buffer)?;
            let bytes = &self.buffer[..read as usize * self.frame_bytes];
            if !bytes.is_empty() {
                consume(bytes, info.flags.silent);
            }
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.client.stop_stream();
    }
}

// WAVEFORMATEXTENSIBLE speaker bits, in channel order.
const SPEAKERS: [(u32, ChannelPosition); 11] = [
    (0x1, ChannelPosition::FrontLeft),
    (0x2, ChannelPosition::FrontRight),
    (0x4, ChannelPosition::FrontCenter),
    (0x8, ChannelPosition::LowFrequency),
    (0x10, ChannelPosition::RearLeft),
    (0x20, ChannelPosition::RearRight),
    (0x40, ChannelPosition::FrontLeftCenter),
    (0x80, ChannelPosition::FrontRightCenter),
    (0x100, ChannelPosition::RearCenter),
    (0x200, ChannelPosition::SideLeft),
    (0x400, ChannelPosition::SideRight),
];

fn positions_from_mask(mask: u32, channels: usize) -> [ChannelPosition; MAX_AUDIO_CHANNELS] {
    let mut positions = [ChannelPosition::Unknown; MAX_AUDIO_CHANNELS];
    let assigned = SPEAKERS.iter().filter(|(bit, _)| mask & bit != 0);
    for (slot, (_, position)) in positions[..channels].iter_mut().zip(assigned) {
        *slot = *position;
    }
    if channels == 1 && mask == 0x4 {
        positions[0] = ChannelPosition::Mono;
    }
    // Unknown slots get fallback positions when the layout is normalized.
    positions
}

fn mask_from_positions(positions: &[ChannelPosition]) -> u32 {
    let bit = |position: &ChannelPosition| {
        let position = match position {
            ChannelPosition::Mono => ChannelPosition::FrontCenter,
            other => *other,
        };
        SPEAKERS
            .iter()
            .find(|(_, candidate)| *candidate == position)
            .map_or(0, |(bit, _)| *bit)
    };
    let mask = positions.iter().map(bit).fold(0, |mask, bit| mask | bit);
    // WASAPI wants one bit per channel; otherwise let it pick the default layout.
    if mask.count_ones() as usize == positions.len() {
        mask
    } else {
        wasapi::make_simple_channelmask(positions.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChannelPosition::*;

    #[test]
    fn channel_masks_round_trip_common_layouts() {
        let stereo = positions_from_mask(0x3, 2);
        assert_eq!(&stereo[..2], &[FrontLeft, FrontRight]);
        assert_eq!(mask_from_positions(&stereo[..2]), 0x3);

        // 7.1: FL FR FC LFE BL BR SL SR
        let surround = positions_from_mask(0x63f, 8);
        assert_eq!(
            surround,
            [
                FrontLeft,
                FrontRight,
                FrontCenter,
                LowFrequency,
                RearLeft,
                RearRight,
                SideLeft,
                SideRight
            ]
        );
        assert_eq!(mask_from_positions(&surround), 0x63f);
        assert_eq!(
            mask_from_positions(&normalized(2, positions_from_mask(0, 2))),
            0x3
        );
    }

    #[test]
    fn missing_mask_bits_leave_positions_to_normalization() {
        let positions = positions_from_mask(0, 2);
        assert_eq!(&positions[..2], &[Unknown, Unknown]);
        let format = AudioFormat::new(2, SampleRate::DEFAULT, positions).unwrap();
        assert_eq!(&format.positions()[..2], &[FrontLeft, FrontRight]);
    }
}
