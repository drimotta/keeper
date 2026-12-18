//! Command-line argument parsing for the `keeper` binary.

// Hand-rolled until `clap` is vendored (see STACK.md): this keeps the
// scaffold free of dependencies, so it builds offline today.

use std::ffi::OsString;
use std::path::PathBuf;

/// Help text, printed by `keeper --help` and after usage errors.
pub const USAGE: &str = "\
Usage: keeper <command> [arguments]

Commands:
  analyze <FILES>...   Detect tempo and key of one or more audio files
  help                 Show this help

Options:
  -h, --help           Show this help
  -V, --version        Show the version
";

/// What the user asked the CLI to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    /// Print the help text.
    Help,
    /// Print the version.
    Version,
    /// Analyse each file in turn.
    Analyze {
        /// Input files, in the order given.
        files: Vec<PathBuf>,
    },
}

/// A command line that can't be understood. The CLI exits with status 2.
#[derive(Debug, PartialEq, Eq)]
pub struct UsageError(pub String);

/// Parses the arguments that follow the program name.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, UsageError> {
    let mut args = args.into_iter();
    let Some(first) = args.next() else {
        return Err(UsageError("missing command".into()));
    };
    // Commands and flags must be UTF-8; file names (parsed later) need not be.
    let Some(first) = first.to_str() else {
        return Err(UsageError(format!("unknown command {first:?}")));
    };

    match first {
        "help" | "-h" | "--help" => Ok(Command::Help),
        "-V" | "--version" => Ok(Command::Version),
        "analyze" => parse_files(args).map(|files| Command::Analyze { files }),
        other => Err(UsageError(format!("unknown command '{other}'"))),
    }
}

/// Collects input files, rejecting options; `--` ends option parsing so
/// files whose names start with `-` can still be given.
fn parse_files(args: impl Iterator<Item = OsString>) -> Result<Vec<PathBuf>, UsageError> {
    let mut files = Vec::new();
    let mut options_ended = false;

    for arg in args {
        if !options_ended {
            if arg == "--" {
                options_ended = true;
                continue;
            }
            // to_string_lossy: an option is only recognised by its leading
            // dash, and a non-UTF-8 option is reported, not silently treated
            // as a file.
            let text = arg.to_string_lossy();
            if text.starts_with('-') && text.len() > 1 {
                return Err(UsageError(format!("unknown option '{text}'")));
            }
        }
        files.push(PathBuf::from(arg));
    }

    if files.is_empty() {
        return Err(UsageError("no input files given".into()));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turns string literals into the `OsString`s `parse` receives.
    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    /// Unwraps a usage error's message, failing the test on success.
    fn usage_error(args: &[&str]) -> String {
        match parse(os(args)) {
            Err(UsageError(message)) => message,
            Ok(command) => panic!("expected a usage error, got {command:?}"),
        }
    }

    #[test]
    fn no_arguments_is_a_usage_error() {
        assert!(usage_error(&[]).contains("command"));
    }

    #[test]
    fn help_flags_and_command_ask_for_help() {
        for args in [&["--help"][..], &["-h"], &["help"]] {
            assert_eq!(parse(os(args)), Ok(Command::Help), "{args:?}");
        }
    }

    #[test]
    fn version_flags_ask_for_the_version() {
        for args in [&["--version"][..], &["-V"]] {
            assert_eq!(parse(os(args)), Ok(Command::Version), "{args:?}");
        }
    }

    #[test]
    fn analyze_takes_files_in_order() {
        assert_eq!(
            parse(os(&["analyze", "a.wav", "b.flac"])),
            Ok(Command::Analyze {
                files: vec!["a.wav".into(), "b.flac".into()],
            })
        );
    }

    #[test]
    fn analyze_needs_at_least_one_file() {
        assert!(usage_error(&["analyze"]).contains("no input files"));
    }

    #[test]
    fn analyze_rejects_unknown_options() {
        assert!(usage_error(&["analyze", "--format", "json"]).contains("--format"));
    }

    #[test]
    fn double_dash_allows_files_that_start_with_a_dash() {
        assert_eq!(
            parse(os(&["analyze", "--", "-odd.wav"])),
            Ok(Command::Analyze {
                files: vec!["-odd.wav".into()],
            })
        );
    }

    #[test]
    fn unknown_commands_are_named_in_the_error() {
        assert!(usage_error(&["frobnicate"]).contains("frobnicate"));
    }

    #[cfg(unix)]
    #[test]
    fn file_names_need_not_be_utf8() {
        use std::os::unix::ffi::OsStringExt;

        let odd = OsString::from_vec(vec![b's', 0xFF, b'.', b'w', b'a', b'v']);
        let args = vec![OsString::from("analyze"), odd.clone()];

        assert_eq!(
            parse(args),
            Ok(Command::Analyze {
                files: vec![PathBuf::from(odd)],
            })
        );
    }
}
