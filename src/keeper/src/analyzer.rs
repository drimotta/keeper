//! The `Analyzer` facade: the library's single entry point.

use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use crate::{Analysis, AnalyzerConfig, KeeperError};

/// Runs the full analysis pipeline (decode → features → tempo → key).
///
/// Need: give the host application one object to configure once and reuse
/// across many files, so per-call setup cost (FFT plans, filterbanks) is
/// paid only once. Cloning is cheap: the shared state sits behind an `Arc`,
/// so sessions and FFI objects can hold their own handle.
#[derive(Debug, Clone)]
pub struct Analyzer {
    // Arc so clones share caches added in later milestones without copying.
    config: Arc<AnalyzerConfig>,
}

impl Analyzer {
    /// Builds an analyzer, validating the configuration eagerly so that bad
    /// settings fail at startup rather than mid-batch.
    pub fn new(config: AnalyzerConfig) -> Result<Self, KeeperError> {
        config.validate()?;
        Ok(Self {
            config: Arc::new(config),
        })
    }

    /// The configuration this analyzer was built with.
    pub fn config(&self) -> &AnalyzerConfig {
        &self.config
    }

    /// Analyses an audio file on disk.
    ///
    /// Currently opens the file (so missing or unreadable files are
    /// reported accurately) and then returns
    /// [`KeeperError::NotImplemented`], until decoding lands in M1.
    pub fn analyze_path(&self, path: impl AsRef<Path>) -> Result<Analysis, KeeperError> {
        let _file = File::open(path.as_ref())?;
        Err(KeeperError::NotImplemented {
            feature: "audio decoding",
        })
    }
}
