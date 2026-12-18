# Keeper — Implementation plan

This is the detailed, test-first plan behind [ROADMAP.md](ROADMAP.md). It is
written so that any contributor (human or agent) can pick up a milestone,
read its section, and start with the first failing test.

Contents:

1. [Conventions](#1-conventions)
2. [Glossary](#2-glossary)
3. [Architecture](#3-architecture)
4. [Public API](#4-public-api) (including the Kotlin/Swift layer, §4.5, and the C ABI, §4.6)
5. [Internal data representation](#5-internal-data-representation)
6. [Dependencies and air-gap procedure](#6-dependencies-and-air-gap-procedure)
7. [Phase 0 milestones](#7-phase-0--foundations)
8. [Phase 1 milestones](#8-phase-1--constant-tempo-and-key) (including the FFI track, F1–F5)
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
- **Signal processing only.** No trained models (neural networks, learned
  classifiers, embedded weights), even ones that run offline. This was
  decided by the product owner on 2026-12-18. Fitting a handful of
  documented parameters (thresholds, fusion weights, a confidence mapping) on
  a dev split by grid search is allowed; that is tuning, not a model.
- **Five platforms, pure Rust.** The host app runs on Linux, macOS, Windows,
  Android and iOS. Every dependency (library, CLI and dev) must be pure Rust:
  no C/C++ sources, no `cc`/`cmake`/`bindgen` build scripts, no system
  libraries. This keeps cross-compilation to all five platforms a matter of
  installing Rust targets ([§6.4](#64-cross-platform-builds-and-tests)).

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

### 3.1 Workspace layout

A Cargo **virtual workspace** with one crate per concern. Following the
workspace convention, all code lives under `src/`:

```
keeper/
├── Cargo.toml                  # [workspace] only: members, shared profiles, lints
├── rust-toolchain.toml
├── .cargo/config.toml          # vendored source replacement, offline
├── vendor/                     # cargo vendor output (committed or provided out-of-band, see §6)
├── scripts/                    # ci.sh, targets.txt, build-{android,apple,desktop}.sh, make-fixtures.sh
├── src/
│   ├── keeper/                 # core library + test CLIs (this section, below)
│   ├── keeper-uniffi/          # UniFFI layer for Kotlin and Swift (§4.5)
│   ├── keeper-c/               # stable C ABI for any language on the desktop (§4.6)
│   └── bindings/
│       ├── android/            # Gradle library module → AAR (Kotlin)
│       └── apple/              # Swift package wrapping an XCFramework
└── docs/
```

| Crate / project | Kind | Depends on | Consumers |
|-----------------|------|------------|-----------|
| `keeper` | Rust library + feature-gated bins | vendored crates only | Rust hosts, `keeper-uniffi`, the CLIs |
| `keeper-uniffi` | Rust `cdylib` + `staticlib` | `keeper` public API, `uniffi` | `bindings/android`, `bindings/apple` |
| `bindings/android` | Gradle Android library | `libkeeper_uniffi.so` per ABI + generated Kotlin | Kotlin host app |
| `bindings/apple` | Swift package | XCFramework + generated Swift | Swift host app |
| `keeper-c` | Rust `cdylib` + `staticlib` + C header | `keeper` public API (`serde` feature) | Desktop hosts in any language (C, C++, C#, Go, Python, JVM, …) |

The core never knows the FFI layers exist. The FFI crates never reach past
the core's public API, so anything they need that is missing is added to
that public API first (with its own tests). The two FFI crates don't depend
on each other.

### 3.1.1 Core crate layout

The core is a library first. The binaries are feature-gated, so a Rust host
depending on `keeper` with `default-features = false` compiles none of the
CLI dependencies. Module paths elsewhere in this plan (such as `src/audio/`
or `tests/`) are relative to `src/keeper/`.

```
src/keeper/
├── Cargo.toml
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
│       ├── keeper/             # analysis CLI (feature `cli`): main.rs, args.rs
│       └── keeper-eval.rs      # evaluation CLI (features `cli`, `eval`, `testkit`)
├── tests/                      # integration tests (public API only)
│   ├── fixtures/               # tiny committed audio files (< 100 KB each)
│   └── *.rs
└── benches/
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

Across crates:

```
bindings/* ──▶ keeper-uniffi (generated code only)
keeper-uniffi ──▶ keeper public API
keeper-c      ──▶ keeper public API
keeper        ──▶ (never keeper-uniffi, keeper-c or bindings)
```

Why: `seq` and `dsp` stay reusable and trivially unit-testable; `tempo` and
`key` never touch files; the host app sees only the facade; and changes to
the Kotlin/Swift surface can never leak into the analysis code.

### 3.3 Feature flags

| Feature   | Default | Enables |
|-----------|---------|---------|
| `cli`     | yes     | `keeper` binary, `clap`, `serde_json` (implies `serde`) |
| `serde`   | no      | `Serialize`/`Deserialize` on result and config types |
| `eval`    | no      | `eval` module, `keeper-eval` binary |
| `testkit` | no      | `testkit` module (also enabled for tests via dev-dependency self-reference) |
| `plots`   | no      | Debug PNGs of intermediate features via `plotters` (pure-Rust backend only, see STACK.md) |

`cli` is on by default so that `cargo run -p keeper -- analyze song.mp3` just works for
developers. The host app opts out:

```toml
# In the host application's Cargo.toml.
keeper = { path = "../keeper/src/keeper", default-features = false, features = ["serde"] }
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

### 3.5 Names and identifiers

The project is **keeper**, by **software.drimotta.dev**. Identifiers that
use reverse-DNS notation are rooted at `dev.drimotta.software`.

| What | Name |
|------|------|
| Cargo crates | `keeper`, `keeper-uniffi`, `keeper-c` |
| Cargo metadata (workspace) | `authors = ["software.drimotta.dev"]`, `publish = false` (nothing is published, per the privacy rule) |
| Kotlin package (hand-written API) | `dev.drimotta.software.keeper` |
| Kotlin package (generated by UniFFI) | `dev.drimotta.software.keeper.uniffi` |
| Android namespace | `dev.drimotta.software.keeper` |
| Maven coordinates (AAR) | `dev.drimotta.software:keeper:<version>` |
| Swift package and library product | `Keeper` |
| Swift modules | `Keeper` (hand-written API + generated Swift), `KeeperFFI` (C module inside `KeeperFFI.xcframework`) |
| Native libraries | `libkeeper_uniffi.so` (Android), `libkeeper_uniffi.a` (Apple), `libkeeper_c.{so,dylib,a}`, `keeper_c.{dll,lib}` (desktop) |
| C header, symbols, types | `keeper.h`; functions `keeper_*`; types `Keeper*`; constants `KEEPER_*` |
| pkg-config module | `keeper` |
| Sample app identifiers | `dev.drimotta.software.keeper.sample` (Android application ID and iOS bundle ID) |
| Desktop archives | `keeper-<version>-<rust-target>.tar.gz` (`.zip` on Windows) |

UniFFI is configured in `src/keeper-uniffi/uniffi.toml`:

```toml
# Puts generated Kotlin in its own subpackage so the hand-written API owns
# the short package name, and pins the native library name JNA loads.
[bindings.kotlin]
package_name = "dev.drimotta.software.keeper.uniffi"
cdylib_name = "keeper_uniffi"

# Swift module names, matching the Swift package layout.
[bindings.swift]
module_name = "Keeper"
ffi_module_name = "KeeperFFI"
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
///
/// Cloning is cheap (the caches sit behind an `Arc`), so sessions and FFI
/// objects can hold their own handle without borrowing.
#[derive(Clone)]
pub struct Analyzer { /* Arc<config + cached FFT plans and filterbanks> */ }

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

    /// Starts an incremental analysis fed with decoded PCM in chunks.
    ///
    /// Need: hosts that decode with a platform decoder (MediaCodec,
    /// AVFoundation, Media Foundation) can stream samples in without holding
    /// the whole track, which keeps memory low on phones. File decoding uses
    /// the same path internally, so there is one pipeline, not two.
    pub fn session(&self, sample_rate: u32, channels: u16) -> Result<Session, KeeperError>;
}

/// An analysis in progress, fed chunk by chunk. Owns its own `Analyzer`
/// handle, so it has no lifetime and can be stored across FFI calls.
pub struct Session { /* analyzer handle, resampler state, feature accumulators */ }

impl Session {
    /// Appends interleaved samples. Chunks may be any length; the result
    /// does not depend on how the audio was split (tested in M9).
    pub fn push(&mut self, interleaved: &[f32]) -> Result<(), KeeperError>;

    /// Ends the input and runs the remaining stages (tempo, beats, key).
    pub fn finish(self) -> Result<Analysis, KeeperError>;

    /// Same as `finish`, with progress and cancellation hooks.
    pub fn finish_with(self, hooks: &mut dyn Hooks) -> Result<Analysis, KeeperError>;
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
    /// Stage timings and intermediate statistics. Unstable: for debugging
    /// and performance work, not for host-app logic.
    pub diagnostics: Diagnostics,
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
(written in M9) and versioned with a `schema_version` field emitted by the CLI.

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

While the pipeline is being built, a temporary
`NotImplemented { feature: &'static str }` variant reports stages that don't
exist yet. It is removed once phase 1 is complete.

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

### 4.5 FFI layer for Kotlin and Swift (`keeper-uniffi`)

The Android and iOS host apps are written in Kotlin and Swift. They use
Keeper through `keeper-uniffi`, a separate crate on top of the core's public
API (see [§3.1](#31-workspace-layout)).

**Tool: UniFFI** (Mozilla), used in proc-macro mode (no UDL file).
- It generates idiomatic Kotlin and Swift from one set of Rust
  annotations. Rust objects become reference-counted classes, `Result`
  errors become Kotlin exceptions and Swift `throws`, and traits can be
  implemented on the Kotlin/Swift side (used for progress callbacks).
- It is pure Rust. The `uniffi-bindgen` generator is a small binary in the
  FFI crate, built from vendored sources, so it works offline.
- Alternatives rejected: a hand-written C ABI with JNI and Swift wrappers
  (three layers of hand-written `unsafe` glue to keep in sync), or
  `jni-rs` + `swift-bridge` (two unrelated tools for one surface).
- Trade-off: UniFFI's Kotlin code uses JNA at runtime. JNA is a Java library
  with its own native part, shipped as an AAR. It is a Kotlin-side
  dependency, outside the Rust pure-Rust rule, and must be mirrored for
  offline Gradle builds ([§6.4](#64-cross-platform-builds-and-tests)).

**Separate types, not annotated core types.** The FFI crate defines its own
records (`AnalysisResult`, `SegmentInfo`, …) and converts from the core types
in one module, `convert.rs`. This keeps `uniffi` out of the core, lets the
Kotlin/Swift surface be versioned on its own, and avoids a clash with the
core's `#[non_exhaustive]` types, which Kotlin and Swift records can't
express.

```rust
/// Analyses audio for Kotlin and Swift hosts by wrapping `keeper::Analyzer`.
///
/// Need: give mobile apps one long-lived, thread-safe object. UniFFI turns it
/// into a Kotlin class and a Swift class backed by an `Arc`.
#[derive(uniffi::Object)]
pub struct KeeperAnalyzer { inner: keeper::Analyzer }

#[uniffi::export]
impl KeeperAnalyzer {
    /// Creates an analyzer. `None` uses the defaults validated by keeper-eval.
    #[uniffi::constructor]
    pub fn new(settings: Option<AnalyzerSettings>) -> Result<Arc<Self>, KeeperFfiError>;

    /// Analyses a file the app can open by path (app sandbox, cache dir,
    /// a file URL's path on iOS).
    pub fn analyze_file(
        &self,
        path: String,
        control: Option<Arc<AnalysisControl>>,
    ) -> Result<AnalysisResult, KeeperFfiError>;

    /// Analyses encoded audio held in memory, e.g. read from an Android
    /// content URI that has no file path.
    pub fn analyze_bytes(
        &self,
        bytes: Vec<u8>,
        format_hint: Option<String>,
        control: Option<Arc<AnalysisControl>>,
    ) -> Result<AnalysisResult, KeeperFfiError>;

    /// Starts a push session for PCM decoded by the platform (MediaCodec,
    /// AVFoundation), for formats symphonia can't read.
    pub fn start_session(
        &self,
        sample_rate: u32,
        channels: u16,
    ) -> Result<Arc<PcmSession>, KeeperFfiError>;
}

/// Push-style analysis of PCM decoded by the host app.
#[derive(uniffi::Object)]
pub struct PcmSession {
    // Mutex<Option<…>>: UniFFI objects are shared and only get `&self`, but
    // `keeper::Session::finish` consumes the session. Taking it out of the
    // Option makes a second `finish` return an error instead of panicking.
    inner: Mutex<Option<keeper::Session>>,
}

#[uniffi::export]
impl PcmSession {
    /// Appends interleaved samples. Recommended chunk: 0.5–1 s of audio,
    /// because each call copies the chunk across the boundary.
    pub fn push(&self, interleaved: Vec<f32>) -> Result<(), KeeperFfiError>;

    /// Ends the input and returns the analysis. Callable once.
    pub fn finish(&self, control: Option<Arc<AnalysisControl>>)
        -> Result<AnalysisResult, KeeperFfiError>;
}

/// Cancellation and progress for one analysis, usable from any thread.
#[derive(uniffi::Object)]
pub struct AnalysisControl {
    // An atomic flag the host sets, rather than a Kotlin/Swift callback the
    // core polls: polling a foreign callback would cross the FFI boundary
    // thousands of times per analysis.
    cancelled: AtomicBool,
    observer: Option<Arc<dyn ProgressObserver>>,
}

#[uniffi::export]
impl AnalysisControl {
    /// Creates a control, optionally with a progress observer.
    #[uniffi::constructor]
    pub fn new(observer: Option<Arc<dyn ProgressObserver>>) -> Arc<Self>;

    /// Requests cancellation. The running analysis stops within about
    /// 100 ms and fails with `KeeperFfiError::Cancelled`.
    pub fn cancel(&self);
}

/// Implemented in Kotlin or Swift to receive progress updates.
#[uniffi::export(with_foreign)]
pub trait ProgressObserver: Send + Sync {
    /// Called from the analysis thread, throttled to at most 10 calls per
    /// second so the UI isn't flooded.
    fn on_progress(&self, stage: AnalysisStage, fraction: f32);
}
```

The records mirror [§4.2](#42-result-types): `AnalysisResult`, `SegmentInfo`,
`TempoInfo`, `KeyInfo`, `BeatInfo`, `TuningInfo`, `AnalyzerSettings`, with
enums `PitchClass`, `KeyMode` and `AnalysisStage`. Phase 3 adds a
`KeyMode::Other { tonic_hz, degrees_cents }` variant. `KeeperFfiError` is a
flat enum mirroring `KeeperError`, plus `Internal { message }` for anything
unexpected, including a caught panic.

**Design rules**
- **Synchronous functions only.** Analysis is CPU-bound, and UniFFI's async
  support would run it on whatever thread polls the future. The wrappers in
  `bindings/` add the platform idiom: a Kotlin `suspend fun` that runs on
  `Dispatchers.Default` and turns coroutine cancellation into
  `AnalysisControl.cancel()`, and a Swift `async throws` function that runs
  in a detached task and does the same for `Task` cancellation.
- **Plain data across the boundary.** Results are small (a few thousand
  beats at most), so copying them is fine. Audio crosses as files, bytes or
  PCM chunks, never as one huge PCM buffer.
- **No hand-written `unsafe`.** The UniFFI macros generate `unsafe` code, so
  `forbid(unsafe_code)` can't be used here. Instead a test greps the crate
  for `unsafe` outside generated code.
- **Panics never cross the boundary.** The `keeper-uniffi` release profiles
  keep `panic = "unwind"`. UniFFI catches panics at the boundary, and they
  surface as `KeeperFfiError::Internal`. The core is panic-free by design
  anyway ([§12](#12-performance-robustness-and-error-handling)).
- **Logging.** `set_log_sink(sink: Arc<dyn LogSink>, level: LogLevel)`
  forwards `log` records to a Kotlin/Swift implementation, which the
  bindings route to Logcat and `os_log`. It can be called once per process.
- **Versioning.** Kotlin and Swift records are exhaustive, so adding a field
  breaks binding consumers even though it doesn't break Rust consumers. The
  FFI crate and bindings carry their own version and changelog. UniFFI's
  load-time checksums catch a mismatch between the native library and the
  generated code.
- **Crate types:** `["lib", "cdylib", "staticlib"]`. Android loads the
  `cdylib` (`libkeeper_uniffi.so`). Apple platforms link the `staticlib`
  through an XCFramework, which avoids embedding and signing a dynamic
  library. `lib` is for Rust tests and `uniffi-bindgen`.

**Packaging**

| | Android | iOS (and macOS) |
|-|---------|-----------------|
| Build | `scripts/build-android.sh`: `cargo ndk` for `arm64-v8a`, `armeabi-v7a`, `x86_64` → `jniLibs/` | `scripts/build-apple.sh`: `cargo build` per target, `lipo` the simulator slices and the macOS slices |
| Bindings | `uniffi-bindgen generate --library … --language kotlin` | `uniffi-bindgen generate --library … --language swift` (Swift file, C header, module map) |
| Artifact | Gradle Android library → AAR | `xcodebuild -create-xcframework` → `KeeperFFI.xcframework` inside a Swift package (`binaryTarget` + Swift wrapper target) |
| Platform notes | Shared libraries must be 16 KB page-aligned for Android 15+ devices (link with `-Wl,-z,max-page-size=16384` or use NDK r28+), checked with `llvm-readelf`. Ship consumer R8/ProGuard rules that keep JNA and the generated classes, otherwise release builds crash at load time. | The macOS slice lets a Swift host on macOS use the same package. Swift wrappers declare `Sendable` where UniFFI objects are thread-safe, with the reason documented. |

Generated Kotlin/Swift code is a build output: it is not committed and is
regenerated by the build scripts, so it can't drift from the Rust side.
On the desktop, hosts in any language (Kotlin on the JVM included) use the
C ABI of [§4.6](#46-c-abi-for-desktop-hosts-keeper-c) instead. The
exception is Swift on macOS, which can also use this package's macOS
slice.

### 4.6 C ABI for desktop hosts (`keeper-c`)

Desktop callers can be written in any language, so the desktop interface is
the one thing every language can call: a **stable C ABI**. It's a shared and
static library plus `keeper.h`, usable from C and C++ directly, and from C#
(P/Invoke), Go (cgo), Python (ctypes/cffi), Java (FFM API or JNA), Node,
Ruby, Zig and others through their standard FFI. Rust desktop hosts can skip
it and use the core crate directly.

**Results cross as JSON.** Every analysis returns a UTF-8 JSON string in the
versioned schema of `docs/OUTPUT_SCHEMA.md` (the same output as
`keeper analyze --format json`). Every language has a JSON parser, and new
result fields in later phases are additions to the JSON, not ABI breaks.
The C surface itself stays small and almost never changes.

```c
/* keeper.h — generated by cbindgen from src/keeper-c, committed, and
 * checked in CI to be up to date. Excerpt; every function is documented in
 * the header itself. */

#define KEEPER_ABI_VERSION 1

typedef enum KeeperStatus {
    KEEPER_OK = 0,
    KEEPER_ERR_UNSUPPORTED_FORMAT = 1,
    KEEPER_ERR_DECODE = 2,
    KEEPER_ERR_TOO_SHORT = 3,
    KEEPER_ERR_TOO_LONG = 4,
    KEEPER_ERR_SILENT = 5,
    KEEPER_ERR_INVALID_CONFIG = 6,
    KEEPER_ERR_CANCELLED = 7,
    KEEPER_ERR_IO = 8,
    KEEPER_ERR_INVALID_ARGUMENT = 9,   /* null pointer, bad UTF-8, wrong state */
    KEEPER_ERR_INTERNAL = 255          /* caught panic or unexpected failure */
} KeeperStatus;

typedef struct KeeperAnalyzer KeeperAnalyzer;   /* opaque, thread-safe */
typedef struct KeeperSession  KeeperSession;    /* opaque, one thread at a time */
typedef struct KeeperControl  KeeperControl;    /* opaque, thread-safe */

/* Called from the analysis thread, at most 10 times per second. */
typedef void (*KeeperProgressFn)(void *user_data, uint32_t stage, float fraction);

/* Version checks: callers compare keeper_abi_version() with the
 * KEEPER_ABI_VERSION they compiled against. */
uint32_t    keeper_abi_version(void);
const char *keeper_version(void);               /* static string, never freed */

/* settings_json may be NULL for defaults. On failure, *out_error receives a
 * message to release with keeper_string_free (out_error may be NULL). */
KeeperStatus keeper_analyzer_new(const char *settings_json,
                                 KeeperAnalyzer **out_analyzer,
                                 char **out_error);
void         keeper_analyzer_free(KeeperAnalyzer *analyzer);

KeeperStatus keeper_analyze_file(const KeeperAnalyzer *analyzer,
                                 const char *path_utf8,
                                 const KeeperControl *control,   /* may be NULL */
                                 char **out_json, char **out_error);

KeeperStatus keeper_analyze_bytes(const KeeperAnalyzer *analyzer,
                                  const uint8_t *data, size_t len,
                                  const char *format_hint,       /* may be NULL */
                                  const KeeperControl *control,
                                  char **out_json, char **out_error);

/* Push-style analysis of PCM decoded by the host. */
KeeperStatus keeper_session_new(const KeeperAnalyzer *analyzer,
                                uint32_t sample_rate, uint16_t channels,
                                KeeperSession **out_session, char **out_error);
KeeperStatus keeper_session_push(KeeperSession *session,
                                 const float *interleaved, size_t frames,
                                 char **out_error);
KeeperStatus keeper_session_finish(KeeperSession *session,
                                   const KeeperControl *control,
                                   char **out_json, char **out_error);
void         keeper_session_free(KeeperSession *session);

KeeperControl *keeper_control_new(KeeperProgressFn progress, void *user_data);
void           keeper_control_cancel(const KeeperControl *control);
void           keeper_control_free(KeeperControl *control);

void keeper_string_free(char *s);
```

**Design rules**
- **Ownership is explicit.** Every `*_new` has a matching `*_free`, and
  every `char*` returned through an out-parameter is released with
  `keeper_string_free`. Freeing `NULL` is a no-op. Memory allocated by the
  library is never freed by the caller's allocator, which matters on Windows,
  where each C runtime has its own heap.
- **Errors are status codes plus an optional message** through
  `out_error`, not a thread-local "last error". Runtimes such as Go, C# and
  the JVM move work between OS threads, which makes thread-local error state
  unreliable.
- **No unwinding across the boundary.** Every exported function wraps its
  body in `catch_unwind` and returns `KEEPER_ERR_INTERNAL` on a panic.
- **`unsafe` is confined.** Turning raw pointers into references, slices and
  strings happens in one module, `ffi_ptr.rs`. Each conversion checks for
  null and validates UTF-8, and each `unsafe` block carries a `// SAFETY:`
  comment. The crate uses `#![deny(unsafe_op_in_unsafe_fn)]` and clippy's
  `undocumented_unsafe_blocks`.
- **Threading.** `KeeperAnalyzer` and `KeeperControl` may be shared across
  threads. A `KeeperSession` must be used by one thread at a time (that's
  documented, and the session holds a mutex so a misuse returns
  `KEEPER_ERR_INVALID_ARGUMENT` instead of corrupting state).
  `keeper_session_finish` consumes the session's input; the handle still has
  to be freed.
- **Paths are UTF-8 on every OS.** On Windows, Rust's standard library
  converts them to UTF-16 internally, so non-ASCII paths work.
- **Zero-copy PCM.** `keeper_session_push` reads the caller's buffer in
  place, so pushing audio costs no extra copy beyond the resampler's input.
- **Stability.** Adding functions bumps the library's minor version.
  Changing or removing one bumps `KEEPER_ABI_VERSION` and the major version.
  The JSON schema is versioned on its own through its `schema_version`
  field.

**Packaging** (`scripts/build-desktop.sh`, one archive per desktop target):

```
keeper-<version>-<rust-target>/
├── include/keeper.h
├── lib/        libkeeper_c.so | libkeeper_c.dylib | keeper_c.dll + keeper_c.dll.lib
│               plus the static library (libkeeper_c.a / keeper_c.lib)
├── lib/pkgconfig/keeper.pc        # Linux and macOS
├── LICENSE
└── OUTPUT_SCHEMA.md
```

On macOS, the dylib's install name is `@rpath/libkeeper_c.dylib`, so host
apps can bundle it. On Linux, the library is built against the glibc
baseline in [§6.4](#64-cross-platform-builds-and-tests).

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
- **Memory (designed for phones):** target peak memory < 100 MB for a
  10-minute track. Two rules follow from that, applied from the first
  milestone rather than retrofitted:
  - *Streaming decode.* Decoded packets are downmixed and resampled
    incrementally (M1). Only the mono 22,050 Hz buffer is kept: ≈ 53 MB for
    10 minutes, ≈ 21 MB for 4 minutes. Holding the decoded 44.1 kHz stereo
    audio for 10 minutes would take ≈ 210 MB.
  - *Chunked features.* The full STFT of a 4-minute track would take
    ≈ 20,700 × 1,025 f32 ≈ 85 MB. Instead, STFT frames are produced in
    chunks and turned straight into the compact features (onset envelope:
    one value per frame; chroma: 12 per frame). HPSS needs ±15 frames of
    context, which a ring buffer provides. The full matrix is materialised
    only for debug plots.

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
2. Check it and its dependencies are pure Rust: no C/C++ sources, and no
   `build.rs` that compiles native code, links system libraries or touches
   the network. `scripts/ci.sh` enforces this (see below).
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

# Pure-Rust rule: no crate that builds or links native code anywhere in the tree.
if cargo tree --offline --all-features -e normal,build,dev --prefix none \
     | grep -E '^(cc|cmake|bindgen|pkg-config|vcpkg) ' ; then
  echo "native build dependency found" >&2; exit 1
fi

# Every target must at least type-check; pure Rust means no linker is needed.
for target in $(cat scripts/targets.txt); do
  cargo check --offline --no-default-features --target "$target"
done
```

### 6.4 Cross-platform builds and tests

**Targets** (listed in `scripts/targets.txt`):

| Platform | Targets |
|----------|---------|
| Linux | `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` |
| macOS | `x86_64-apple-darwin`, `aarch64-apple-darwin` |
| Windows | `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc` |
| Android | `aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android` (emulator) |
| iOS | `aarch64-apple-ios`, `aarch64-apple-ios-sim`, `x86_64-apple-ios` (simulator on Intel Macs) |

**Minimum OS versions.** Mobile baselines target mid-range phones still in
common use; desktop baselines are the oldest versions still widely
supported.

| Platform | Minimum | Where it is set |
|----------|---------|-----------------|
| Android | Android 10 (API 29); `targetSdk`/`compileSdk` = latest stable at build time | Gradle `minSdk = 29`, `cargo ndk --platform 29` |
| iOS | iOS 16 (iPhone 8 and later) | `IPHONEOS_DEPLOYMENT_TARGET=16.0`, Swift package `platforms: [.iOS(.v16)]` |
| macOS | macOS 12 | `MACOSX_DEPLOYMENT_TARGET=12.0`, Swift package `.macOS(.v12)` |
| Windows | Windows 10 and 11 | Rust's own baseline for the MSVC targets |
| Linux | glibc 2.31 (e.g. Ubuntu 20.04, Debian 11) | Release builds run in a container or sysroot with glibc 2.31 |

Android 10 and iOS 16 cover the mid-range phones of the last several years.
Both have everything the wrappers use: `MediaCodec` and coroutines on
Android; `AVAudioFile`, Swift concurrency and `AsyncStream` on iOS.

**Reference devices.** The "mid-range phone" budgets in
[§12](#12-performance-robustness-and-error-handling) are measured on a
2023–2024 mid-range Android phone (Samsung Galaxy A54/A55 or Pixel 7a
class) and an iPhone SE (3rd generation) or iPhone 12 class device. The
oldest supported devices (an Android 10 phone from 2019, an iPhone 8) must
run correctly, but the budgets don't apply to them.

**Air-gapped toolchain bundle**, prepared on a connected machine:
- `rust-std` for every target above, installed through `rustup` and copied
  over (or with the standalone installers). The `rust-toolchain.toml`
  `targets` list must match `scripts/targets.txt`.
- The Android NDK (for linking Android test binaries), Xcode with the iOS
  SDK on the macOS machine, and the MSVC build tools on the Windows machine.
  These are linkers, not dependencies: the pure-Rust rule still holds.
- `cargo-ndk` and `cargo-dinghy`, built from vendored sources, for running
  tests on Android emulators and iOS simulators.
- For the bindings ([§4.5](#45-ffi-layer-for-kotlin-and-swift-keeper-uniffi)):
  a JDK, the Kotlin compiler, Gradle with a local Maven mirror (Android
  Gradle Plugin, Kotlin, coroutines, JNA), Android emulator system images,
  and the iOS simulator runtimes in Xcode.

**Test levels:**
1. Every commit: `cargo check` for all targets (in `ci.sh`, any host).
2. Every merge to `main`: the full test suite natively on Linux, macOS and
   Windows; the library tests (`--no-default-features --features testkit`)
   on an Android emulator and an iOS simulator through `cargo-dinghy`; the
   Kotlin and Swift binding tests and the C smoke test (F2–F5).
3. Before each release: the benchmark suite on the two reference devices
   below, and a correctness run on an Android 10 emulator and an iOS 16
   simulator (the minimum versions), recorded in `docs/EVAL_RESULTS.md`.

**Cross-platform consistency.** FFT crates pick SIMD code paths per CPU (AVX
on x86_64, NEON on ARM), so floats differ in the last bits between
platforms. Golden-file tests use tolerances, and the categorical outputs
(key, BPM rounded to 0.1, beat count) must be identical on every platform
for the fixture suite.

**Binary size.** Mobile apps care about size. Measure the library's
contribution to a release build with LTO on `aarch64-linux-android` and
`aarch64-apple-ios` in M9. The initial target is < 3 MB per architecture.
Only the symphonia codecs actually needed are enabled.

## 7. Phase 0 — Foundations

Every milestone uses the same template: **Goal**, **Tests first** (written
and failing before any implementation), **Tasks**, **Done when**. Each
milestone is one worktree/branch and several small commits.

### M0 — Package skeleton and tooling

**Goal:** a library + CLI package that builds, tests and lints offline.

**Tests first**
- `tests/api_surface.rs`: `keeper::Analyzer`, `AnalyzerConfig`, `Analysis`
  and `KeeperError` are nameable from outside the crate. Until decoding
  lands, `analyze_path` reports a missing file as `KeeperError::Io` and a
  readable one as `KeeperError::NotImplemented`.
- `tests/cli.rs`: `keeper --version`, `--help`, usage errors (exit 2) and
  `keeper analyze` reaching the library (exit 1 with the library's message).
- `cargo test --no-default-features` compiles. This guards the rule that the
  library never depends on CLI crates.

**Tasks**
1. Turn the repository into the virtual workspace of
   [§3.1](#31-workspace-layout): move the scaffold to `src/keeper/`, replace
   `src/main.rs` with `src/lib.rs` + `src/bin/keeper/main.rs`, declare
   `[[bin]] required-features = ["cli"]` and the feature table from
   [§3.3](#33-feature-flags). Shared lints, release profiles and
   `[workspace.package]` metadata (`authors`, `publish = false`, see
   [§3.5](#35-names-and-identifiers)) live in the workspace `Cargo.toml`.
   `src/keeper-uniffi/` and `src/keeper-c/` are created later, in F1 and F5.
2. Add `#![forbid(unsafe_code)]` to `lib.rs`, and `missing_docs = "warn"`
   to the workspace lints. `missing_docs` enforces the doc-comment
   convention mechanically.
3. Add `rust-toolchain.toml` (pin the current stable, plus `clippy`,
   `rustfmt` and the `targets` from [§6.4](#64-cross-platform-builds-and-tests)),
   `rustfmt.toml` and `clippy.toml`.
4. Vendor the initial dependencies and set up `.cargo/config.toml`
   ([§6.1](#61-vendoring)).
5. Add `scripts/ci.sh` ([§6.3](#63-ci-script)) and `scripts/targets.txt`.
6. Add a stub `KeeperError` and the result types with their doc comments.

**Status (2026-12-18):** tasks 1, 2 and 6 are done, plus a `clippy.toml` and
a dependency-free `keeper` CLI (`help`, `--version`, `analyze`). Its
argument parser is hand-written until `clap` is vendored (task 4). Remaining:
tasks 3–5.

**Done when:** `scripts/ci.sh` passes with networking disabled, including
`cargo check` for all eleven targets.

### M1 — Audio input

**Goal:** any supported file (or reader, or raw PCM) → `AudioBuffer`
(mono `f32` at 22,050 Hz).

**Tests first** (`src/audio/*` unit tests + `tests/decode.rs`)
- Decoding a 1 s, 44.1 kHz stereo WAV fixture gives 22,050 ± 1 samples
  after resampling.
- Format coverage: the same 2 s test tone in WAV (16-bit and 32-bit float),
  FLAC, MP3, AAC/M4A, Ogg Vorbis and ALAC decodes. For lossy formats, the
  dominant frequency is within ±1 Hz of 440 Hz and the duration within
  ±50 ms. (Lossy encoders add encoder delay and padding; that tolerance is
  intentional.)
- Downmix: L = sine, R = −sine → near-silence (verifies averaging, not
  summing a single channel). L = sine, R = silence → amplitude halved.
- Resampling 48 kHz → 22,050 Hz keeps a 1 kHz tone at 1 kHz (FFT peak) and
  attenuates a 15 kHz tone by ≥ 60 dB (anti-aliasing).
- Garbage bytes → `Err(UnsupportedFormat)`. A truncated MP3 → `Ok` with a
  shorter duration (decode what's there, warn via `log`) or `Err(Decode)`,
  never a panic.
- Edge cases: 0 samples → `TooShort`; all zeros → `Silent`; samples
  containing NaN/±∞ → those samples are replaced with 0 and a warning is
  logged; a file over `max_duration_s` → `TooLong`, detected from container
  metadata when available, before decoding the whole file.
- Streaming: decoding a 10-minute 44.1 kHz stereo file keeps peak heap
  growth below 70 MB (the 53 MB output plus working buffers), measured with
  a counting global allocator installed in that test binary only.
- Chunk-size independence: resampling in chunks of 1,000, 4,096 and 65,536
  samples gives outputs that agree to 1e-6.

**Tasks**
1. `audio::decode`: symphonia probe → first audio track → packet loop →
   `SampleBuffer<f32>`, with each packet downmixed and fed to the resampler
   straight away; the decoded native-rate audio is never held in full. Handle `DecodeError` per packet by skipping and
   counting; give up only if more than 10% of packets fail.
2. `audio::downmix`: mean of channels.
3. `audio::resample`: `rubato` sinc resampler with a fixed, documented
   quality preset, used incrementally (fixed input chunks, carried state).
   Skip it when the rate already matches.
4. `audio::AudioBuffer { samples, sample_rate, original_rate, original_channels }`.
5. Fixture script `scripts/make-fixtures.sh`, run once on a connected
   machine. It generates tones with `testkit`, encodes them with the
   `ffmpeg`/`flac`/`lame` command-line tools, and records SHA-256 sums in
   `tests/fixtures/CHECKSUMS`. Keep each fixture under 100 KB. These tools
   only produce committed test files; they are not dependencies of keeper.

**Done when:** all format tests pass and `cargo run -p keeper -- info <file>` prints
the duration, original rate and channel count.

### M2 — Testkit (synthetic ground truth)

**Goal:** deterministic synthetic audio with exact ground truth. This is the
backbone of unit tests and of the synthetic evaluation suite.

**Tests first**
- A click track at 120 BPM for 10 s has clicks at exactly `k × 0.5 s`
  (sample-accurate).
- `tones::note(A4, tuning = 0)` has its FFT peak at 440 Hz;
  with `tuning = +30 cents`, at 440 × 2^(30/1200) ≈ 447.7 Hz.
- The same seed gives bit-identical output across runs.
- `song::Scenario::constant(bpm, key)` returns audio plus a `GroundTruth`
  whose beat list and key match the parameters.

**Tasks**
1. A small in-house PCG32 RNG instead of the `rand` crate, so output stays
   stable across crate updates and platforms.
2. `clicks`: decaying noise bursts or sine bursts; accents on downbeats;
   swing ratio; timing jitter (ms, seeded).
3. `tones`: additive synthesis (harmonics with 1/n amplitudes), ADSR
   envelope, tuning offset in cents.
4. Drum voices: synthetic kick (pitch-swept sine), snare (noise + tone),
   hi-hat (high-passed noise).
5. `song::Scenario`: drums + chord progression (I–IV–V–I in major,
   i–iv–V–i in minor) + bass line + optional melody from the key's scale;
   configurable BPM, key, tuning, duration, SNR (added noise), and
   `changes: Vec<Change>` (tempo/key changes at given bars) for phase 2.
6. `GroundTruth { beats, downbeats, segments }`, serialisable for eval
   reports.

**Done when:** `keeper-eval render --scenario … --out x.wav` writes a file
that sounds right when listened to (a manual check, recorded in the PR).

### M3 — Evaluation metrics

**Goal:** trusted metrics before any algorithm exists.

**Tests first** (hand-computed reference values)
- `tempo_acc1(est = 123, ref = 120)` → true (2.5% < 4%);
  `tempo_acc1(130, 120)` → false; `tempo_acc2(60.5, 120)` → true (half);
  `tempo_acc2(40, 120)` → true (third).
- Beat F-measure: identical lists → 1.0; all estimates shifted by 60 ms →
  1.0; shifted by 80 ms → 0.0; half of the beats missing → P = 1,
  R = 0.5, F ≈ 0.667. Beats in the first 5 s are ignored, following the
  mir_eval convention, and this is configurable.
- MIREX key: C major vs C major → 1.0; G major vs C major (estimate a fifth
  above) → 0.5; A minor vs C major → 0.3; C minor vs C major → 0.2;
  F# major vs C major → 0.0. Note that mir_eval by default credits only a
  fifth *above* the reference. Match that, with a flag for descending
  fifths.
- Aggregation: mean and a 95% bootstrap CI (seeded) over a list of
  per-track scores.

**Tasks:** `eval::metrics` (pure functions), `eval::report` (per-track rows +
summary, serialisable to JSON and Markdown).

**Done when:** all hand-computed cases pass. If Python and `mir_eval` are
available on any machine, a one-off cross-check on 20 random cases is noted
in the PR (optional).

## 8. Phase 1 — Constant tempo and key

### M4 — DSP core

**Goal:** the transforms everything else is built on.

**Tests first**
- `window::hann(n)` is symmetric/periodic as documented, and its sum
  matches the analytic value.
- STFT of a 1 kHz sine: the peak bin is `round(1000 × n_fft / sr)` in every
  frame. Energy (Parseval, with the window correction) is within 1%.
- `FrameClock`: `frame_to_time(time_to_frame(t)) ≈ t` within half a hop.
  With centred frames, frame 0 is at t = 0.
- Mel filterbank: each filter has unit area (Slaney normalisation), centre
  frequencies increase monotonically, and a 1 kHz tone's energy lands in the
  expected band.
- HPSS on a "sustained 440 Hz tone + clicks every 0.5 s" mix: the harmonic
  output keeps ≥ 90% of the tone's energy and ≤ 10% of the clicks', and
  vice versa.
- CQT at 36 bins/octave from C2 (65.41 Hz): an A4 tone peaks at the bin for
  A4. A tone 1/3 semitone sharp peaks one bin higher. The CQT of a linear
  sum equals the sum of the CQTs (linearity).
- `dsp::filters::median` matches a naive implementation (property test on
  random input).
- Chunked processing: computing the onset envelope and chroma in chunks of
  64, 512 and 4,096 frames gives the same result as one pass over the whole
  signal (to 1e-5), including at chunk boundaries where HPSS needs
  neighbouring frames.

**Tasks**
1. `Matrix<f32>` (row-major, frame-first), with row/column iterators.
2. `stft(samples, n_fft = 2048, hop = 256, window = Hann, centre = true)`
   using a cached `realfft` plan. Return magnitudes; keep phase only behind a
   flag (phase 3 needs it for complex-domain onsets).
3. `mel(spec, n_mels = 128, fmin = 30, fmax = 11_000)`.
4. A chunked driver (`dsp::FrameStream`) that yields STFT frames in blocks
   and keeps a ring buffer of the ±15 frames HPSS needs. Downstream features
   consume blocks, so the full spectrogram is never stored
   ([§5](#5-internal-data-representation)).
5. `hpss(spec, kernel_time = 31, kernel_freq = 31, power = 2.0)` with soft
   Wiener masks (Fitzgerald 2010; Driedger et al. 2014 for the margin
   variant).
6. `cqt`: Brown–Puckette spectral-kernel method. Precompute a sparse kernel
   (threshold 0.0054) once per configuration and cache it in the `Analyzer`.
   Defaults: `fmin = C2`, 6 octaves, 36 bins/octave, hop 512. The lowest bin
   needs a window of ≈ 17,400 samples at 22,050 Hz, hence an FFT size of
   32,768. If profiling shows this is slow, switch to octave-wise
   decimation (Schörkhuber & Klapuri 2010).
7. Log compression helper `log1p(γ · x)` with γ documented per use.

**Done when:** all tests pass and a criterion benchmark records STFT/CQT
throughput for a 4-minute signal.

### M5 — Onset envelope

**Goal:** a per-frame signal peaking at note and drum onsets.

**Tests first**
- Click track at 120 BPM: the envelope's local maxima align with clicks
  within ±1 frame (±11.6 ms) for ≥ 98% of clicks.
- A steady sine (no onsets after the first) gives a near-zero envelope after
  the first 100 ms.
- Gain invariance: scaling the input by 0.1 changes the normalised envelope
  by < 1e-3 (max abs).
- The envelope length equals the STFT frame count.

**Tasks**
1. Spectral flux on the log-mel of the *percussive* component: frame-to-frame
   difference (lag 1), half-wave rectified, summed over bands.
2. Remove slow trends with a moving-average subtraction (window ≈ 0.5 s),
   then rectify again.
3. Normalise to unit standard deviation (not max, so one loud hit doesn't
   flatten the rest).
4. Plot hook (`plots` feature): spectrogram + envelope PNG for debugging.

**Done when:** tests pass and plots of three synthetic scenarios look right
in a manual check.

### M6 — Global tempo estimate

**Goal:** a single BPM with confidence and a runner-up.

**Tests first**
- Synthetic click tracks from 60 to 200 BPM in steps of 7 BPM: estimate
  within ±1% (Acc1 at 1%, stricter than the 4% eval standard).
- Synthetic songs (drums + harmony) at 70, 95, 128, 174 BPM: Acc1 at 4%.
  At 174 BPM, the runner-up is 87 BPM. This is the octave-ambiguity
  contract.
- Swing (ratio 2:1) at 100 BPM → 100 BPM, not 150 or 300.
- Jitter of ±15 ms per beat doesn't move the estimate by more than 1%.
- Pure noise or a steady drone → confidence < 0.3.

**Tasks**
1. Autocorrelation of the onset envelope over lags
   `[60·fps/max_bpm, 60·fps/min_bpm]` (fps ≈ 86.13).
2. Harmonic enhancement: score(lag) = ACF(lag) + ½·ACF(2·lag) + ⅓·ACF(3·lag),
   favouring the beat level over sub-beats.
3. Multiply by a log-Gaussian prior centred on `prior_center_bpm` with width
   `prior_octave_width` (in octaves).
4. Peak picking with parabolic interpolation for sub-frame lag precision.
   Convert to BPM.
5. Runner-up: the best peak whose BPM isn't within 4% of the winner.
   Confidence: the ratio of the winner's score to (winner + runner-up),
   rescaled to [0, 1]. Calibrated later in M10.
6. Keep the full scored curve available to the beat tracker and to debug
   plots.

**Done when:** synthetic tests pass. The real-data baseline comes in M10.

### M7 — Beat tracking (dynamic programming)

**Goal:** beat times consistent with the global tempo (Ellis 2007).

**Tests first**
- Click tracks: beat F-measure ≥ 0.99, with every estimate within ±1 frame.
- Synthetic songs: F-measure ≥ 0.95.
- A song with an 8 s drum-less intro (pads only) still gives beats once the
  drums enter, with F ≥ 0.9 after the intro.
- Changing `tightness` from 100 to 400 doesn't change the click-track
  results. This checks the DP isn't fragile.
- `seq::dp` is unit-tested on its own with a toy scoring function.

**Tasks**
1. `seq::dp`: generic "best chain of events" DP:
   `score[t] = local[t] + max_{τ ∈ window(t)} (score[τ] + transition(t − τ))`,
   with back-pointers.
2. `tempo::beats`: local = onset envelope; transition =
   `−tightness · (ln((t − τ) / period))²`; window = `[t − 2·period, t − period/2]`.
3. Backtrack from the highest-scoring frame in the last period. Trim beats
   with weak local onset strength at the start and end (threshold relative
   to the median).
4. Refine the BPM as 60 / median inter-beat interval. Report it if it's
   within 2% of the global estimate, otherwise keep the global estimate and
   log a warning.

**Done when:** tests pass, and beats are written as a click overlay WAV by
`keeper analyze --sonify out.wav` for listening checks.

### M8 — Tuning, chroma and global key

**Goal:** tonic + mode with confidence and a runner-up.

**Tests first**
- Tuning: synthetic songs with offsets of −45, −20, 0, +20, +45 cents →
  estimate within ±3 cents. Offsets near ±50 cents are ambiguous by
  definition: assert only that the key result is a semitone-consistent
  answer.
- Chroma of a C major triad: the C, E and G bins hold the top three values.
- All 24 keys: synthetic I–IV–V–I / i–iv–V–i songs → correct key (24/24),
  including with +30 cents of tuning offset and 10 dB SNR noise.
- Transposition invariance: the same song transposed by n semitones moves
  the tonic by n.
- Drums-only input → confidence < 0.3.

**Tasks**
1. `features::tuning`: STFT peak picking with parabolic interpolation →
   deviation from the nearest 12-EDO pitch in cents → magnitude-weighted
   *circular* mean. Circular because −49 and +49 cents are close, not far
   apart.
2. Retune by shifting the CQT `fmin` by the estimated offset (the CQT is
   recomputed; this is cheap compared with decoding).
3. `features::chroma`: CQT of the harmonic component → log compression →
   fold 3 bins/semitone onto 12 pitch classes, weighting the centre bin →
   L2-normalise per frame.
4. `key::profiles`: Krumhansl–Kessler, Temperley and Albrecht–Shanahan
   major/minor profiles as `const [f32; 12]`. Transcribe them from the
   source papers ([§14](#14-references)) and cite the table in the doc
   comment. For reference, the Krumhansl–Kessler major profile is
   `[6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88]`.
5. `key::global`: energy-weighted mean chroma → Pearson correlation with the
   24 rotated profiles → best and runner-up. Confidence comes from the
   correlation margin.
6. Enharmonic spelling follows a fixed, documented table (e.g. F# major,
   E♭ minor) until the host app states a preference.

**Done when:** all synthetic key tests pass for all three profile families.
The default profile is picked in M10.

### M9 — Analyzer facade and CLI v1

**Goal:** the public API works end to end, and the CLI exercises it.

**Tests first**
- `tests/analyze.rs`: `Analyzer::analyze_path` on a synthetic fixture gives
  one segment with correct BPM (±1%) and key, and beats with F ≥ 0.95.
- `analyze_samples` and `analyze_path` give identical results on the same
  audio.
- Determinism: two runs give bit-identical `Analysis`, and so do runs on
  two threads sharing one `Analyzer` (also asserts `Analyzer: Send + Sync`).
- Cancellation: `Hooks::is_cancelled` returning `true` at the first poll
  gives `Err(Cancelled)` within one stage.
- Sessions: pushing a fixture's PCM through `Analyzer::session` in chunks of
  1, 1,000 and 100,000 frames gives the same `Analysis` as
  `analyze_samples` (bit-identical on one platform). `finish` with no
  samples pushed gives `TooShort`.
- CLI (`tests/cli.rs`, running the built binary via `CARGO_BIN_EXE_keeper`):
  `keeper analyze fixture.wav --format json` emits valid JSON with
  `schema_version`. A non-existent file exits with code 1 and a readable
  message; bad flags exit with code 2.

**Tasks**
1. `Session`: wire the streaming decode (M1) and chunked features (M4) into
   it; `analyze_path`, `analyze_reader` and `analyze_samples` become thin
   wrappers that feed a session.
2. `Analyzer` orchestration with stage timings recorded in a `Diagnostics`
   struct, exposed as `Analysis::diagnostics` (useful for perf work and
   debugging; documented as unstable).
3. CLI subcommands:
   - `keeper analyze <FILES…> [--format text|json] [--beats] [--sonify OUT.wav]`
     processes files in parallel with `std::thread::scope`, keeps going after
     a failed file, and exits with 1 if any file failed.
   - `keeper info <FILE>`: decode metadata only.
   - `keeper features <FILE> --plot DIR` (`plots` feature): writes PNGs of the
     spectrogram, onset envelope, tempo curve and chroma.
4. `docs/OUTPUT_SCHEMA.md`: the JSON schema with an example, versioned.

**Done when:** tests pass, and `keeper analyze` on a handful of real songs
gives output that a listener checks by ear.

### M10 — Real-data baseline and calibration

**Goal:** know where we stand on real music, then fix the defaults.

**Datasets** (obtained on a connected machine, copied in, never committed;
used for internal evaluation only):

| Dataset | Annotations | Used for |
|---------|-------------|----------|
| GTZAN | Tempo (Percival & Tzanetakis), key (Kraft et al.), beats (Marchand & Peeters) | Tempo, key, beats; genre spread |
| GiantSteps Tempo / Key | Per-track `.bpm` / `.key` | EDM tempo and key |
| Ballroom | Tempo + beats | Tempo and beats, dance styles |
| SMC_MIREX | Beats | Hard beat cases (preview of phase 3) |

Layout: `$KEEPER_DATASETS/<name>/{audio/, annotations/}`. Loaders in
`eval::datasets` handle the formats "one value per file", "one beat time per
line" and an optional `manifest.csv` (`audio_path,bpm,key,beats_path`), so
in-house sets need no new code.

**Tests first**
- Loader tests on tiny fake dataset trees in `tests/fixtures/datasets/`
  (annotations only, with silent 1 s WAVs).
- `keeper-eval` refuses to run if the dev and test splits overlap.

**Tasks**
1. `keeper-eval dataset <name> [--split dev|test] [--out report.json]` and
   `keeper-eval synthetic --suite phase1`.
2. Fixed, seeded dev/test splits (70/30) per dataset, stored as track lists
   in `tests/baselines/splits/`.
3. Tune the parameters that matter (tempo prior centre and width, HPSS
   kernels, key profile, chroma compression γ) on **dev only**, by a small
   grid search. Report the final numbers on **test** once.
4. Calibrate confidence so that, on dev, confidence ≥ 0.8 is correct at
   least 90% of the time. Fit a monotone mapping (isotonic regression or
   piecewise-linear) and commit it as constants.
5. Commit `tests/baselines/phase1.json`.
   `keeper-eval --baseline … --fail-on-regression 1.0` fails if any metric
   drops by more than 1 point. Wire this into `scripts/ci.sh` behind
   `KEEPER_DATASETS` being set.
6. Record results, per-genre breakdowns and the 20 worst tracks per metric
   (with listening notes) in `docs/EVAL_RESULTS.md`.

**Done when:** the phase 1 exit criteria in ROADMAP.md are met, or are
consciously renegotiated, with the reasons recorded in `EVAL_RESULTS.md`.

### FFI track (F1–F5)

The FFI work starts once the M9 facade is stable and runs alongside M10.
F2 (Kotlin), F3 (Swift) and F5 (C ABI) are independent of each other and can
run in parallel. F4 checks all of them against each other and closes
phase 1. From then on, **every milestone that adds a public result field
also updates `keeper-uniffi` and the binding tests**. That is part of its
"done when". `keeper-c` needs no change for new fields, because its results
are JSON in the versioned output schema; only `docs/OUTPUT_SCHEMA.md` and
the parity fixtures are updated.

#### F1 — `keeper-uniffi` crate

**Goal:** the complete Rust side of the FFI, tested without Kotlin or Swift.

**Tests first**
- Conversions: every field of a fully populated core `Analysis` arrives in
  `AnalysisResult` with the same value. Each enum mapping is exhaustive: a
  test matches every core variant, so a new variant fails to compile until
  it is mapped.
- Errors: every `KeeperError` variant maps to the expected `KeeperFfiError`.
- Calling the exported Rust functions directly on a fixture gives the same
  result as the core `Analyzer`.
- `PcmSession`: `finish` twice → error, not panic; `push` after `finish` →
  error; pushing in chunks gives the same result as `analyze_bytes` on the
  same audio.
- `AnalysisControl::cancel` before or during analysis → `Cancelled` within
  100 ms.
- Progress: the observer receives non-decreasing fractions, at most 10 calls
  per second.
- The grep test: no hand-written `unsafe` in `src/keeper-uniffi/src/`.

**Tasks**
1. `src/keeper-uniffi/` with `lib.rs` (exports), `records.rs`, `convert.rs`,
   `error.rs`, `control.rs`, `log.rs`, and `src/bin/uniffi-bindgen.rs`.
2. Add `keeper-uniffi` to the workspace with
   `crate-type = ["lib", "cdylib", "staticlib"]`. Add a `release-mobile`
   profile (`lto = "fat"`, `codegen-units = 1`, `strip = true`,
   `panic = "unwind"`) and measure `opt-level = 3` against `"s"` for speed
   and size before picking one.
3. Extend `scripts/ci.sh`: `cargo check -p keeper-uniffi` for every mobile
   target, and generate both bindings once to catch generator errors.

**Done when:** tests pass, and `cargo check -p keeper-uniffi` passes for all
Android and iOS targets.

#### F2 — Kotlin bindings (Android)

**Goal:** an AAR that a Kotlin app adds to analyse audio in a few lines.

**Tests first**
- JVM smoke test (fast, runs on the Linux/macOS machine): a UniFFI
  foreign-language test in Kotlin against the host-built `cdylib`, covering
  `analyze_file`, the session path, cancellation, and errors surfacing as
  exceptions.
- Android instrumented tests (`androidTest`, on the emulator):
  - analyse a fixture bundled as an asset, through `analyze_bytes`;
  - decode an AAC fixture with `MediaCodec` and feed it through
    `PcmSession`;
  - cancel the coroutine mid-analysis → `CancellationException`, and the
    native work stops;
  - the release build with R8 enabled still loads the library.
- The 16 KB alignment check on every `.so`.

**Tasks**
1. `scripts/build-android.sh` (cargo-ndk + bindgen).
2. Gradle library module in `src/bindings/android/`: generated Kotlin, the
   JNA AAR dependency, consumer R8 rules.
3. Kotlin wrapper: `suspend fun analyze(file | bytes | pcmFlow)`, progress as
   a `Flow<Progress>`, KDoc on every public symbol.
4. Offline Gradle: mirror the Android Gradle Plugin, Kotlin, coroutines and
   JNA artefacts into a local Maven repository and build with `--offline`.

**Done when:** a minimal sample app (kept in `src/bindings/android/sample/`)
shows BPM and key for a bundled file on the emulator.

#### F3 — Swift bindings (iOS, macOS)

**Goal:** a Swift package that a Swift app adds to analyse audio in a few
lines.

**Tests first**
- macOS smoke test: a UniFFI foreign-language test in Swift, with the same
  coverage as F2's JVM test.
- XCTest in the Swift package, on the iOS simulator
  (`xcodebuild test -destination 'platform=iOS Simulator,…'`):
  - a fixture file URL through `analyze_file`; the same file read into
    `Data` through `analyze_bytes`;
  - decode an AAC fixture with `AVAudioFile` and feed it through
    `PcmSession`;
  - cancel the `Task` mid-analysis → `CancellationError`, and the native work
    stops.

**Tasks**
1. `scripts/build-apple.sh` (per-target builds, `lipo`, bindgen,
   `xcodebuild -create-xcframework`).
2. Swift package in `src/bindings/apple/`: `binaryTarget` for the
   XCFramework, a target with the generated Swift and a hand-written wrapper.
3. Swift wrapper: `func analyze(_:) async throws -> AnalysisResult`,
   progress as an `AsyncStream`, DocC comments on every public symbol.

**Done when:** a minimal sample app (`src/bindings/apple/Sample/`) shows BPM
and key for a bundled file on the simulator.

#### F4 — Cross-language contract and release checks

**Tests first**
- Parity: the same three fixtures analysed through the core, Kotlin, Swift
  and the C ABI give identical categorical results (key, BPM rounded to 0.1, beat
  count) and beat times within 1 ms. Each language writes a canonical JSON
  that is compared with a committed expected file.
- On the reference Android phone and iPhone: the performance and memory
  budgets of §12 and the size budget of §6.4, recorded in
  `docs/EVAL_RESULTS.md`.

**Tasks**
1. Add the binding tests to the merge-to-`main` checks
   ([§6.4](#64-cross-platform-builds-and-tests)).
2. `docs/FFI.md`: an integration guide for app developers (adding the AAR or
   Swift package, threading, cancellation, errors, supported formats and
   the PCM path for the rest).

**Done when:** parity passes on emulator and simulator, and the budgets are
met on real devices or consciously renegotiated.

#### F5 — C ABI for desktop (`keeper-c`)

**Goal:** desktop hosts in any language can analyse audio through
`keeper.h`. This can run in parallel with F2 and F3.

**Tests first**
- Rust-side tests call the `extern "C"` functions through raw pointers, just
  as a foreign caller would:
  - every `KeeperStatus` value is reachable and maps from the right
    `KeeperError`;
  - null pointers, invalid UTF-8 and calls in the wrong order (push after
    finish, finish twice) return `KEEPER_ERR_INVALID_ARGUMENT` and never
    crash;
  - a forced panic inside an exported function returns
    `KEEPER_ERR_INTERNAL`;
  - the JSON from `keeper_analyze_file` deserialises into the core
    `Analysis` and equals the core result for the same fixture;
  - `keeper_session_push` in chunks gives the same JSON as
    `keeper_analyze_bytes`;
  - `keeper_control_cancel` from another thread returns
    `KEEPER_ERR_CANCELLED` within 100 ms.
- A C smoke test (`src/keeper-c/tests/c/smoke.c`), compiled with the
  platform's C compiler on Linux, macOS and Windows: it links against the
  built library, analyses a fixture, prints the JSON, and frees everything.
  It runs under the platform's leak checker where one is available
  (valgrind on Linux, `leaks` on macOS).
- Header check: regenerating `keeper.h` with cbindgen gives a byte-identical
  file.
- The `unsafe` audit test: every `unsafe` block in `src/keeper-c/src/` has a
  `// SAFETY:` comment and sits in `ffi_ptr.rs` or an exported function.

**Tasks**
1. `src/keeper-c/` with `lib.rs` (exports), `ffi_ptr.rs`, `status.rs`,
   `control.rs`, `cbindgen.toml`, and the committed `include/keeper.h`.
2. Turn on the core's `serde` feature, and use `serde_json` for results and
   settings.
3. `scripts/build-desktop.sh` producing the archives above, plus the
   `keeper.pc` template.
4. `docs/C_API.md`: an integration guide with short examples in C, C#,
   Python and Go, covering ownership, threading and errors.

**Done when:** the C smoke test passes on all three desktop OSes, and the
archives for the six desktop targets build.

## 9. Phase 2 — Changing but quantized tempo and key

Phase 2 keeps all phase 1 features and adds sequence models on top.
`AnalyzerConfig::segmentation = Segmentation::Quantized { … }` turns it on.
`Global` stays the default until phase 2 meets its exit criteria.

### M11 — Generic HMM / Viterbi (`seq::viterbi`)

**Goal:** one well-tested decoder reused by tempo, beats and key.

**Tests first**
- A textbook 2-state example (the classic "weather" HMM) gives the
  hand-computed best path and log-probability.
- A degenerate HMM (one state; deterministic transitions) gives the obvious
  path.
- Log-space stability: 100,000 frames with probabilities around 1e-5 give no
  underflow (no −∞ or NaN in the result).
- Sparse and dense transition representations give identical paths on random
  small HMMs (property test).

**Tasks**
1. A `Transitions` trait with dense and sparse (CSR-style, per-state
   predecessor lists) implementations. Bar-pointer models (M13) need sparse.
2. A log-space Viterbi with back-pointers stored as `u32`. Memory is
   T × S × 4 bytes; document it, and add a checkpointed variant only if M13
   needs it.
3. An emission provider trait (`fn log_emission(&self, t, s) -> f32`), so
   emissions can be computed on the fly instead of materialised.
4. Forward–backward posteriors, used for confidence values in M12 and M14.

### M12 — Tempo segmentation

**Goal:** piecewise-constant tempo with change points.

**Tests first**
- A synthetic song at 100 BPM for 32 bars, then 140 BPM: one boundary within
  ±2 beats of the true change, with both segments' BPM within 1%.
- A constant-tempo song gives exactly one segment. This is the
  no-false-alarm contract, checked on the whole phase 1 synthetic suite.
- Four changes, including a ×2 change (90 → 180): all found, with no octave
  confusion inside a segment.
- Segments shorter than `min_segment_beats` (default 8) are merged.

**Tasks**
1. `features::tempogram`: windowed autocorrelation of the onset envelope
   (window ≈ 8 s, hop ≈ 0.5 s) with the same harmonic enhancement as M6.
2. HMM states: a log-spaced BPM grid over `[min_bpm, max_bpm]` with 0.5%
   spacing (≈ 240 states). Emissions: the tempogram column, softmax-normalised
   with temperature β. Transitions: stay with probability 1 − ε, jump to
   neighbouring states (±1–2) for slight drift, and jump anywhere uniformly
   with a small probability for real changes.
3. Turn the path into segments, merge short ones, then refine each segment's
   BPM with the M6 estimator restricted to that segment.
4. Run the M7 beat tracker per segment, with continuity across boundaries.

### M13 — Joint beat / tempo / downbeat model (bar pointer)

**Goal:** beats, downbeats and meter from one model. This replaces the
segment-wise M7 tracker when it outperforms it.

**Tests first**
- Synthetic 4/4 and 3/4 songs with accented downbeats: meter detected
  correctly, downbeat F ≥ 0.9.
- Beat F-measure on the M12 tempo-change suite ≥ that of M12 + M7.
- The state-space size for the defaults is asserted (≈ 3,000 states per beat
  × beats per bar), so accidental blow-ups fail the test.

**Tasks**
1. State = (beat period in frames, position within the bar). Use the
   efficient state space of Krebs, Böck & Widmer 2015: each tempo has
   exactly as many position states as its period length.
2. Transitions: position advances by 1 frame; at a beat boundary, the period
   may change to a neighbouring one with a small probability.
3. Observations: the onset envelope for beat positions, plus a low-frequency
   and harmonic-change feature for downbeats.
4. Run for 3 and 4 beats per bar and keep the higher likelihood. Report it
   as `Segment::meter`.
5. Note: downbeat accuracy from hand-crafted features will be modest.
   Track it, but don't gate phase 2 on it.

### M14 — Key segmentation

**Goal:** key segments with modulations.

**Tests first**
- Synthetic C major for 16 bars, then D major: boundary within ±2 bars,
  both keys correct.
- Relative-key move (C major → A minor) is detected when it lasts ≥ 8 bars,
  and *not* detected for a single borrowed chord.
- A constant-key song gives one segment across the whole phase 1 suite.

**Tasks**
1. Beat-synchronous chroma: the median of the M8 chroma frames between
   consecutive beats.
2. HMM with 24 key states. Emissions: softmax(β · correlation with the
   rotated profile) over a short sliding context (≈ 4 beats). Transitions:
   stay with high probability (≈ 1 − 1e-3 per beat); otherwise move with
   probability decaying with distance on the circle of fifths, with
   relative keys treated as neighbours.
3. Merge segments shorter than `min_key_segment_beats` (default 16).
4. Optional sub-milestone: a small chord-recognition stage (24 triads +
   no-chord), with the key HMM taking chords as observations. Do it only if
   M14 misses its target with chroma alone.

### M15 — Segment integration and evaluation

**Tests first**
- Combining tempo segments [0–30, 30–60] with key segments [0–45, 45–60]
  gives [0–30, 30–45, 45–60] with the correct attribute in each.
- Segment metrics on hand-built cases: boundary F-measure (hit if within
  ±2 beats, or ±1 s when beats are absent) and frame-wise tempo/key accuracy
  (10 ms frames, tempo within 4%).

**Tasks**
1. Merge tempo and key boundaries into `Analysis::segments`.
2. `keeper-eval synthetic --suite phase2`: 200 seeded scenarios with 0–4
   changes of each kind.
3. An in-house annotated set of 30–50 real tracks with tempo or key changes
   (live recordings with a click, classical with modulations, prog rock).
   Annotate in Sonic Visualiser (offline) and import its CSV through the
   manifest format.
4. Phase 1 regression gate: constant-tempo metrics must not drop by more
   than 1 point with `Quantized` enabled. When that holds, make `Quantized`
   the default.

## 10. Phase 3 — Free timing and microtonal music

Phase 3 is research. Each milestone starts with a short design note in
`docs/research/` (hypothesis, method, success metric), then follows the
usual test-first flow. The order below is a suggestion.

### M16 — Robust onset detection

- **Why:** rubato and unaccompanied material has soft attacks that spectral
  flux misses.
- **Tests first:** synthetic legato violin-like notes (slow attack,
  vibrato ±30 cents): onset recall ≥ 0.85 within ±50 ms, with vibrato
  producing ≤ 1 false onset per 10 s.
- **Tasks:** SuperFlux (maximum filter across frequency before differencing,
  which suppresses vibrato); a complex-domain detection function (needs STFT
  phase from M4); a fusion of the two as a fixed weighted sum, with the
  weight picked by grid search on dev; keep the M5 detector as the default until the new one wins on the
  phase 1 suite.

### M17 — Continuous tempo

- **Output:** `Analysis::tempo_curve: Vec<(f64, f64)>` (time, BPM), plus
  segments derived by thresholding the curve's slope. The `#[non_exhaustive]`
  types allow adding this without breaking changes.
- **Tests first:** synthetic accelerando 80 → 120 BPM over 30 s, and a
  ritardando: curve error ≤ 3% RMS; beat F ≥ 0.85. Expressive timing with
  ±40 ms jitter: beat F ≥ 0.8.
- **Tasks:** a bar-pointer model that allows period changes at every beat,
  with a smoothness penalty (M13 with different transitions); alternatively a
  particle filter over (phase, period) if the state space becomes too large.
  Evaluate on SMC_MIREX and the in-house set.

### M18 — Multi-cue beat observation

- **Why:** state-of-the-art beat trackers replace the onset envelope with a
  beat activation from a trained network. Keeper is signal-processing only
  ([§1](#1-conventions)), so this milestone gets as close as hand-crafted
  features allow by combining several cues into one observation signal.
- **Tests first:** on synthetic material where one cue is missing (no drums;
  legato strings; a sparse piano with long sustains), the fused observation
  gives beat F at least as high as the best single cue, and never more than
  0.02 below it on the phase 1 suite. Each cue has its own unit tests on
  signals built to trigger it (a chord change every 2 beats for the
  harmonic-change cue, for example).
- **Tasks:**
  1. Band-wise onset functions: spectral flux in 4–6 frequency bands, each
     normalised on its own, so a quiet hi-hat isn't drowned out by a loud
     bass.
  2. A harmonic-change detection function: the distance between consecutive
     beat-scale chroma frames (Harte, Sandler & Gasser 2006). Chord changes
     tend to fall on beats and downbeats even when there are no attacks.
  3. Predominant local pulse (PLP, Grosche & Müller 2011): turns each cue
     into a smooth, locally periodic curve, which is robust when attacks
     are soft.
  4. Fusion: a fixed weighted sum of the normalised cues. The weights are a
     few documented constants found by grid search on dev. The output feeds
     M13/M17 in place of the onset envelope, so the decoders are unchanged.
- **Expectation:** on expressive, unaccompanied recordings this will still
  trail published neural trackers. The goal is the best signal-processing
  result, with the gap measured and recorded in `docs/EVAL_RESULTS.md`.

### M19 — High-resolution pitch analysis

- **Tests first:** a synthetic 24-EDO scale (50-cent steps) and a just
  intonation major scale: every scale degree recovered within ±5 cents. A
  12-EDO song gives a 12-peak histogram with peaks within ±3 cents of 12-EDO
  once tuning is corrected.
- **Tasks:** a CQT at 120 bins/octave (10 cents) with parabolic peak
  interpolation; a pitch-class histogram with 1,200 bins (1 cent), folded
  modulo the octave and weighted by salience; for monophonic material, a pYIN
  f0 tracker (Mauch & Dixon 2014) feeding the same histogram.

### M20 — Scale and tonic inference

- **Result type:**
  `Scale { tonic_hz: f64, degrees_cents: Vec<f64>, nearest_system: Option<(SystemId, f64 /* residual cents */)> }`,
  exposed through `Mode::Other(Scale)`.
- **Tests first:** synthetic recordings in 12-, 19-, 24- and 31-EDO, just
  intonation, and a maqam with neutral seconds (≈ 150 cents): correct nearest
  system; tonic correct when a drone is present. Real 12-EDO pop songs
  must still come out as `Major`/`Minor`. That's the "don't break phase 1"
  contract.
- **Tasks:** peak picking on the circularly smoothed histogram (kernel
  ≈ 10–15 cents); tonic detection from a sustained low drone, the most stable
  pitch, and the final note (Gulati et al. 2014 for raga tonic); a library of
  named tuning systems as cents arrays, matched by circular minimum-cost
  assignment; fall back to 12-EDO major/minor whenever the 12-EDO residual is
  below a threshold.

### M21 — Tuning drift

- **Why:** unaccompanied singers and some instruments drift tens of cents
  over a performance, which smears the histogram.
- **Tests first:** a synthetic song drifting linearly by +40 cents over 3
  minutes: drift curve error ≤ 5 cents; scale degrees after compensation
  within ±5 cents.
- **Tasks:** windowed tuning estimation (≈ 10 s windows, 50% overlap),
  smoothed with a small HMM or spline. Compensate before building the M19
  histogram. Expose it as `Analysis::tuning_curve`.

## 11. Testing strategy

| Layer | Where | What | When it runs |
|-------|-------|------|--------------|
| Unit | `#[cfg(test)]` in each module | Single functions, hand-computed values | Every `cargo test` |
| Property | Unit tests with `proptest` | Invariants (below) | Every `cargo test` |
| Integration | `tests/*.rs` | Public API and CLI only, on committed fixtures | Every `cargo test` |
| Synthetic eval | `keeper-eval synthetic` | Hundreds of seeded scenarios, aggregate metrics | `scripts/ci.sh` |
| Real-data eval | `keeper-eval dataset` | Public + in-house datasets vs committed baselines | `scripts/ci.sh` when `KEEPER_DATASETS` is set; before every merge to `main` |
| FFI (Rust side) | `src/keeper-uniffi/` unit tests | Conversions, error mapping, session and cancellation behaviour | Every `cargo test` |
| Bindings | Kotlin (JVM + Android emulator), Swift (macOS + iOS simulator) | The public Kotlin/Swift API, platform decoders feeding `PcmSession`, cross-language parity | Every merge to `main` |
| C ABI | `src/keeper-c/` Rust tests (every `cargo test`) and the C smoke test on Linux, macOS, Windows (every merge to `main`) | Status codes, ownership, misuse handling, JSON parity, leaks | See left |
| Benchmarks | `benches/` (criterion) | Per-stage throughput | On demand; before merging perf-sensitive changes |

**Invariants worth property-testing**
- Gain invariance: scaling the input by any factor in [1e-3, 1] gives the same
  tempo and key.
- Sample-rate invariance: the same synthetic song rendered at 22.05, 44.1 and
  48 kHz gives the same BPM (±0.5%) and key.
- Time-shift invariance: prepending up to 2 s of silence shifts every beat by
  exactly that amount (±1 frame) and leaves BPM and key unchanged.
- Transposition equivariance (key): transposing by n semitones rotates the
  tonic by n.
- Robustness: any `Vec<f32>` (including NaN, ±∞, denormals, DC, a single
  sample) and any `Vec<u8>` given to the decoder produce `Ok` or `Err`,
  never a panic.

**Determinism.** Analysis is deterministic for a given build: no
time-seeded randomness, no unordered hash-map iteration feeding results, and
no thread-count-dependent reductions. A test asserts bit-identical output
across runs and threads. Results across *platforms* may differ in the last
float bits, so cross-platform comparisons use tolerances.

**Golden files.** Intermediate features (onset envelope, chroma) for three
fixtures are stored as small JSON files with tolerances, and regenerated
only with `KEEPER_BLESS=1 cargo test`. A regenerated golden file must be
in its own commit with an explanation.

**Test-first in practice.** Each milestone's first commit adds its failing
tests (marked `#[ignore]` only if they would break the build of other
work). The following commits make them pass one at a time.

## 12. Performance, robustness and error handling

**Performance budget** (4-minute track, single thread; measured by
criterion and by `Diagnostics` timings). The phone column is a first guess,
to be confirmed on the reference devices of
[§6.4](#64-cross-platform-builds-and-tests):

| Stage | Developer laptop | Mid-range phone |
|-------|------------------|-----------------|
| Decode + resample | 400 ms | 1.2 s |
| STFT + HPSS | 400 ms | 1.2 s |
| Onset + tempo + beats | 200 ms | 0.6 s |
| CQT + tuning + chroma + key | 600 ms | 1.8 s |
| **Total phase 1** | **< 2 s** | **< 6 s** |
| Phase 2 additions (HMMs) | < 1.5 s | < 4.5 s |

Peak memory: < 100 MB for a 10-minute track on every platform
([§5](#5-internal-data-representation)).

**Robustness**
- Sanitise input: non-finite samples → 0 with a `warn!`.
- Silence detection: RMS below −60 dBFS over the whole track → `Silent`.
- Minimum duration: 6 s for tempo (≥ 6 beats at 60 BPM). Shorter tracks
  get a key (if ≥ 2 s) and `TempoEstimate` with confidence 0. Below 2 s →
  `TooShort`.
- `max_duration_s` guards memory. It's checked from container metadata when
  available, otherwise during decoding.
- Errors are values (`KeeperError`). `unwrap`/`expect` are banned outside
  tests by `clippy::unwrap_used` and `clippy::expect_used`, except where an
  invariant is proven and documented in a comment.

**Library etiquette**
- No global state, no thread pools created by the library, no `println!`;
  diagnostics go through `log` at `debug`/`trace`.
- `Analyzer` is `Send + Sync`; caches are immutable after construction.
- Mobile-friendly: cancellation is polled often enough to stop within
  ≈ 100 ms (an app moving to the background must be able to stop work);
  `analyze_reader` and `analyze_samples` cover hosts that have no file
  paths, such as Android content URIs.
- FFI-friendly results: result types are plain owned data (numbers, enums,
  `Vec`s, no lifetimes or generics), so a binding layer for Kotlin or Swift
  can wrap them thinly if one is needed ([§13](#13-open-questions)).
- Public types are `#[non_exhaustive]` and gain fields as phases land.
  Removing or renaming fields requires a major version bump.

## 13. Open questions

Please answer these before or during the relevant milestones; each one
changes the plan.

Answered so far (2026-12-18):
- Formats: symphonia's set is enough. No FFmpeg.
- Targets: Linux, macOS, Windows, Android and iOS. Pure-Rust dependencies
  only.
- Phase 3: signal processing only, no trained models.
- Mobile host languages: Kotlin on Android, Swift on iOS, through a separate
  FFI crate ([§4.5](#45-ffi-layer-for-kotlin-and-swift-keeper-uniffi)).
- Desktop hosts: language-agnostic, through a stable C ABI
  ([§4.6](#46-c-abi-for-desktop-hosts-keeper-c)).
- OS baselines: mid-range phones, which gives Android 10 and iOS 16
  ([§6.4](#64-cross-platform-builds-and-tests)).
- Names: project keeper, author software.drimotta.dev, reverse-DNS root
  `dev.drimotta.software` ([§3.5](#35-names-and-identifiers)).

1. **Distribution.** How do host apps get the AAR, the Swift package and the
   desktop archives: a local path, an internal Maven repository and git
   server, or release archives copied by hand?
2. **Toolchain.** If any host uses the core crate directly from Rust, what
   is its Rust version? The crate's MSRV must not exceed it.
3. **Input profile.** Typical genres, lengths and BPM range? Is 60–200 BPM
   right? For half-time genres (DnB, trap), should 87 or 174 be the primary
   answer?
4. **Phase 1 output.** Does the host app need beat positions in phase 1, or
   only BPM and key? Does it need enharmonic spelling rules (F# vs G♭) or
   modes beyond major/minor (Dorian, Mixolydian) before phase 3?
5. **Phase 2 granularity.** Minimum segment length that's useful to the host
   app (seconds, bars)?
6. **Vendoring.** Commit `vendor/` to the repo, or ship it as a separate
   archive?
7. **Datasets.** Which datasets can legally be copied into the air-gapped
   environment? Is there an in-house catalogue that could be annotated?
8. **Latency and resources.** Are the laptop and phone budgets in §12
   right, and is 100 MB peak memory acceptable on the oldest supported
   phones? Will streaming/incremental analysis ever be needed?

## 14. References

- D. P. W. Ellis, "Beat Tracking by Dynamic Programming", *J. New Music
  Research*, 2007.
- J. P. Bello et al., "A Tutorial on Onset Detection in Music Signals", *IEEE
  TSAP*, 2005.
- S. Böck, G. Widmer, "Maximum Filter Vibrato Suppression for Onset
  Detection" (SuperFlux), DAFx 2013.
- P. Grosche, M. Müller, "Extracting Predominant Local Pulse Information from
  Music Recordings" (tempogram, PLP), *IEEE TASLP*, 2011.
- N. Whiteley, A. T. Cemgil, S. Godsill, "Bayesian Modelling of Temporal
  Structure in Musical Audio" (bar pointer), ISMIR 2006.
- F. Krebs, S. Böck, G. Widmer, "An Efficient State-Space Model for Joint
  Tempo and Meter Tracking", ISMIR 2015.
- C. Harte, M. Sandler, M. Gasser, "Detecting Harmonic Change in Musical
  Audio", ACM Workshop on Audio and Music Computing Multimedia, 2006.
- D. Fitzgerald, "Harmonic/Percussive Separation Using Median Filtering",
  DAFx 2010; J. Driedger, M. Müller, S. Disch, "Extending Harmonic-Percussive
  Separation of Audio Signals", ISMIR 2014.
- J. C. Brown, "Calculation of a Constant Q Spectral Transform", *JASA*,
  1991; J. C. Brown, M. S. Puckette, "An Efficient Algorithm for the
  Calculation of a Constant Q Transform", *JASA*, 1992.
- C. Schörkhuber, A. Klapuri, "Constant-Q Transform Toolbox for Music
  Processing", SMC 2010.
- C. L. Krumhansl, *Cognitive Foundations of Musical Pitch*, OUP, 1990.
- D. Temperley, "What's Key for Key? The Krumhansl-Schmuckler Key-Finding
  Algorithm Reconsidered", *Music Perception*, 1999.
- J. Albrecht, D. Shanahan, "The Use of Large Corpora to Train a New Type of
  Key-Finding Algorithm", *Music Perception*, 2013.
- M. Mauch, S. Dixon, "pYIN: A Fundamental Frequency Estimator Using
  Probabilistic Threshold Distributions", ICASSP 2014.
- S. Gulati et al., "Automatic Tonic Identification in Indian Art Music:
  Approaches and Evaluation", *J. New Music Research*, 2014.
- F. Gouyon et al., "An Experimental Comparison of Audio Tempo Induction
  Algorithms" (Acc1/Acc2), *IEEE TASLP*, 2006.
- C. Raffel et al., "mir_eval: A Transparent Implementation of Common MIR
  Metrics", ISMIR 2014.
- S. Böck et al., "madmom: A New Python Audio and Music Signal Processing
  Library", ACM MM 2016. A reference design for the HMM-based trackers.
