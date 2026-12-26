// SPDX-License-Identifier: GPL-3.0-or-later

//! Keeper: pure signal-processing library for musical key and tempo (BPM)
//! detection without statistical or machine-learning models.
//!
//! # Quick start
//!
//! ```no_run
//! use keeper::Analyzer;
//!
//! let analyzer = Analyzer::new();
//! let result = analyzer.analyze_file("track.flac")?;
//! println!("{} BPM, {}", result.tempo.bpm, result.key);
//! # Ok::<(), keeper::KeeperError>(())
//! ```

#![forbid(unsafe_code)]

pub mod analyzer;
pub mod audio;
pub mod dsp;
pub mod error;
pub mod key;
pub mod tempo;

pub use analyzer::{AnalysisResult, Analyzer};
pub use error::KeeperError;
pub use key::{KeyCandidate, KeyEstimate, KeySegment, Mode, PitchClass};
pub use tempo::{SubbandEnergy, TempoCandidate, TempoEstimate};
