//! `hushmic selftest`: proves the engine works without a microphone, a cable
//! or a sound card.
//!
//! This is what the Windows CI job runs, and what a user can run when `run`
//! says something is wrong. A synthetic signal - a voice-ish tone over hiss,
//! with a gap where only the hiss is left - goes through the same engine,
//! model and ONNX Runtime the live path uses, and the gap measures how much
//! the noise actually dropped.

use crate::audio::RATE;
use crate::engine::{Engine, Settings};
use crate::paths::Layout;

/// What the test found, in dBFS.
pub struct Report {
    pub noise_in_db: f32,
    pub noise_out_db: f32,
    pub voice_in_db: f32,
    pub voice_out_db: f32,
    pub engine_name: String,
}

impl Report {
    /// The floor has to fall by a margin that no amount of luck produces, and
    /// the voice has to survive: a model that outputs silence "removes" noise
    /// perfectly.
    pub fn passed(&self) -> bool {
        let noise_drop = self.noise_in_db - self.noise_out_db;
        let voice_kept = self.voice_in_db - self.voice_out_db;
        noise_drop >= 6.0 && voice_kept <= 20.0
    }
}

/// Seconds of synthetic audio: voice, a gap, voice again.
const SECONDS: f32 = 4.0;
const GAP: (f32, f32) = (1.6, 2.4);

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|s| s * s).sum();
    (sum / samples.len() as f32).sqrt()
}

fn db(level: f32) -> f32 {
    // -120 dBFS floor keeps the printed numbers finite for digital silence.
    20.0 * level.max(1e-6).log10()
}

/// The test signal: a 150 Hz fundamental with two harmonics and a little
/// vibrato (speech-shaped enough for the model's voice detector), plus white
/// hiss at a level a keyboard fan would produce.
fn synthesize() -> (Vec<f32>, Vec<usize>, Vec<usize>) {
    let n = (SECONDS * RATE as f32) as usize;
    let mut signal = Vec::with_capacity(n);
    let mut seed: u32 = 0x2545_F491;
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let in_gap = t >= GAP.0 && t < GAP.1;
        let voice = if in_gap {
            0.0
        } else {
            // Fade in and out so the model does not see a click.
            let envelope = (t * std::f32::consts::PI).sin().max(0.0);
            let f0 = 150.0 + 4.0 * (2.0 * std::f32::consts::PI * 5.0 * t).sin();
            let phase = 2.0 * std::f32::consts::PI * f0 * t;
            0.25 * envelope
                * (phase.sin() + 0.5 * (2.0 * phase).sin() + 0.25 * (3.0 * phase).sin())
        };
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let hiss = ((seed >> 8) as f32 / 8_388_608.0 - 1.0) * 0.04;
        signal.push(voice + hiss);
    }

    // Measure inside the gap, away from its edges (the engine's own 50 ms
    // latency plus the model's release time blur a boundary).
    let gap_from = ((GAP.0 + 0.2) * RATE as f32) as usize;
    let gap_to = ((GAP.1 - 0.2) * RATE as f32) as usize;
    // The voice region is the steady part of the first phrase.
    let voice_from = (0.5 * RATE as f32) as usize;
    let voice_to = (1.2 * RATE as f32) as usize;
    (
        signal,
        (gap_from..gap_to).collect(),
        (voice_from..voice_to).collect(),
    )
}

fn levels(signal: &[f32], indeces: &[usize]) -> f32 {
    let picked: Vec<f32> = indeces.iter().filter_map(|&i| signal.get(i).copied()).collect();
    rms(&picked)
}

/// Load the engine and measure what it does to the synthetic signal.
pub fn run(layout: &Layout, settings: &Settings) -> Result<Report, String> {
    let (signal, gap, voice) = synthesize();
    let mut engine = Engine::open(layout, settings)?;
    let engine_name = engine.engine_name().to_string();
    let cleaned = engine.process_whole(&signal);
    if let Some(err) = engine.take_error() {
        return Err(format!("the engine failed: {err}"));
    }
    Ok(Report {
        noise_in_db: db(levels(&signal, &gap)),
        noise_out_db: db(levels(&cleaned, &gap)),
        voice_in_db: db(levels(&signal, &voice)),
        voice_out_db: db(levels(&cleaned, &voice)),
        engine_name,
    })
}

/// Print the report and say whether it passed. The caller turns `false` into
/// a non-zero exit code.
pub fn report_and_pass(report: &Report) -> bool {
    let passed = report.passed();
    println!("hushmic selftest - {} on the synthetic signal", report.engine_name);
    println!(
        "  noise floor   {:+6.1} dBFS in, {:+6.1} dBFS out  ({:+.1} dB)",
        report.noise_in_db,
        report.noise_out_db,
        report.noise_out_db - report.noise_in_db
    );
    println!(
        "  voice         {:+6.1} dBFS in, {:+6.1} dBFS out  ({:+.1} dB)",
        report.voice_in_db,
        report.voice_out_db,
        report.voice_out_db - report.voice_in_db
    );
    if passed {
        println!("PASS: the engine runs and cleans.");
    } else {
        println!(
            "FAIL: the engine ran but did not clean as expected \
             (noise must drop by at least 6 dB, voice must stay within 20 dB)."
        );
    }
    passed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_synthetic_signal_is_the_length_it_claims() {
        let (signal, gap, voice) = synthesize();
        assert_eq!(signal.len(), (SECONDS * RATE as f32) as usize);
        assert!(gap.len() > 1000);
        assert!(voice.len() > 1000);
        // The gap really is quieter than the voice region.
        assert!(levels(&signal, &gap) < levels(&signal, &voice));
    }

    #[test]
    fn flattening_the_noise_passes_and_silencing_the_voice_fails() {
        let (signal, gap, voice) = synthesize();
        let ideal = Report {
            noise_in_db: -40.0,
            noise_out_db: -70.0,
            voice_in_db: -12.0,
            voice_out_db: -13.0,
            engine_name: "test".into(),
        };
        assert!(ideal.passed());

        // A model that emits silence "cleans" the noise entirely; the voice
        // check is what catches it.
        let mute = Report {
            noise_in_db: db(levels(&signal, &gap)),
            noise_out_db: -120.0,
            voice_in_db: db(levels(&signal, &voice)),
            voice_out_db: -120.0,
            engine_name: "test".into(),
        };
        assert!(!mute.passed());
    }

    #[test]
    fn db_is_finite_for_silence() {
        assert!(db(0.0).is_finite());
        assert_eq!(db(0.0), -120.0);
    }
}
