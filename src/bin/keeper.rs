// SPDX-License-Identifier: GPL-3.0-or-later

//! `keeper`: machine-readable CLI for musical key and tempo (BPM) detection.
//!
//! Reads audio bytes from `stdin` (or from `--file <path>`) and emits a single
//! JSON object on `stdout` so external processes such as web backends can run
//! analysis over a clean subprocess boundary without C/FFI bindings.

#![forbid(unsafe_code)]

use std::io::{self, Read};
use std::path::PathBuf;
use std::process::ExitCode;

use keeper::key::format_key_compact;
use keeper::{AnalysisResult, Analyzer};

/// Maximum number of bytes accepted on `stdin` (50 MiB) to guard against
/// accidental unbounded memory growth when invoked by a server process.
const MAX_STDIN_BYTES: u64 = 50 * 1024 * 1024;

const USAGE: &str = "\
Usage:
  keeper [--ext <EXTENSION>]        Read audio bytes from stdin and print JSON
  keeper --file <AUDIO_PATH>        Analyze a local audio file and print JSON

Options:
  --ext <EXT>     Optional container/codec hint for stdin (e.g. mp3, m4a, wav, flac)
  --file <PATH>   Read from a file on disk instead of stdin
  -h, --help      Show this help
";

/// Parsed command-line options for the `keeper` binary.
struct CliOptions {
    ext: Option<String>,
    file: Option<PathBuf>,
    help: bool,
}

/// Parses raw CLI arguments into [`CliOptions`].
fn parse_args(args: &[String]) -> Result<CliOptions, String> {
    let mut opts = CliOptions {
        ext: None,
        file: None,
        help: false,
    };

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                opts.help = true;
                return Ok(opts);
            }
            "--ext" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    return Err("--ext requires a value".to_string());
                };
                opts.ext = Some(val.trim().trim_start_matches('.').to_string());
            }
            "--file" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    return Err("--file requires a path".to_string());
                };
                opts.file = Some(PathBuf::from(val));
            }
            other => {
                return Err(format!("unknown argument '{other}'"));
            }
        }
        i += 1;
    }

    Ok(opts)
}

/// Formats an [`AnalysisResult`] as a compact, single-line JSON object without
/// pulling in external serialization crates.
fn format_json(result: &AnalysisResult) -> String {
    // Non-finite floats would produce invalid JSON; clamp them to 0.0.
    let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
    let key = format_key_compact(result.key.tonic, result.key.mode);

    format!(
        "{{\"bpm\":{:.2},\"bpmConfidence\":{:.4},\"key\":\"{}\",\"keyConfidence\":{:.4},\"tuningOffsetCents\":{:.2},\"durationSecs\":{:.2}}}",
        finite(result.tempo.bpm),
        finite(result.tempo.confidence),
        key,
        finite(result.key.confidence),
        finite(result.key.tuning_offset_cents),
        finite(result.duration_secs),
    )
}

/// Reads up to [`MAX_STDIN_BYTES`] from `stdin`, failing if input exceeds the
/// limit so the caller receives a clear error rather than truncated audio.
fn read_stdin_bounded() -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    let limit = MAX_STDIN_BYTES + 1;
    io::stdin()
        .take(limit)
        .read_to_end(&mut buf)
        .map_err(|err| format!("failed to read stdin: {err}"))?;
    if buf.len() as u64 > MAX_STDIN_BYTES {
        return Err(format!("stdin exceeds maximum size of {MAX_STDIN_BYTES} bytes"));
    }
    if buf.is_empty() {
        return Err("stdin was empty".to_string());
    }
    Ok(buf)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opts = match parse_args(&args) {
        Ok(opts) => opts,
        Err(msg) => {
            eprintln!("keeper: {msg}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    if opts.help {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }

    let analyzer = Analyzer::new();
    let result = if let Some(path) = opts.file {
        analyzer.analyze_file(path)
    } else {
        let bytes = match read_stdin_bounded() {
            Ok(bytes) => bytes,
            Err(msg) => {
                eprintln!("keeper: {msg}");
                return ExitCode::from(1);
            }
        };
        analyzer.analyze_bytes(bytes, opts.ext.as_deref())
    };

    match result {
        Ok(analysis) => {
            println!("{}", format_json(&analysis));
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("keeper: {err}");
            ExitCode::from(1)
        }
    }
}
