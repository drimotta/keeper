//! Public API surface of the `keeper` library.
//!
//! These tests use only what a host application can see from outside the
//! crate, so they break whenever the public contract changes by accident.

use std::io::ErrorKind;
use std::path::Path;

use keeper::{Analyzer, AnalyzerConfig, KeeperError};

/// Compile-time check that a type can be shared across threads and cloned.
///
/// Need: the host app may analyse on worker threads with one shared
/// `Analyzer` (docs/IMPLEMENTATION_PLAN.md §4).
fn assert_send_sync_clone<T: Send + Sync + Clone>() {}

#[test]
fn version_matches_the_crate_version() {
    assert_eq!(keeper::VERSION, env!("CARGO_PKG_VERSION"));
    assert!(!keeper::VERSION.is_empty());
}

#[test]
fn analyzer_builds_from_the_default_config() {
    assert!(Analyzer::new(AnalyzerConfig::default()).is_ok());
}

#[test]
fn analyzer_is_send_sync_and_clone() {
    assert_send_sync_clone::<Analyzer>();
}

#[test]
fn analyzing_a_missing_file_reports_an_io_error() {
    let analyzer = Analyzer::new(AnalyzerConfig::default()).unwrap();

    let error = analyzer
        .analyze_path("/definitely/not/here/song.wav")
        .unwrap_err();

    match error {
        KeeperError::Io(io) => assert_eq!(io.kind(), ErrorKind::NotFound),
        other => panic!("expected an I/O error, got {other:?}"),
    }
}

#[test]
fn analyzing_a_readable_file_reports_that_decoding_is_not_implemented() {
    let analyzer = Analyzer::new(AnalyzerConfig::default()).unwrap();
    // Any readable file will do until decoding lands in M1.
    let readable = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");

    let error = analyzer.analyze_path(&readable).unwrap_err();

    assert!(
        matches!(error, KeeperError::NotImplemented { .. }),
        "expected NotImplemented, got {error:?}"
    );
}

#[test]
fn errors_have_readable_messages() {
    let not_implemented = KeeperError::NotImplemented {
        feature: "audio decoding",
    };
    assert_eq!(
        not_implemented.to_string(),
        "audio decoding is not implemented yet"
    );

    let invalid = KeeperError::InvalidConfig("min_bpm must be positive".into());
    assert_eq!(
        invalid.to_string(),
        "invalid configuration: min_bpm must be positive"
    );
}
