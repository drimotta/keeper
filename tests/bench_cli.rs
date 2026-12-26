// SPDX-License-Identifier: GPL-3.0-or-later

//! End-to-end CLI smoke test for `keeper-bench`.

use std::f64::consts::PI;
use std::fs;
use std::process::Command;

fn write_temp_wav(path: &std::path::Path) {
    let sr = 22_050_u32;
    let len = sr as usize * 6; // 6 seconds
    let mut pcm = Vec::with_capacity(len);
    for i in 0..len {
        let t = i as f64 / f64::from(sr);
        // Simple A minor chord + 120 BPM pulse
        let pulse = if (i % (sr as usize / 2)) < 400 {
            0.5 * (2.0 * PI * 120.0 * t).sin()
        } else {
            0.0
        };
        let chord = 0.25 * (2.0 * PI * 110.0 * t).sin()
            + 0.2 * (2.0 * PI * 261.63 * t).sin()
            + 0.2 * (2.0 * PI * 329.63 * t).sin();
        let s = ((pulse + chord).clamp(-1.0, 1.0) * 32767.0) as i16;
        pcm.push(s);
    }

    let data_bytes = (pcm.len() * 2) as u32;
    let mut wav = Vec::with_capacity((44 + data_bytes) as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&sr.to_le_bytes());
    wav.extend_from_slice(&(sr * 2).to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for s in pcm {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    fs::write(path, wav).unwrap();
}

#[test]
fn bench_cli_prints_anonymized_diagnostics_for_single_file() {
    let tmp = std::env::temp_dir().join("keeper_bench_smoke_test.wav");
    write_temp_wav(&tmp);

    let output = Command::new(env!("CARGO_BIN_EXE_keeper-bench"))
        .args(["--file", tmp.to_str().unwrap(), "--anonymize"])
        .output()
        .unwrap();

    let _ = fs::remove_file(&tmp);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("[track_01]"), "expected anonymized label, got:\n{stdout}");
    assert!(!stdout.contains("keeper_bench_smoke_test"), "filename should be redacted");
    assert!(stdout.contains("top5_bpm:"));
    assert!(stdout.contains("top5_key:"));
    assert!(stdout.contains("full_hpcp:"));
    assert!(stdout.contains("bass_hpcp:"));
}
