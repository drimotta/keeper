// SPDX-License-Identifier: GPL-3.0-or-later

//! Multi-band onset strength function (OSF) combining log-compressed spectral
//! flux and complex-domain phase deviation.

use crate::dsp::stft::{ComplexSpectrogram, compute_stft};
use crate::tempo::SubbandEnergy;

/// STFT FFT size for onset detection (~46.4 ms at 22,050 Hz).
pub const ONSET_FFT_SIZE: usize = 1024;

/// STFT hop size for onset detection (~11.61 ms at 22,050 Hz → 86.13 fps).
pub const ONSET_HOP_SIZE: usize = 256;

/// Logarithmic compression factor `gamma` in `ln(1 + gamma * |X|)`.
///
/// Compresses dynamic range so transients in heavily brickwall-limited modern
/// metal mixes stand out against sustained distorted guitars.
const LOG_GAMMA: f64 = 100.0;

/// Extracted onset strength envelope and per-band energy diagnostics.
#[derive(Debug, Clone)]
pub struct OnsetEnvelope {
    /// Combined, baseline-removed onset strength values per STFT frame.
    pub values: Vec<f64>,
    /// Baseline-removed, RMS-normalized low-frequency (`20–150 Hz`) onset
    /// envelope capturing kick drum / samba *surdo* pulse independently of
    /// upper-band syncopation.
    pub low_band: Vec<f64>,
    /// Envelope frame rate in frames per second.
    pub frame_rate: f64,
    /// Relative mean-per-bin raw onset energy across low/mid/high bands.
    pub subband_energy: SubbandEnergy,
}

/// Computes the multi-band onset strength envelope directly from mono audio
/// at `sample_rate` Hz.
pub fn compute_onset_envelope(samples: &[f64], sample_rate: u32) -> OnsetEnvelope {
    let spec = compute_stft(samples, sample_rate, ONSET_FFT_SIZE, ONSET_HOP_SIZE);
    compute_from_stft(&spec)
}

/// Computes the multi-band onset strength envelope from a precomputed complex STFT.
pub fn compute_from_stft(spec: &ComplexSpectrogram) -> OnsetEnvelope {
    let num_frames = spec.frames.len();
    let frame_rate = f64::from(spec.sample_rate) / spec.hop_size as f64;

    if num_frames < 3 {
        return OnsetEnvelope {
            values: vec![0.0; num_frames],
            low_band: vec![0.0; num_frames],
            frame_rate,
            subband_energy: SubbandEnergy {
                low_ratio: 0.0,
                mid_ratio: 0.0,
                high_ratio: 0.0,
            },
        };
    }

    let low_start = spec.hz_to_bin(20.0).max(1);
    let low_end = spec.hz_to_bin(150.0).max(low_start + 1);
    let mid_end = spec.hz_to_bin(2500.0).max(low_end + 1);
    let high_end = spec.hz_to_bin(8000.0).max(mid_end + 1);

    let mut low_raw = vec![0.0_f64; num_frames];
    let mut mid_raw = vec![0.0_f64; num_frames];
    let mut high_raw = vec![0.0_f64; num_frames];
    let mut phase_raw = vec![0.0_f64; num_frames];

    // Precompute magnitudes and phases to keep the flux loop branch-light.
    let num_bins = spec.num_bins();
    let mut prev_log = vec![0.0_f64; num_bins];
    let mut prev_mag = vec![0.0_f64; num_bins];
    let mut prev_phase = vec![0.0_f64; num_bins];
    let mut prev2_phase = vec![0.0_f64; num_bins];

    for (t, frame) in spec.frames.iter().enumerate() {
        let mut s_low = 0.0_f64;
        let mut s_mid = 0.0_f64;
        let mut s_high = 0.0_f64;
        let mut s_phase = 0.0_f64;

        for (k, c) in frame.iter().enumerate() {
            let mag = c.norm();
            let log_mag = (1.0 + LOG_GAMMA * mag).ln();
            let phase = c.arg();

            if t >= 1 {
                let diff = (log_mag - prev_log[k]).max(0.0);
                if k >= low_start && k < low_end {
                    s_low += diff;
                } else if k >= low_end && k < mid_end {
                    s_mid += diff;
                } else if k >= mid_end && k <= high_end {
                    s_high += diff;
                }

                // Complex-domain phase deviation (Bello et al. 2005) catches
                // rhythmic attacks even when brickwall limiting flattens magnitude.
                if t >= 2 && k >= low_start && k <= high_end && mag >= prev_mag[k] * 0.9 {
                    let pred_phase = 2.0 * prev_phase[k] - prev2_phase[k];
                    let pred_re = prev_mag[k] * pred_phase.cos();
                    let pred_im = prev_mag[k] * pred_phase.sin();
                    let err = ((c.re - pred_re).powi(2) + (c.im - pred_im).powi(2)).sqrt();
                    s_phase += (1.0 + LOG_GAMMA * err).ln();
                }
            }

            prev2_phase[k] = prev_phase[k];
            prev_phase[k] = phase;
            prev_mag[k] = mag;
            prev_log[k] = log_mag;
        }

        low_raw[t] = s_low;
        mid_raw[t] = s_mid;
        high_raw[t] = s_high;
        phase_raw[t] = s_phase;
    }

    // Normalize raw band flux by bin count (mean flux per bin) so the
    // diagnostic ratio reflects spectral density rather than FFT bin width.
    let low_bins = (low_end - low_start).max(1) as f64;
    let mid_bins = (mid_end - low_end).max(1) as f64;
    let high_bins = (high_end + 1 - mid_end).max(1) as f64;

    let low_mean: f64 = low_raw.iter().sum::<f64>() / low_bins;
    let mid_mean: f64 = mid_raw.iter().sum::<f64>() / mid_bins;
    let high_mean: f64 = high_raw.iter().sum::<f64>() / high_bins;
    let total_mean = (low_mean + mid_mean + high_mean).max(1e-12);

    let subband_energy = SubbandEnergy {
        low_ratio: low_mean / total_mean,
        mid_ratio: mid_mean / total_mean,
        high_ratio: high_mean / total_mean,
    };

    // Adaptive baseline removal (~0.35 s local mean) + RMS normalization per band
    // prevents relentless 16th-note double-kick in `low` from drowning out the
    // snare backbeat in `mid`.
    let win_radius = ((0.175 * frame_rate).round() as usize).max(2);
    let low_norm = adaptive_normalize(&low_raw, win_radius);
    let mid_norm = adaptive_normalize(&mid_raw, win_radius);
    let high_norm = adaptive_normalize(&high_raw, win_radius);
    let phase_norm = adaptive_normalize(&phase_raw, win_radius);

    // Balanced kick/low and snare/mid weights keep alternating 4/4 kick-snare
    // beats at equal onset strength (preventing 0.5x half-time lock-on), while
    // per-band RMS normalization prevents 16th-note double-kick from drowning
    // out the snare backbeat.
    let values: Vec<f64> = (0..num_frames)
        .map(|t| 0.35 * low_norm[t] + 0.35 * mid_norm[t] + 0.15 * high_norm[t] + 0.15 * phase_norm[t])
        .collect();

    OnsetEnvelope {
        values,
        low_band: low_norm,
        frame_rate,
        subband_energy,
    }
}

/// Subtracts a local moving average, half-wave rectifies, and scales to unit RMS.
fn adaptive_normalize(signal: &[f64], radius: usize) -> Vec<f64> {
    let n = signal.len();
    if n == 0 {
        return Vec::new();
    }

    // Prefix sum for O(n) moving average.
    let mut prefix = vec![0.0_f64; n + 1];
    for (i, &v) in signal.iter().enumerate() {
        prefix[i + 1] = prefix[i] + v;
    }

    let mut out = vec![0.0_f64; n];
    let mut sum_sq = 0.0_f64;
    for i in 0..n {
        let lo = i.saturating_sub(radius);
        let hi = (i + radius + 1).min(n);
        let mean = (prefix[hi] - prefix[lo]) / (hi - lo) as f64;
        let val = (signal[i] - mean).max(0.0);
        out[i] = val;
        sum_sq += val * val;
    }

    let rms = (sum_sq / n as f64).sqrt();
    if rms > 1e-12 {
        let inv = 1.0 / rms;
        for v in &mut out {
            *v *= inv;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn onset_envelope_peaks_on_periodic_impulses() {
        let sr = 22_050;
        let len = sr as usize * 4; // 4 seconds
        let mut samples = vec![0.0_f64; len];
        // 120 BPM = 2 beats/sec = every 11,025 samples
        let step = sr as usize / 2;
        for beat in 0..8 {
            let start = beat * step;
            for j in 0..128 {
                if start + j < len {
                    let decay = (-(j as f64) / 25.0).exp();
                    samples[start + j] +=
                        decay * (2.0 * std::f64::consts::PI * 300.0 * j as f64 / f64::from(sr)).sin();
                }
            }
        }

        let env = compute_onset_envelope(&samples, sr);
        assert!(env.values.len() > 200);
        let max_val = env.values.iter().copied().fold(0.0_f64, f64::max);
        assert!(max_val > 2.0, "expected sharp onset peaks, got max {max_val}");
    }
}
