// SPDX-License-Identifier: GPL-3.0-or-later

//! Integration tests for the `keeper` stdin-to-JSON CLI binary.

use std::f64::consts::PI;
use std::io::Write;
use std::process::{Command, Stdio};

/// Encodes mono 16-bit PCM samples into a minimal RIFF/WAVE byte vector so CLI
/// tests do not depend on external audio fixtures.
fn encode_mono_wav(samples: &[f64], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let byte_rate = sample_rate * 2;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let clamped = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&clamped.to_le_bytes());
    }
    out
}

/// Synthesizes a 6-second 120 BPM A-minor signal (chord pad + kick pulse)
/// suitable for verifying both tempo and key fields in the CLI JSON output.
fn synth_am_120bpm_wav() -> Vec<u8> {
    let sr = 22_050_u32;
    let secs = 6.0_f64;
    let n = (secs * f64::from(sr)) as usize;
    let beat_period = 0.5; // 120 BPM
    let freqs = [110.0, 220.0, 261.63, 329.63, 440.0]; // A2, A3, C4, E4, A4
    let mut samples = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f64 / f64::from(sr);
        let chord: f64 = freqs
            .iter()
            .map(|&f| (2.0 * PI * f * t).sin())
            .sum::<f64>()
            * 0.10;
        let beat_phase = t % beat_period;
        let kick = if beat_phase < 0.08 {
            let env = (-beat_phase * 45.0).exp();
            0.45 * env * (2.0 * PI * 65.0 * beat_phase).sin()
        } else {
            0.0
        };
        samples.push(chord + kick);
    }
    encode_mono_wav(&samples, sr)
}

#[test]
fn analyzes_wav_from_stdin_and_prints_json() {
    let wav = synth_am_120bpm_wav();
    let mut child = Command::new(env!("CARGO_BIN_EXE_keeper"))
        .args(["--ext", "wav"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn keeper binary");

    child
        .stdin
        .take()
        .expect("open stdin")
        .write_all(&wav)
        .expect("write wav bytes");

    let output = child.wait_with_output().expect("wait for keeper");
    assert!(
        output.status.success(),
        "expected success, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    let trimmed = stdout.trim();
    assert!(trimmed.starts_with('{') && trimmed.ends_with('}'), "got: {trimmed}");
    assert!(trimmed.contains("\"bpm\":"), "missing bpm in {trimmed}");
    assert!(trimmed.contains("\"key\":\"Am\""), "expected Am key in {trimmed}");
    assert!(
        trimmed.contains("\"durationSecs\":6.00"),
        "expected 6.00s duration in {trimmed}"
    );
}

#[test]
fn rejects_empty_stdin_with_exit_code_1() {
    let output = Command::new(env!("CARGO_BIN_EXE_keeper"))
        .stdin(Stdio::null())
        .output()
        .expect("run keeper");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("empty"), "stderr: {stderr}");
}

#[test]
fn rejects_unknown_flag_with_exit_code_2() {
    let output = Command::new(env!("CARGO_BIN_EXE_keeper"))
        .arg("--bogus")
        .output()
        .expect("run keeper");
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn prints_help_with_exit_code_0() {
    let output = Command::new(env!("CARGO_BIN_EXE_keeper"))
        .arg("--help")
        .output()
        .expect("run keeper");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("--ext"), "stdout: {stdout}");
}
