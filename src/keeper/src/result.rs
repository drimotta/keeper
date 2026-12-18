//! Analysis results (docs/IMPLEMENTATION_PLAN.md §4.2).
//!
//! All types are `#[non_exhaustive]` so fields can be added as phases land
//! without breaking host apps.

use std::fmt;

/// Complete analysis of one track.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Analysis {
    /// Track duration in seconds, after decoding.
    pub duration: f64,
    /// Time-ordered, non-overlapping segments covering the whole track.
    /// Phase 1 always returns exactly one segment.
    pub segments: Vec<Segment>,
    /// Beat positions across the whole track.
    pub beats: Vec<Beat>,
}

/// A stretch of the track with one tempo and one key.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Segment {
    /// Start time in seconds.
    pub start: f64,
    /// End time in seconds.
    pub end: f64,
    /// Tempo within this segment.
    pub tempo: TempoEstimate,
    /// Key within this segment.
    pub key: KeyEstimate,
}

/// Tempo with confidence and the runner-up candidate.
///
/// Need: half/double-tempo ambiguity is intrinsic, so the host app should be
/// able to show or pick the alternative.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TempoEstimate {
    /// Beats per minute.
    pub bpm: f64,
    /// Confidence in `[0, 1]`.
    pub confidence: f32,
    /// Runner-up tempo and its confidence, if any.
    pub alternative: Option<(f64, f32)>,
}

/// Key estimate with confidence and the runner-up candidate.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct KeyEstimate {
    /// Tonic pitch class.
    pub tonic: PitchClass,
    /// Major or minor (phase 3 adds other scales).
    pub mode: Mode,
    /// Confidence in `[0, 1]`.
    pub confidence: f32,
    /// Runner-up key and its confidence, if any.
    pub alternative: Option<(PitchClass, Mode, f32)>,
}

/// A beat instant.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Beat {
    /// Time in seconds.
    pub time: f64,
    /// Onset strength at the beat, normalised to `[0, 1]`.
    pub strength: f32,
    /// 1-based position within the bar once downbeats are tracked
    /// (phase 2), otherwise `None`.
    pub position: Option<u8>,
}

/// The twelve pitch classes of 12-tone equal temperament, starting at C.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PitchClass {
    /// C
    C,
    /// C♯ / D♭
    CSharp,
    /// D
    D,
    /// D♯ / E♭
    DSharp,
    /// E
    E,
    /// F
    F,
    /// F♯ / G♭
    FSharp,
    /// G
    G,
    /// G♯ / A♭
    GSharp,
    /// A
    A,
    /// A♯ / B♭
    ASharp,
    /// B
    B,
}

/// Key mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Mode {
    /// Major mode.
    Major,
    /// Minor mode.
    Minor,
}

impl fmt::Display for TempoEstimate {
    /// Formats as `"128.0 BPM"`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.1} BPM", self.bpm)
    }
}

impl fmt::Display for KeyEstimate {
    /// Formats as `"F# minor"`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.tonic, self.mode)
    }
}

impl fmt::Display for PitchClass {
    /// Sharp spelling throughout, until the host app states an enharmonic
    /// preference (open question in docs/IMPLEMENTATION_PLAN.md §13).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::C => "C",
            Self::CSharp => "C#",
            Self::D => "D",
            Self::DSharp => "D#",
            Self::E => "E",
            Self::F => "F",
            Self::FSharp => "F#",
            Self::G => "G",
            Self::GSharp => "G#",
            Self::A => "A",
            Self::ASharp => "A#",
            Self::B => "B",
        };
        f.write_str(name)
    }
}

impl fmt::Display for Mode {
    /// Lower-case mode name: `"major"` or `"minor"`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Major => "major",
            Self::Minor => "minor",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitch_classes_use_sharp_spelling() {
        let names: Vec<String> = [
            PitchClass::C,
            PitchClass::CSharp,
            PitchClass::D,
            PitchClass::DSharp,
            PitchClass::E,
            PitchClass::F,
            PitchClass::FSharp,
            PitchClass::G,
            PitchClass::GSharp,
            PitchClass::A,
            PitchClass::ASharp,
            PitchClass::B,
        ]
        .iter()
        .map(ToString::to_string)
        .collect();

        assert_eq!(
            names,
            [
                "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"
            ]
        );
    }

    #[test]
    fn keys_read_as_tonic_and_mode() {
        let key = KeyEstimate {
            tonic: PitchClass::FSharp,
            mode: Mode::Minor,
            confidence: 0.9,
            alternative: None,
        };
        assert_eq!(key.to_string(), "F# minor");
        assert_eq!(Mode::Major.to_string(), "major");
    }

    #[test]
    fn tempos_read_with_one_decimal() {
        let tempo = TempoEstimate {
            bpm: 127.96,
            confidence: 0.8,
            alternative: None,
        };
        assert_eq!(tempo.to_string(), "128.0 BPM");
    }
}
