# Keeper — Tech stack

Keeper is a Rust library (with a test CLI) that analyses audio files offline
and reports tempo (BPM, beat positions) and key/scale. It must build and run
in an **air-gapped** environment.

## Language and toolchain

| Item            | Choice                                   | Notes                                             |
|-----------------|------------------------------------------|---------------------------------------------------|
| Language        | Rust, edition 2024                       | Toolchain pinned via `rust-toolchain.toml`        |
| Package shape   | One package: library + feature-gated bins | `src/lib.rs`, `src/bin/keeper.rs`, `src/bin/keeper-eval.rs` |
| Build           | Cargo, `--offline` always                | All crates vendored under `vendor/`               |
| Lint / format   | `clippy` (`-D warnings`), `rustfmt`      | Shipped with the toolchain, no network needed     |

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

## CLI / tooling dependencies (feature-gated, never pulled in by library users)

| Crate         | Feature | Purpose                                 |
|---------------|---------|-----------------------------------------|
| `clap`        | `cli`   | Argument parsing for `keeper` and `keeper-eval` |
| `serde_json`  | `cli`   | JSON output                             |
| `plotters`    | `plots` | Debug plots (spectrogram, onset envelope, tempogram) |
| `hound`       | dev     | Writing WAV fixtures in tests           |
| `proptest`    | dev     | Property-based tests                    |
| `criterion`   | dev     | Benchmarks                              |

## Optional / later phases

| Crate                 | Feature  | Purpose                                                    |
|-----------------------|----------|------------------------------------------------------------|
| `ffmpeg-next` (static)| `ffmpeg` | Formats symphonia lacks (Opus, WMA, etc.). C dependency, opt-in |

Keeper is **signal processing only**: no machine-learning or inference
crates (`tract`, `ort`, `candle`, `burn`, …) and no embedded model weights.

## Air-gap rules

- Every dependency is vendored (`cargo vendor`) and resolved through
  `.cargo/config.toml` source replacement.
- No crate whose build script downloads anything (e.g. `ort`'s default
  download feature is forbidden).
- Datasets, reference papers and `cargo doc` output are copied in ahead of time;
  datasets live **outside** the repo (see `docs/IMPLEMENTATION_PLAN.md`).
