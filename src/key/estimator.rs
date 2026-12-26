// SPDX-License-Identifier: GPL-3.0-or-later

//! Key estimator combining full-band tonal template correlation with bass-band
//! root anchoring.

use crate::dsp::cqt::CqtSpectrogram;
use crate::key::chroma::extract_dual_hpcp;
use crate::key::templates::best_mode_correlation;
use crate::key::tuning::estimate_tuning_offset_cents;
use crate::key::{KeyCandidate, KeyEstimate, Mode, PitchClass};

/// Weight given to full-band HPCP template correlation vs. bass-band root
/// alignment (`1.0 - FULL_BAND_WEIGHT`).
///
/// Relative major/minor pairs (e.g. G major vs. E minor) share identical scale
/// pitches, so full-band correlation alone frequently ties on riff-driven
/// metal; weighting the low-end bass root (0.28) cleanly disambiguates them.
const FULL_BAND_WEIGHT: f64 = 0.72;

/// Estimates the musical key, mode, tuning offset, confidence, and top-5
/// candidates from a [`CqtSpectrogram`].
pub fn estimate_key(cqt: &CqtSpectrogram) -> KeyEstimate {
    let tuning_offset_cents = estimate_tuning_offset_cents(cqt);
    let dual = extract_dual_hpcp(cqt, tuning_offset_cents);

    let max_bass = dual
        .bass
        .iter()
        .copied()
        .fold(0.0_f64, f64::max)
        .max(1e-12);

    let mut all_candidates = Vec::with_capacity(24);
    for tonic_idx in 0..12 {
        let tonic = PitchClass::from_index(tonic_idx);
        let fifth_idx = (tonic_idx + 7) % 12;
        let fourth_idx = (tonic_idx + 5) % 12;

        // Normalized bass-root alignment in [0, 1].
        let bass_score = (0.65 * dual.bass[tonic_idx]
            + 0.25 * dual.bass[fifth_idx]
            + 0.10 * dual.bass[fourth_idx])
            / max_bass;

        for mode in [Mode::Major, Mode::Minor] {
            let full_score = best_mode_correlation(&dual.full, tonic_idx, mode);
            let score = FULL_BAND_WEIGHT * full_score + (1.0 - FULL_BAND_WEIGHT) * bass_score;
            all_candidates.push(KeyCandidate {
                tonic,
                mode,
                score,
                full_score,
                bass_score,
            });
        }
    }

    all_candidates.sort_by(|a, b| b.score.total_cmp(&a.score));

    let (tonic, mode, confidence) = if let Some(top) = all_candidates.first() {
        let second = all_candidates.get(1).map_or(0.0, |c| c.score);
        // Scale margin into [0, 1]; a 0.15 correlation+bass lead is very decisive.
        let margin = ((top.score - second) / 0.15).clamp(0.0, 1.0);
        let strength = top.full_score.clamp(0.0, 1.0);
        let conf = (0.5 * strength + 0.5 * margin).clamp(0.0, 1.0);
        (top.tonic, top.mode, conf)
    } else {
        (PitchClass::C, Mode::Major, 0.0)
    };

    let (relative_tonic, relative_mode) = relative_key(tonic, mode);
    all_candidates.truncate(5);

    KeyEstimate {
        tonic,
        mode,
        relative_tonic,
        relative_mode,
        tuning_offset_cents,
        confidence,
        harmonic_energy_ratio: dual.harmonic_energy_ratio,
        full_chroma: dual.full,
        bass_chroma: dual.bass,
        candidates: all_candidates,
    }
}

/// Returns the relative minor (for a major key) or relative major (for a minor key).
pub fn relative_key(tonic: PitchClass, mode: Mode) -> (PitchClass, Mode) {
    match mode {
        Mode::Major => (PitchClass::from_index((tonic.index() + 9) % 12), Mode::Minor),
        Mode::Minor => (PitchClass::from_index((tonic.index() + 3) % 12), Mode::Major),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::cqt::CqtEngine;
    use std::f64::consts::PI;

    /// Converts a MIDI note number (`A4 = 69`) + tuning offset in cents to Hz.
    fn midi_to_hz(midi: f64, cents: f64) -> f64 {
        440.0 * 2.0_f64.powf((midi - 69.0 + cents / 100.0) / 12.0)
    }

    /// Synthesizes a 4-bar chord progression (I–IV–V–I for major, i–VI–III–VII
    /// for minor) with bass roots and rich harmonic overtones.
    fn synth_progression(tonic: PitchClass, mode: Mode, cents: f64) -> Vec<f64> {
        let sr = 22_050_u32;
        let chord_secs = 1.5;
        let chord_len = (chord_secs * f64::from(sr)) as usize;
        let root_midi = 36.0 + tonic.index() as f64; // C2..B2 bass range

        // Scale-degree root offsets and triad intervals. Both modes resolve
        // back to the tonic on bar 4 (I–IV–V–I and classic metal i–VI–VII–i).
        let chords: [(f64, [f64; 3]); 4] = match mode {
            Mode::Major => [
                (0.0, [0.0, 4.0, 7.0]), // I
                (5.0, [0.0, 4.0, 7.0]), // IV
                (7.0, [0.0, 4.0, 7.0]), // V
                (0.0, [0.0, 4.0, 7.0]), // I
            ],
            Mode::Minor => [
                (0.0, [0.0, 3.0, 7.0]),  // i
                (8.0, [0.0, 4.0, 7.0]),  // VI
                (10.0, [0.0, 4.0, 7.0]), // VII (Aeolian metal cadence!)
                (0.0, [0.0, 3.0, 7.0]),  // i
            ],
        };

        let mut out = Vec::with_capacity(chord_len * 4);
        for (deg, triad) in chords {
            let bass_hz = midi_to_hz(root_midi + deg, cents);
            let chord_hzs = [
                midi_to_hz(root_midi + 12.0 + deg + triad[0], cents),
                midi_to_hz(root_midi + 12.0 + deg + triad[1], cents),
                midi_to_hz(root_midi + 12.0 + deg + triad[2], cents),
            ];

            for i in 0..chord_len {
                let t = i as f64 / f64::from(sr);
                let mut s = 0.55 * (2.0 * PI * bass_hz * t).sin()
                    + 0.25 * (2.0 * PI * 2.0 * bass_hz * t).sin();
                for &hz in &chord_hzs {
                    s += 0.25 * (2.0 * PI * hz * t).sin()
                        + 0.12 * (2.0 * PI * 2.0 * hz * t).sin();
                }
                out.push((s * 1.4).tanh());
            }
        }
        out
    }

    #[test]
    fn detects_all_24_major_and_minor_keys_accurately() {
        let sr = 22_050;
        let engine = CqtEngine::new(sr);

        for tonic in PitchClass::ALL {
            for mode in [Mode::Major, Mode::Minor] {
                let audio = synth_progression(tonic, mode, 0.0);
                let cqt = engine.compute(&audio);
                let est = estimate_key(&cqt);

                assert_eq!(
                    (est.tonic, est.mode),
                    (tonic, mode),
                    "expected {} {}, got {} {} (candidates: {:?})",
                    tonic,
                    mode,
                    est.tonic,
                    est.mode,
                    est.candidates
                );
            }
        }
    }

    #[test]
    fn detects_detuned_minor_key_at_plus_35_cents() {
        let sr = 22_050;
        let engine = CqtEngine::new(sr);
        let audio = synth_progression(PitchClass::E, Mode::Minor, 35.0);
        let cqt = engine.compute(&audio);
        let est = estimate_key(&cqt);

        assert_eq!((est.tonic, est.mode), (PitchClass::E, Mode::Minor));
        assert!(
            (est.tuning_offset_cents - 35.0).abs() < 5.0,
            "expected ~+35 cents, got {:.2}",
            est.tuning_offset_cents
        );
    }

    #[test]
    fn detects_phrygian_metal_riff_as_tonic_minor_not_fifth_below() {
        let sr = 22_050;
        let engine = CqtEngine::new(sr);
        let chord_len = (1.5 * f64::from(sr)) as usize;
        // A Phrygian metal progression: Am -> Bb -> G -> Am (shares all notes with Dm)
        let root_midi = 45.0_f64; // A2
        let chords: [(f64, [f64; 3]); 4] = [
            (0.0, [0.0, 3.0, 7.0]),  // Am (i)
            (1.0, [0.0, 4.0, 7.0]),  // Bb (bII — Phrygian signature)
            (10.0, [0.0, 4.0, 7.0]), // G (bVII)
            (0.0, [0.0, 3.0, 7.0]),  // Am (i)
        ];

        let mut audio = Vec::with_capacity(chord_len * 4);
        for (deg, triad) in chords {
            let bass_hz = midi_to_hz(root_midi - 12.0 + deg, 0.0);
            let hzs = [
                midi_to_hz(root_midi + deg + triad[0], 0.0),
                midi_to_hz(root_midi + deg + triad[1], 0.0),
                midi_to_hz(root_midi + deg + triad[2], 0.0),
            ];
            for i in 0..chord_len {
                let t = i as f64 / f64::from(sr);
                let mut s = 0.55 * (2.0 * PI * bass_hz * t).sin();
                for &hz in &hzs {
                    s += 0.25 * (2.0 * PI * hz * t).sin();
                }
                audio.push((s * 1.6).tanh());
            }
        }

        let cqt = engine.compute(&audio);
        let est = estimate_key(&cqt);
        assert_eq!(
            (est.tonic, est.mode),
            (PitchClass::A, Mode::Minor),
            "A Phrygian should resolve to A minor, got {} {} (cands: {:?})",
            est.tonic,
            est.mode,
            est.candidates
        );
    }

    #[test]
    fn detects_mixolydian_rock_progression_as_tonic_major() {
        let sr = 22_050;
        let engine = CqtEngine::new(sr);
        let chord_len = (1.5 * f64::from(sr)) as usize;
        // A Mixolydian classic rock progression: A -> G -> D -> A
        let root_midi = 45.0_f64; // A2
        let chords: [(f64, [f64; 3]); 4] = [
            (0.0, [0.0, 4.0, 7.0]),  // A (I)
            (10.0, [0.0, 4.0, 7.0]), // G (bVII)
            (5.0, [0.0, 4.0, 7.0]),  // D (IV)
            (0.0, [0.0, 4.0, 7.0]),  // A (I)
        ];

        let mut audio = Vec::with_capacity(chord_len * 4);
        for (deg, triad) in chords {
            let bass_hz = midi_to_hz(root_midi - 12.0 + deg, 0.0);
            let hzs = [
                midi_to_hz(root_midi + deg + triad[0], 0.0),
                midi_to_hz(root_midi + deg + triad[1], 0.0),
                midi_to_hz(root_midi + deg + triad[2], 0.0),
            ];
            for i in 0..chord_len {
                let t = i as f64 / f64::from(sr);
                let mut s = 0.55 * (2.0 * PI * bass_hz * t).sin();
                for &hz in &hzs {
                    s += 0.25 * (2.0 * PI * hz * t).sin();
                }
                audio.push((s * 1.4).tanh());
            }
        }

        let cqt = engine.compute(&audio);
        let est = estimate_key(&cqt);
        assert_eq!(
            (est.tonic, est.mode),
            (PitchClass::A, Mode::Major),
            "A Mixolydian should resolve to A major, got {} {} (cands: {:?})",
            est.tonic,
            est.mode,
            est.candidates
        );
    }
}
