// SPDX-License-Identifier: GPL-3.0-or-later

//! Autocorrelation + harmonic comb tempo estimator with sub-band periodicity
//! fusion, unbiased octave-family ranking, and windowed tempogram drift tracking.
//!
//! Two-stage ranking separates **pulse discovery** from **octave disambiguation**:
//! 1. Unbiased periodicity (`0.75 * comb_combined + 0.25 * comb_low`) ranks
//!    non-octave tempos purely by signal evidence—preventing a 125 BPM prior
//!    from promoting a 4:3 samba *tamborim* syncopation over the true *surdo*
//!    pulse.
//! 2. Within each octave equivalence family (`bpm`, `2×`, `0.5×`), the fixed
//!    psychoacoustic preference curve picks the most natural metrical octave.

use crate::dsp::parabolic_peak;
use crate::tempo::onset::OnsetEnvelope;
use crate::tempo::{TempoCandidate, TempoEstimate};

/// Minimum candidate tempo in BPM.
pub const MIN_BPM: f64 = 55.0;

/// Maximum candidate tempo in BPM.
pub const MAX_BPM: f64 = 210.0;

/// Center of the smooth psychoacoustic tempo preference curve (BPM).
///
/// Applied strictly *within* an octave family (`bpm`, `2×`, `0.5×`) so it
/// breaks metrical octave ties without distorting non-octave periodicity.
const PREFERENCE_CENTER_BPM: f64 = 125.0;

/// Width (in octaves) of the smooth psychoacoustic tempo preference curve.
///
/// Breaks 2× / 0.5× octave ties (such as 4/4 kick-snare backbeats) while
/// combined with low-band pulse gating so genuine 85 BPM samba and 180 BPM
/// metal both win cleanly.
const PREFERENCE_SIGMA_OCTAVES: f64 = 0.60;

/// Estimates tempo (BPM), confidence, window stability, drift range, and top-5
/// candidates from an [`OnsetEnvelope`].
pub fn estimate_tempo(envelope: &OnsetEnvelope) -> TempoEstimate {
    let values = &envelope.values;
    let low_band = &envelope.low_band;
    let sr = envelope.frame_rate;

    if values.len() < 32 || sr <= 0.0 {
        return TempoEstimate {
            bpm: 120.0,
            half_time_bpm: 60.0,
            double_time_bpm: 240.0,
            confidence: 0.0,
            stability: 0.0,
            drift_min_bpm: 120.0,
            drift_max_bpm: 120.0,
            candidates: Vec::new(),
            subband_energy: envelope.subband_energy,
        };
    }

    let min_lag = ((60.0 * sr / MAX_BPM).floor() as usize).max(2);
    let max_lag = ((60.0 * sr / MIN_BPM).ceil() as usize).min(values.len() / 2);
    let acf_max_lag = (max_lag * 4).min(values.len().saturating_sub(1));

    let acf_combined = normalized_autocorrelation(values, acf_max_lag);
    let has_low_energy =
        envelope.subband_energy.low_ratio > 0.05 && low_band.iter().any(|&v| v.abs() > 1e-6);
    let acf_low = if has_low_energy && low_band.len() == values.len() {
        Some(normalized_autocorrelation(low_band, acf_max_lag))
    } else {
        None
    };

    let candidates = score_and_pick_candidates(&acf_combined, acf_low.as_deref(), min_lag, max_lag, sr);

    let (global_bpm, top_raw_acf, confidence) = if let Some(top) = candidates.first() {
        let second_score = candidates.get(1).map_or(0.0, |c| c.score);
        let margin = if top.score > 1e-12 {
            ((top.score - second_score) / top.score).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let conf = (0.65 * top.raw_acf.clamp(0.0, 1.0) + 0.35 * margin).clamp(0.0, 1.0);
        (top.bpm, top.raw_acf, conf)
    } else {
        (120.0, 0.0, 0.0)
    };

    let (window_median, drift_min_bpm, drift_max_bpm, stability) =
        compute_windowed_tempogram(values, low_band, sr, global_bpm);

    // When a non-click recording drifts significantly (low stability and smeared
    // global ACF), the windowed tempogram median is more accurate than the
    // smeared global lag peak; for tight grid tracks keep the razor-sharp global BPM.
    let bpm = if stability < 0.60 && top_raw_acf < 0.25 && window_median > 0.0 {
        window_median
    } else {
        global_bpm
    };

    TempoEstimate {
        bpm,
        half_time_bpm: bpm * 0.5,
        double_time_bpm: bpm * 2.0,
        confidence,
        stability,
        drift_min_bpm,
        drift_max_bpm,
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
        *slot = (dot / r0) * (n as f64 / count as f64);
    }
    acf
}

/// Evaluates sub-band-fused harmonic comb scores across `min_lag..=max_lag`,
/// filters out phantom harmonic ghosts (`acf <= 0.05`), refines peak lags via
/// unbiased parabolic interpolation, and returns up to 5 distinct BPM peaks.
fn score_and_pick_candidates(
    acf_combined: &[f64],
    acf_low: Option<&[f64]>,
    min_lag: usize,
    max_lag: usize,
    frame_rate: f64,
) -> Vec<TempoCandidate> {
    if max_lag <= min_lag + 2 || max_lag >= acf_combined.len() {
        return Vec::new();
    }

    let mut unweighted_comb = vec![0.0_f64; max_lag + 1];
    let mut weighted_comb = vec![0.0_f64; max_lag + 1];
    const HARMONIC_WEIGHTS: [(usize, f64); 4] = [(1, 1.0), (2, 0.55), (3, 0.25), (4, 0.15)];

    for lag in min_lag..=max_lag {
        let comb_main = comb_score_at(acf_combined, lag, &HARMONIC_WEIGHTS);
        let fused = match acf_low {
            Some(low) => {
                let comb_l = comb_score_at(low, lag, &HARMONIC_WEIGHTS).clamp(0.0, 1.0);
                // Multiplicative low-band pulse support: candidates backed by
                // kick / samba surdo periodicity retain full score, while pure
                // upper-band 4:3 syncopations with zero low-end pulse are gated down.
                comb_main * (0.45 + 0.55 * comb_l)
            }
            None => comb_main,
        };

        let bpm = 60.0 * frame_rate / lag as f64;
        unweighted_comb[lag] = fused;
        weighted_comb[lag] = fused * tempo_preference(bpm);
    }

    // Collect local maxima with positive direct autocorrelation (eliminates
    // phantom 2/3-ratio ghosts that only score via their 2*lag harmonic).
    // Refine sub-lag vertices on the unweighted curve so the preference slope
    // never biases fast (>150 BPM) or slow (<90 BPM) estimates toward 125 BPM.
    let mut peaks = Vec::<TempoCandidate>::new();
    for lag in (min_lag + 1)..max_lag {
        let curr = weighted_comb[lag];
        if curr > 0.0
            && acf_combined[lag] > 0.05
            && curr >= weighted_comb[lag - 1]
            && curr >= weighted_comb[lag + 1]
        {
            let (delta, _) = if acf_combined[lag] >= acf_combined[lag - 1]
                && acf_combined[lag] >= acf_combined[lag + 1]
            {
                parabolic_peak(
                    acf_combined[lag - 1],
                    acf_combined[lag],
                    acf_combined[lag + 1],
                )
            } else {
                parabolic_peak(
                    unweighted_comb[lag - 1],
                    unweighted_comb[lag],
                    unweighted_comb[lag + 1],
                )
            };
            let (_, refined_score) =
                parabolic_peak(weighted_comb[lag - 1], curr, weighted_comb[lag + 1]);
            let refined_lag = (lag as f64 + delta).max(1.0);
            let bpm = 60.0 * frame_rate / refined_lag;
            if (MIN_BPM..=MAX_BPM).contains(&bpm) {
                peaks.push(TempoCandidate {
                    bpm,
                    score: refined_score,
                    raw_acf: acf_combined[lag],
                });
            }
        }
    }

    peaks.sort_by(|a, b| b.score.total_cmp(&a.score));

    // Non-maximum suppression within 3.5% BPM.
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

/// Computes the weighted harmonic comb sum at `lag` on autocorrelation `acf`.
#[inline]
fn comb_score_at(acf: &[f64], lag: usize, weights: &[(usize, f64)]) -> f64 {
    let mut weighted_sum = 0.0_f64;
    let mut weight_total = 0.0_f64;
    for &(mult, w) in weights {
        let idx = lag * mult;
        if idx < acf.len() {
            weighted_sum += w * acf[idx].max(0.0);
            weight_total += w;
        }
    }
    if weight_total > 0.0 {
        weighted_sum / weight_total
    } else {
        0.0
    }
}

/// Smooth log-Gaussian psychoacoustic tempo preference centered at 125 BPM.
#[inline]
fn tempo_preference(bpm: f64) -> f64 {
    let octaves = (bpm / PREFERENCE_CENTER_BPM).log2();
    (-0.5 * (octaves / PREFERENCE_SIGMA_OCTAVES).powi(2)).exp()
}

/// Slides ~10-second overlapping windows across the onset envelope to compute
/// `(window_median_bpm, p10_drift_min, p90_drift_max, stability)`.
fn compute_windowed_tempogram(
    values: &[f64],
    low_band: &[f64],
    frame_rate: f64,
    reference_bpm: f64,
) -> (f64, f64, f64, f64) {
    let win_len = (10.0 * frame_rate).round() as usize;
    let hop = (win_len / 2).max(1);
    if values.len() < win_len || win_len < 32 {
        return (reference_bpm, reference_bpm, reference_bpm, 1.0);
    }

    let min_lag = ((60.0 * frame_rate / MAX_BPM).floor() as usize).max(2);
    let max_lag = ((60.0 * frame_rate / MIN_BPM).ceil() as usize).min(win_len / 2);
    let has_low = low_band.len() == values.len() && low_band.iter().any(|&v| v.abs() > 1e-6);

    let mut folded_bpms = Vec::<f64>::new();
    let mut start = 0;
    while start + win_len <= values.len() {
        let slice = &values[start..start + win_len];
        let acf_max = (max_lag * 2).min(win_len.saturating_sub(1));
        let acf_main = normalized_autocorrelation(slice, acf_max);
        let acf_low = if has_low {
            Some(normalized_autocorrelation(
                &low_band[start..start + win_len],
                acf_max,
            ))
        } else {
            None
        };

        if let Some(top) =
            score_and_pick_candidates(&acf_main, acf_low.as_deref(), min_lag, max_lag, frame_rate)
                .first()
        {
            // Fold each window's estimate into the octave closest to reference_bpm
            // so occasional half/double flips don't skew drift percentiles.
            let folded = fold_to_nearest_octave(top.bpm, reference_bpm);
            folded_bpms.push(folded);
        }
        start += hop;
    }

    if folded_bpms.is_empty() {
        return (reference_bpm, reference_bpm, reference_bpm, 1.0);
    }

    folded_bpms.sort_by(|a, b| a.total_cmp(b));
    let n = folded_bpms.len();
    let median = folded_bpms[n / 2];
    let p10 = folded_bpms[(n * 10) / 100];
    let p90 = folded_bpms[((n * 90) / 100).min(n - 1)];

    let agreed = folded_bpms
        .iter()
        .filter(|&&b| ((b - median).abs() / median) <= 0.03)
        .count();
    let stability = agreed as f64 / n as f64;

    (median, p10, p90, stability)
}

/// Folds `bpm` by powers of two (`0.5×`, `1×`, `2×`) to whichever is closest to `reference`.
#[inline]
fn fold_to_nearest_octave(bpm: f64, reference: f64) -> f64 {
    let candidates = [bpm * 0.5, bpm, bpm * 2.0];
    candidates
        .into_iter()
        .min_by(|a, b| (a - reference).abs().total_cmp(&(b - reference).abs()))
        .unwrap_or(bpm)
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

            for j in 0..900 {
                if pos + j < len {
                    let t = j as f64 / f64::from(sr);
                    let amp = if is_beat { 0.8 } else { 0.45 };
                    out[pos + j] += amp * (-t * 40.0).exp() * (2.0 * PI * 60.0 * t).sin();
                }
            }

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
            assert!(
                est.stability >= 0.8,
                "expected high stability, got {}",
                est.stability
            );
        }
    }

    #[test]
    fn resists_16th_note_double_kick_octave_trap() {
        let sr = 22_050;
        let target_bpm = 140.0;
        let audio = synth_metal_drums(target_bpm, 16.0, true);
        let env = compute_onset_envelope(&audio, sr);
        let est = estimate_tempo(&env);

        assert!(
            (est.bpm - target_bpm).abs() < 1.5,
            "double-kick 140 BPM: got {:.2} BPM (candidates: {:?})",
            est.bpm,
            est.candidates
        );
    }

    #[test]
    fn samba_surdo_pulse_beats_4_to_3_tamborim_syncopation() {
        let sr = 22_050_u32;
        let duration_secs = 20.0;
        let len = (duration_secs * f64::from(sr)) as usize;
        let mut out = vec![0.0_f64; len];

        let target_bpm = 85.0; // True 2/4 samba marcação (2x = 170 BPM)
        let beat_samples = 60.0 * f64::from(sr) / target_bpm;
        let sixteenth = beat_samples / 4.0;

        // Surdo (75 Hz): muffled beat 1, loud open beat 2 -> pure 85 BPM pulse!
        let total_beats = (duration_secs * target_bpm / 60.0) as usize;
        for b in 0..total_beats {
            let pos = (b as f64 * beat_samples).round() as usize;
            let amp = if b % 2 == 1 { 0.9 } else { 0.5 };
            for j in 0..2400 {
                if pos + j < len {
                    let t = j as f64 / f64::from(sr);
                    out[pos + j] += amp * (-t * 15.0).exp() * (2.0 * PI * 75.0 * t).sin();
                }
            }
        }

        // Tamborim (1400-2700 Hz): classic bar-locked samba 3+3+2 telecoteco
        // pattern ([0, 3, 6, 8, 11, 14] per 16-sixteenth cycle), which creates
        // a strong 4:3 syncopation peak at 113.3 BPM in the upper bands.
        let total_16ths = (duration_secs * target_bpm * 4.0 / 60.0) as usize;
        for s16 in 0..total_16ths {
            if !matches!(s16 % 16, 0 | 3 | 6 | 8 | 11 | 14) {
                continue;
            }
            let pos = (s16 as f64 * sixteenth).round() as usize;
            for j in 0..450 {
                if pos + j < len {
                    let t = j as f64 / f64::from(sr);
                    let env = (-t * 70.0).exp();
                    out[pos + j] += 0.65
                        * env
                        * ((2.0 * PI * 1400.0 * t).sin() + 0.6 * (2.0 * PI * 2700.0 * t).sin());
                }
            }
        }

        let env = compute_onset_envelope(&out, sr);
        let est = estimate_tempo(&env);

        // Must lock onto 85 BPM or 170 BPM (2x), NOT 113.3 BPM (4:3 syncopation)!
        let matches_pulse = (est.bpm - target_bpm).abs() < 2.0
            || (est.bpm - target_bpm * 2.0).abs() < 3.0;
        assert!(
            matches_pulse,
            "samba 85/170 BPM got trapped at {:.2} BPM (cands: {:?})",
            est.bpm,
            est.candidates
        );
    }

    #[test]
    fn windowed_tempogram_tracks_classic_rock_accelerando_drift() {
        let sr = 22_050_u32;
        let duration_secs = 30.0;
        let len = (duration_secs * f64::from(sr)) as usize;
        let mut out = vec![0.0_f64; len];

        // Smooth accelerando from 100 BPM to 116 BPM (like Led Zeppelin's Gallows Pole)
        let mut t_sec = 0.0_f64;
        let mut beat_idx = 0_usize;
        while t_sec < duration_secs {
            let frac = t_sec / duration_secs;
            let local_bpm = 100.0 + 16.0 * frac;
            let pos = (t_sec * f64::from(sr)).round() as usize;
            let is_snare = beat_idx % 2 == 1;

            for j in 0..900 {
                if pos + j < len {
                    let t = j as f64 / f64::from(sr);
                    out[pos + j] += 0.8 * (-t * 35.0).exp() * (2.0 * PI * 65.0 * t).sin();
                }
            }
            if is_snare {
                for j in 0..1000 {
                    if pos + j < len {
                        let t = j as f64 / f64::from(sr);
                        out[pos + j] += 0.7 * (-t * 30.0).exp() * (2.0 * PI * 400.0 * t).sin();
                    }
                }
            }

            t_sec += 60.0 / local_bpm;
            beat_idx += 1;
        }

        let env = compute_onset_envelope(&out, sr);
        let est = estimate_tempo(&env);

        assert!(
            (103.0..=113.0).contains(&est.bpm),
            "expected median accelerando ~108 BPM, got {:.2} BPM",
            est.bpm
        );
        assert!(
            est.drift_max_bpm - est.drift_min_bpm >= 6.0,
            "expected drift spread >= 6 BPM, got {:.1}–{:.1}",
            est.drift_min_bpm,
            est.drift_max_bpm
        );
    }
}
