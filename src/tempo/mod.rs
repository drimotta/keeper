// SPDX-License-Identifier: GPL-3.0-or-later

//! Pure signal-processing tempo (BPM) estimation.
//!
//! Combines multi-band log-compressed spectral flux and complex-domain phase
//! deviation (resilient to brickwall-limited modern metal masters) with
//! autocorrelation + harmonic comb scoring and octave disambiguation.

pub mod estimator;
pub mod onset;

/// A candidate tempo peak ranked by periodicity score.
#[derive(Debug, Clone, PartialEq)]
pub struct TempoCandidate {
    /// Candidate tempo in beats per minute.
    pub bpm: f64,
    /// Weighted comb-filter periodicity score (higher is stronger).
    pub score: f64,
    /// Raw autocorrelation strength at the candidate lag (`[-1, 1]`).
    pub raw_acf: f64,
}

/// Relative onset energy across the three rhythmic frequency bands.
///
/// Useful for diagnosing double-kick dominance vs. snare backbeat balance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubbandEnergy {
    /// Kick / sub-bass (`20–150 Hz`) share of raw onset flux (`[0, 1]`).
    pub low_ratio: f64,
    /// Snare body / guitar chugs (`150–2500 Hz`) share of raw onset flux (`[0, 1]`).
    pub mid_ratio: f64,
    /// Cymbals / snare snap / pick attack (`2500–8000 Hz`) share (`[0, 1]`).
    pub high_ratio: f64,
}

/// Final tempo estimation result for a track.
#[derive(Debug, Clone, PartialEq)]
pub struct TempoEstimate {
    /// Primary detected tempo in BPM.
    pub bpm: f64,
    /// Half-time interpretation (`bpm / 2.0`).
    pub half_time_bpm: f64,
    /// Double-time interpretation (`bpm * 2.0`).
    pub double_time_bpm: f64,
    /// Periodicity confidence in `[0, 1]` based on peak strength and margin.
    pub confidence: f64,
    /// Fraction of ~10 s analysis windows agreeing within ±3% of the median tempo (`[0, 1]`).
    pub stability: f64,
    /// 10th-percentile local tempo across ~10 s windows (captures tempo drift in non-click recordings).
    pub drift_min_bpm: f64,
    /// 90th-percentile local tempo across ~10 s windows (captures tempo drift / accelerando).
    pub drift_max_bpm: f64,
    /// Top ranked BPM candidates (up to 5) for diagnostics and disambiguation.
    pub candidates: Vec<TempoCandidate>,
    /// Mean-per-bin raw onset energy split across low/mid/high bands.
    pub subband_energy: SubbandEnergy,
}
