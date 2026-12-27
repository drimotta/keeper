# Keeper

> *Keeper of the Seven Keys* — keys A through G, seven of them.

**Keeper** is a pure signal-processing Rust library and CLI suite that detects a
song's **musical key** and **tempo (BPM)** from WAV, MP3, FLAC, and AAC/M4A
audio—completely offline, with **no neural networks, no HMMs, and no
corpus-trained statistical models**.

## Highlights

- **Pure Rust (`#![forbid(unsafe_code)]`)**: Zero C/FFI or system-library
  dependencies (`symphonia` for WAV/MP3/FLAC/AAC/M4A decoding, `rustfft` for
  FFTs).
- **Tempo (BPM) pipeline**:
  - Multi-band log-compressed spectral flux + complex-domain phase deviation
    (resilient to brickwall-limited modern metal masters).
  - Multiplicative low-band (`20–150 Hz`) pulse gating to anchor kick /
    *surdo* grooves and suppress upper-band 4:3 syncopation traps.
  - Unbiased normalized autocorrelation + harmonic comb scoring with unbiased
    parabolic sub-lag refinement.
  - 10-second windowed tempogram reporting tempo `stability` and `p10–p90`
    drift range for non-click-track recordings.
- **Musical key pipeline**:
  - Octave-decimated Constant-Q Transform spanning `C1 (32.7 Hz)` to `B6` at
    36 bins/octave—resolving drop-tuned 6/7/8-string guitars and 5-string bass.
  - Circular-mean A4 reference tuning offset estimation (`[-50, +50]` cents)
    over `C3–C6` to handle analog tape speed / varispeed without low-drum bias.
  - 2D median-filter Harmonic-Percussive Source Separation (HPSS) in CQT space.
  - Tuned dual-band HPCP (full-band + `32–208 Hz` bass-band) matched against
    analytical major/minor, Phrygian minor, and Mixolydian major templates with
    bass-root anchoring.
  - 18-second windowed key segmentation to surface mid-song modulations.

## Library usage

Add `keeper` as a path dependency in your `Cargo.toml`:

```toml
[dependencies]
keeper = { path = "../keeper/src" }
```

Analyze an audio file (reuse `Analyzer` across files to share precomputed CQT
kernels):

```rust
use keeper::Analyzer;

fn main() -> Result<(), keeper::KeeperError> {
    let analyzer = Analyzer::new();
    let result = analyzer.analyze_file("track.flac")?;

    println!(
        "{:.2} BPM (drift {:.1}-{:.1}, stability {:.2})",
        result.tempo.bpm,
        result.tempo.drift_min_bpm,
        result.tempo.drift_max_bpm,
        result.tempo.stability,
    );
    println!(
        "{} (A4 {:+.1} cents, confidence {:.2})",
        result.key,
        result.key.tuning_offset_cents,
        result.key.confidence,
    );
    Ok(())
}
```

In-memory bytes (`analyze_bytes`) and raw mono `f64` PCM (`analyze_samples` /
`analyze_buffer`) are also supported.

## Machine-readable CLI (`keeper`)

`keeper` reads audio bytes from `stdin` (up to 50 MiB, with an optional
`--ext` format hint) or from `--file <PATH>` and emits a single compact JSON
line on `stdout`—designed for subprocess integration with web backends or other
host apps without C/FFI bindings.

```bash
# Analyze a file on disk:
cargo run --release --bin keeper -- --file /path/to/song.flac

# Pipe audio bytes via stdin (with optional container/codec hint):
cargo run --release --bin keeper -- --ext m4a < /path/to/song.m4a
```

Example JSON output:

```json
{"bpm":160.39,"bpmConfidence":0.4400,"key":"Bm","keyConfidence":0.8300,"tuningOffsetCents":1.90,"durationSecs":334.40}
```

Exit codes: `0` on success, `1` on read/decode/analysis error, `2` on invalid
arguments.

## Local diagnostic CLI (`keeper-bench`)

`keeper-bench` evaluates local audio files and prints compact DSP diagnostics
(crest factor, HPSS harmonic ratio, sub-band onset split, top-5 BPM candidates,
drift range, A4 tuning offset, top-5 key candidates, key segments, and 12-bin
full/bass HPCP vectors).

```bash
# Single file:
cargo run --release --bin keeper-bench -- --file /path/to/song.flac

# Single file with filename redacted as track_01:
cargo run --release --bin keeper-bench -- --file /path/to/song.flac --anonymize

# Batch evaluation against a local CSV manifest (path,genre,expected_key,expected_bpm):
cargo run --release --bin keeper-bench -- /path/to/manifest.csv --anonymize
```

Manifest CSV format (header optional, `#` comments ignored):

```csv
path,genre,expected_key,expected_bpm
/path/to/song1.flac,metal,Bm,160
/path/to/song2.mp3,rock,Em,139
```

## Module layout

```text
src/
├── lib.rs              # Public API re-exports
├── analyzer.rs         # Reusable Analyzer facade
├── error.rs            # Typed KeeperError
├── audio/              # symphonia WAV/MP3/FLAC/AAC/M4A decoder, DC blocker, anti-aliased resampler
├── dsp/                # Windows, STFT, 2D median HPSS, octave-decimated CQT
├── tempo/              # Multi-band onset envelope, comb estimator, windowed tempogram
├── key/                # A4 tuning, dual CQT HPCP, analytical/modal templates, segmentation
└── bin/
    ├── keeper.rs       # Machine-readable JSON CLI (stdin or --file)
    └── keeper-bench.rs # Local-only evaluation and diagnostic CLI
```

## Development

```bash
# Run all unit, synthetic integration, CLI, and doc tests
cargo test

# Run tests in release mode (much faster for full-mix DSP tests)
cargo test --release

# Lint with warnings treated as errors
cargo clippy --all-targets -- -D warnings
```

## License

Licensed under the GNU General Public License v3.0 or later
(`GPL-3.0-or-later`). See [LICENSE](LICENSE).
