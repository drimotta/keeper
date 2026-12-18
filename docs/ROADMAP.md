# Keeper — Roadmap

Keeper ingests a song from an audio file, analyses its waveform fully offline,
and reports its **tempo** (BPM and beat positions) and **key** (later: scale
and tuning). It is a library first, meant to be embedded in a host
application, with a CLI for testing and evaluation. Kotlin (Android) and
Swift (iOS) apps use it through a UniFFI layer; desktop hosts in any
language use it through a stable C ABI.

This document covers the *what* and *when*. The *how*, milestone by milestone
and test by test, is in [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md).

## Guiding principles

1. **Measure before optimising.** The evaluation harness exists before the
   first algorithm. Every phase has numeric exit criteria.
2. **Each phase extends the last.** Features computed in phase 1 (spectrogram,
   onset envelope, chroma) are reused by sequence models in phase 2 and by
   continuous models in phase 3. Nothing gets thrown away.
3. **One output schema from day one.** Results are always a list of time
   segments. Phase 1 simply returns one segment, so the host app never sees a
   breaking change when phase 2 lands.
4. **Library hygiene.** No global state, no panics on any input, no logger
   installed, no I/O beyond what the caller asks for. CLI-only dependencies
   are feature-gated.
5. **Air-gapped by construction.** Vendored crates, offline builds, no
   network at build or run time.
6. **Signal processing only.** No trained models of any kind, including ones
   that would run offline inside the binary.
7. **Five platforms, pure Rust.** Linux, macOS, Windows, Android and iOS.
   Every dependency is pure Rust, so cross-compiling needs nothing but Rust
   targets. Memory and speed budgets are set for phones, not just laptops.
8. **The FFI is a layer, not a concern of the core.** The Kotlin/Swift
   bindings (`keeper-uniffi`) and the C ABI (`keeper-c`) are separate crates
   on top of the core's public API. The analysis code never knows they
   exist.

## Phases at a glance

| Phase | Scope | Core technique | Status |
|-------|-------|----------------|--------|
| 0 | Foundations: tooling, decoding, synthetic test signals, metrics | — | Planned |
| 1 | Constant tempo and key | Onset envelope + autocorrelation, DP beat tracking, chroma + key profiles | Planned |
| 2 | Changing but quantized tempo and key | HMM / Viterbi over tempo and key states | Planned |
| 3 | Free timing (no metronome) and microtonal music | Continuous tempo tracking, high-resolution pitch histograms, scale inference | Research |

## Phase 0 — Foundations

**Goal:** a repository where any algorithm can be written test-first and
measured.

- Cargo workspace: the core crate (library + CLIs behind feature flags
  `cli`, `serde`, `plots`) and, from phase 1, the two FFI crates.
- Vendored dependencies; `cargo build --offline` and `cargo test --offline`
  pass on an air-gapped machine.
- Audio input: any symphonia-supported format → mono `f32` at 22,050 Hz,
  decoded and resampled in a streaming fashion to keep memory low.
- Cross-platform checks: the library type-checks for all eleven targets
  (desktop, Android, iOS).
- `testkit`: synthetic signal generator (click tracks, chord progressions,
  tuning offsets, swing, noise, tempo/key changes).
- Evaluation metrics: tempo Acc1/Acc2, beat F-measure, MIREX key score.

**Exit criteria:** a CI script runs fmt, clippy and tests offline, and
`cargo check` passes for every target. Synthetic
WAV, FLAC and MP3 fixtures decode to the expected length and sample rate.
Metrics match hand-computed reference values.

## Phase 1 — Constant tempo and key

**Goal:** correct BPM, beat positions and key for songs with a steady
metronome and one key.

- STFT, mel spectrogram, harmonic/percussive separation (HPSS), constant-Q
  transform (CQT), global tuning estimation.
- Onset strength envelope (spectral flux).
- Global tempo estimate (autocorrelation/tempogram + tempo prior), returning
  the top two candidates.
- Beat tracking (Ellis dynamic programming).
- Chroma (tuning-corrected) + key-profile correlation over the 24 major/minor
  keys.
- Public `Analyzer` API (including a streaming `Session` for PCM pushed in
  chunks) and `keeper analyze` CLI with JSON/text output.
- `keeper-eval` running against local copies of public datasets.
- FFI track: the `keeper-uniffi` crate (UniFFI), an Android AAR for Kotlin and
  a Swift package (XCFramework) for iOS and macOS, each with an idiomatic
  async wrapper, cancellation and progress; and the `keeper-c` crate, a
  stable C ABI (`keeper.h`, JSON results) for desktop hosts in any language.
- Minimum OS versions: Android 10, iOS 16, macOS 12, Windows 10, Linux with
  glibc 2.31.

**Exit criteria (initial targets, recalibrated once the baseline is
measured):**

| Metric | Synthetic set | Real datasets |
|--------|---------------|---------------|
| Tempo Acc1 (±4%) | ≥ 99% | ≥ 70% (GTZAN, GiantSteps) |
| Tempo Acc2 (octave-tolerant) | 100% | ≥ 90% |
| Beat F-measure (±70 ms) | ≥ 0.95 | ≥ 0.70 (Ballroom) |
| Key MIREX weighted | ≥ 0.98 | ≥ 0.60 (GiantSteps key) |
| Runtime, 4-min track, single thread | — | < 2 s on a developer laptop, < 6 s on a mid-range phone |
| Peak memory, 10-min track | — | < 100 MB |

FFI exit criteria: sample apps on the Android emulator and the iOS simulator
show BPM and key for a bundled file. A C smoke test passes on Linux, macOS
and Windows. Core, Kotlin, Swift and C give identical key, BPM and beat count
on the shared fixtures. The budgets above hold on the mid-range reference
phones (a 2023–2024 mid-range Android phone, an iPhone SE 3rd generation or
iPhone 12 class device).

## Phase 2 — Changing but quantized tempo and key

**Goal:** detect *where* tempo and key change, when changes are discrete steps
(e.g. a click track set to 120 then 140 BPM, a modulation up a whole tone).

- Generic log-space HMM / Viterbi module.
- Local tempogram + tempo-state HMM → tempo segments.
- Joint tempo/phase "bar pointer" model → beats, downbeats and meter.
- Beat-synchronous chroma + 24-state key HMM → key segments.
- Segment-level metrics: change-boundary F-measure, frame-wise accuracy.

**Exit criteria:** on synthetic songs with 1–4 changes, boundaries found
within ±2 beats with F ≥ 0.9, and per-segment BPM/key correct ≥ 95%. Phase-1
scores on constant-tempo data do not regress by more than 1 point.

## Phase 3 — Free timing and microtonal music (research)

**Goal:** useful answers for rubato or unaccompanied performances and for
music outside 12-tone equal temperament.

- Robust onset detection for soft attacks (SuperFlux, complex domain).
- Continuous tempo curve from inter-beat intervals (fine-grained HMM or
  particle filter).
- Multi-cue beat observation: band-wise onsets, harmonic change and
  predominant local pulse fused into one signal, standing in for the trained
  beat activations used by state-of-the-art trackers.
- High-resolution pitch-class histograms (1 cent bins), tonic detection,
  scale inference as a set of cents, matching against known systems (EDOs,
  just intonation, maqam, raga), tuning drift tracking.

**Exit criteria:** defined at the start of phase 3, together with a small
hand-annotated in-house dataset. Public benchmarks here are scarce and
contested.

## Non-goals (for now)

- Real-time/streaming analysis. Analysis is offline, on whole files. The API
  must not *preclude* streaming later, though.
- Source separation, transcription, or chord labelling as end-user features.
  Chords may appear internally as an intermediate step.
- Any network access, cloud model, or trained model.
- Language-specific desktop bindings (C#, Python, Go packages, …). Desktop
  languages call the C ABI through their own FFI; idiomatic wrappers can be
  added later, each as its own project.
- WebAssembly. Not a target, though nothing in the design rules it out.

## Risks

| Risk | Mitigation |
|------|------------|
| Tempo octave errors (half/double) | Tempo prior, report top-2 candidates, track Acc2 alongside Acc1 |
| Relative major/minor and modal ambiguity | Report runner-up key with confidence; use MIREX weighted score |
| Recordings not tuned to A440 | Global (phase 1) and time-varying (phase 3) tuning estimation |
| Formats symphonia can't decode (e.g. Opus voice notes on Android) | Out of scope for decoding; the host app can decode with the platform decoder (MediaCodec, AVFoundation, Media Foundation) and call `analyze_samples` |
| Slow or memory-starved phones | Streaming decode, chunked features, phone budgets measured on real devices before each release |
| Float results differing across CPUs (SIMD paths) | Tolerance-based golden tests; categorical results must match on every platform |
| Signal-processing ceiling on free-timed music | Fuse several cues (band-wise onsets, harmonic change, local pulse); measure the gap to published neural trackers and accept it |
| Dataset licensing | Datasets stay outside the repo and are used for internal evaluation only |
| Offline Kotlin/Swift builds (Gradle plugins, JNA, simulator runtimes) | Local Maven mirror and pre-installed SDKs as part of the air-gap bundle; Gradle always runs `--offline` |
| Result fields added in later phases break Kotlin/Swift consumers (their records are exhaustive) | The FFI crate and bindings are versioned separately from the core, with a changelog; UniFFI checksums catch library/binding mismatches |
| Memory-safety bugs at the C boundary | `unsafe` confined to one module with documented invariants, misuse tests, a C smoke test under leak checkers; results cross as JSON, so the C surface stays small |
| Release builds of the Android app stripping JNA or generated classes | Consumer R8/ProGuard rules shipped in the AAR, tested with R8 enabled |
