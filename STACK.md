# Keeper — Tech stack

Keeper is a Rust library (with a test CLI) that analyses audio files offline
and reports tempo (BPM, beat positions) and key/scale. It must build and run
in an **air-gapped** environment, on **Linux, macOS, Windows, Android and
iOS**, using **signal processing only** (no trained models).

## Targets

| Platform | Rust targets | Minimum OS | Host interface |
|----------|--------------|------------|----------------|
| Linux    | `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` | glibc 2.31 | C ABI (`keeper-c`), or the Rust crate |
| macOS    | `x86_64-apple-darwin`, `aarch64-apple-darwin` | macOS 12 | C ABI, the Rust crate, or the Swift package |
| Windows  | `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc` | Windows 10 | C ABI, or the Rust crate |
| Android  | `aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android` | Android 10 (API 29) | Kotlin AAR (`keeper-uniffi`) |
| iOS      | `aarch64-apple-ios`, `aarch64-apple-ios-sim`, `x86_64-apple-ios` | iOS 16 | Swift package (`keeper-uniffi`) |

Names are rooted at `dev.drimotta.software` (author: software.drimotta.dev):
Kotlin package `dev.drimotta.software.keeper`, Maven
`dev.drimotta.software:keeper`, Swift module `Keeper`, C header `keeper.h`.
The full table is in `docs/IMPLEMENTATION_PLAN.md` §3.5.

**Pure-Rust rule.** Every dependency (library, CLI and dev) is pure Rust: no
C/C++ sources, no `cc`/`cmake`/`bindgen` build scripts, no system libraries.
`scripts/ci.sh` checks this. Platform linkers (Android NDK, Xcode, MSVC) are
needed to produce binaries, but nothing is compiled with them except Rust
output.

## Language and toolchain

| Item            | Choice                                   | Notes                                             |
|-----------------|------------------------------------------|---------------------------------------------------|
| Language        | Rust, edition 2024                       | Toolchain pinned via `rust-toolchain.toml`        |
| Package shape   | Cargo virtual workspace | `src/keeper/` (core lib + feature-gated CLIs; exists), `src/keeper-uniffi/` (Kotlin/Swift FFI), `src/keeper-c/` (C ABI), `src/bindings/{android,apple}/` (planned) |
| Build           | Cargo, `--offline` always                | All crates vendored under `vendor/`               |
| Lint / format   | `clippy` (`-D warnings`), `rustfmt`      | Shipped with the toolchain, no network needed     |
| Cross-platform  | `rust-std` for every target, `cargo-ndk`, `cargo-dinghy` | Copied in ahead of time; see `docs/IMPLEMENTATION_PLAN.md` §6.4 |

## Runtime dependencies (library)

| Crate               | Purpose                                     | License        |
|---------------------|---------------------------------------------|----------------|
| `symphonia`         | Pure-Rust decoding (WAV, FLAC, MP3, AAC/M4A, Vorbis, ALAC) | MPL-2.0 |
| `rubato`            | High-quality sample-rate conversion          | MIT            |
| `realfft`/`rustfft` | FFTs for STFT and CQT                        | MIT/Apache-2.0 |
| `thiserror`         | Library error types                          | MIT/Apache-2.0 |
| `log`               | Logging facade (the lib never installs a logger) | MIT/Apache-2.0 |
| `serde` (optional)  | Serialising results, behind the `serde` feature | MIT/Apache-2.0 |

`ndarray` and `rayon` are deliberately **not** required up front. Start with
plain `Vec<f32>` plus a small row-major `Matrix` type, and add them only if
profiling shows the need. This keeps the library light for the host app.

## FFI crates

| Crate        | Used by         | Purpose                                                    | License |
|--------------|-----------------|------------------------------------------------------------|---------|
| `uniffi`     | `keeper-uniffi` | Generates Kotlin and Swift bindings from Rust annotations; pure Rust, including the `uniffi-bindgen` binary built from vendored sources | MPL-2.0 |
| `serde_json` | `keeper-c`      | JSON results and settings across the C ABI                 | MIT/Apache-2.0 |
| `cbindgen`   | `keeper-c` (tool) | Generates `keeper.h`; run as a vendored command-line tool, not a build script, and its output is committed | MPL-2.0 |

## Kotlin and Swift toolchains (bindings only)

| Platform | Tools | Runtime dependencies shipped to apps |
|----------|-------|--------------------------------------|
| Android  | JDK, Kotlin, Gradle + Android Gradle Plugin (local Maven mirror, `--offline`), Android SDK/NDK, emulator images | JNA (AAR, required by UniFFI's Kotlin code), kotlinx-coroutines |
| iOS / macOS | Xcode (Swift, `xcodebuild`, `lipo`), iOS simulator runtimes | None beyond the XCFramework |

JNA contains its own native library. It is a Kotlin-side dependency, so the
pure-Rust rule (which covers Rust crates) doesn't apply to it.

## CLI / tooling dependencies (feature-gated, never pulled in by library users)

| Crate         | Feature | Purpose                                 |
|---------------|---------|-----------------------------------------|
| `clap`        | `cli`   | Argument parsing for `keeper` and `keeper-eval` |
| `serde_json`  | `cli`   | JSON output                             |
| `plotters`    | `plots` | Debug plots (spectrogram, onset envelope, tempogram). Use `default-features = false` with `bitmap_backend` and `ab_glyph`: the default font stack links native libraries |
| `hound`       | dev     | Writing WAV fixtures in tests           |
| `proptest`    | dev     | Property-based tests                    |
| `criterion`   | dev     | Benchmarks                              |

## Ruled out

- **FFmpeg** (and any other C decoder): symphonia's formats are enough. For
  anything else, the host app decodes with the platform's own decoder and
  calls `analyze_samples`.
- **Machine-learning or inference crates** (`tract`, `ort`, `candle`, `burn`,
  …) and embedded model weights: Keeper is signal processing only.

## Air-gap rules

- Every dependency is vendored (`cargo vendor`) and resolved through
  `.cargo/config.toml` source replacement.
- No crate whose build script downloads anything (e.g. `ort`'s default
  download feature is forbidden).
- Datasets, reference papers and `cargo doc` output are copied in ahead of time;
  datasets live **outside** the repo (see `docs/IMPLEMENTATION_PLAN.md`).
