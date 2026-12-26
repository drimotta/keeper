// SPDX-License-Identifier: GPL-3.0-or-later

//! Octave-decimated Constant-Q Transform (CQT) with sparse spectral kernels.
//!
//! Standard STFTs have linear frequency spacing, which leaves less than 1.5
//! bins per semitone below 80 Hz—far too coarse for drop-tuned metal guitars
//! and 5-string bass (down to C1 = 32.7 Hz). By computing a single 36-bin/octave
//! sparse spectral kernel at the highest octave (`C6–B6`) and repeatedly
//! decimating the signal by 2× with anti-aliasing, every octave down to `C1`
//! achieves uniform 3-bin-per-semitone resolution at ~30× lower cost than a
//! monolithic 65,536-point FFT.

use std::f64::consts::PI;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

use crate::dsp::window;

/// Lowest CQT pitch: C1 (MIDI 24) ≈ 32.7032 Hz.
///
/// Covers standard bass (E1 = 41.2 Hz), 5-string bass / 8-string guitar
/// (B0/C1/F#1), and all drop-tuned metal guitars (Drop D through Drop A).
pub const CQT_F_MIN_HZ: f64 = 32.703_195_662_574_83;

/// Number of CQT bins per octave (3 bins per semitone = 33.3 cents spacing).
pub const CQT_BINS_PER_OCTAVE: usize = 36;

/// Number of octaves spanned by the CQT (`C1` through `B6`, 216 total bins).
pub const CQT_OCTAVES: usize = 6;

/// Hop size at the canonical 22,050 Hz rate (2048 samples ≈ 92.88 ms/frame).
///
/// Must be divisible by `2^(CQT_OCTAVES - 1)` (= 32) so every decimated octave
/// shares the exact same frame timestamps without fractional drift.
pub const CQT_TOP_HOP: usize = 2048;

/// FFT length used for the single-octave sparse spectral kernel.
///
/// At `fs = 22_050 Hz` and `f_top_min = C6 ≈ 1046.5 Hz`, the longest window
/// `Q * fs / f_top_min` is ~1084 samples, which fits cleanly inside 2048.
const KERNEL_FFT_SIZE: usize = 2048;

/// Magnitude Constant-Q spectrogram (`C1` to `B6`, 36 bins/octave).
#[derive(Debug, Clone)]
pub struct CqtSpectrogram {
    /// Time-ordered frames; each frame has `octaves * bins_per_octave` magnitudes
    /// ordered from lowest pitch (`C1`) to highest (`B6 + 2/3 semitone`).
    pub frames: Vec<Vec<f64>>,
    /// Lowest bin center frequency in Hz (`C1`).
    pub f_min_hz: f64,
    /// Bins per octave (`36`).
    pub bins_per_octave: usize,
    /// Number of octaves (`6`).
    pub octaves: usize,
    /// Frame rate in Hz (`sample_rate / top_hop`).
    pub frame_rate: f64,
}

impl CqtSpectrogram {
    /// Returns the total number of CQT frequency bins per frame.
    pub fn num_bins(&self) -> usize {
        self.octaves * self.bins_per_octave
    }

    /// Returns the center frequency in Hz of CQT bin `bin`.
    pub fn bin_to_hz(&self, bin: usize) -> f64 {
        self.f_min_hz * 2.0_f64.powf(bin as f64 / self.bins_per_octave as f64)
    }
}

/// Sparse frequency-domain representation of one CQT bin's conjugated kernel.
struct SparseKernelRow {
    entries: Vec<(usize, Complex<f64>)>,
}

/// Reusable octave-decimated Constant-Q Transform engine.
pub struct CqtEngine {
    sample_rate: u32,
    kernels: Vec<SparseKernelRow>,
}

impl CqtEngine {
    /// Precomputes the sparse spectral kernels for one octave at `sample_rate`.
    pub fn new(sample_rate: u32) -> Self {
        let f_top_start = CQT_F_MIN_HZ * (1_u32 << (CQT_OCTAVES - 1)) as f64;
        let q = 1.0 / (2.0_f64.powf(1.0 / CQT_BINS_PER_OCTAVE as f64) - 1.0);

        let mut planner = FftPlanner::<f64>::new();
        let fft = planner.plan_fft_forward(KERNEL_FFT_SIZE);
        let mut scratch = vec![Complex::new(0.0, 0.0); fft.get_inplace_scratch_len()];
        let mut kernels = Vec::with_capacity(CQT_BINS_PER_OCTAVE);

        for k in 0..CQT_BINS_PER_OCTAVE {
            let freq = f_top_start * 2.0_f64.powf(k as f64 / CQT_BINS_PER_OCTAVE as f64);
            let win_len = ((q * f64::from(sample_rate) / freq).round() as usize)
                .clamp(16, KERNEL_FFT_SIZE);
            let win = window::hann(win_len);
            let offset = (KERNEL_FFT_SIZE - win_len) / 2;

            // Normalize by window sum so a unit sine wave produces consistent
            // magnitude across all bins and all octaves.
            let win_sum: f64 = win.iter().sum::<f64>().max(1e-12);
            let norm = 2.0 / win_sum;

            let mut buf = vec![Complex::new(0.0, 0.0); KERNEL_FFT_SIZE];
            for (n, &w) in win.iter().enumerate() {
                let phase = 2.0 * PI * freq * (n as f64 - win_len as f64 * 0.5)
                    / f64::from(sample_rate);
                buf[offset + n] = Complex::new(phase.cos(), phase.sin()) * (w * norm);
            }

            fft.process_with_scratch(&mut buf, &mut scratch);

            // Parseval scaling (1 / N) + complex conjugate for frequency-domain inner product.
            let inv_n = 1.0 / KERNEL_FFT_SIZE as f64;
            let max_mag = buf.iter().map(|c| c.norm()).fold(0.0_f64, f64::max);
            let thresh = max_mag * 0.005;

            let mut entries = Vec::new();
            for (idx, c) in buf.iter().enumerate() {
                if c.norm() >= thresh {
                    entries.push((idx, c.conj() * inv_n));
                }
            }
            kernels.push(SparseKernelRow { entries });
        }

        Self {
            sample_rate,
            kernels,
        }
    }

    /// Computes the magnitude [`CqtSpectrogram`] for mono `samples` at `self.sample_rate`.
    pub fn compute(&self, samples: &[f64]) -> CqtSpectrogram {
        let total_bins = CQT_OCTAVES * CQT_BINS_PER_OCTAVE;
        let frame_rate = f64::from(self.sample_rate) / CQT_TOP_HOP as f64;

        if samples.is_empty() {
            return CqtSpectrogram {
                frames: Vec::new(),
                f_min_hz: CQT_F_MIN_HZ,
                bins_per_octave: CQT_BINS_PER_OCTAVE,
                octaves: CQT_OCTAVES,
                frame_rate,
            };
        }

        let num_frames = (samples.len() / CQT_TOP_HOP).max(1);
        let mut frames = vec![vec![0.0_f64; total_bins]; num_frames];

        let mut planner = FftPlanner::<f64>::new();
        let fft = planner.plan_fft_forward(KERNEL_FFT_SIZE);
        let mut scratch = vec![Complex::new(0.0, 0.0); fft.get_inplace_scratch_len()];
        let mut fft_buf = vec![Complex::new(0.0, 0.0); KERNEL_FFT_SIZE];

        let mut current = samples.to_vec();

        // Process from top octave (d = 0, C6..B6) down to bottom octave (d = 5, C1..B1).
        for decimation in 0..CQT_OCTAVES {
            let octave_idx = CQT_OCTAVES - 1 - decimation;
            let bin_offset = octave_idx * CQT_BINS_PER_OCTAVE;
            let hop = CQT_TOP_HOP >> decimation;
            let half_fft = KERNEL_FFT_SIZE / 2;

            for (frame_idx, frame) in frames.iter_mut().enumerate() {
                let center = frame_idx * hop + hop / 2;
                for (i, slot) in fft_buf.iter_mut().enumerate() {
                    let sample_pos = center as isize + i as isize - half_fft as isize;
                    let s = if sample_pos >= 0 && (sample_pos as usize) < current.len() {
                        current[sample_pos as usize]
                    } else {
                        0.0
                    };
                    *slot = Complex::new(s, 0.0);
                }

                fft.process_with_scratch(&mut fft_buf, &mut scratch);

                for (k, row) in self.kernels.iter().enumerate() {
                    let mut acc = Complex::new(0.0, 0.0);
                    for &(bin_idx, weight) in &row.entries {
                        acc += fft_buf[bin_idx] * weight;
                    }
                    frame[bin_offset + k] = acc.norm();
                }
            }

            if decimation + 1 < CQT_OCTAVES {
                current = decimate_by_two(&current);
            }
        }

        CqtSpectrogram {
            frames,
            f_min_hz: CQT_F_MIN_HZ,
            bins_per_octave: CQT_BINS_PER_OCTAVE,
            octaves: CQT_OCTAVES,
            frame_rate,
        }
    }
}

/// Anti-aliased 2× decimation using a zero-phase 2nd-order Butterworth low-pass
/// filter at `0.42 * fs_new` (`0.21 * fs_old`) followed by taking every 2nd sample.
fn decimate_by_two(samples: &[f64]) -> Vec<f64> {
    if samples.len() <= 2 {
        return samples.to_vec();
    }
    let mut work = samples.to_vec();

    // Cutoff at 0.21 * fs_old gives >20 dB attenuation at the new Nyquist (0.25 * fs_old).
    let omega = 2.0 * PI * 0.21;
    let sin_w = omega.sin();
    let cos_w = omega.cos();
    let alpha = sin_w / std::f64::consts::SQRT_2;

    let b0 = (1.0 - cos_w) * 0.5;
    let b1 = 1.0 - cos_w;
    let b2 = b0;
    let a0 = 1.0 + alpha;
    let a1 = -2.0 * cos_w;
    let a2 = 1.0 - alpha;
    let (b0, b1, b2, a1, a2) = (b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0);

    let (mut z1, mut z2) = (0.0_f64, 0.0_f64);
    for s in &mut work {
        let x = *s;
        let y = b0 * x + z1;
        z1 = b1 * x - a1 * y + z2;
        z2 = b2 * x - a2 * y;
        *s = y;
    }
    z1 = 0.0;
    z2 = 0.0;
    for s in work.iter_mut().rev() {
        let x = *s;
        let y = b0 * x + z1;
        z1 = b1 * x - a1 * y + z2;
        z2 = b2 * x - a2 * y;
        *s = y;
    }

    work.into_iter().step_by(2).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cqt_resolves_low_metal_fundamentals_and_mid_pitches_accurately() {
        let sr = 22_050;
        let engine = CqtEngine::new(sr);

        // Test C1 (32.7 Hz, 8-string/bass), E1 (41.2 Hz), A2 (110 Hz), A4 (440 Hz)
        let test_cases = [
            (32.703_2, 0_usize),  // C1 -> bin 0
            (41.203_4, 12_usize), // E1 (4 semitones above C1 -> bin 12)
            (110.0, 63_usize),    // A2 (21 semitones above C1 -> bin 63)
            (440.0, 135_usize),   // A4 (45 semitones above C1 -> bin 135)
        ];

        for (freq, expected_bin) in test_cases {
            // 3 seconds so low-frequency C1 windows sit cleanly inside steady state.
            let samples: Vec<f64> = (0..sr as usize * 3)
                .map(|i| (2.0 * PI * freq * i as f64 / f64::from(sr)).sin())
                .collect();

            let cqt = engine.compute(&samples);
            let mid_frame = &cqt.frames[cqt.frames.len() / 2];
            let (peak_bin, peak_val) = mid_frame
                .iter()
                .enumerate()
                .fold((0, 0.0_f64), |(bi, bv), (i, &v)| {
                    if v > bv { (i, v) } else { (bi, bv) }
                });

            assert!(
                peak_bin.abs_diff(expected_bin) <= 1,
                "freq {freq} Hz: expected bin {expected_bin}, got {peak_bin} (val {peak_val})"
            );
            assert!(
                (peak_val - 1.0).abs() < 0.2,
                "freq {freq} Hz: expected ~1.0 normalized amplitude, got {peak_val}"
            );
        }
    }
}
