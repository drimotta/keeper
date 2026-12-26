// SPDX-License-Identifier: GPL-3.0-or-later

//! Core deterministic digital signal processing primitives: windowing, STFT,
//! 2D median-filter HPSS, and octave-decimated Constant-Q Transform (CQT).

pub mod cqt;
pub mod hpss;
pub mod stft;
pub mod window;

/// Estimates sub-bin peak offset and interpolated height via quadratic
/// (parabolic) interpolation through three adjacent samples `(y_prev, y_curr, y_next)`.
///
/// Returns `(delta, peak_value)` where `delta` is clamped to `[-0.5, 0.5]`.
/// Used for sub-bin frequency estimation (tuning) and sub-frame lag refinement (BPM).
pub fn parabolic_peak(y_prev: f64, y_curr: f64, y_next: f64) -> (f64, f64) {
    let denom = y_prev - 2.0 * y_curr + y_next;
    if denom.abs() <= 1e-15 {
        return (0.0, y_curr);
    }
    let delta = (0.5 * (y_prev - y_next) / denom).clamp(-0.5, 0.5);
    let peak = y_curr - 0.25 * (y_prev - y_next) * delta;
    (delta, peak)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parabolic_peak_finds_exact_vertex_of_quadratic() {
        // y(x) = 10 - (x - 0.25)^2 evaluated at x = -1, 0, 1
        let f = |x: f64| 10.0 - (x - 0.25).powi(2);
        let (delta, peak) = parabolic_peak(f(-1.0), f(0.0), f(1.0));
        assert!((delta - 0.25).abs() < 1e-12);
        assert!((peak - 10.0).abs() < 1e-12);
    }
}
