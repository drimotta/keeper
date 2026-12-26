// SPDX-License-Identifier: GPL-3.0-or-later

//! `keeper-bench`: local-only evaluation and diagnostic CLI for `keeper`.
//!
//! Runs against local WAV/MP3/FLAC files or a CSV manifest and prints compact
//! text diagnostics (with optional `--anonymize` to redact filenames/titles)
//! so DSP accuracy can be evaluated and refined without sharing audio files.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use keeper::key::{Mode, PitchClass, format_key_compact, parse_key_label};
use keeper::{AnalysisResult, Analyzer};

const USAGE: &str = "\
Usage:
  keeper-bench <manifest.csv> [--anonymize]
  keeper-bench --file <audio_path> [--anonymize]

Manifest CSV format (header optional, # comments ignored):
  path,genre,expected_key,expected_bpm

Options:
  --file <PATH>   Analyze a single audio file and print full DSP diagnostics
  --anonymize     Replace file names with track_01, track_02, ... in output
  -h, --help      Show this help
";

/// Parsed row from a benchmark CSV manifest.
struct ManifestRow {
    path: PathBuf,
    genre: String,
    expected_key: Option<(PitchClass, Mode)>,
    expected_bpm: Option<f64>,
}

/// Running accuracy totals for one genre or the overall corpus.
#[derive(Default)]
struct ScoreBoard {
    tracks: usize,
    bpm_total: usize,
    bpm_exact: usize,
    bpm_octave: usize,
    key_total: usize,
    key_exact: usize,
    key_mirex_sum: f64,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }

    let mut anonymize = false;
    let mut single_file: Option<PathBuf> = None;
    let mut manifest_path: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--anonymize" => anonymize = true,
            "--file" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    single_file = Some(PathBuf::from(p));
                } else {
                    eprintln!("keeper-bench: --file requires a path\n\n{USAGE}");
                    return ExitCode::from(2);
                }
            }
            other if other.starts_with('-') => {
                eprintln!("keeper-bench: unknown option '{other}'\n\n{USAGE}");
                return ExitCode::from(2);
            }
            other => {
                manifest_path = Some(PathBuf::from(other));
            }
        }
        i += 1;
    }

    let analyzer = Analyzer::new();

    if let Some(file) = single_file {
        let row = ManifestRow {
            path: file,
            genre: "single".into(),
            expected_key: None,
            expected_bpm: None,
        };
        return run_batch(&analyzer, &[row], anonymize);
    }

    let Some(manifest) = manifest_path else {
        eprintln!("keeper-bench: missing manifest.csv or --file\n\n{USAGE}");
        return ExitCode::from(2);
    };

    let rows = match parse_manifest(&manifest) {
        Ok(rows) => rows,
        Err(msg) => {
            eprintln!("keeper-bench: {msg}");
            return ExitCode::from(1);
        }
    };

    if rows.is_empty() {
        eprintln!("keeper-bench: manifest contained no tracks");
        return ExitCode::from(1);
    }

    run_batch(&analyzer, &rows, anonymize)
}

/// Runs analysis across all manifest rows, printing per-track diagnostics and
/// an aggregate summary table.
fn run_batch(analyzer: &Analyzer, rows: &[ManifestRow], anonymize: bool) -> ExitCode {
    let mut overall = ScoreBoard::default();
    let mut by_genre: BTreeMap<String, ScoreBoard> = BTreeMap::new();
    let mut failed = false;

    for (idx, row) in rows.iter().enumerate() {
        let label = if anonymize {
            format!("track_{:02}", idx + 1)
        } else {
            row.path
                .file_name()
                .map_or_else(|| row.path.display().to_string(), |n| n.to_string_lossy().into_owned())
        };

        match analyzer.analyze_file(&row.path) {
            Ok(res) => {
                print_track_diagnostics(&label, row, &res);
                record_scores(&mut overall, row, &res);
                record_scores(by_genre.entry(row.genre.clone()).or_default(), row, &res);
            }
            Err(err) => {
                failed = true;
                eprintln!("ERROR [{label}]: {err}");
            }
        }
    }

    if overall.tracks > 1 || overall.bpm_total > 0 || overall.key_total > 0 {
        println!("=== SUMMARY ===");
        for (genre, sb) in &by_genre {
            print_scoreboard(genre, sb);
        }
        if by_genre.len() > 1 {
            print_scoreboard("OVERALL", &overall);
        }
    }

    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// Prints a compact, self-contained DSP diagnostic report for one track.
fn print_track_diagnostics(label: &str, row: &ManifestRow, res: &AnalysisResult) {
    println!("--- [{label}] genre={} ---", row.genre);
    println!(
        "  signal: dur={:.1}s sr={}Hz crest={:.1}dB hpss_harm={:.2}",
        res.duration_secs,
        res.source_sample_rate,
        res.crest_factor_db,
        res.key.harmonic_energy_ratio
    );

    let bpm_status = match row.expected_bpm {
        Some(exp) => {
            let (tag, err_pct) = classify_bpm(exp, res.tempo.bpm);
            format!("expected={exp:.1} status={tag} (err={err_pct:+.1}%)")
        }
        None => "expected=n/a".into(),
    };
    println!(
        "  tempo:  detected={:.2} BPM (half={:.1}, dbl={:.1}) drift={:.1}-{:.1} conf={:.2} stab={:.2} | {bpm_status}",
        res.tempo.bpm,
        res.tempo.half_time_bpm,
        res.tempo.double_time_bpm,
        res.tempo.drift_min_bpm,
        res.tempo.drift_max_bpm,
        res.tempo.confidence,
        res.tempo.stability
    );
    println!(
        "          bands: low={:.2} mid={:.2} high={:.2}",
        res.tempo.subband_energy.low_ratio,
        res.tempo.subband_energy.mid_ratio,
        res.tempo.subband_energy.high_ratio
    );
    let bpm_cands: Vec<String> = res
        .tempo
        .candidates
        .iter()
        .map(|c| format!("{:.1}({:.2}/{:.2})", c.bpm, c.score, c.raw_acf))
        .collect();
    println!("          top5_bpm: {}", bpm_cands.join(", "));

    let det_key = format_key_compact(res.key.tonic, res.key.mode);
    let rel_key = format_key_compact(res.key.relative_tonic, res.key.relative_mode);
    let key_status = match row.expected_key {
        Some((et, em)) => {
            let (tag, mirex) = classify_key((et, em), (res.key.tonic, res.key.mode));
            format!(
                "expected={} status={tag} (mirex={mirex:.1})",
                format_key_compact(et, em)
            )
        }
        None => "expected=n/a".into(),
    };
    println!(
        "  key:    detected={det_key} (rel={rel_key}) cents={:+.1} conf={:.2} | {key_status}",
        res.key.tuning_offset_cents, res.key.confidence
    );
    let key_cands: Vec<String> = res
        .key
        .candidates
        .iter()
        .map(|c| {
            format!(
                "{}({:.2}:f={:.2},b={:.2})",
                format_key_compact(c.tonic, c.mode),
                c.score,
                c.full_score,
                c.bass_score
            )
        })
        .collect();
    println!("          top5_key: {}", key_cands.join(", "));
    if res.key.segments.len() > 1 {
        let segs: Vec<String> = res
            .key
            .segments
            .iter()
            .map(|s| {
                format!(
                    "{}-{}:{}",
                    format_mmss(s.start_secs),
                    format_mmss(s.end_secs),
                    format_key_compact(s.tonic, s.mode)
                )
            })
            .collect();
        println!("          segments: {}", segs.join(" | "));
    }
    println!("          full_hpcp: {}", format_chroma(&res.key.full_chroma));
    println!("          bass_hpcp: {}", format_chroma(&res.key.bass_chroma));
}

/// Formats seconds as `M:SS`.
fn format_mmss(secs: f64) -> String {
    let total = secs.round().max(0.0) as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

/// Formats a 12-bin chroma vector aligned to chromatic note names `C..B`.
fn format_chroma(chroma: &[f64; 12]) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    NAMES
        .iter()
        .zip(chroma.iter())
        .map(|(n, v)| format!("{n}:{v:.2}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Classifies BPM accuracy against `expected` using standard ±2% tolerance
/// and 2× / 0.5× octave checks.
fn classify_bpm(expected: f64, detected: f64) -> (&'static str, f64) {
    let err_pct = ((detected - expected) / expected) * 100.0;
    if err_pct.abs() <= 2.0 {
        ("EXACT", err_pct)
    } else if ((detected - expected * 2.0).abs() / (expected * 2.0)) <= 0.02 {
        ("2X", err_pct)
    } else if ((detected - expected * 0.5).abs() / (expected * 0.5)) <= 0.02 {
        ("0.5X", err_pct)
    } else {
        ("MISS", err_pct)
    }
}

/// Classifies key accuracy using the standard MIREX tonal similarity weights:
/// exact = 1.0, perfect fifth = 0.5, relative major/minor = 0.3, parallel = 0.2.
fn classify_key(
    expected: (PitchClass, Mode),
    detected: (PitchClass, Mode),
) -> (&'static str, f64) {
    let (et, em) = expected;
    let (dt, dm) = detected;
    if et == dt && em == dm {
        return ("EXACT", 1.0);
    }
    if em == dm {
        let diff = (dt.index() + 12 - et.index()) % 12;
        if diff == 7 || diff == 5 {
            return ("FIFTH", 0.5);
        }
    }
    if keeper::key::estimator::relative_key(et, em) == (dt, dm) {
        return ("RELATIVE", 0.3);
    }
    if et == dt && em != dm {
        return ("PARALLEL", 0.2);
    }
    ("MISS", 0.0)
}

fn record_scores(sb: &mut ScoreBoard, row: &ManifestRow, res: &AnalysisResult) {
    sb.tracks += 1;
    if let Some(exp_bpm) = row.expected_bpm {
        sb.bpm_total += 1;
        match classify_bpm(exp_bpm, res.tempo.bpm).0 {
            "EXACT" => {
                sb.bpm_exact += 1;
                sb.bpm_octave += 1;
            }
            "2X" | "0.5X" => {
                sb.bpm_octave += 1;
            }
            _ => {}
        }
    }
    if let Some(exp_key) = row.expected_key {
        sb.key_total += 1;
        let (tag, mirex) = classify_key(exp_key, (res.key.tonic, res.key.mode));
        if tag == "EXACT" {
            sb.key_exact += 1;
        }
        sb.key_mirex_sum += mirex;
    }
}

fn print_scoreboard(name: &str, sb: &ScoreBoard) {
    let bpm_str = if sb.bpm_total > 0 {
        format!(
            "BPM exact={}/{} ({:.0}%) oct={}/{} ({:.0}%)",
            sb.bpm_exact,
            sb.bpm_total,
            100.0 * sb.bpm_exact as f64 / sb.bpm_total as f64,
            sb.bpm_octave,
            sb.bpm_total,
            100.0 * sb.bpm_octave as f64 / sb.bpm_total as f64,
        )
    } else {
        "BPM n/a".into()
    };

    let key_str = if sb.key_total > 0 {
        format!(
            "KEY exact={}/{} ({:.0}%) mirex={:.1}%",
            sb.key_exact,
            sb.key_total,
            100.0 * sb.key_exact as f64 / sb.key_total as f64,
            100.0 * sb.key_mirex_sum / sb.key_total as f64,
        )
    } else {
        "KEY n/a".into()
    };

    println!("  {name:<12} n={:<3} | {bpm_str} | {key_str}", sb.tracks);
}

/// Parses a CSV manifest (`path,genre,expected_key,expected_bpm`).
fn parse_manifest(path: &Path) -> Result<Vec<ManifestRow>, String> {
    let content = fs::read_to_string(path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut rows = Vec::new();

    for (line_no, raw_line) in content.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Skip optional header row.
        if line_no == 0 && line.to_ascii_lowercase().starts_with("path,") {
            continue;
        }
        let cols: Vec<&str> = line.split(',').map(str::trim).collect();
        if cols.is_empty() || cols[0].is_empty() {
            continue;
        }
        let raw_path = PathBuf::from(cols[0]);
        let resolved_path = if raw_path.is_absolute() {
            raw_path
        } else {
            base_dir.join(raw_path)
        };
        let genre = cols
            .get(1)
            .filter(|s| !s.is_empty())
            .map_or_else(|| "unknown".to_string(), |s| (*s).to_string());
        let expected_key = cols
            .get(2)
            .filter(|s| !s.is_empty())
            .and_then(|s| parse_key_label(s));
        let expected_bpm = cols
            .get(3)
            .filter(|s| !s.is_empty())
            .and_then(|s| s.parse::<f64>().ok());

        rows.push(ManifestRow {
            path: resolved_path,
            genre,
            expected_key,
            expected_bpm,
        });
    }
    Ok(rows)
}
