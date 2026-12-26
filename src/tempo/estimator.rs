// SPDX-License-Identifier: GPL-3.0-or-later

//! Autocorrelation + harmonic comb tempo estimator with octave disambiguation.

use crate::dsp::parabolic_peak;
use crate::tempo::onset::OnsetEnvelope;
use crate::tempo::{TempoCandidate, TempoEstimate};

/// Minimum candidate tempo in BPM.
pub const MIN_BPM: f64 = 55.0;

/// Maximum candidate tempo in BPM.
pub const MAX_BPM: f64 = 210.0;

/// Center of the smooth psychoacoustic tempo preference curve (BPM).
///
/// Not a trained model—this is a fixed analytical log-Gaussian resonance curve
/// (Ellis 2007) used solely to break 2× / 0.5× octave ties.
const PREFERENCE_CENTER_BPM: f64 = 125.0;

/// Width (in octaves) of the tempo preference curve.
///
/// Breaks 2× / 0.5× ties caused by alternating 4/4 kick-snare backbeats while
/// still allowing genuine 170–200 BPM thrash/death metal or 65 BPM doom metal
/// to win when periodicity is clear.
const PREFERENCE_SIGMA_OCTAVES: f64 = 0.60;

/// Estimates tempo (BPM), confidence, window stability, and top-5 candidates
/// from an [`OnsetEnvelope`].
pub fn estimate_tempo(envelope: &OnsetEnvelope) -> TempoEstimate {
    let values = &envelope.values;
    let sr = envelope.frame_rate;

    if values.len() < 32 || sr <= 0.0 {
        return TempoEstimate {
            bpm: 120.0,
            half_time_bpm: 60.0,
            double_time_bpm: 240.0,
            confidence: 0.0,
            stability: 0.0,
            candidates: Vec::new(),
            subband_energy: envelope.subband_energy,
        };
    }

    let min_lag = ((60.0 * sr / MAX_BPM).floor() as usize).max(2);
    let max_lag = ((60.0 * sr / MIN_BPM).ceil() as usize).min(values.len() / 2);
    // Compute ACF up to 4 * max_lag (clamped to len/2) so comb harmonics are available.
    let acf_max_lag = (max_lag * 4).min(values.len().saturating_sub(1));

    let acf = normalized_autocorrelation(values, acf_max_lag);
    let candidates = score_and_pick_candidates(&acf, min_lag, max_lag, sr);

    let (bpm, confidence) = if let Some(top) = candidates.first() {
        let second_score = candidates.get(1).map_or(0.0, |c| c.score);
        let margin = if top.score > 1e-12 {
            ((top.score - second_score) / top.score).clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Combine absolute periodicity strength with margin over runner-up.
        let conf = (0.65 * top.raw_acf.clamp(0.0, 1.0) + 0.35 * margin).clamp(0.0, 1.0);
        (top.bpm, conf)
    } else {
        (120.0, 0.0)
    };

    let stability = compute_window_stability(values, sr, bpm);

    TempoEstimate {
        bpm,
        half_time_bpm: bpm * 0.5,
        double_time_bpm: bpm * 2.0,
        confidence,
        stability,
        candidates,
        subband_energy: envelope.subband_energy,
    }
}

/// Computes normalized autocorrelation `R[lag] / R[0]` for lags `0..=max_lag`
/// after removing the mean of `signal`.
fn normalized_autocorrelation(signal: &[f64], max_lag: usize) -> Vec<f64> {
    let n = signal.len();
    let mean = signal.iter().sum::<f64>() / n as f64;
    let centered: Vec<f64> = signal.iter().map(|&v| v - mean).collect();

    let r0: f64 = centered.iter().map(|&v| v * v).sum();
    if r0 <= 1e-15 {
        return vec![0.0; max_lag + 1];
    }

    let mut acf = vec![0.0_f64; max_lag + 1];
    acf[0] = 1.0;

    for (lag, slot) in acf.iter_mut().enumerate().skip(1) {
        let count = n - lag;
        if count == 0 {
            break;
        }
        let mut dot = 0.0_f64;
        for i in 0..count {
            dot += centered[i] * centered[i + lag];
        }
        // Unbiased scaling compensates for fewer overlapping samples at longer lags.
        *slot = (dot / r0) * (n as f64 / count as f64);
    }
    acf
}

/// Evaluates harmonic comb scores across `min_lag..=max_lag`, refines local
/// maxima via parabolic interpolation, and returns up to 5 distinct BPM peaks.
fn score_and_pick_candidates(
    acf: &[f64],
    min_lag: usize,
    max_lag: usize,
    frame_rate: f64,
) -> Vec<TempoCandidate> {
    if max_lag <= min_lag + 2 || max_lag >= acf.len() {
        return Vec::new();
    }

    let mut unweighted_comb = vec![0.0_f64; max_lag + 1];
    let mut comb = vec![0.0_f64; max_lag + 1];
    const HARMONIC_WEIGHTS: [(usize, f64); 4] = [(1, 1.0), (2, 0.55), (3, 0.25), (4, 0.15)];

    for lag in min_lag..=max_lag {
        let mut weighted_sum = 0.0_f64;
        let mut weight_total = 0.0_f64;
        for &(mult, w) in &HARMONIC_WEIGHTS {
            let idx = lag * mult;
            if idx < acf.len() {
                weighted_sum += w * acf[idx].max(0.0);
                weight_total += w;
            }
        }
        let base_score = if weight_total > 0.0 {
            weighted_sum / weight_total
        } else {
            0.0
        };

        let bpm = 60.0 * frame_rate / lag as f64;
        let prior = tempo_preference(bpm);
        unweighted_comb[lag] = base_score;
        comb[lag] = base_score * prior;
    }

    // Collect local maxima. Refine the sub-lag vertex on `acf` (or unweighted
    // comb) rather than the prior-weighted curve so the preference slope does
    // not bias high-BPM (>150) or low-BPM (<90) estimates toward 125 BPM.
    let mut peaks = Vec::<TempoCandidate>::new();
    for lag in (min_lag + 1)..max_lag {
        let curr = comb[lag];
        if curr > 0.0 && curr >= comb[lag - 1] && curr >= comb[lag + 1] {
            let (delta, _) = if acf[lag] >= acf[lag - 1] && acf[lag] >= acf[lag + 1] {
                parabolic_peak(acf[lag - 1], acf[lag], acf[lag + 1])
            } else {
                parabolic_peak(
                    unweighted_comb[lag - 1],
                    unweighted_comb[lag],
                    unweighted_comb[lag + 1],
                )
            };
            let (_, refined_score) = parabolic_peak(comb[lag - 1], curr, comb[lag + 1]);
            let refined_lag = (lag as f64 + delta).max(1.0);
            let bpm = 60.0 * frame_rate / refined_lag;
            if (MIN_BPM..=MAX_BPM).contains(&bpm) {
                peaks.push(TempoCandidate {
                    bpm,
                    score: refined_score,
                    raw_acf: acf[lag],
                });
            }
        }
    }

    peaks.sort_by(|a, b| b.score.total_cmp(&a.score));

    // Non-maximum suppression: keep peaks separated by at least 3.5% in BPM.
    let mut selected = Vec::<TempoCandidate>::new();
    for cand in peaks {
        let too_close = selected
            .iter()
            .any(|s| ((cand.bpm - s.bpm).abs() / s.bpm) < 0.035);
        if !too_close {
            selected.push(cand);
            if selected.len() == 5 {
                break;
            }
        }
    }
    selected
}

/// Smooth log-Gaussian psychoacoustic tempo preference centered at 120 BPM.
#[inline]
fn tempo_preference(bpm: f64) -> f64 {
    let octaves = (bpm / PREFERENCE_CENTER_BPM).log2();
    (-0.5 * (octaves / PREFERENCE_SIGMA_OCTAVES).powi(2)).exp()
}

/// Measures how consistently ~10-second overlapping windows agree with
/// `global_bpm` (allowing exact, 2×, or 0.5× octave agreement within ±3%).
fn compute_window_stability(values: &[f64], frame_rate: f64, global_bpm: f64) -> f64 {
    let win_len = (10.0 * frame_rate).round() as usize;
    let hop = (win_len / 2).max(1);
    if values.len() < win_len || win_len < 32 {
        return 1.0;
    }

    let min_lag = ((60.0 * frame_rate / MAX_BPM).floor() as usize).max(2);
    let max_lag = ((60.0 * frame_rate / MIN_BPM).ceil() as usize).min(win_len / 2);

    let mut total = 0_usize;
    let mut agreed = 0_usize;

    let mut start = 0;
    while start + win_len <= values.len() {
        let slice = &values[start..start + win_len];
        let acf_max = (max_lag * 2).min(win_len.saturating_sub(1));
        let acf = normalized_autocorrelation(slice, acf_max);
        if let Some(top) = score_and_pick_candidates(&acf, min_lag, max_lag, frame_rate).first() {
            total += 1;
            let matches = [1.0, 2.0, 0.5].iter().any(|&mult| {
                let target = global_bpm * mult;
                ((top.bpm - target).abs() / target) <= 0.03
            });
            if matches {
                agreed += 1;
            }
        }
        start += hop;
    }

    if total == 0 {
        1.0
    } else {
        agreed as f64 / total as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempo::onset::compute_onset_envelope;
    use std::f64::consts::PI;

    /// Synthesizes a quantized metal drum pattern:
    /// - Kick drum (~60 Hz decaying thump) on 16th notes (double-kick!) or quarter notes
    /// - Snare drum (200 Hz body + mid-band burst) on beats 2 & 4
    fn synth_metal_drums(bpm: f64, duration_secs: f64, double_kick: bool) -> Vec<f64> {
        let sr = 22_050_u32;
        let len = (duration_secs * f64::from(sr)) as usize;
        let mut out = vec![0.0_f64; len];
        let beat_samples = 60.0 * f64::from(sr) / bpm;

        let sub_per_beat = if double_kick { 4 } else { 1 };
        let total_subs = ((duration_secs * bpm / 60.0) * sub_per_beat as f64) as usize;

        for sub in 0..total_subs {
            let pos = (sub as f64 * beat_samples / sub_per_beat as f64).round() as usize;
            let is_beat = sub % sub_per_beat == 0;
            let beat_idx = sub / sub_per_beat;
            let is_snare = is_beat && (beat_idx % 2 == 1);

            // Kick thump (60 Hz)
            for j in 0..900 {
                if pos + j < len {
                    let t = j as f64 / f64::from(sr);
                    let amp = if is_beat { 0.8 } else { 0.45 };
                    out[pos + j] += amp * (-t * 40.0).exp() * (2.0 * PI * 60.0 * t).sin();
                }
            }

            // Snare backbeat (strong mid-band harmonic cluster on beats 2 & 4)
            if is_snare {
                for j in 0..1200 {
                    if pos + j < len {
                        let t = j as f64 / f64::from(sr);
                        let env = (-t * 30.0).exp();
                        let snare = (2.0 * PI * 210.0 * t).sin()
                            + 0.7 * (2.0 * PI * 470.0 * t).sin()
                            + 0.5 * (2.0 * PI * 1100.0 * t).sin()
                            + 0.3 * (2.0 * PI * 3200.0 * t).sin();
                        out[pos + j] += 0.7 * env * snare;
                    }
                }
            }
        }

        // Apply brickwall soft-clipping (tanh) to simulate modern metal mastering.
        for s in &mut out {
            *s = (*s * 3.0).tanh();
        }
        out
    }

    #[test]
    fn detects_quantized_tempos_accurately_across_metal_range() {
        let sr = 22_050;
        for &target_bpm in &[90.0, 120.0, 138.0, 160.0, 180.0] {
            let audio = synth_metal_drums(target_bpm, 16.0, false);
            let env = compute_onset_envelope(&audio, sr);
            let est = estimate_tempo(&env);

            assert!(
                (est.bpm - target_bpm).abs() < 1.0,
                "target {target_bpm} BPM: got {:.2} BPM (candidates: {:?})",
                est.bpm,
                est.candidates
            );
            assert!(est.stability >= 0.8, "expected high stability, got {}", est.stability);
        }
    }

    #[test]
    fn resists_16th_note_double_kick_octave_trap() {
        let sr = 22_050;
        let target_bpm = 140.0;
        let audio = synth_metal_drums(target_bpm, 16.0, true);
        let env = compute_onset_envelope(&audio, sr);
        let est = estimate_tempo(&env);

        // Must detect 140 BPM (or at worst 70 BPM half-time), NOT 280/560 BPM double-kick rate.
        assert!(
            (est.bpm - target_bpm).abs() < 1.5,
            "double-kick 140 BPM: got {:.2} BPM (candidates: {:?})",
            est.bpm,
            est.candidates
        );
    }
}
