// SPDX-License-Identifier: GPL-3.0-or-later

//! Deterministic analytical major and minor tonal templates.
//!
//! Rather than corpus-trained statistical weights, these 12-bin profiles encode
//! music-theory scale hierarchy and acoustic triad stability (tonic, 3rd, 5th,
//! subdominant, diatonic neighbors). The minor template weights the natural
//! minor `b7` (scale degree 10) strongly alongside the harmonic minor leading
//! tone (scale degree 11), which is essential for rock and metal riffs rooted
//! in Aeolian/Phrygian rather than Baroque common-practice harmony.

use crate::key::Mode;

/// Major tonal profile relative to tonic = index 0 (`C major`: C, D, E, F, G, A, B).
pub const MAJOR_TEMPLATE: [f64; 12] = [
    5.0, // 0: Tonic (I)
    1.0, // 1: b2 (non-diatonic)
    3.2, // 2: Major 2nd (ii)
    1.0, // 3: b3 (non-diatonic)
    4.3, // 4: Major 3rd (III)
    3.8, // 5: Perfect 4th (IV)
    1.0, // 6: Tritone (non-diatonic)
    4.6, // 7: Perfect 5th (V)
    1.0, // 8: b6 (non-diatonic)
    3.4, // 9: Major 6th (vi)
    1.2, // 10: b7 (mixolydian/rock borrowing)
    3.6, // 11: Major 7th (vii°)
];

/// Mixolydian major profile (`1, 2, 3, 4, 5, 6, b7`), common in classic rock
/// (`I – bVII – IV` progressions such as Led Zeppelin and AC/DC).
pub const MIXOLYDIAN_MAJOR_TEMPLATE: [f64; 12] = [
    5.0, // 0: Tonic (I)
    1.0, // 1: b2
    3.2, // 2: Major 2nd
    1.0, // 3: b3
    4.3, // 4: Major 3rd
    3.8, // 5: Perfect 4th (IV)
    1.0, // 6: Tritone
    4.6, // 7: Perfect 5th (V)
    1.0, // 8: b6
    3.3, // 9: Major 6th
    3.7, // 10: Minor 7th (bVII)
    1.8, // 11: Major 7th
];

/// Minor tonal profile relative to tonic = index 0 (`C minor`: C, D, Eb, F, G, Ab, Bb/B).
pub const MINOR_TEMPLATE: [f64; 12] = [
    5.0, // 0: Tonic (i)
    1.4, // 1: b2 (Phrygian color common in metal)
    3.2, // 2: Major 2nd (ii°)
    4.4, // 3: Minor 3rd (III)
    1.0, // 4: Major 3rd (non-diatonic)
    3.8, // 5: Perfect 4th (iv)
    1.2, // 6: b5 (tritone passing tone in metal/blues)
    4.6, // 7: Perfect 5th (v/V)
    3.5, // 8: Minor 6th (VI)
    1.0, // 9: Major 6th (non-diatonic)
    3.6, // 10: Minor 7th (VII — Aeolian, dominant in metal/rock)
    2.6, // 11: Leading tone (harmonic minor V7)
];

/// Phrygian minor profile (`1, b2, b3, 4, 5, b6, b7`), pervasive in modern and
/// thrash metal. Without this template, `X Phrygian` shares all 7 scale tones
/// with `(X - 7) minor` and is routinely misclassified a fifth below.
pub const PHRYGIAN_MINOR_TEMPLATE: [f64; 12] = [
    5.0, // 0: Tonic (i)
    3.7, // 1: Minor 2nd (bII — signature Phrygian tension)
    1.4, // 2: Major 2nd
    4.2, // 3: Minor 3rd (III)
    1.0, // 4: Major 3rd
    3.8, // 5: Perfect 4th (iv)
    1.2, // 6: b5
    4.6, // 7: Perfect 5th (v)
    3.5, // 8: Minor 6th (bVI)
    1.0, // 9: Major 6th
    3.5, // 10: Minor 7th (bVII)
    1.6, // 11: Leading tone
];

/// Rotates an arbitrary 12-bin template so that `tonic_idx` (`0..12`) aligns
/// with index 0 of `base`.
pub fn rotate_profile(base: &[f64; 12], tonic_idx: usize) -> [f64; 12] {
    let mut out = [0.0_f64; 12];
    for (i, slot) in out.iter_mut().enumerate() {
        let rel = (i + 12 - (tonic_idx % 12)) % 12;
        *slot = base[rel];
    }
    out
}

/// Rotates the primary major or minor template so that `tonic_idx` (`0..12`)
/// aligns with the template's tonic slot.
pub fn rotated_template(tonic_idx: usize, mode: Mode) -> [f64; 12] {
    let base = match mode {
        Mode::Major => &MAJOR_TEMPLATE,
        Mode::Minor => &MINOR_TEMPLATE,
    };
    rotate_profile(base, tonic_idx)
}

/// Computes the best analytical template correlation for `(tonic_idx, mode)`,
/// checking both the primary scale (Ionian / Aeolian-harmonic) and its rock/metal
/// modal counterpart (Mixolydian / Phrygian) with a slight tie-break preference
/// (`0.97`) for the primary scale.
pub fn best_mode_correlation(chroma: &[f64; 12], tonic_idx: usize, mode: Mode) -> f64 {
    let (primary, modal) = match mode {
        Mode::Major => (&MAJOR_TEMPLATE, &MIXOLYDIAN_MAJOR_TEMPLATE),
        Mode::Minor => (&MINOR_TEMPLATE, &PHRYGIAN_MINOR_TEMPLATE),
    };
    let r_primary = pearson_correlation(chroma, &rotate_profile(primary, tonic_idx));
    let r_modal = pearson_correlation(chroma, &rotate_profile(modal, tonic_idx)) * 0.97;
    r_primary.max(r_modal)
}

/// Computes the Pearson correlation coefficient (`[-1.0, 1.0]`) between two
/// 12-dimensional pitch-class vectors.
pub fn pearson_correlation(a: &[f64; 12], b: &[f64; 12]) -> f64 {
    let mean_a = a.iter().sum::<f64>() / 12.0;
    let mean_b = b.iter().sum::<f64>() / 12.0;

    let mut num = 0.0_f64;
    let mut den_a = 0.0_f64;
    let mut den_b = 0.0_f64;

    for i in 0..12 {
        let da = a[i] - mean_a;
        let db = b[i] - mean_b;
        num += da * db;
        den_a += da * da;
        den_b += db * db;
    }

    let denom = (den_a * den_b).sqrt();
    if denom <= 1e-12 {
        0.0
    } else {
        (num / denom).clamp(-1.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_self_correlation_is_one_and_beats_all_other_keys() {
        for tonic in 0..12 {
            for mode in [Mode::Major, Mode::Minor] {
                let target = rotated_template(tonic, mode);
                let self_r = pearson_correlation(&target, &target);
                assert!((self_r - 1.0).abs() < 1e-12);

                for other_t in 0..12 {
                    for other_m in [Mode::Major, Mode::Minor] {
                        if other_t == tonic && other_m == mode {
                            continue;
                        }
                        let r = pearson_correlation(&target, &rotated_template(other_t, other_m));
                        assert!(
                            r < self_r - 0.1,
                            "expected distinct separation for ({tonic},{mode:?}) vs ({other_t},{other_m:?}): r={r}"
                        );
                    }
                }
            }
        }
    }
}
