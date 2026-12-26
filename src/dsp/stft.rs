// SPDX-License-Identifier: GPL-3.0-or-later

//! Short-Time Fourier Transform (STFT) built on `rustfft`.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

use crate::dsp::window;

/// Complex positive-frequency STFT spectrogram (`0..=fft_size / 2` bins per frame).
#[derive(Debug, Clone)]
pub struct ComplexSpectrogram {
    /// Time-ordered frames, each containing `fft_size / 2 + 1` complex bins.
    pub frames: Vec<Vec<Complex<f64>>>,
    /// FFT window length in samples.
    pub fft_size: usize,
    /// Step size between consecutive frames in samples.
    pub hop_size: usize,
    /// Audio sample rate in Hz.
    pub sample_rate: u32,
}

impl ComplexSpectrogram {
    /// Returns the number of frequency bins per frame (`fft_size / 2 + 1`).
    pub fn num_bins(&self) -> usize {
        self.fft_size / 2 + 1
    }

    /// Returns the frequency in Hz corresponding to bin index `bin`.
    pub fn bin_to_hz(&self, bin: usize) -> f64 {
        bin as f64 * f64::from(self.sample_rate) / self.fft_size as f64
    }

    /// Returns the nearest bin index for frequency `hz`.
    pub fn hz_to_bin(&self, hz: f64) -> usize {
        let max_bin = self.num_bins().saturating_sub(1);
        ((hz * self.fft_size as f64 / f64::from(self.sample_rate)).round() as usize).min(max_bin)
    }

    /// Converts this complex spectrogram into a [`MagnitudeSpectrogram`].
    pub fn to_magnitude(&self) -> MagnitudeSpectrogram {
        let frames = self
            .frames
            .iter()
            .map(|frame| frame.iter().map(|c| c.norm()).collect())
            .collect();
        MagnitudeSpectrogram {
            frames,
            fft_size: self.fft_size,
            hop_size: self.hop_size,
            sample_rate: self.sample_rate,
        }
    }
}

/// Real-valued magnitude STFT spectrogram (`0..=fft_size / 2` bins per frame).
#[derive(Debug, Clone)]
pub struct MagnitudeSpectrogram {
    /// Time-ordered frames, each containing `fft_size / 2 + 1` bin magnitudes.
    pub frames: Vec<Vec<f64>>,
    /// FFT window length in samples.
    pub fft_size: usize,
    /// Step size between consecutive frames in samples.
    pub hop_size: usize,
    /// Audio sample rate in Hz.
    pub sample_rate: u32,
}

impl MagnitudeSpectrogram {
    /// Returns the number of frequency bins per frame (`fft_size / 2 + 1`).
    pub fn num_bins(&self) -> usize {
        self.fft_size / 2 + 1
    }

    /// Returns the frame rate in frames per second (`sample_rate / hop_size`).
    pub fn frame_rate(&self) -> f64 {
        f64::from(self.sample_rate) / self.hop_size as f64
    }

    /// Returns the nearest bin index for frequency `hz`.
    pub fn hz_to_bin(&self, hz: f64) -> usize {
        let max_bin = self.num_bins().saturating_sub(1);
        ((hz * self.fft_size as f64 / f64::from(self.sample_rate)).round() as usize).min(max_bin)
    }
}

/// Computes the Hann-windowed complex STFT of `samples`.
///
/// Pads short inputs with zeros so at least one frame is always produced when
/// `samples` is non-empty.
pub fn compute_stft(
    samples: &[f64],
    sample_rate: u32,
    fft_size: usize,
    hop_size: usize,
) -> ComplexSpectrogram {
    let num_bins = fft_size / 2 + 1;
    if samples.is_empty() || fft_size == 0 || hop_size == 0 {
        return ComplexSpectrogram {
            frames: Vec::new(),
            fft_size,
            hop_size,
            sample_rate,
        };
    }

    let win = window::hann(fft_size);
    let mut planner = FftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(fft_size);
    let mut scratch = vec![Complex::new(0.0, 0.0); fft.get_inplace_scratch_len()];
    let mut buffer = vec![Complex::new(0.0, 0.0); fft_size];

    let num_frames = if samples.len() <= fft_size {
        1
    } else {
        (samples.len() - fft_size) / hop_size + 1
    };

    let mut frames = Vec::with_capacity(num_frames);

    for frame_idx in 0..num_frames {
        let start = frame_idx * hop_size;
        for (i, slot) in buffer.iter_mut().enumerate() {
            let s = samples.get(start + i).copied().unwrap_or(0.0);
            *slot = Complex::new(s * win[i], 0.0);
        }
        fft.process_with_scratch(&mut buffer, &mut scratch);
        frames.push(buffer[..num_bins].to_vec());
    }

    ComplexSpectrogram {
        frames,
        fft_size,
        hop_size,
        sample_rate,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::parabolic_peak;

    #[test]
    fn stft_locates_pure_sine_wave_frequency_accurately() {
        let sr = 22_050;
        let freq = 440.0;
        let samples: Vec<f64> = (0..sr as usize)
            .map(|i| (2.0 * std::f64::consts::PI * freq * i as f64 / f64::from(sr)).sin())
            .collect();

        let spec = compute_stft(&samples, sr, 2048, 512);
        let mag = spec.to_magnitude();
        assert!(!mag.frames.is_empty());

        let frame = &mag.frames[mag.frames.len() / 2];
        let (peak_bin, _) = frame
            .iter()
            .enumerate()
            .fold((0, 0.0_f64), |(bi, bv), (i, &v)| {
                if v > bv { (i, v) } else { (bi, bv) }
            });

        let (delta, _) = parabolic_peak(frame[peak_bin - 1], frame[peak_bin], frame[peak_bin + 1]);
        let est_hz = (peak_bin as f64 + delta) * f64::from(sr) / 2048.0;
        assert!(
            (est_hz - freq).abs() < 0.5,
            "expected ~440 Hz, got {est_hz} Hz"
        );
    }
}
