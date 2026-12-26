// SPDX-License-Identifier: GPL-3.0-or-later

//! Audio loading, mono normalization, DC blocking, and resampling.
//!
//! All downstream DSP stages operate on a canonical mono `f64` [`AudioBuffer`]
//! at [`CANONICAL_SAMPLE_RATE`] (22,050 Hz) so FFT bin spacings and filter
//! cutoffs are invariant to the source file's native format.

pub mod decode;
pub mod resample;

use crate::error::KeeperError;

/// Working sample rate (22,050 Hz) used by the analysis pipeline.
///
/// Nyquist at 11,025 Hz preserves both percussive transients (up to ~8 kHz)
/// and musical fundamentals/harmonics (up to C8 ≈ 4,186 Hz) while halving
/// FFT cost compared to 44.1 kHz.
pub const CANONICAL_SAMPLE_RATE: u32 = 22_050;

/// Mono, floating-point PCM audio buffer with its sample rate.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioBuffer {
    /// Mono samples normalized into roughly `[-1.0, 1.0]`.
    pub samples: Vec<f64>,
    /// Sample rate in Hertz.
    pub sample_rate: u32,
}

impl AudioBuffer {
    /// Creates a validated mono audio buffer.
    pub fn new(samples: Vec<f64>, sample_rate: u32) -> Result<Self, KeeperError> {
        if sample_rate == 0 {
            return Err(KeeperError::InvalidInput(
                "sample rate must be greater than zero".into(),
            ));
        }
        if samples.is_empty() {
            return Err(KeeperError::InvalidInput(
                "audio buffer must contain at least one sample".into(),
            ));
        }
        Ok(Self {
            samples,
            sample_rate,
        })
    }

    /// Returns the buffer duration in seconds.
    pub fn duration_secs(&self) -> f64 {
        self.samples.len() as f64 / f64::from(self.sample_rate)
    }

    /// Computes the signal crest factor (`20 * log10(peak / rms)`) in dB.
    ///
    /// Heavily brickwall-limited modern metal masters typically exhibit low
    /// crest factors (~4–8 dB), whereas uncompressed acoustic recordings sit
    /// higher (~12–20 dB). Returns `0.0` for silent signals.
    pub fn crest_factor_db(&self) -> f64 {
        let mut peak = 0.0_f64;
        let mut sum_sq = 0.0_f64;
        for &s in &self.samples {
            let a = s.abs();
            if a > peak {
                peak = a;
            }
            sum_sq += s * s;
        }
        let rms = (sum_sq / self.samples.len() as f64).sqrt();
        if rms <= 1e-12 || peak <= 1e-12 {
            return 0.0;
        }
        20.0 * (peak / rms).log10()
    }

    /// Removes DC offset using a first-order high-pass filter (~20 Hz cutoff).
    ///
    /// DC bias leaks into low-frequency FFT/CQT bins and distorts onset energy
    /// envelopes; a simple 1-pole recursive blocker removes it cleanly.
    pub fn remove_dc(&mut self) {
        // Pole radius r = exp(-2 * pi * fc / fs) for fc = 20 Hz.
        let r = (-2.0 * std::f64::consts::PI * 20.0 / f64::from(self.sample_rate)).exp();
        let mut prev_x = 0.0_f64;
        let mut prev_y = 0.0_f64;
        for sample in &mut self.samples {
            let x = *sample;
            let y = x - prev_x + r * prev_y;
            prev_x = x;
            prev_y = y;
            *sample = y;
        }
    }

    /// Scales samples so the peak absolute amplitude equals `1.0`.
    ///
    /// Silent buffers (peak ≤ `1e-12`) are left unchanged to avoid amplifying
    /// floating-point noise.
    pub fn normalize_peak(&mut self) {
        let peak = self
            .samples
            .iter()
            .fold(0.0_f64, |acc, &s| acc.max(s.abs()));
        if peak > 1e-12 {
            let scale = 1.0 / peak;
            for s in &mut self.samples {
                *s *= scale;
            }
        }
    }

    /// Prepares the buffer for analysis: removes DC, resamples to
    /// [`CANONICAL_SAMPLE_RATE`], and normalizes peak amplitude.
    pub fn into_canonical(mut self) -> Result<Self, KeeperError> {
        self.remove_dc();
        let mut resampled = if self.sample_rate != CANONICAL_SAMPLE_RATE {
            resample::resample(&self, CANONICAL_SAMPLE_RATE)?
        } else {
            self
        };
        resampled.normalize_peak();
        Ok(resampled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_or_zero_sample_rate() {
        assert!(AudioBuffer::new(vec![], 44_100).is_err());
        assert!(AudioBuffer::new(vec![0.0; 10], 0).is_err());
    }

    #[test]
    fn removes_dc_offset_while_preserving_ac_signal() {
        let sr = 22_050;
        let n = sr as usize; // 1 second
        let samples: Vec<f64> = (0..n)
            .map(|i| {
                let t = i as f64 / f64::from(sr);
                0.5 + 0.4 * (2.0 * std::f64::consts::PI * 440.0 * t).sin()
            })
            .collect();
        let mut buf = AudioBuffer::new(samples, sr).unwrap();
        buf.remove_dc();

        // Check steady-state second half has near-zero mean and preserved 440 Hz amplitude.
        let tail = &buf.samples[n / 2..];
        let mean: f64 = tail.iter().sum::<f64>() / tail.len() as f64;
        let peak = tail.iter().fold(0.0_f64, |a, &x| a.max(x.abs()));
        assert!(mean.abs() < 1e-3, "expected near-zero DC mean, got {mean}");
        assert!((peak - 0.4).abs() < 0.02, "expected ~0.4 peak, got {peak}");
    }

    #[test]
    fn sine_wave_crest_factor_is_about_3db() {
        let sr = 22_050;
        let samples: Vec<f64> = (0..sr as usize)
            .map(|i| (2.0 * std::f64::consts::PI * 220.0 * i as f64 / f64::from(sr)).sin())
            .collect();
        let buf = AudioBuffer::new(samples, sr).unwrap();
        let cf = buf.crest_factor_db();
        assert!((cf - 3.01).abs() < 0.05, "expected ~3.01 dB, got {cf}");
    }
}
