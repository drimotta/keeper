# Keeper

Keeper finds the **tempo** and **key** of a song. Give it an audio file, and
it reports the BPM, beat positions and key, computed entirely offline from
the waveform. No network, no cloud model.

It is a Rust **library** meant to be embedded in a host application, plus a
**CLI** for testing and evaluation. Kotlin (Android) and Swift (iOS, macOS)
apps use it through a separate FFI layer.

> **Status: scaffold.** The workspace, the library's entry points and the
> `keeper` CLI exist, but no analysis yet: `keeper analyze` reports that
> audio decoding is not implemented. Everything else below is the target
> described in [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md).
>
> ```bash
> cargo test
> cargo run -p keeper -- --help
> ```

## Scope

| Phase | What Keeper handles |
|-------|---------------------|
| 1 | Songs with constant tempo and a single key |
| 2 | Tempo and key changes in discrete steps (segments) |
| 3 | Free timing without a metronome, and microtonal scales (research) |

See [docs/ROADMAP.md](docs/ROADMAP.md) for the exit criteria of each phase.

## Repository layout

```
src/keeper/          core library + test CLIs (keeper, keeper-eval)
src/keeper-uniffi/   UniFFI layer exposing the core to Kotlin and Swift
src/keeper-c/        stable C ABI (keeper.h) for desktop hosts in any language
src/bindings/        Android library (AAR) and Swift package built on keeper-uniffi
docs/              roadmap and implementation plan
```

## Using the library from Rust (planned API)

```toml
# Cargo.toml of the host application. Disabling default features leaves the
# CLI dependencies out of the host build.
[dependencies]
keeper = { path = "../keeper/src/keeper", default-features = false }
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
cancellation hooks for UIs. `session` accepts PCM pushed in chunks.

## Using it from Kotlin and Swift (planned API)

```kotlin
// Runs on Dispatchers.Default; cancelling the coroutine cancels the analysis.
val analyzer = KeeperAnalyzer(settings = null)
val result = analyzer.analyze(File(context.cacheDir, "song.mp3"))
val first = result.segments.first()
println("${first.tempo.bpm} BPM, ${first.key}")
```

```swift
// Runs in a detached task; cancelling the Task cancels the analysis.
let analyzer = try KeeperAnalyzer(settings: nil)
let result = try await analyzer.analyze(fileURL)
if let first = result.segments.first {
    print("\(first.tempo.bpm) BPM, \(first.key)")
}
```

For formats Keeper can't decode, decode with `MediaCodec` or `AVFoundation`
and push the samples through a `PcmSession`. The integration guide will be
`docs/FFI.md`.

Packages: Kotlin `dev.drimotta.software.keeper` (Maven
`dev.drimotta.software:keeper`), Swift package and module `Keeper`.

## Using it from any language on the desktop (planned C ABI)

```c
/* Analyses one file and prints the JSON result (schema: docs/OUTPUT_SCHEMA.md). */
#include <stdio.h>
#include "keeper.h"

int main(void) {
    KeeperAnalyzer *analyzer = NULL;
    char *json = NULL, *error = NULL;

    if (keeper_analyzer_new(NULL, &analyzer, &error) != KEEPER_OK) {
        fprintf(stderr, "%s\n", error);
        keeper_string_free(error);
        return 1;
    }
    if (keeper_analyze_file(analyzer, "song.flac", NULL, &json, &error) == KEEPER_OK) {
        puts(json);
    } else {
        fprintf(stderr, "%s\n", error);
    }
    keeper_string_free(json);
    keeper_string_free(error);
    keeper_analyzer_free(analyzer);
    return 0;
}
```

C#, Go, Python, Java and others call the same functions through their own
FFI. The integration guide will be `docs/C_API.md`.

## Using the CLI (planned)

```bash
cargo run --release -p keeper -- analyze song.mp3
```

```bash
cargo run --release -p keeper -- analyze songs/*.flac --format json --beats
```

```bash
cargo run --release -p keeper -- analyze song.wav --sonify clicks.wav
```

`--sonify` writes the song with a click on every detected beat, so you can
check the beats by ear.

Evaluation against synthetic songs and local datasets:

```bash
cargo run --release -p keeper --features eval,testkit --bin keeper-eval -- synthetic --suite phase1
```

## Supported formats

Through [symphonia](https://github.com/pdeljanov/Symphonia): WAV, FLAC,
MP3, AAC/M4A, Ogg Vorbis, ALAC. For anything else, decode it in the host
app and pass the samples to `analyze_samples`.

## Platforms

| Platform | Minimum | Use it through |
|----------|---------|----------------|
| Android | Android 10 | Kotlin AAR |
| iOS | iOS 16 | Swift package |
| macOS | macOS 12 | C ABI, Swift package or Rust |
| Windows | Windows 10 | C ABI or Rust |
| Linux | glibc 2.31 | C ABI or Rust |

All dependencies are pure Rust, so building for a platform only needs its
Rust target installed (plus the platform linker to produce binaries).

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
