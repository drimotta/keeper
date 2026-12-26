// SPDX-License-Identifier: GPL-3.0-or-later

//! High-level [`Analyzer`] facade coordinating audio decoding, canonical
//! pre-processing, tempo estimation, and key detection.

use std::path::Path;

use crate::audio::{AudioBuffer, CANONICAL_SAMPLE_RATE, decode};
use crate::dsp::cqt::CqtEngine;
use crate::error::KeeperError;
use crate::key::{KeyEstimate, estimator as key_estimator};
use crate::tempo::{TempoEstimate, estimator as tempo_estimator, onset};

/// Minimum audio duration (in seconds) required for reliable periodicity and
/// harmonic pitch-class estimation.
const MIN_DURATION_SECS: f64 = 1.0;

/// Complete key, tempo, and signal-level diagnostic result for one track.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisResult {
    /// Decoded track duration in seconds.
    pub duration_secs: f64,
    /// Native sample rate of the source audio before canonical resampling.
    pub source_sample_rate: u32,
    /// Crest factor (`20 * log10(peak / rms)`) of the source audio in dB.
    pub crest_factor_db: f64,
    /// Tempo (BPM) estimate and rhythmic diagnostics.
    pub tempo: TempoEstimate,
    /// Musical key estimate and harmonic/chroma diagnostics.
    pub key: KeyEstimate,
}

/// Reusable pure-DSP audio analyzer.
///
/// Precomputes the sparse Constant-Q Transform kernels once at construction so
/// batch evaluation across many files avoids repeated setup work.
pub struct Analyzer {
    cqt_engine: CqtEngine,
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyzer {
    /// Constructs an [`Analyzer`] with precomputed CQT kernels at
    /// [`CANONICAL_SAMPLE_RATE`] (22,050 Hz).
    pub fn new() -> Self {
        Self {
            cqt_engine: CqtEngine::new(CANONICAL_SAMPLE_RATE),
        }
    }

    /// Decodes a WAV, MP3, or FLAC file on disk and analyzes its key and tempo.
    pub fn analyze_file(&self, path: impl AsRef<Path>) -> Result<AnalysisResult, KeeperError> {
        let buffer = decode::decode_file(path)?;
        self.analyze_buffer(buffer)
    }

    /// Decodes audio bytes in memory (with an optional extension hint such as
    /// `"wav"`, `"mp3"`, or `"flac"`) and analyzes key and tempo.
    pub fn analyze_bytes(
        &self,
        bytes: Vec<u8>,
        extension_hint: Option<&str>,
    ) -> Result<AnalysisResult, KeeperError> {
        let buffer = decode::decode_bytes(bytes, extension_hint)?;
        self.analyze_buffer(buffer)
    }

    /// Analyzes raw mono floating-point PCM samples at `sample_rate` Hz.
    pub fn analyze_samples(
        &self,
        samples: &[f64],
        sample_rate: u32,
    ) -> Result<AnalysisResult, KeeperError> {
        let buffer = AudioBuffer::new(samples.to_vec(), sample_rate)?;
        self.analyze_buffer(buffer)
    }

    /// Analyzes a pre-decoded mono [`AudioBuffer`].
    pub fn analyze_buffer(&self, buffer: AudioBuffer) -> Result<AnalysisResult, KeeperError> {
        let duration_secs = buffer.duration_secs();
        if duration_secs < MIN_DURATION_SECS {
            return Err(KeeperError::InvalidInput(format!(
                "audio is too short ({duration_secs:.2}s); need at least {MIN_DURATION_SECS:.1}s"
            )));
        }

        let source_sample_rate = buffer.sample_rate;
        let crest_factor_db = buffer.crest_factor_db();
        let canonical = buffer.into_canonical()?;

        // Rhythm branch: multi-band onset envelope -> autocorrelation + comb BPM.
        let onset_env = onset::compute_onset_envelope(&canonical.samples, canonical.sample_rate);
        let tempo = tempo_estimator::estimate_tempo(&onset_env);

        // Pitch branch: octave-decimated CQT -> tuning -> HPSS + dual HPCP -> key.
        let cqt = self.cqt_engine.compute(&canonical.samples);
        let key = key_estimator::estimate_key(&cqt);

        Ok(AnalysisResult {
            duration_secs,
            source_sample_rate,
            crest_factor_db,
            tempo,
            key,
        })
    }
}
