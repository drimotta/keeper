# Keeper

Keeper finds the **tempo** and **key** of a song. Give it an audio file, and
it reports the BPM, beat positions and key, computed entirely offline from
the waveform. No network, no cloud model.

It is a Rust **library** meant to be embedded in a host application, plus a
**CLI** for testing and evaluation.

> **Status: planning.** Nothing below is implemented yet. The API and CLI
> shown here are the targets described in
> [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md).

## Scope

| Phase | What Keeper handles |
|-------|---------------------|
| 1 | Songs with constant tempo and a single key |
| 2 | Tempo and key changes in discrete steps (segments) |
| 3 | Free timing without a metronome, and microtonal scales (research) |

See [docs/ROADMAP.md](docs/ROADMAP.md) for the exit criteria of each phase.

## Using the library (planned API)

```toml
# Cargo.toml of the host application. Disabling default features leaves the
# CLI dependencies out of the host build.
[dependencies]
keeper = { path = "../keeper", default-features = false }
```

```rust
use keeper::{Analyzer, AnalyzerConfig};

/// Prints the tempo and key of one file.
fn main() -> Result<(), keeper::KeeperError> {
    // Build once and reuse: FFT plans and filterbanks are cached inside.
    let analyzer = Analyzer::new(AnalyzerConfig::default())?;
    let analysis = analyzer.analyze_path("song.flac")?;

    // Phase 1 always yields exactly one segment covering the whole track.
    for segment in &analysis.segments {
        println!(
            "{:>7.2}s–{:>7.2}s  {}  {}",
            segment.start, segment.end, segment.tempo.bpm, segment.key
        );
    }
    Ok(())
}
```

Other entry points accept a `Read + Seek` source (`analyze_reader`) or
decoded PCM (`analyze_samples`). `analyze_with` adds progress and
cancellation hooks for UIs.

## Using the CLI (planned)

```bash
cargo run --release -- analyze song.mp3
```

```bash
cargo run --release -- analyze songs/*.flac --format json --beats
```

```bash
cargo run --release -- analyze song.wav --sonify clicks.wav
```

`--sonify` writes the song with a click on every detected beat, so you can
check the beats by ear.

Evaluation against synthetic songs and local datasets:

```bash
cargo run --release --features eval,testkit --bin keeper-eval -- synthetic --suite phase1
```

## Supported formats

Through [symphonia](https://github.com/pdeljanov/Symphonia): WAV, FLAC,
MP3, AAC/M4A, Ogg Vorbis, ALAC. For anything else, decode it in the host
app and pass the samples to `analyze_samples`.

## Platforms

Linux, macOS, Windows, Android and iOS. All dependencies are pure Rust, so
building for a platform only needs its Rust target installed (plus the
platform linker to produce binaries).

Keeper uses signal processing only: there are no trained models inside.

## Building offline

All dependencies are vendored, and `.cargo/config.toml` forces offline
builds. See [docs/IMPLEMENTATION_PLAN.md §6](docs/IMPLEMENTATION_PLAN.md#6-dependencies-and-air-gap-procedure).

```bash
scripts/ci.sh
```

## Documentation

- [STACK.md](STACK.md): toolchain and dependencies
- [docs/ROADMAP.md](docs/ROADMAP.md): phases, goals and exit criteria
- [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md): architecture,
  API, test-first milestones, open questions

## License

BSD; see [LICENSE](LICENSE). This repository is private and not published.
