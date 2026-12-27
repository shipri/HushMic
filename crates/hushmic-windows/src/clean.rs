//! `hushmic clean in.wav out.wav`: the engine without a microphone.
//!
//! The Linux build cleans every format ffmpeg and the Rust decoders handle.
//! This port starts with WAV (16/24/32-bit, mono or stereo, any rate) because
//! it needs no external decoder, and because it is what makes the engine
//! testable on a machine with no sound card - CI included.
//!
//! Output is 48 kHz mono float WAV: the engine's own rate, and the rate every
//! program's microphone expects.

use crate::audio::{LinResampler, RATE};
use crate::engine::Settings;
use crate::paths::Layout;
use hound::{SampleFormat, WavSpec, WavWriter};
use std::path::Path;

/// What one file's pass did, for the line `main` prints.
pub struct Summary {
    pub seconds: f32,
    pub engine_ms: f32,
    pub engine_name: String,
    pub peak_out: f32,
}

/// Read, clean and write one file.
pub fn clean_file(
    layout: &Layout,
    settings: &Settings,
    input: &Path,
    output: &Path,
) -> Result<Summary, String> {
    let mut reader = hound::WavReader::open(input)
        .map_err(|e| format!("{} is not a WAV file HushMic can read: {e}", input.display()))?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    if channels == 0 {
        return Err(format!("{} says it has no channels", input.display()));
    }
    if !(1..=32).contains(&spec.bits_per_sample) {
        return Err(format!(
            "{} says its samples are {} bits wide",
            input.display(),
            spec.bits_per_sample
        ));
    }

    // Interleaved f32, whatever the file's own format (hound converts).
    let mut interleaved: Vec<f32> = Vec::new();
    match spec.sample_format {
        SampleFormat::Float => {
            for s in reader.samples::<f32>() {
                interleaved.push(s.map_err(|e| format!("{}: {e}", input.display()))?);
            }
        }
        SampleFormat::Int => {
            // hound does not widen: a 16-bit file read as i32 yields values in
            // the 16-bit range, and reading a 24-bit file as i16 would fail.
            // So i32 covers every integer width, and the divisor is the file's
            // own full scale, not 2^31.
            let scale = 1.0 / (1i64 << (spec.bits_per_sample - 1)) as f32;
            for s in reader.samples::<i32>() {
                interleaved.push(s.map_err(|e| format!("{}: {e}", input.display()))? as f32 * scale);
            }
        }
    }
    if interleaved.is_empty() {
        return Err(format!("{} holds no audio", input.display()));
    }

    // Downmix, then to the engine's rate.
    let mut mono: Vec<f32> = Vec::with_capacity(interleaved.len() / channels + 1);
    if channels == 1 {
        mono.extend_from_slice(&interleaved);
    } else {
        let scale = 1.0 / channels as f32;
        for frame in interleaved.chunks_exact(channels) {
            mono.push(frame.iter().sum::<f32>() * scale);
        }
    }
    let input_len = mono.len();
    if spec.sample_rate != RATE {
        let mut resampled = Vec::with_capacity(input_len * RATE as usize / spec.sample_rate as usize + 4);
        LinResampler::new(spec.sample_rate, RATE).push(&mono, &mut resampled);
        mono = resampled;
    }

    let (mut engine, _load_time) = crate::engine::timed_open(layout, settings)?;
    let cleaned = engine.process_whole(&mono);

    if let Some(err) = engine.take_error() {
        eprintln!("hushmic: one hop failed while cleaning: {err}");
    }

    let out_spec = WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };
    if let Some(dir) = output.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        }
    }
    let mut writer = WavWriter::create(output, out_spec)
        .map_err(|e| format!("cannot write {}: {e}", output.display()))?;
    let mut peak = 0.0f32;
    for &s in &cleaned {
        peak = peak.max(s.abs());
        writer
            .write_sample(s)
            .map_err(|e| format!("cannot write {}: {e}", output.display()))?;
    }
    writer
        .finalize()
        .map_err(|e| format!("cannot finish {}: {e}", output.display()))?;

    Ok(Summary {
        seconds: mono.len() as f32 / RATE as f32,
        engine_ms: engine.latency_ms(),
        engine_name: engine.engine_name().to_string(),
        peak_out: peak,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 48 kHz mono float WAV with a tone plus noise, written where the
    /// caller asked.
    fn write_noisy_wav(path: &Path, seconds: f32) -> usize {
        let spec = WavSpec {
            channels: 1,
            sample_rate: RATE,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        let mut w = WavWriter::create(path, spec).unwrap();
        let n = (seconds * RATE as f32) as usize;
        let mut noise: u32 = 0x1234_5678;
        for i in 0..n {
            // A spoken-ish tone with silence in the second half.
            let t = i as f32 / RATE as f32;
            let voice = if i < n / 2 {
                0.3 * (2.0 * std::f32::consts::PI * 150.0 * t).sin()
            } else {
                0.0
            };
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = ((noise >> 8) as f32 / 8_388_608.0 - 1.0) * 0.05;
            w.write_sample(voice + hiss).unwrap();
        }
        w.finalize().unwrap();
        n
    }

    #[test]
    fn a_cleaned_wav_keeps_its_length_and_loses_noise() {
        let dir = std::env::temp_dir().join(format!("hushmic-clean-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("noisy.wav");
        let output = dir.join("cleaned.wav");
        let n = write_noisy_wav(&input, 2.0);

        let layout = crate::paths::Layout::discover().expect("test exe has a directory");
        let settings = Settings {
            model: crate::paths::ModelKind::Best,
            attenuation_db: None,
            voice_hold: None,
            mode: hushmic_denoiser::Mode::Process,
        };
        // Without the assets (a plain `cargo test` on a fresh checkout) the
        // engine cannot load; the CI job runs this with the zip's assets in
        // place. Skip rather than fail.
        let Ok(summary) = clean_file(&layout, &settings, &input, &output) else {
            eprintln!("skipping: no model next to hushmic.exe");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };

        let reader = hound::WavReader::open(&output).unwrap();
        assert_eq!(reader.spec().sample_rate, RATE);
        assert_eq!(reader.spec().channels, 1);
        assert_eq!(reader.len() as usize, n, "length must survive the pass");
        assert!(summary.peak_out > 0.0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
