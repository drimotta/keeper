// SPDX-License-Identifier: GPL-3.0-or-later

//! Harmonic Pitch Class Profile (HPCP / Chromagram) extraction from CQT.
//!
//! Applies 2D median-filter HPSS directly on the CQT spectrogram to strip
//! broadband percussive noise (cymbals, snare, pick scratch), shifts pitch
//! centers by the detected A4 tuning offset, and extracts both a full-band
//! chromagram (`C1–B6`) and a bass-band chromagram (`C1–G#3`, ~32–208 Hz)
//! to anchor tonal centers on drop-tuned power-chord riffs.

use std::f64::consts::PI;

use crate::dsp::cqt::CqtSpectrogram;

/// Dual chromagram output plus HPSS harmonic energy ratio diagnostic.
#[derive(Debug, Clone)]
pub struct DualChroma {
    /// L2-normalized 12-bin full-band HPCP (`C` through `B`).
    pub full: [f64; 12],
    /// L2-normalized 12-bin bass-band HPCP (`32.7–208 Hz`, `C` through `B`).
    pub bass: [f64; 12],
    /// Fraction of total CQT energy classified as harmonic by 2D median HPSS.
    pub harmonic_energy_ratio: f64,
}

/// Extracts tuning-compensated full-band and bass-band HPCP vectors from `cqt`.
pub fn extract_dual_hpcp(cqt: &CqtSpectrogram, tuning_offset_cents: f64) -> DualChroma {
    let num_frames = cqt.frames.len();
    let num_bins = cqt.num_bins();
    if num_frames == 0 || num_bins == 0 {
        return DualChroma {
            full: [0.0; 12],
            bass: [0.0; 12],
            harmonic_energy_ratio: 0.5,
        };
    }

    // Step 1: 2D median-filter HPSS in CQT space (9 frames ≈ 0.84 s horizontal,
    // 15 bins = 5 semitones vertical) removes broadband drum transients while
    // preserving sustained guitar/bass/vocal pitch ridges.
    let (harmonic_frames, harmonic_energy_ratio) = cqt_harmonic_mask(&cqt.frames, 9, 15);

    // Compute per-frame harmonic energy to discard near-silent intros/outros.
    let energies: Vec<f64> = harmonic_frames
        .iter()
        .map(|f| f.iter().map(|&v| v * v).sum::<f64>())
        .collect();
    let mut sorted_e = energies.clone();
    sorted_e.sort_by(|a, b| a.total_cmp(b));
    let silence_thresh = sorted_e[sorted_e.len() / 5] * 0.5;

    let bins_per_semitone = cqt.bins_per_octave as f64 / 12.0;
    let tuning_shift_bins = (tuning_offset_cents / 100.0) * bins_per_semitone;
    // Bass band: C1 (32.7 Hz, bin 0) through G#3 (~207.6 Hz, bin 96 = 32 semitones).
    let bass_hi_bin = (32 * (cqt.bins_per_octave / 12)).min(num_bins);

    // Precompute for each CQT bin its nearest pitch class (0..12) and cosine-squared
    // window weight around the tuned semitone center.
    let mut bin_map = Vec::with_capacity(num_bins);
    for b in 0..num_bins {
        let shifted_semi = (b as f64 - tuning_shift_bins) / bins_per_semitone;
        let nearest_semi = shifted_semi.round();
        let dist = (shifted_semi - nearest_semi).abs(); // in [0, 0.5]
        let weight = if dist < 0.5 {
            let c = (PI * dist).cos();
            c * c
        } else {
            0.0
        };
        let pc = (nearest_semi as isize).rem_euclid(12) as usize;
        bin_map.push((pc, weight));
    }

    let mut full_acc = [0.0_f64; 12];
    let mut bass_acc = [0.0_f64; 12];

    for (frame, &energy) in harmonic_frames.iter().zip(energies.iter()) {
        if energy < silence_thresh || energy <= 1e-12 {
            continue;
        }

        let mut frame_full = [0.0_f64; 12];
        let mut frame_bass = [0.0_f64; 12];

        for (b, &mag) in frame.iter().enumerate() {
            let (pc, w) = bin_map[b];
            if w <= 0.0 || mag <= 1e-12 {
                continue;
            }
            // Log compression tames high-gain distortion overtones so the
            // fundamental, 3rd, and melody notes remain balanced.
            let val = (1.0 + 10.0 * mag).ln() * w;
            frame_full[pc] += val;
            if b < bass_hi_bin {
                frame_bass[pc] += val;
            }
        }

        // Per-frame L2 normalization gives equal voice to quieter clean/melodic
        // passages and loud distorted rhythm sections.
        normalize_l2(&mut frame_full);
        normalize_l2(&mut frame_bass);

        for pc in 0..12 {
            full_acc[pc] += frame_full[pc];
            bass_acc[pc] += frame_bass[pc];
        }
    }

    normalize_l2(&mut full_acc);
    normalize_l2(&mut bass_acc);

    DualChroma {
        full: full_acc,
        bass: bass_acc,
        harmonic_energy_ratio,
    }
}

/// Applies 2D median-filter HPSS directly on CQT magnitude frames and returns
/// `(harmonic_frames, harmonic_energy_ratio)`.
fn cqt_harmonic_mask(
    frames: &[Vec<f64>],
    time_kernel: usize,
    freq_kernel: usize,
) -> (Vec<Vec<f64>>, f64) {
    let num_frames = frames.len();
    let num_bins = frames[0].len();
    let r_t = time_kernel / 2;
    let r_f = freq_kernel / 2;

    let mut h_med = vec![vec![0.0_f64; num_bins]; num_frames];
    let mut p_med = vec![vec![0.0_f64; num_bins]; num_frames];
    let mut scratch = Vec::with_capacity((2 * r_t + 1).max(2 * r_f + 1));

    for k in 0..num_bins {
        for (t, h_row) in h_med.iter_mut().enumerate() {
            let t0 = t.saturating_sub(r_t);
            let t1 = (t + r_t).min(num_frames - 1);
            scratch.clear();
            for frame in &frames[t0..=t1] {
                scratch.push(frame[k]);
            }
            h_row[k] = median_in_place(&mut scratch);
        }
    }

    for (t, frame) in frames.iter().enumerate() {
        for (k, p_slot) in p_med[t].iter_mut().enumerate() {
            let k0 = k.saturating_sub(r_f);
            let k1 = (k + r_f).min(num_bins - 1);
            scratch.clear();
            scratch.extend_from_slice(&frame[k0..=k1]);
            *p_slot = median_in_place(&mut scratch);
        }
    }

    let mut harmonic = vec![vec![0.0_f64; num_bins]; num_frames];
    let mut h_energy = 0.0_f64;
    let mut p_energy = 0.0_f64;

    for t in 0..num_frames {
        for k in 0..num_bins {
            let h2 = h_med[t][k] * h_med[t][k];
            let p2 = p_med[t][k] * p_med[t][k];
            let denom = h2 + p2;
            let m_h = if denom > 1e-24 { h2 / denom } else { 0.5 };
            let mag = frames[t][k];
            let hv = mag * m_h;
            let pv = mag * (1.0 - m_h);
            harmonic[t][k] = hv;
            h_energy += hv * hv;
            p_energy += pv * pv;
        }
    }

    let total = h_energy + p_energy;
    let ratio = if total > 1e-24 { h_energy / total } else { 0.5 };
    (harmonic, ratio)
}

#[inline]
fn median_in_place(values: &mut [f64]) -> f64 {
    let mid = values.len() / 2;
    values.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
    values[mid]
}

#[inline]
fn normalize_l2(v: &mut [f64; 12]) {
    let norm = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    if norm > 1e-12 {
        let inv = 1.0 / norm;
        for x in v.iter_mut() {
            *x *= inv;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::cqt::CqtEngine;

    #[test]
    fn hpcp_peaks_on_e_and_b_for_low_drop_e_power_chord() {
        let sr = 22_050;
        let engine = CqtEngine::new(sr);
        // E1 (41.20 Hz) + B1 (61.74 Hz) + E2 (82.41 Hz) power chord
        let samples: Vec<f64> = (0..sr as usize * 3)
            .map(|i| {
                let t = i as f64 / f64::from(sr);
                let raw = 0.6 * (2.0 * PI * 41.203_4 * t).sin()
                    + 0.45 * (2.0 * PI * 61.735_4 * t).sin()
                    + 0.5 * (2.0 * PI * 82.406_9 * t).sin();
                (raw * 2.5).tanh() // simulated distortion
            })
            .collect();

        let cqt = engine.compute(&samples);
        let chroma = extract_dual_hpcp(&cqt, 0.0);

        // Pitch class 4 = E, 11 = B. Both must be the top two bins in bass chroma.
        let mut ranked: Vec<(usize, f64)> = chroma.bass.iter().copied().enumerate().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        let top2 = [ranked[0].0, ranked[1].0];
        assert!(
            top2.contains(&4) && top2.contains(&11),
            "expected E(4) and B(11) as top 2 bass chroma bins, got {ranked:?}"
        );
    }
}
