// SPDX-License-Identifier: GPL-3.0-or-later

//! End-to-end integration tests simulating complete Phase 1 modern metal
//! mixes (quantized drums + distorted drop-tuned guitar riffs + bass) fed
//! through WAV decoding and the public [`Analyzer`] facade.

use std::f64::consts::PI;

use keeper::{Analyzer, Mode, PitchClass};

fn midi_to_hz(midi: f64, cents: f64) -> f64 {
    440.0 * 2.0_f64.powf((midi - 69.0 + cents / 100.0) / 12.0)
}

/// Encodes mono `f64` samples in `[-1, 1]` into a 16-bit PCM WAV byte vector.
fn encode_mono_wav(samples: &[f64], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let byte_rate = sample_rate * 2;
    let riff_size = 36 + data_bytes;

    let mut out = Vec::with_capacity((44 + data_bytes) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let clamped = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&clamped.to_le_bytes());
    }
    out
}

/// Synthesizes a 16-second quantized modern metal track at 44,100 Hz combining:
/// - Kick + Snare backbeat drums at `bpm`
/// - Drop-tuned distorted bass + guitar power-chord/triad progression in `(tonic, mode)`
/// - Brickwall tanh mastering
fn synth_full_metal_track(
    bpm: f64,
    tonic: PitchClass,
    mode: Mode,
    cents: f64,
) -> (Vec<f64>, u32) {
    let sr = 44_100_u32;
    let duration_secs = 16.0;
    let len = (duration_secs * f64::from(sr)) as usize;
    let mut out = vec![0.0_f64; len];

    let beat_samples = 60.0 * f64::from(sr) / bpm;
    let total_beats = (duration_secs * bpm / 60.0) as usize;

    // 4-bar chord cycle (4 beats per chord) resolving to tonic.
    let root_midi = 36.0 + tonic.index() as f64; // C2..B2
    let chords: [(f64, [f64; 3]); 4] = match mode {
        Mode::Major => [
            (0.0, [0.0, 4.0, 7.0]),
            (5.0, [0.0, 4.0, 7.0]),
            (7.0, [0.0, 4.0, 7.0]),
            (0.0, [0.0, 4.0, 7.0]),
        ],
        Mode::Minor => [
            (0.0, [0.0, 3.0, 7.0]),
            (8.0, [0.0, 4.0, 7.0]),
            (10.0, [0.0, 4.0, 7.0]),
            (0.0, [0.0, 3.0, 7.0]),
        ],
    };

    // Harmonic layer: distorted rhythm guitar + bass
    for (i, slot) in out.iter_mut().enumerate() {
        let beat = (i as f64 / beat_samples) as usize;
        let (deg, triad) = chords[(beat / 4) % 4];
        let t = i as f64 / f64::from(sr);

        let bass_hz = midi_to_hz(root_midi + deg, cents);
        let mut gtr = 0.45 * (2.0 * PI * bass_hz * t).sin()
            + 0.20 * (2.0 * PI * 2.0 * bass_hz * t).sin();
        for &iv in &triad {
            let hz = midi_to_hz(root_midi + 12.0 + deg + iv, cents);
            gtr += 0.18 * (2.0 * PI * hz * t).sin() + 0.08 * (2.0 * PI * 2.0 * hz * t).sin();
        }
        *slot += (gtr * 2.2).tanh() * 0.55;
    }

    // Drum layer: kick on beats 1 & 3, snare on beats 2 & 4
    for beat in 0..total_beats {
        let pos = (beat as f64 * beat_samples).round() as usize;
        let is_snare = beat % 2 == 1;

        for j in 0..1600 {
            if pos + j < len {
                let t = j as f64 / f64::from(sr);
                out[pos + j] += 0.65 * (-t * 40.0).exp() * (2.0 * PI * 60.0 * t).sin();
            }
        }
        if is_snare {
            for j in 0..2200 {
                if pos + j < len {
                    let t = j as f64 / f64::from(sr);
                    let env = (-t * 28.0).exp();
                    let snare = (2.0 * PI * 210.0 * t).sin()
                        + 0.7 * (2.0 * PI * 520.0 * t).sin()
                        + 0.5 * (2.0 * PI * 1400.0 * t).sin()
                        + 0.3 * (2.0 * PI * 3600.0 * t).sin();
                    out[pos + j] += 0.55 * env * snare;
                }
            }
        }
    }

    // Master brickwall soft-limiter
    for s in &mut out {
        *s = (*s * 2.0).tanh() * 0.9;
    }
    (out, sr)
}

#[test]
fn analyzes_full_metal_mix_from_44100hz_wav_bytes() {
    let analyzer = Analyzer::new();

    let (samples, sr) = synth_full_metal_track(148.0, PitchClass::D, Mode::Minor, 0.0);
    let wav = encode_mono_wav(&samples, sr);
    let res = analyzer.analyze_bytes(wav, Some("wav")).unwrap();

    assert_eq!(res.source_sample_rate, 44_100);
    assert!((res.duration_secs - 16.0).abs() < 0.05);
    assert!(
        (res.tempo.bpm - 148.0).abs() < 1.5,
        "expected ~148 BPM, got {:.2} BPM (cands: {:?})",
        res.tempo.bpm,
        res.tempo.candidates
    );
    assert_eq!(
        (res.key.tonic, res.key.mode),
        (PitchClass::D, Mode::Minor),
        "expected D minor, got {} {} (cands: {:?})",
        res.key.tonic,
        res.key.mode,
        res.key.candidates
    );
}

#[test]
fn analyzes_detuned_eb_major_mix_with_drums_and_guitars() {
    let analyzer = Analyzer::new();

    let (samples, sr) = synth_full_metal_track(124.0, PitchClass::DSharp, Mode::Major, -25.0);
    let res = analyzer.analyze_samples(&samples, sr).unwrap();

    assert!(
        (res.tempo.bpm - 124.0).abs() < 1.5,
        "expected ~124 BPM, got {:.2} BPM",
        res.tempo.bpm
    );
    assert_eq!((res.key.tonic, res.key.mode), (PitchClass::DSharp, Mode::Major));
    assert!(
        (res.key.tuning_offset_cents + 25.0).abs() < 6.0,
        "expected ~-25 cents, got {:.2}",
        res.key.tuning_offset_cents
    );
}
