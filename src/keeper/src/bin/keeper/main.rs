//! `keeper`: command-line front end to the keeper library, for testing and
//! evaluation. It only calls the library's public API.

mod args;

use std::path::Path;
use std::process::ExitCode;

use args::{Command, USAGE, UsageError};
use keeper::{Analysis, Analyzer, AnalyzerConfig, KeeperError};

/// Exit status when at least one input file could not be analysed.
const EXIT_FILE_FAILED: u8 = 1;
/// Exit status when the command line couldn't be understood.
const EXIT_USAGE: u8 = 2;

/// Parses the command line, runs the command and maps the outcome to the
/// documented exit statuses (0 success, 1 a file failed, 2 bad usage).
fn main() -> ExitCode {
    match args::parse(std::env::args_os().skip(1)) {
        Ok(Command::Help) => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ok(Command::Version) => {
            println!("keeper {}", keeper::VERSION);
            ExitCode::SUCCESS
        }
        Ok(Command::Analyze { files }) => analyze(&files),
        Err(UsageError(message)) => {
            eprintln!("keeper: {message}\n\n{USAGE}");
            ExitCode::from(EXIT_USAGE)
        }
    }
}

/// Analyses every file, printing one result line per file to stdout and one
/// error line per failure to stderr. Keeps going after a failure so a batch
/// reports everything at once.
fn analyze(files: &[impl AsRef<Path>]) -> ExitCode {
    let analyzer = match Analyzer::new(AnalyzerConfig::default()) {
        Ok(analyzer) => analyzer,
        Err(error) => {
            eprintln!("keeper: {error}");
            return ExitCode::from(EXIT_FILE_FAILED);
        }
    };

    let mut failed = false;
    for file in files {
        let file = file.as_ref();
        match analyzer.analyze_path(file) {
            Ok(analysis) => println!("{}: {}", file.display(), summary(&analysis)),
            Err(error) => {
                failed = true;
                report(file, &error);
            }
        }
    }

    if failed {
        ExitCode::from(EXIT_FILE_FAILED)
    } else {
        ExitCode::SUCCESS
    }
}

/// One-line text summary: each segment's time range, tempo and key.
fn summary(analysis: &Analysis) -> String {
    analysis
        .segments
        .iter()
        .map(|segment| {
            format!(
                "{:.2}s–{:.2}s {}, {}",
                segment.start, segment.end, segment.tempo, segment.key
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Prints a failure for one file to stderr, prefixed with its path.
fn report(file: &Path, error: &KeeperError) {
    eprintln!("keeper: {}: {error}", file.display());
}
