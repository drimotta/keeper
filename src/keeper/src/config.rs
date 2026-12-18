//! Analyzer configuration.

use crate::KeeperError;

/// Settings for an [`Analyzer`](crate::Analyzer).
///
/// Need: one place for every tunable, with defaults validated by
/// `keeper-eval`. Empty for now: fields (sample rate, BPM range, key
/// profile, …) arrive with the milestones that use them, which is why the
/// struct is `#[non_exhaustive]` and built through `Default`.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct AnalyzerConfig {}

impl AnalyzerConfig {
    /// Checks the settings are consistent, so bad configurations fail when
    /// the analyzer is built rather than in the middle of a batch.
    pub(crate) fn validate(&self) -> Result<(), KeeperError> {
        Ok(())
    }
}
