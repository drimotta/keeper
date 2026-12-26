// SPDX-License-Identifier: GPL-3.0-or-later

//! Deterministic anti-aliased sample-rate conversion.
//!
//! Downsampling without low-pass filtering folds frequencies above the new
//! Nyquist rate into the musical spectrum, corrupting both CQT chroma and
//! onset envelopes. We apply a zero-phase (forward + backward) 2nd-order
//! Butterworth low-pass filter before Catmull-Rom cubic interpolation.

use crate::audio::AudioBuffer;
use crate::error::KeeperError;

/// Resamples `input` to `target_rate` Hz using anti-aliased cubic interpolation.
pub fn resample(input: &AudioBuffer, target_rate: u32) -> Result<AudioBuffer, KeeperError> {
    if target_rate == 0 {
        return Err(KeeperError::InvalidInput(
            "target sample rate must be greater than zero".into(),
        ));
    }
    if input.sample_rate == target_rate {
        return Ok(input.clone());
    }

    let mut work = input.samples.clone();

    // Anti-alias before downsampling at 0.45 * target_rate (just under the new Nyquist).
    if target_rate < input.sample_rate {
        let cutoff_hz = 0.45 * f64::from(target_rate);
        lowpass_zero_phase(&mut work, f64::from(input.sample_rate), cutoff_hz);
    }

    let ratio = f64::from(input.sample_rate) / f64::from(target_rate);
    let out_len = ((work.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    let last_idx = work.len() - 1;

    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = pos - idx as f64;

        let y0 = work[idx.saturating_sub(1)];
        let y1 = work[idx.min(last_idx)];
        let y2 = work[(idx + 1).min(last_idx)];
        let y3 = work[(idx + 2).min(last_idx)];

        out.push(catmull_rom(y0, y1, y2, y3, frac));
    }

    AudioBuffer::new(out, target_rate)
}

/// Evaluates a Catmull-Rom cubic spline at `t` in `[0, 1]` between `y1` and `y2`.
#[inline]
fn catmull_rom(y0: f64, y1: f64, y2: f64, y3: f64, t: f64) -> f64 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * y1)
        + (-y0 + y2) * t
        + (2.0 * y0 - 5.0 * y1 + 4.0 * y2 - y3) * t2
        + (-y0 + 3.0 * y1 - 3.0 * y2 + y3) * t3)
}

/// Applies a 2nd-order Butterworth low-pass biquad forward and backward for
/// zero phase shift and 4th-order (-24 dB/oct) roll-off.
fn lowpass_zero_phase(samples: &mut [f64], sample_rate: f64, cutoff_hz: f64) {
    let omega = 2.0 * std::f64::consts::PI * (cutoff_hz / sample_rate).clamp(1e-4, 0.49);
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

    // Forward pass (Direct Form II transposed).
    let (mut z1, mut z2) = (0.0_f64, 0.0_f64);
    for s in samples.iter_mut() {
        let x = *s;
        let y = b0 * x + z1;
        z1 = b1 * x - a1 * y + z2;
        z2 = b2 * x - a2 * y;
        *s = y;
    }

    // Backward pass cancels phase delay and doubles stopband attenuation.
    z1 = 0.0;
    z2 = 0.0;
    for s in samples.iter_mut().rev() {
        let x = *s;
        let y = b0 * x + z1;
        z1 = b1 * x - a1 * y + z2;
        z2 = b2 * x - a2 * y;
        *s = y;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downsampling_preserves_inband_tone_and_attenuates_aliasing_tone() {
        let sr_in = 44_100;
        let sr_out = 22_050;
        let n = sr_in as usize; // 1 second

        // 440 Hz tone (well inside passband)
        let inband: Vec<f64> = (0..n)
            .map(|i| (2.0 * std::f64::consts::PI * 440.0 * i as f64 / f64::from(sr_in)).sin())
            .collect();
        let buf_in = AudioBuffer::new(inband, sr_in).unwrap();
        let buf_out = resample(&buf_in, sr_out).unwrap();
        assert_eq!(buf_out.sample_rate, sr_out);
        assert_eq!(buf_out.samples.len(), sr_out as usize);

        let rms_inband = (buf_out.samples[2000..20_000]
            .iter()
            .map(|x| x * x)
            .sum::<f64>()
            / 18_000.0)
            .sqrt();
        assert!(
            (rms_inband - std::f64::consts::FRAC_1_SQRT_2).abs() < 0.02,
            "expected ~0.707 RMS for preserved 440 Hz tone, got {rms_inband}"
        );

        // 18 kHz tone (above 11.025 kHz target Nyquist — must be strongly attenuated)
        let high: Vec<f64> = (0..n)
            .map(|i| (2.0 * std::f64::consts::PI * 18_000.0 * i as f64 / f64::from(sr_in)).sin())
            .collect();
        let buf_high = AudioBuffer::new(high, sr_in).unwrap();
        let buf_high_out = resample(&buf_high, sr_out).unwrap();
        let rms_high = (buf_high_out.samples[2000..20_000]
            .iter()
            .map(|x| x * x)
            .sum::<f64>()
            / 18_000.0)
            .sqrt();
        assert!(
            rms_high < 0.05,
            "expected >26 dB attenuation of 18 kHz tone, got RMS {rms_high}"
        );
    }
}
