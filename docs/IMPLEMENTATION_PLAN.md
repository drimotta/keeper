# Keeper — Implementation plan

This is the detailed, test-first plan behind [ROADMAP.md](ROADMAP.md). It is
written so that any contributor (human or agent) can pick up a milestone,
read its section, and start with the first failing test.

Contents:

1. [Conventions](#1-conventions)
2. [Glossary](#2-glossary)
3. [Architecture](#3-architecture)
4. [Public API](#4-public-api)
5. [Internal data representation](#5-internal-data-representation)
6. [Dependencies and air-gap procedure](#6-dependencies-and-air-gap-procedure)
7. [Phase 0 milestones](#7-phase-0--foundations)
8. [Phase 1 milestones](#8-phase-1--constant-tempo-and-key)
9. [Phase 2 milestones](#9-phase-2--changing-but-quantized-tempo-and-key)
10. [Phase 3 milestones](#10-phase-3--free-timing-and-microtonal-music)
11. [Testing strategy](#11-testing-strategy)
12. [Performance, robustness and error handling](#12-performance-robustness-and-error-handling)
13. [Open questions](#13-open-questions)
14. [References](#14-references)

---

## 1. Conventions

These follow the workspace `AGENTS.md`. They are repeated here because they
shape every milestone.

- **TDD is mandatory.** Every milestone below lists its tests *before* its
  implementation tasks. Write the test, watch it fail, implement, refactor.
- **Code lives under `src/`, documents under `docs/`.** Integration tests live
  in `tests/` (Cargo convention), benchmarks in `benches/`.
- **Every public and private item has a `///` doc comment** stating its
  purpose and the need it solves. Add a plain `//` comment wherever an
  implementation choice is non-obvious (a magic constant, a numerical trick,
  a deviation from the paper). The goal is that the next agent finds and
  reuses existing code instead of rewriting it.
- **Separation of concerns.** Decoding knows nothing about tempo, tempo knows
  nothing about files, and the CLI only calls the public API (see
  [§3.2](#32-module-dependency-rules)).
- **Git.** One worktree per task, created as a sibling of `src/`. Commits are
  small and signed, and show how the work evolved: a failing test, then the
  code that makes it pass, then the refactor. No `Co-Authored-By` lines.
- **Privacy.** Nothing from this repository is published.

## 2. Glossary

| Term | Meaning |
|------|---------|
| **BPM** | Beats per minute. Beats per second = BPM / 60. |
| **Frame / hop** | Analysis frames are `n_fft` samples long and advance by `hop` samples. |
| **STFT** | Short-time Fourier transform: a magnitude spectrogram of shape *frames × bins*. |
| **Mel spectrogram** | STFT magnitudes pooled into perceptually spaced bands. |
| **CQT** | Constant-Q transform: logarithmically spaced bins, *B* bins per octave, aligned with musical pitch. |
| **HPSS** | Harmonic/percussive source separation by median filtering along time vs. frequency. |
| **Onset envelope** | A 1-D signal, one value per frame, peaking where notes or drums start. |
| **Tempogram** | Time × tempo representation of local periodicity in the onset envelope. |
| **Chroma** | 12 (or more) pitch-class energies per frame, with octaves folded together. |
| **Key profile** | A 12-element template of pitch-class weights for a major or minor key (Krumhansl–Schmuckler, Temperley, …). |
| **HMM / Viterbi** | Hidden Markov model / the algorithm for its most likely state path. |
| **Acc1 / Acc2** | Tempo accuracy within ±4%. Acc2 also accepts ×2, ×½, ×3, ×⅓ errors. |
| **MIREX key score** | Key accuracy: 1.0 correct, 0.5 fifth, 0.3 relative, 0.2 parallel, 0 otherwise. |
| **EDO / TET** | Equal division of the octave (12-EDO is standard Western tuning). |
| **Cents** | 1/100 of a 12-EDO semitone; 1200 cents per octave. |

## 3. Architecture

### 3.1 Package layout

A single Cargo package that is a library first. The binaries are
feature-gated, so a host app depending on `keeper` with
`default-features = false` compiles none of the CLI dependencies.

```
keeper/
├── Cargo.toml
├── rust-toolchain.toml
├── .cargo/config.toml          # vendored source replacement, offline
├── vendor/                     # cargo vendor output (committed or provided out-of-band, see §6)
├── src/
│   ├── lib.rs                  # public API re-exports only
│   ├── analyzer.rs             # Analyzer facade: orchestrates the pipeline
│   ├── config.rs               # AnalyzerConfig and per-stage configs
│   ├── result.rs               # Analysis, Segment, Beat, Key, Scale, Confidence
│   ├── error.rs                # KeeperError
│   ├── audio/                  # decoding, downmix, resampling (no DSP)
│   │   ├── mod.rs
│   │   ├── decode.rs
│   │   └── resample.rs
│   ├── dsp/                    # signal transforms, no musical knowledge
│   │   ├── mod.rs
│   │   ├── matrix.rs           # small row-major Matrix<f32>
│   │   ├── window.rs
│   │   ├── stft.rs
│   │   ├── mel.rs
│   │   ├── cqt.rs
│   │   ├── hpss.rs
│   │   └── filters.rs          # median filter, smoothing, normalisation
│   ├── features/               # musically meaningful features built on dsp
│   │   ├── mod.rs
│   │   ├── onset.rs
│   │   ├── tuning.rs
│   │   ├── chroma.rs
│   │   └── tempogram.rs
│   ├── seq/                    # generic sequence models, knows nothing about music
│   │   ├── mod.rs
│   │   ├── viterbi.rs
│   │   └── dp.rs
│   ├── tempo/                  # tempo estimation and beat tracking
│   │   ├── mod.rs
│   │   ├── global.rs           # phase 1
│   │   ├── beats.rs            # phase 1 DP beat tracker
│   │   └── segments.rs         # phase 2 HMM
│   ├── key/                    # key / scale estimation
│   │   ├── mod.rs
│   │   ├── profiles.rs
│   │   ├── global.rs           # phase 1
│   │   ├── segments.rs         # phase 2 HMM
│   │   └── scale.rs            # phase 3 microtonal
│   ├── testkit/                # synthetic signals (feature `testkit`)
│   │   ├── mod.rs
│   │   ├── clicks.rs
│   │   ├── tones.rs
│   │   └── song.rs             # composed scenarios with ground truth
│   ├── eval/                   # metrics + dataset loading (feature `eval`)
│   │   ├── mod.rs
│   │   ├── metrics.rs
│   │   ├── datasets.rs
│   │   └── report.rs
│   └── bin/
│       ├── keeper.rs           # analysis CLI (feature `cli`)
│       └── keeper-eval.rs      # evaluation CLI (features `cli`, `eval`, `testkit`)
├── tests/                      # integration tests (public API only)
│   ├── fixtures/               # tiny committed audio files (< 100 KB each)
│   └── *.rs
├── benches/
└── docs/
```

### 3.2 Module dependency rules

Arrows mean "may depend on". Anything not shown is forbidden. Each rule is
checked in code review, and later by a small test that greps `use` lines.

```
bin/*  ──▶  lib public API (analyzer, config, result, error) [+ eval, testkit]
analyzer ──▶ audio, features, tempo, key, config, result, error
tempo   ──▶ features, seq, dsp
key     ──▶ features, seq, dsp
features ─▶ dsp
eval    ──▶ result (and testkit for synthetic sets)
testkit ──▶ (nothing internal)
audio, dsp, seq ──▶ (nothing internal except error)
```

Why: `seq` and `dsp` stay reusable and trivially unit-testable; `tempo` and
`key` never touch files; the host app sees only the facade.

### 3.3 Feature flags

| Feature   | Default | Enables |
|-----------|---------|---------|
| `cli`     | yes     | `keeper` binary, `clap`, `serde_json` (implies `serde`) |
| `serde`   | no      | `Serialize`/`Deserialize` on result and config types |
| `eval`    | no      | `eval` module, `keeper-eval` binary |
| `testkit` | no      | `testkit` module (also enabled for tests via dev-dependency self-reference) |
| `plots`   | no      | Debug PNGs of intermediate features via `plotters` |
| `ffmpeg`  | no      | FFmpeg decoding fallback (C dependency, static) |
| `ml`      | no      | Phase 3 embedded beat-activation model via `tract` |

`cli` is on by default so that `cargo run -- analyze song.mp3` just works for
developers. The host app opts out:

```toml
# In the host application's Cargo.toml.
keeper = { path = "../keeper", default-features = false, features = ["serde"] }
```

### 3.4 Pipeline

```
file/bytes/samples
   │  audio::decode  → interleaved f32 @ native rate
   │  audio::downmix → mono
   │  audio::resample → mono f32 @ 22,050 Hz            (AudioBuffer)
   ▼
dsp::stft  → magnitude spectrogram  ─┬─▶ dsp::hpss → percussive / harmonic
                                     │
     percussive ─▶ dsp::mel ─▶ features::onset ─▶ tempo::global ─▶ tempo::beats
                                                    (phase 2: features::tempogram ─▶ tempo::segments)
     harmonic   ─▶ dsp::cqt ─▶ features::tuning ─▶ features::chroma ─▶ key::global
                                                    (phase 2: beat-sync chroma ─▶ key::segments)
   ▼
result::Analysis { segments, beats, tuning, diagnostics }
```

## 4. Public API

The API is designed for embedding. It is synchronous, deterministic and
`Send + Sync`, uses no global state, supports cancellation and progress
reporting, and is `#[non_exhaustive]` so fields can be added without breaking
the host app.

### 4.1 Entry points

```rust
/// Runs the full analysis pipeline (decode → features → tempo → key).
///
/// Need: give the host application one object to configure once and reuse
/// across many files, so per-call setup cost (FFT plans, filterbanks) is
/// paid only once.
pub struct Analyzer { /* config + cached FFT plans and filterbanks */ }

impl Analyzer {
    /// Builds an analyzer, validating the configuration eagerly so that bad
    /// settings fail at startup rather than mid-batch.
    pub fn new(config: AnalyzerConfig) -> Result<Self, KeeperError>;

    /// Analyses an audio file on disk. The format is detected from the
    /// content, with the extension used only as a hint.
    pub fn analyze_path(&self, path: impl AsRef<Path>) -> Result<Analysis, KeeperError>;

    /// Analyses encoded audio from any seekable reader (e.g. bytes held in
    /// memory by the host app).
    pub fn analyze_reader<R: Read + Seek + Send + Sync + 'static>(
        &self,
        reader: R,
        format_hint: Option<&str>,
    ) -> Result<Analysis, KeeperError>;

    /// Analyses already-decoded PCM. The host app may own its own decoding.
    /// `channels` are planar: one slice per channel.
    pub fn analyze_samples(
        &self,
        channels: &[&[f32]],
        sample_rate: u32,
    ) -> Result<Analysis, KeeperError>;

    /// Same as the other entry points, with progress and cancellation hooks.
    pub fn analyze_with(
        &self,
        input: Input<'_>,
        hooks: &mut dyn Hooks,
    ) -> Result<Analysis, KeeperError>;
}

/// Lets the host app observe progress and cancel long analyses.
///
/// Need: the host may run analysis on a worker thread behind a UI.
pub trait Hooks {
    /// Called between pipeline stages, with `fraction` in `[0, 1]`.
    fn progress(&mut self, stage: Stage, fraction: f32) {}
    /// Polled between stages and inside long loops; return `true` to abort
    /// with `KeeperError::Cancelled`.
    fn is_cancelled(&self) -> bool { false }
}
```

### 4.2 Result types

```rust
/// Complete analysis of one track.
#[non_exhaustive]
pub struct Analysis {
    /// Track duration in seconds, after decoding.
    pub duration: f64,
    /// Time-ordered, non-overlapping segments covering the whole track.
    /// Phase 1 always returns exactly one segment.
    pub segments: Vec<Segment>,
    /// Beat positions across the whole track.
    pub beats: Vec<Beat>,
    /// Estimated reference tuning (deviation from A440).
    pub tuning: Tuning,
}

/// A stretch of the track with one tempo and one key.
#[non_exhaustive]
pub struct Segment {
    pub start: f64,                 // seconds
    pub end: f64,                   // seconds
    pub tempo: TempoEstimate,
    pub key: KeyEstimate,
}

/// Tempo with confidence and the runner-up candidate.
///
/// Need: half/double-tempo ambiguity is intrinsic, so the host app should be
/// able to show or pick the alternative.
#[non_exhaustive]
pub struct TempoEstimate {
    pub bpm: f64,
    pub confidence: f32,            // [0, 1]
    pub alternative: Option<(f64, f32)>,
}

/// A beat instant. `position` is the 1-based position within the bar once
/// downbeats are tracked (phase 2), otherwise `None`.
#[non_exhaustive]
pub struct Beat { pub time: f64, pub strength: f32, pub position: Option<u8> }

/// Key estimate. Phase 3 adds `Scale` for non-12-EDO results.
#[non_exhaustive]
pub struct KeyEstimate {
    pub tonic: PitchClass,          // C, C#, … B
    pub mode: Mode,                 // Major | Minor (phase 3: Other(Scale))
    pub confidence: f32,
    pub alternative: Option<(PitchClass, Mode, f32)>,
}

/// Reference tuning: offset of the concert A from 440 Hz, in cents.
#[non_exhaustive]
pub struct Tuning { pub a4_hz: f64, pub offset_cents: f64 }
```

`Display` implementations give `"128.0 BPM"` and `"F# minor"`. With the
`serde` feature, the JSON schema is documented in `docs/OUTPUT_SCHEMA.md`
(written in M8) and versioned with a `schema_version` field emitted by the CLI.

### 4.3 Errors

```rust
/// Every failure the library can report. The library never panics on input.
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum KeeperError {
    #[error("unsupported or unrecognised audio format")]
    UnsupportedFormat,
    #[error("failed to decode audio: {0}")]
    Decode(String),
    #[error("audio too short for analysis: {seconds:.2}s (minimum {minimum:.2}s)")]
    TooShort { seconds: f64, minimum: f64 },
    #[error("audio too long: {seconds:.0}s (limit {limit:.0}s)")]
    TooLong { seconds: f64, limit: f64 },
    #[error("audio is silent")]
    Silent,
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    #[error("analysis cancelled")]
    Cancelled,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
```

### 4.4 Configuration

`AnalyzerConfig` is a plain struct with a `Default` and per-stage
sub-structs (`AudioConfig`, `TempoConfig`, `KeyConfig`). The defaults are the
values validated by `keeper-eval`. Every numeric default carries a `//`
comment citing where it came from (a paper, or an eval run ID).

Key knobs:

| Field | Default | Purpose |
|-------|---------|---------|
| `audio.sample_rate` | 22,050 | Internal analysis rate |
| `audio.max_duration_s` | 1,800 | Guard against pathological inputs |
| `tempo.min_bpm` / `max_bpm` | 60 / 200 | Search range |
| `tempo.prior_center_bpm` | 120 | Log-Gaussian prior centre |
| `tempo.prior_octave_width` | 1.0 | Prior width in octaves |
| `key.profile` | `Profile::Temperley` | Key template family (chosen by eval) |
| `segmentation` | `Segmentation::Global` | Phase 2: `Quantized { … }`; phase 3: `Free { … }` |

## 5. Internal data representation

- **Samples:** mono `Vec<f32>` at 22,050 Hz, peak-normalised to ±1. This rate
  keeps everything up to about 11 kHz, which is enough for onsets and pitch,
  and halves the cost compared with 44.1 kHz.
- **STFT:** `n_fft = 2048` (≈ 93 ms, frequency resolution ≈ 10.8 Hz),
  `hop = 256` (≈ 11.6 ms, ≈ 86 frames/s), Hann window.
- **`Matrix<f32>`:** row-major, one row per frame. The time axis comes first
  because nearly every algorithm iterates over frames.
- **Time ↔ frame conversion** lives in exactly one place (`dsp::FrameClock`).
  It accounts for the centred-window offset, so the off-by-half-a-frame bug
  is impossible to reintroduce.
- **Memory:** a 4-minute track ≈ 5.3 M samples ≈ 21 MB; its STFT ≈
  20,700 × 1,025 f32 ≈ 85 MB. That's acceptable for phase 1. If the host app
  needs less, compute the onset envelope and chroma frame by frame and drop
  the full spectrogram. The module boundaries above allow that without API
  changes.

## 6. Dependencies and air-gap procedure

### 6.1 Vendoring

On a connected machine:

```bash
cargo vendor --versioned-dirs vendor > .cargo/config.toml.vendor
```

Then commit `vendor/` and a `.cargo/config.toml` like this:

```toml
# Forces every build to resolve crates from vendor/ and never touch the
# network, so builds behave identically on the air-gapped machine.
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "vendor"

[net]
offline = true
```

Whether `vendor/` is committed or shipped as a separate archive is an open
question ([§13](#13-open-questions)). Committing it is simplest, at a cost of
about 50–150 MB of history.

### 6.2 Adding a dependency

1. Check its license is compatible with the project's BSD license (MIT,
   Apache-2.0, MPL-2.0, BSD and Zlib are fine; GPL is not).
2. Check its `build.rs` (and its dependencies') does no network access.
3. Re-run `cargo vendor` on the connected machine and commit the vendor
   update in its own commit.
4. Add the crate to `STACK.md` with a one-line rationale.

### 6.3 CI script

`scripts/ci.sh` runs on the air-gapped machine:

```bash
#!/usr/bin/env bash
# Runs every quality gate offline; mirrors what a hosted CI would do.
set -euo pipefail
cargo fmt --all -- --check
cargo clippy --offline --all-targets --all-features -- -D warnings
cargo test --offline --all-features
cargo test --offline --no-default-features            # the lib alone must build
cargo doc --offline --no-deps --all-features
```

## 7. Phase 0 — Foundations

_(Milestones are detailed in the next sections.)_
