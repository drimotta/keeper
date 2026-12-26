// SPDX-License-Identifier: GPL-3.0-or-later

//! Pure signal-processing musical key detection.
//!
//! Extracts A4 tuning offset, applies CQT-domain HPSS to strip percussive
//! bleed, builds tuned full-band and bass-band HPCP chromagrams, and matches
//! them against analytical major/minor tonal templates with bass-root anchoring.

pub mod chroma;
pub mod estimator;
pub mod templates;
pub mod tuning;

use std::fmt;

/// The twelve pitch classes of 12-tone equal temperament, starting at C (`0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PitchClass {
    /// C (0)
    C = 0,
    /// C♯ / D♭ (1)
    CSharp = 1,
    /// D (2)
    D = 2,
    /// D♯ / E♭ (3)
    DSharp = 3,
    /// E (4)
    E = 4,
    /// F (5)
    F = 5,
    /// F♯ / G♭ (6)
    FSharp = 6,
    /// G (7)
    G = 7,
    /// G♯ / A♭ (8)
    GSharp = 8,
    /// A (9)
    A = 9,
    /// A♯ / B♭ (10)
    ASharp = 10,
    /// B (11)
    B = 11,
}

impl PitchClass {
    /// All twelve pitch classes in chromatic order from C to B.
    pub const ALL: [Self; 12] = [
        Self::C,
        Self::CSharp,
        Self::D,
        Self::DSharp,
        Self::E,
        Self::F,
        Self::FSharp,
        Self::G,
        Self::GSharp,
        Self::A,
        Self::ASharp,
        Self::B,
    ];

    /// Converts an index (modulo 12) into a [`PitchClass`].
    pub fn from_index(idx: usize) -> Self {
        Self::ALL[idx % 12]
    }

    /// Returns the chromatic index in `0..12` (`C = 0`).
    pub fn index(self) -> usize {
        self as usize
    }

    /// Parses a pitch-class name supporting both sharp and flat spellings
    /// (e.g. `"C"`, `"C#"`, `"Db"`, `"F#"`, `"Bb"`).
    pub fn parse_name(s: &str) -> Option<Self> {
        match s.trim() {
            "C" | "B#" => Some(Self::C),
            "C#" | "Db" | "C♯" | "D♭" => Some(Self::CSharp),
            "D" => Some(Self::D),
            "D#" | "Eb" | "D♯" | "E♭" => Some(Self::DSharp),
            "E" | "Fb" => Some(Self::E),
            "F" | "E#" => Some(Self::F),
            "F#" | "Gb" | "F♯" | "G♭" => Some(Self::FSharp),
            "G" => Some(Self::G),
            "G#" | "Ab" | "G♯" | "A♭" => Some(Self::GSharp),
            "A" => Some(Self::A),
            "A#" | "Bb" | "A♯" | "B♭" => Some(Self::ASharp),
            "B" | "Cb" => Some(Self::B),
            _ => None,
        }
    }
}

impl fmt::Display for PitchClass {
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

/// Musical key mode (major or minor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Major mode (Ionian).
    Major,
    /// Minor mode (Aeolian / harmonic minor).
    Minor,
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Major => "major",
            Self::Minor => "minor",
        })
    }
}

/// Parses a human-readable key string such as `"Em"`, `"E minor"`, `"F#m"`,
/// `"Bb"`, or `"C# major"` into `(PitchClass, Mode)`.
pub fn parse_key_label(input: &str) -> Option<(PitchClass, Mode)> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Handle space-separated form like "E minor", "F# major", "Bb min".
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.len() == 2 {
        let tonic = PitchClass::parse_name(parts[0])?;
        let mode = match parts[1].to_ascii_lowercase().as_str() {
            "maj" | "major" => Mode::Major,
            "min" | "minor" | "m" => Mode::Minor,
            _ => return None,
        };
        return Some((tonic, mode));
    }

    // Handle compact form like "Em", "F#m", "Bbm", "C", "Eb".
    if let Some(prefix) = trimmed.strip_suffix('m')
        && !prefix.is_empty()
    {
        return Some((PitchClass::parse_name(prefix)?, Mode::Minor));
    }
    Some((PitchClass::parse_name(trimmed)?, Mode::Major))
}

/// Formats `(PitchClass, Mode)` in compact notation (e.g. `"Em"`, `"F#m"`, `"A"`).
pub fn format_key_compact(tonic: PitchClass, mode: Mode) -> String {
    match mode {
        Mode::Major => format!("{tonic}"),
        Mode::Minor => format!("{tonic}m"),
    }
}

/// A single scored key candidate.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyCandidate {
    /// Candidate tonic pitch class.
    pub tonic: PitchClass,
    /// Candidate mode.
    pub mode: Mode,
    /// Combined final score (full-band correlation + bass-root alignment).
    pub score: f64,
    /// Full-band HPCP Pearson correlation (`[-1, 1]`).
    pub full_score: f64,
    /// Bass-band (`32–200 Hz`) root/fifth alignment score (`[0, 1]`).
    pub bass_score: f64,
}

/// A contiguous time segment with a detected musical key.
///
/// Tracks mid-song modulations (e.g. verse-to-chorus key changes in samba or
/// whole-step modulations in progressive metal epics).
#[derive(Debug, Clone, PartialEq)]
pub struct KeySegment {
    /// Segment start time in seconds.
    pub start_secs: f64,
    /// Segment end time in seconds.
    pub end_secs: f64,
    /// Detected tonic pitch class in this segment.
    pub tonic: PitchClass,
    /// Detected mode in this segment.
    pub mode: Mode,
    /// Segment confidence in `[0, 1]`.
    pub confidence: f64,
}

/// Final musical key estimation result and diagnostic pitch profiles.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyEstimate {
    /// Primary detected tonic pitch class.
    pub tonic: PitchClass,
    /// Primary detected mode.
    pub mode: Mode,
    /// Relative major/minor counterpart of the primary key.
    pub relative_tonic: PitchClass,
    /// Mode of the relative counterpart.
    pub relative_mode: Mode,
    /// Detected reference tuning deviation from A4 = 440 Hz, in cents (`[-50, 50]`).
    pub tuning_offset_cents: f64,
    /// Confidence in `[0, 1]` derived from margin over the runner-up candidate.
    pub confidence: f64,
    /// Fraction of CQT energy classified as harmonic by HPSS (`[0, 1]`).
    pub harmonic_energy_ratio: f64,
    /// L2-normalized 12-bin full-band HPCP (`C` through `B`).
    pub full_chroma: [f64; 12],
    /// L2-normalized 12-bin bass-band HPCP (`32–200 Hz`, `C` through `B`).
    pub bass_chroma: [f64; 12],
    /// Top ranked key candidates (up to 5) for diagnostics and disambiguation.
    pub candidates: Vec<KeyCandidate>,
    /// Contiguous key segments across the track (reveals mid-song modulations).
    pub segments: Vec<KeySegment>,
}

impl fmt::Display for KeyEstimate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.tonic, self.mode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_compact_and_verbose_key_labels() {
        assert_eq!(parse_key_label("Em"), Some((PitchClass::E, Mode::Minor)));
        assert_eq!(parse_key_label("F#m"), Some((PitchClass::FSharp, Mode::Minor)));
        assert_eq!(parse_key_label("Bb"), Some((PitchClass::ASharp, Mode::Major)));
        assert_eq!(parse_key_label("Db minor"), Some((PitchClass::CSharp, Mode::Minor)));
        assert_eq!(parse_key_label("A major"), Some((PitchClass::A, Mode::Major)));
        assert_eq!(parse_key_label("invalid"), None);
    }
}
