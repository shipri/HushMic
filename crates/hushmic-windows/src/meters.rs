//! What the window draws: levels and a spectrum.
//!
//! Both are computed on the engine's thread, from the very samples that go
//! into the cable, and handed to the UI as plain numbers. The UI thread never
//! touches audio: it reads a snapshot every frame.
//!
//! Levels use VU-ish ballistics (fast attack, slow release) because a bar that
//! follows every 10 ms sample exactly is unreadable, and a peak-hold marker
//! because that is what tells a user whether they are clipping.

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// A level meter: RMS and peak, in linear amplitude, with a slow hold.
#[derive(Clone, Debug)]
pub struct LevelMeter {
    rms: f32,
    peak: f32,
    hold: f32,
}

impl LevelMeter {
    pub fn new() -> LevelMeter {
        LevelMeter {
            rms: 0.0,
            peak: 0.0,
            hold: 0.0,
        }
    }

    /// One hop in.
    pub fn push(&mut self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let sum: f32 = samples.iter().map(|s| s * s).sum();
        let rms = (sum / samples.len() as f32).sqrt();
        let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));

        // Attack instantly, release over about ten hops.
        self.rms = self.rms.max(rms) * 0.6 + rms * 0.4;
        self.peak = self.peak.max(peak);
        self.peak *= 0.88;
        self.hold = self.hold.max(peak) * 0.995;
    }

    /// Forget everything (a stopped session).
    pub fn reset(&mut self) {
        *self = LevelMeter::new();
    }

    pub fn rms_db(&self) -> f32 {
        to_db(self.rms)
    }

    pub fn peak_db(&self) -> f32 {
        to_db(self.peak)
    }

    pub fn hold_db(&self) -> f32 {
        to_db(self.hold)
    }

    /// 0.0 at the floor, 1.0 at full scale: what a bar fills.
    pub fn fraction(&self, db: f32) -> f32 {
        ((db - FLOOR_DB) / (0.0 - FLOOR_DB)).clamp(0.0, 1.0)
    }
}

impl Default for LevelMeter {
    fn default() -> Self {
        LevelMeter::new()
    }
}

/// Bar floors, in dBFS.
pub const FLOOR_DB: f32 = -60.0;

fn to_db(amplitude: f32) -> f32 {
    20.0 * amplitude.max(1e-6).log10()
}

/// A log-frequency spectrum for the picture above each meter.
///
/// One 1024-point FFT per hop (100 per second at 10 ms) is a few microseconds
/// of the engine thread's budget, and it is the same thread that already runs
/// the model, so no extra thread is needed.
pub struct Spectrum {
    n: usize,
    ring: Vec<f32>,
    pos: usize,
    window: Vec<f32>,
    fft: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex<f32>>,
    bars: Vec<f32>,
    /// First and last bin each bar covers.
    bar_bins: Vec<(usize, usize)>,
    bar_floor: f32,
}

/// Bars the window draws; the GUI scales this to its width.
pub const BARS: usize = 48;

impl Spectrum {
    /// `rate` is the audio rate (48 kHz); `low`/`high` are the bar range.
    pub fn new(rate: f32, low_hz: f32, high_hz: f32) -> Spectrum {
        let n = 1024;
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(n);

        // Hann window: without it, every tone smears into its neighbours.
        let window: Vec<f32> = (0..n)
            .map(|i| {
                0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (n - 1) as f32).cos()
            })
            .collect();

        let bin_hz = rate / n as f32;
        let high = high_hz.min(rate * 0.48);
        let mut bar_bins = Vec::with_capacity(BARS);
        for bar in 0..BARS {
            let t0 = bar as f32 / BARS as f32;
            let t1 = (bar + 1) as f32 / BARS as f32;
            let f0 = low_hz * (high / low_hz).powf(t0);
            let f1 = low_hz * (high / low_hz).powf(t1);
            let b0 = ((f0 / bin_hz).floor() as usize).max(1).min(n / 2 - 1);
            let b1 = ((f1 / bin_hz).ceil() as usize).max(b0).min(n / 2 - 1);
            bar_bins.push((b0, b1));
        }

        Spectrum {
            n,
            ring: vec![0.0; n],
            pos: 0,
            window,
            fft,
            scratch: vec![Complex::new(0.0, 0.0); n],
            bars: vec![0.0; BARS],
            bar_bins,
            // A laptop microphone's own noise sits around here; anything
            // below is drawn as silence.
            bar_floor: -95.0,
        }
    }

    /// One hop in: write it into the ring and recompute the bars.
    pub fn push(&mut self, samples: &[f32]) {
        for &s in samples {
            self.ring[self.pos] = s;
            self.pos = (self.pos + 1) % self.n;
        }
        self.recompute();
    }

    fn recompute(&mut self) {
        for i in 0..self.n {
            let s = self.ring[(self.pos + i) % self.n] * self.window[i];
            self.scratch[i] = Complex::new(s, 0.0);
        }
        self.fft.process(&mut self.scratch);
        // Normalise by the window's own gain so the numbers mean dBFS-ish.
        let scale = 2.0 / (self.n as f32 * 0.5);
        for (bar, &(b0, b1)) in self.bar_bins.iter().enumerate() {
            let mut peak = 0.0f32;
            for bin in b0..=b1 {
                peak = peak.max(self.scratch[bin].norm());
            }
            let db = 20.0 * (peak * scale).max(1e-9).log10();
            let level = ((db - self.bar_floor) / (0.0 - self.bar_floor)).clamp(0.0, 1.0);
            // Rise at once, fall slowly: movement reads as sound.
            self.bars[bar] = if level > self.bars[bar] {
                level
            } else {
                self.bars[bar] * 0.88 + level * 0.12
            };
        }
    }

    pub fn bars(&self) -> &[f32] {
        &self.bars
    }

    pub fn clear(&mut self) {
        self.ring.iter_mut().for_each(|s| *s = 0.0);
        self.bars.iter_mut().for_each(|b| *b = 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * hz * i as f32 / 48_000.0).sin() * 0.5)
            .collect()
    }

    #[test]
    fn a_meter_rises_with_a_signal_and_falls_when_it_stops() {
        let mut meter = LevelMeter::new();
        assert!(meter.rms_db() < -100.0);
        for _ in 0..10 {
            meter.push(&sine(440.0, 480));
        }
        let loud = meter.rms_db();
        assert!(loud > -20.0, "expected a healthy level, got {loud:.1}");
        for _ in 0..200 {
            meter.push(&[0.0; 480]);
        }
        assert!(
            meter.rms_db() < loud - 20.0,
            "the meter must come down when the sound stops"
        );
    }

    #[test]
    fn peak_hold_keeps_the_loudest_sample_for_a_while() {
        let mut meter = LevelMeter::new();
        let mut loud = vec![0.0f32; 480];
        loud[100] = 0.9;
        meter.push(&loud);
        let held = meter.hold_db();
        assert!(held > -2.0, "hold should sit near the peak, got {held}");
        for _ in 0..5 {
            meter.push(&[0.0; 480]);
        }
        assert!(meter.hold_db() > -3.0, "hold must not drop instantly");
    }

    #[test]
    fn fractions_follow_the_bar_floor() {
        let meter = LevelMeter::new();
        assert_eq!(meter.fraction(FLOOR_DB), 0.0);
        assert_eq!(meter.fraction(0.0), 1.0);
        assert!((meter.fraction(-30.0) - 0.5).abs() < 0.01);
    }

    #[test]
    fn the_spectrum_puts_a_tone_in_the_bar_that_covers_it() {
        let mut spectrum = Spectrum::new(48_000.0, 40.0, 16_000.0);
        // Feed enough audio to fill the 1024-sample ring several times over.
        let tone = sine(1000.0, 48_000);
        for chunk in tone.chunks(480) {
            spectrum.push(chunk);
        }
        let bars = spectrum.bars();
        let loudest = bars
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .map(|(i, _)| i)
            .unwrap();
        // Where 1 kHz should land: 40 Hz * (16000/40)^(i/48) = 1000
        let expected = (48.0 * (1000.0f32 / 40.0).log(16_000.0 / 40.0)).round() as usize;
        assert!(
            loudest.abs_diff(expected) <= 1,
            "1 kHz should light bar {expected}, the loudest was {loudest}"
        );
        assert!(bars[loudest] > 0.5, "and it should be clearly visible");
    }

    #[test]
    fn silence_leaves_the_spectrum_dark() {
        let mut spectrum = Spectrum::new(48_000.0, 40.0, 16_000.0);
        for _ in 0..20 {
            spectrum.push(&[0.0; 480]);
        }
        assert!(spectrum.bars().iter().all(|&b| b == 0.0));
    }

    #[test]
    fn clearing_resets_both_the_ring_and_the_bars() {
        let mut spectrum = Spectrum::new(48_000.0, 40.0, 16_000.0);
        spectrum.push(&sine(1000.0, 4800));
        spectrum.clear();
        assert!(spectrum.bars().iter().all(|&b| b == 0.0));
    }
}
