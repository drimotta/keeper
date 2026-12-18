//! Keeper: offline tempo (BPM, beat positions) and key detection for audio.
//!
//! The entry point is [`Analyzer`]. Build one from an [`AnalyzerConfig`],
//! reuse it for many files, and read the results from [`Analysis`].
//!
//! Status: scaffold. The API shape follows docs/IMPLEMENTATION_PLAN.md §4;
//! analysis itself arrives milestone by milestone, and until then
//! [`Analyzer::analyze_path`] returns [`KeeperError::NotImplemented`].

// The core never needs `unsafe`; FFI crates that do live elsewhere.
#![forbid(unsafe_code)]

mod analyzer;
mod config;
mod error;
mod result;

pub use analyzer::Analyzer;
pub use config::AnalyzerConfig;
pub use error::KeeperError;
pub use result::{Analysis, Beat, KeyEstimate, Mode, PitchClass, Segment, TempoEstimate};

/// The library version, as set in Cargo.toml.
///
/// Need: lets the CLI and host apps report which build produced a result.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
