// SPDX-License-Identifier: GPL-3.0-or-later

//! Deterministic 2D median-filter Harmonic-Percussive Source Separation (HPSS).
//!
//! Based on Fitzgerald (2010): sustained tonal harmonics appear as horizontal
//! ridges across time in a magnitude spectrogram, while percussive transients
//! appear as vertical broadband spikes across frequency. Median filtering along
//! each axis followed by soft Wiener masking separates the two cleanly without
//! any trained model.

use crate::dsp::stft::MagnitudeSpectrogram;

/// Output of Harmonic-Percussive Source Separation.
#[derive(Debug, Clone)]
pub struct HpssResult {
    /// Harmonic (tonal/sustained) magnitude spectrogram.
    pub harmonic: MagnitudeSpectrogram,
    /// Percussive (transient/broadband) magnitude spectrogram.
    pub percussive: MagnitudeSpectrogram,
    /// Fraction of total spectral energy assigned to the harmonic component (`[0, 1]`).
    pub harmonic_energy_ratio: f64,
}

/// Separates `spec` into harmonic and percussive components using 2D median
/// filtering with odd kernel sizes `time_kernel` (frames) and `freq_kernel` (bins).
///
/// Larger `time_kernel` enforces stricter harmonic steadiness; larger
/// `freq_kernel` enforces stricter broadband percussiveness.
pub fn separate(spec: &MagnitudeSpectrogram, time_kernel: usize, freq_kernel: usize) -> HpssResult {
    let num_frames = spec.frames.len();
    let num_bins = spec.num_bins();

    if num_frames == 0 || num_bins == 0 {
        return HpssResult {
            harmonic: spec.clone(),
            percussive: spec.clone(),
            harmonic_energy_ratio: 0.5,
        };
    }

    let r_t = time_kernel / 2;
    let r_f = freq_kernel / 2;

    let mut h_med = vec![vec![0.0_f64; num_bins]; num_frames];
    let mut p_med = vec![vec![0.0_f64; num_bins]; num_frames];

    // Horizontal median filter across time for each frequency bin.
    let mut scratch = Vec::with_capacity((2 * r_t + 1).max(2 * r_f + 1));
    for k in 0..num_bins {
        for (t, h_row) in h_med.iter_mut().enumerate() {
            let t0 = t.saturating_sub(r_t);
            let t1 = (t + r_t).min(num_frames - 1);
            scratch.clear();
            for frame in &spec.frames[t0..=t1] {
                scratch.push(frame[k]);
            }
            h_row[k] = median_in_place(&mut scratch);
        }
    }

    // Vertical median filter across frequency for each time frame.
    for (t, frame) in spec.frames.iter().enumerate() {
        for (k, p_slot) in p_med[t].iter_mut().enumerate() {
            let k0 = k.saturating_sub(r_f);
            let k1 = (k + r_f).min(num_bins - 1);
            scratch.clear();
            scratch.extend_from_slice(&frame[k0..=k1]);
            *p_slot = median_in_place(&mut scratch);
        }
    }

    // Soft Wiener masking (power p = 2) avoids musical-noise artifacts of hard masks.
    let mut harmonic_frames = vec![vec![0.0_f64; num_bins]; num_frames];
    let mut percussive_frames = vec![vec![0.0_f64; num_bins]; num_frames];
    let mut h_energy = 0.0_f64;
    let mut p_energy = 0.0_f64;

    for t in 0..num_frames {
        for k in 0..num_bins {
            let h2 = h_med[t][k] * h_med[t][k];
            let p2 = p_med[t][k] * p_med[t][k];
            let denom = h2 + p2;
            let (m_h, m_p) = if denom > 1e-24 {
                (h2 / denom, p2 / denom)
            } else {
                (0.5, 0.5)
            };
            let mag = spec.frames[t][k];
            let hv = mag * m_h;
            let pv = mag * m_p;
            harmonic_frames[t][k] = hv;
            percussive_frames[t][k] = pv;
            h_energy += hv * hv;
            p_energy += pv * pv;
        }
    }

    let total = h_energy + p_energy;
    let harmonic_energy_ratio = if total > 1e-24 {
        h_energy / total
    } else {
        0.5
    };

    HpssResult {
        harmonic: MagnitudeSpectrogram {
            frames: harmonic_frames,
            fft_size: spec.fft_size,
            hop_size: spec.hop_size,
            sample_rate: spec.sample_rate,
        },
        percussive: MagnitudeSpectrogram {
            frames: percussive_frames,
            fft_size: spec.fft_size,
            hop_size: spec.hop_size,
            sample_rate: spec.sample_rate,
        },
        harmonic_energy_ratio,
    }
}

/// Computes the median of `values` in-place using O(n) quickselect.
#[inline]
fn median_in_place(values: &mut [f64]) -> f64 {
    let n = values.len();
    if n == 0 {
        return 0.0;
    }
    let mid = n / 2;
    values.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
    values[mid]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::stft::compute_stft;

    #[test]
    fn separates_sustained_sine_from_broadband_impulses() {
        let sr = 22_050;
        let len = sr as usize * 2; // 2 seconds
        let mut samples = vec![0.0_f64; len];

        // Sustained 440 Hz sine wave (purely harmonic)
        for (i, s) in samples.iter_mut().enumerate() {
            *s += 0.5 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / f64::from(sr)).sin();
        }
        // Periodic sharp clicks every 0.25s (purely percussive)
        for beat in 0..8 {
            let idx = beat * (sr as usize / 4);
            if idx < len {
                samples[idx] += 1.0;
            }
        }

        let spec = compute_stft(&samples, sr, 1024, 256).to_magnitude();
        let res = separate(&spec, 17, 17);

        let bin_440 = spec.hz_to_bin(440.0);
        let bin_4000 = spec.hz_to_bin(4000.0);

        let h_at_440: f64 = res.harmonic.frames.iter().map(|f| f[bin_440]).sum();
        let p_at_440: f64 = res.percussive.frames.iter().map(|f| f[bin_440]).sum();
        let h_at_4000: f64 = res.harmonic.frames.iter().map(|f| f[bin_4000]).sum();
        let p_at_4000: f64 = res.percussive.frames.iter().map(|f| f[bin_4000]).sum();

        assert!(
            h_at_440 > p_at_440 * 5.0,
            "440 Hz sine should land in harmonic: h={h_at_440}, p={p_at_440}"
        );
        assert!(
            p_at_4000 > h_at_4000 * 3.0,
            "4 kHz click energy should land in percussive: h={h_at_4000}, p={p_at_4000}"
        );
    }
}
