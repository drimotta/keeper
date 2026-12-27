// SPDX-License-Identifier: GPL-3.0-or-later

//! Pure-Rust audio decoding for WAV, MP3, and FLAC via `symphonia`.

use std::fs::File;
use std::io::Cursor;
use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::audio::AudioBuffer;
use crate::error::KeeperError;

/// Decodes a WAV, MP3, or FLAC file on disk into a mono [`AudioBuffer`].
///
/// Multi-channel streams are downmixed by averaging all channels per frame so
/// stereo panning does not bias tempo or pitch analysis.
pub fn decode_file(path: impl AsRef<Path>) -> Result<AudioBuffer, KeeperError> {
    let path = path.as_ref();
    let file = File::open(path)?;
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    decode_source(Box::new(file), hint)
}

/// Decodes audio bytes from memory with an optional file-extension hint
/// (e.g. `"wav"`, `"mp3"`, `"flac"`, `"m4a"`).
pub fn decode_bytes(mut bytes: Vec<u8>, extension_hint: Option<&str>) -> Result<AudioBuffer, KeeperError> {
    // Strip leading ID3v2 tags before probing: keeper only uses PCM audio, and
    // symphonia 0.5 fails with "out of bounds" on 0-byte ID3v2.4 headers
    // commonly emitted by streaming preview CDNs (e.g. Deezer).
    let skip = leading_id3v2_len(&bytes);
    if skip > 0 && skip < bytes.len() {
        bytes.drain(..skip);
    }
    let mut hint = Hint::new();
    if let Some(ext) = extension_hint {
        hint.with_extension(ext);
    }
    decode_source(Box::new(Cursor::new(bytes)), hint)
}

/// Returns the total byte length of any leading ID3v2 tag(s) at the start of
/// `bytes`, or `0` if none are present or if the header is malformed.
fn leading_id3v2_len(bytes: &[u8]) -> usize {
    let mut offset = 0;
    while bytes.len().saturating_sub(offset) >= 10 {
        let hdr = &bytes[offset..offset + 10];
        if &hdr[0..3] != b"ID3" || hdr[3] == 0xFF || hdr[4] == 0xFF {
            break;
        }
        // ID3v2 tag size is a 28-bit syncsafe integer (MSB of each byte must be 0).
        if (hdr[6] | hdr[7] | hdr[8] | hdr[9]) & 0x80 != 0 {
            break;
        }
        let payload = ((hdr[6] as usize) << 21)
            | ((hdr[7] as usize) << 14)
            | ((hdr[8] as usize) << 7)
            | (hdr[9] as usize);
        let footer = if hdr[5] & 0x10 != 0 { 10 } else { 0 };
        let Some(tag_len) = 10_usize
            .checked_add(payload)
            .and_then(|n| n.checked_add(footer))
        else {
            break;
        };
        if offset + tag_len > bytes.len() {
            break;
        }
        offset += tag_len;
    }
    offset
}

/// Shared `symphonia` probe-and-decode loop for any [`MediaSource`].
fn decode_source(source: Box<dyn MediaSource>, hint: Hint) -> Result<AudioBuffer, KeeperError> {
    let mss = MediaSourceStream::new(source, Default::default());

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| KeeperError::Decode(format!("unsupported or unreadable format: {e}")))?;

    let mut format = probed.format;

    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| KeeperError::Decode("no supported audio track found".into()))?;

    let track_id = track.id;
    let sample_rate = track
        .codec_params
        .sample_rate
        .ok_or_else(|| KeeperError::Decode("audio track is missing sample rate".into()))?;

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| KeeperError::Decode(format!("failed to initialize codec: {e}")))?;

    let mut mono = Vec::<f64>::new();
    let mut sample_buf: Option<SampleBuffer<f64>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                // Chained streams (rare in WAV/MP3/FLAC) reset codec state.
                decoder.reset();
                continue;
            }
            Err(err) => {
                return Err(KeeperError::Decode(format!("packet read failed: {err}")));
            }
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            // Recoverable framing glitches in MP3 streams should not abort full-track analysis.
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(err) => {
                return Err(KeeperError::Decode(format!("decode error: {err}")));
            }
        };

        let spec = *decoded.spec();
        let channels = spec.channels.count().max(1);
        let capacity = decoded.capacity() as u64;

        let buf = sample_buf.get_or_insert_with(|| SampleBuffer::<f64>::new(capacity, spec));
        if buf.capacity() < decoded.capacity() * channels {
            *buf = SampleBuffer::<f64>::new(capacity, spec);
        }
        buf.copy_interleaved_ref(decoded);

        let samples = buf.samples();
        if channels == 1 {
            mono.extend_from_slice(samples);
        } else {
            let inv_ch = 1.0 / channels as f64;
            for frame in samples.chunks_exact(channels) {
                let sum: f64 = frame.iter().sum();
                mono.push(sum * inv_ch);
            }
        }
    }

    AudioBuffer::new(mono, sample_rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encodes mono or stereo 16-bit PCM into a minimal RIFF/WAV byte vector
    /// for self-contained decoder tests without external fixtures.
    fn encode_pcm16_wav(samples_interleaved: &[i16], channels: u16, sample_rate: u32) -> Vec<u8> {
        let data_bytes = (samples_interleaved.len() * 2) as u32;
        let byte_rate = sample_rate * u32::from(channels) * 2;
        let block_align = channels * 2;
        let riff_size = 36 + data_bytes;

        let mut out = Vec::with_capacity((44 + data_bytes) as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16_u32.to_le_bytes()); // PCM chunk size
        out.extend_from_slice(&1_u16.to_le_bytes()); // PCM format
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&16_u16.to_le_bytes()); // bits per sample
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for &s in samples_interleaved {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    #[test]
    fn decodes_stereo_wav_and_downmixes_to_mono() {
        let sr = 44_100;
        let frames = 2048;
        let mut interleaved = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f64 / f64::from(sr);
            let left = (0.8 * (2.0 * std::f64::consts::PI * 440.0 * t).sin() * 32767.0) as i16;
            let right = (0.4 * (2.0 * std::f64::consts::PI * 440.0 * t).sin() * 32767.0) as i16;
            interleaved.push(left);
            interleaved.push(right);
        }

        let wav = encode_pcm16_wav(&interleaved, 2, sr);
        let buf = decode_bytes(wav, Some("wav")).unwrap();

        assert_eq!(buf.sample_rate, sr);
        assert_eq!(buf.samples.len(), frames);
        let peak = buf.samples.iter().fold(0.0_f64, |a, &x| a.max(x.abs()));
        // Average of 0.8 and 0.4 is 0.6.
        assert!((peak - 0.6).abs() < 0.01, "expected ~0.6 peak, got {peak}");
    }

    #[test]
    fn rejects_non_audio_bytes() {
        let err = decode_bytes(b"not an audio file".to_vec(), Some("wav"));
        assert!(matches!(err, Err(KeeperError::Decode(_))));
    }

    #[test]
    fn measures_zero_byte_id3v24_header() {
        // Deezer 30s MP3 previews begin with an empty 10-byte ID3v2.4 header.
        let mut data = b"ID3\x04\x00\x00\x00\x00\x00\x00".to_vec();
        data.extend_from_slice(b"\xff\xfb\x92\x64");
        assert_eq!(leading_id3v2_len(&data), 10);
    }
}
