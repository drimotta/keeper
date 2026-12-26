// SPDX-License-Identifier: GPL-3.0-or-later

//! Window functions for spectral analysis.

use std::f64::consts::PI;

/// Generates a periodic Hann window of length `len`.
///
/// Periodic form (`2πn / N`) satisfies the constant-overlap-add (COLA)
/// property for standard STFT hop sizes (`N/2`, `N/4`).
pub fn hann(len: usize) -> Vec<f64> {
    if len == 0 {
        return Vec::new();
    }
    if len == 1 {
        return vec![1.0];
    }
    let n = len as f64;
    (0..len)
        .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f64 / n).cos()))
        .collect()
}

/// Generates a 4-term Blackman-Harris window of length `len`.
///
/// Sidelobe suppression (~-92 dB) minimizes spectral leakage when resolving
/// closely spaced low-frequency harmonics.
pub fn blackman_harris(len: usize) -> Vec<f64> {
    if len == 0 {
        return Vec::new();
    }
    if len == 1 {
        return vec![1.0];
    }
    const A0: f64 = 0.358_75;
    const A1: f64 = 0.488_29;
    const A2: f64 = 0.141_28;
    const A3: f64 = 0.011_68;
    let n = len as f64;
    (0..len)
        .map(|i| {
            let x = 2.0 * PI * i as f64 / n;
            A0 - A1 * x.cos() + A2 * (2.0 * x).cos() - A3 * (3.0 * x).cos()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hann_window_starts_at_zero_and_peaks_at_center() {
        let w = hann(1024);
        assert_eq!(w.len(), 1024);
        assert!(w[0].abs() < 1e-12);
        assert!((w[512] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn blackman_harris_window_is_non_negative_and_peaks_near_one() {
        let w = blackman_harris(1024);
        assert_eq!(w.len(), 1024);
        assert!(w.iter().all(|&v| v >= -1e-12));
        assert!((w[512] - 1.0).abs() < 1e-4);
    }
}
