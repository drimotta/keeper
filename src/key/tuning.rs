// SPDX-License-Identifier: GPL-3.0-or-later

//! Reference tuning offset estimation (deviation from A4 = 440 Hz in cents).
//!
//! Uses parabolic interpolation on CQT spectral peaks in the mid-pitch range
//! (`C2–C6`) and computes the circular mean of fractional semitone deviations.
//! Circular averaging avoids wrap-around bias near ±50 cents (e.g. classic
//! rock records sped up or slowed down on analog tape).

use std::f64::consts::PI;

use crate::dsp::cqt::CqtSpectrogram;
use crate::dsp::parabolic_peak;

/// Estimates the global reference tuning offset in cents (`[-50.0, +50.0]`)
/// relative to A4 = 440 Hz from a [`CqtSpectrogram`].
pub fn estimate_tuning_offset_cents(cqt: &CqtSpectrogram) -> f64 {
    let bins_per_semitone = cqt.bins_per_octave as f64 / 12.0;
    let num_bins = cqt.num_bins();
    if cqt.frames.is_empty() || num_bins < 6 {
        return 0.0;
    }

    // Focus on C3..C6 (octaves 2..5, ~130–1046 Hz) where melodic/guitar
    // harmonics are sharpest and resonant low percussion (such as samba surdos
    // at 65–100 Hz) cannot bias the A4 reference tuning estimate.
    let lo_bin = (cqt.bins_per_octave * 2).min(num_bins - 2).max(1);
    let hi_bin = (cqt.bins_per_octave * 5).min(num_bins - 1);

    let mut sum_cos = 0.0_f64;
    let mut sum_sin = 0.0_f64;
    let mut total_weight = 0.0_f64;

    for frame in &cqt.frames {
        let frame_max = frame[lo_bin..hi_bin]
            .iter()
            .copied()
            .fold(0.0_f64, f64::max);
        if frame_max <= 1e-6 {
            continue;
        }
        let peak_thresh = frame_max * 0.25;

        for b in lo_bin..hi_bin {
            let curr = frame[b];
            if curr >= peak_thresh && curr > frame[b - 1] && curr >= frame[b + 1] {
                let (delta, _) = parabolic_peak(frame[b - 1], curr, frame[b + 1]);
                let refined_bin = b as f64 + delta;
                let semitones = refined_bin / bins_per_semitone;
                // Fractional deviation in [-0.5, 0.5] semitones = [-50, +50] cents.
                let frac = semitones - semitones.round();
                let angle = 2.0 * PI * frac;
                let w = curr * curr;
                sum_cos += w * angle.cos();
                sum_sin += w * angle.sin();
                total_weight += w;
            }
        }
    }

    if total_weight <= 1e-12 {
        return 0.0;
    }

    let mean_angle = sum_sin.atan2(sum_cos);
    (mean_angle / (2.0 * PI)) * 100.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::cqt::CqtEngine;

    #[test]
    fn estimates_detuned_a4_offset_within_three_cents() {
        let sr = 22_050;
        let engine = CqtEngine::new(sr);

        for &target_cents in &[-30.0_f64, 0.0, 25.0] {
            let ratio = 2.0_f64.powf(target_cents / 1200.0);
            let f0 = 220.0 * ratio; // Detuned A3 + 2nd & 3rd harmonics
            let samples: Vec<f64> = (0..sr as usize * 2)
                .map(|i| {
                    let t = i as f64 / f64::from(sr);
                    0.6 * (2.0 * PI * f0 * t).sin()
                        + 0.3 * (2.0 * PI * 2.0 * f0 * t).sin()
                        + 0.15 * (2.0 * PI * 3.0 * f0 * t).sin()
                })
                .collect();

            let cqt = engine.compute(&samples);
            let est = estimate_tuning_offset_cents(&cqt);
            assert!(
                (est - target_cents).abs() < 3.0,
                "target {target_cents} cents: got {est:.2} cents"
            );
        }
    }
}
