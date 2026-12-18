//! End-to-end tests of the `keeper` binary.
//!
//! They run the built executable, so they check what a user sees: output,
//! error messages and exit codes (0 success, 1 a file failed, 2 bad usage).

use std::path::Path;
use std::process::{Command, Output};

/// Runs the `keeper` binary built for this test with the given arguments.
// A helper outside #[test] isn't covered by clippy's test exemption, but a
// binary that can't start should fail the test loudly.
#[allow(clippy::expect_used)]
fn keeper(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_keeper"))
        .args(args)
        .output()
        .expect("the keeper binary should start")
}

/// Captured stdout as text.
fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Captured stderr as text.
fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn version_prints_the_library_version() {
    let output = keeper(&["--version"]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stdout(&output), format!("keeper {}\n", keeper::VERSION));
}

#[test]
fn help_prints_usage_to_stdout() {
    let output = keeper(&["--help"]);

    assert_eq!(output.status.code(), Some(0));
    assert!(stdout(&output).contains("Usage: keeper"));
}

#[test]
fn no_arguments_prints_usage_and_exits_2() {
    let output = keeper(&[]);

    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("Usage: keeper"));
}

#[test]
fn unknown_command_exits_2_and_names_it() {
    let output = keeper(&["frobnicate"]);

    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("frobnicate"));
}

#[test]
fn analyze_without_files_exits_2() {
    assert_eq!(keeper(&["analyze"]).status.code(), Some(2));
}

#[test]
fn analyzing_a_missing_file_exits_1_with_its_path() {
    let output = keeper(&["analyze", "/definitely/not/here/song.wav"]);

    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("/definitely/not/here/song.wav"));
}

#[test]
fn analyzing_a_readable_file_reaches_the_library() {
    // Any readable file reaches the library, which reports that decoding
    // isn't implemented yet: proof that the CLI calls into the library.
    let readable = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let output = keeper(&["analyze", readable.to_str().unwrap()]);

    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("not implemented yet"));
}

#[test]
fn every_file_is_attempted_even_after_a_failure() {
    let output = keeper(&["analyze", "/missing/one.wav", "/missing/two.wav"]);

    assert_eq!(output.status.code(), Some(1));
    let errors = stderr(&output);
    assert!(errors.contains("one.wav") && errors.contains("two.wav"));
}
