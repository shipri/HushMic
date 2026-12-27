//! A ten-band graphic equaliser for the cleaned voice.
//!
//! HushMic's model decides what is noise; it says nothing about how the voice
//! that remains should sound. A podcast voice wants the 200 Hz mud gone and
//! some presence at 3 kHz; a laptop microphone wants its 8 kHz hiss shelf
//! pulled down. That is a taste question, so it is the one knob here that is
//! not about noise.
//!
//! Each band is an RBJ peaking biquad at a fixed centre frequency, in
//! transposed direct form II (one multiply-add chain, good numerical
//! behaviour for f32). Coefficients are rebuilt when a gain changes; the
//! filter state is deliberately *not* reset, so a slider drag bends the sound
//! instead of clicking.
//!
//! Bands are an octave apart and Q is 1.41 (one octave wide), so neighbouring
//! sliders overlap the way a graphic EQ's are expected to.

/// The centres, in Hz. Ten octaves from 31 Hz to 16 kHz.
pub const BANDS_HZ: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16_000.0,
];

/// How far a band may go up or down.
pub const MAX_GAIN_DB: f32 = 12.0;

/// One octave wide, the classic graphic-EQ bandwidth.
const Q: f32 = 1.41;

/// Where the sliders are, and their names: `31`, `62`, ..., `16k`.
pub fn band_label(index: usize) -> String {
    let hz = BANDS_HZ[index];
    if hz >= 1000.0 {
        format!("{}k", (hz / 1000.0).round() as i32)
    } else {
        format!("{}", hz.round() as i32)
    }
}

/// A biquad section, transposed direct form II.
#[derive(Clone, Copy, Debug)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    /// A pass-through section (no gain), for a band at 0 dB.
    fn unity() -> Biquad {
        Biquad {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// RBJ cookbook peaking EQ.
    fn peaking(rate: f32, freq: f32, gain_db: f32) -> Biquad {
        if gain_db.abs() < 1e-3 {
            return Biquad::unity();
        }
        // A band at or above Nyquist cannot be placed; leave it out rather
        // than producing an unstable section.
        if freq <= 0.0 || freq >= rate * 0.49 {
            return Biquad::unity();
        }
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f32::consts::PI * freq / rate;
        let cos = w0.cos();
        let alpha = w0.sin() / (2.0 * Q);

        let a0 = 1.0 + alpha / a;
        Biquad {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cos) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cos) / a0,
            a2: (1.0 - alpha / a) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// The whole equaliser: ten gains, an on/off switch, and the filter state.
#[derive(Clone, Debug)]
pub struct EqBank {
    pub enabled: bool,
    pub gains_db: [f32; 10],
    filters: [Biquad; 10],
    rate: f32,
}

impl EqBank {
    /// A flat equaliser at `rate` (the engine runs at 48 kHz; the field exists
    /// so the tests can probe other rates).
    pub fn new(rate: f32) -> EqBank {
        let mut bank = EqBank {
            enabled: true,
            gains_db: [0.0; 10],
            filters: [Biquad::unity(); 10],
            rate,
        };
        bank.rebuild();
        bank
    }

    /// Set every gain (clamped to ±[`MAX_GAIN_DB`]) and rebuild the sections.
    pub fn set_gains(&mut self, gains: [f32; 10]) {
        for (slot, gain) in self.gains_db.iter_mut().zip(gains) {
            *slot = gain.clamp(-MAX_GAIN_DB, MAX_GAIN_DB);
        }
        self.rebuild();
    }

    pub fn set_gain(&mut self, band: usize, gain_db: f32) {
        if let Some(slot) = self.gains_db.get_mut(band) {
            *slot = gain_db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB);
            self.rebuild();
        }
    }

    fn rebuild(&mut self) {
        for (i, filter) in self.filters.iter_mut().enumerate() {
            // Keep the delay lines: a gain change must not click.
            let (z1, z2) = (filter.z1, filter.z2);
            *filter = Biquad::peaking(self.rate, BANDS_HZ[i], self.gains_db[i]);
            filter.z1 = z1;
            filter.z2 = z2;
        }
    }

    /// True when every band sits at 0 dB (so the filter can be skipped).
    pub fn is_flat(&self) -> bool {
        self.gains_db.iter().all(|g| g.abs() < 1e-3)
    }

    /// True when the equaliser would change nothing right now.
    pub fn is_bypassed(&self) -> bool {
        !self.enabled || self.is_flat()
    }

    /// Filter a block in place. No allocation, no state reset.
    pub fn process(&mut self, buf: &mut [f32]) {
        if self.is_bypassed() {
            return;
        }
        for filter in self.filters.iter_mut() {
            if filter.is_unity() {
                continue;
            }
            for sample in buf.iter_mut() {
                *sample = filter.process(*sample);
            }
        }
    }

    /// Load one of [`PRESETS`]; `None` is ignored.
    pub fn apply_preset(&mut self, name: &str) {
        if let Some((_, gains)) = PRESETS.iter().find(|(n, _)| *n == name) {
            self.set_gains(*gains);
        }
    }
}

impl Biquad {
    fn is_unity(&self) -> bool {
        self.b0 == 1.0 && self.b1 == 0.0 && self.b2 == 0.0 && self.a1 == 0.0 && self.a2 == 0.0
    }
}

/// A few starting points, named for what they are for rather than by curve.
pub const PRESETS: [(&str, [f32; 10]); 5] = [
    ("Flat", [0.0; 10]),
    // Cut the mud, lift the consonants: the usual podcast voice.
    (
        "Voice",
        [-6.0, -4.0, -2.0, 0.0, 0.0, 1.0, 2.0, 3.0, 1.0, -2.0],
    ),
    // Fuller low end, softer top, for a thin headset microphone.
    (
        "Warm",
        [4.0, 3.0, 2.0, 1.0, 0.0, 0.0, -1.0, -2.0, -3.0, -4.0],
    ),
    // Broadcast: tight bottom, strong presence, de-hissed top.
    (
        "Broadcast",
        [-9.0, -6.0, -3.0, -1.0, 1.0, 3.0, 4.0, 3.0, 0.0, -4.0],
    ),
    // For a laptop's built-in microphone: no bottom it cannot reproduce.
    (
        "Laptop mic",
        [-12.0, -9.0, -4.0, 0.0, 1.0, 2.0, 3.0, 2.0, 1.0, -1.0],
    ),
];

/// The preset these gains are, if they are exactly one: the window shows it in
/// its dropdown, so a fader dragged back onto a preset says so.
pub fn matching_preset(gains_db: &[f32; 10]) -> Option<&'static str> {
    PRESETS
        .iter()
        .find(|(_, gains)| {
            gains
                .iter()
                .zip(gains_db.iter())
                .all(|(preset, actual)| (preset - actual).abs() < 0.01)
        })
        .map(|(name, _)| *name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: f32, hz: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                (2.0 * std::f32::consts::PI * hz * i as f32 / rate).sin() * 0.5
            })
            .collect()
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    /// Steady-state RMS ratio of `output` to `input`, in dB, skipping the
    /// filter's settling time.
    fn gain_db(rate: f32, hz: f32, bank: &mut EqBank) -> f32 {
        let input = sine(rate, hz, 24_000);
        let mut output = input.clone();
        bank.process(&mut output);
        let skip = 4_000;
        20.0 * (rms(&output[skip..]) / rms(&input[skip..])).log10()
    }

    #[test]
    fn a_preset_is_named_after_the_curve_it_sets() {
        assert_eq!(matching_preset(&[0.0; 10]), Some("Flat"));
        let mut bank = EqBank::new(48_000.0);
        for (name, _) in PRESETS {
            bank.apply_preset(name);
            assert_eq!(matching_preset(&bank.gains_db), Some(name), "{name}");
        }
        // One band off is Custom.
        let mut custom = [0.0f32; 10];
        custom[3] = 2.5;
        assert_eq!(matching_preset(&custom), None);
    }

    #[test]
    fn a_flat_equaliser_changes_nothing() {
        let rate = 48_000.0;
        let mut bank = EqBank::new(rate);
        assert!(bank.is_bypassed());
        let mut buf = sine(rate, 1000.0, 4096);
        let before = buf.clone();
        bank.process(&mut buf);
        assert_eq!(buf, before, "a flat EQ must leave the samples untouched");
    }

    #[test]
    fn switching_it_off_passes_the_signal_through() {
        let rate = 48_000.0;
        let mut bank = EqBank::new(rate);
        bank.set_gains([12.0; 10]);
        bank.enabled = false;
        assert!(bank.is_bypassed());
        let mut buf = sine(rate, 1000.0, 4096);
        let before = buf.clone();
        bank.process(&mut buf);
        assert_eq!(buf, before);
    }

    #[test]
    fn a_boosted_band_lifts_its_own_frequency_by_about_its_gain() {
        let rate = 48_000.0;
        let mut bank = EqBank::new(rate);
        bank.set_gain(5, 6.0); // +6 dB at 1 kHz
        let measured = gain_db(rate, 1000.0, &mut bank);
        assert!(
            (measured - 6.0).abs() < 0.6,
            "expected about +6 dB at 1 kHz, measured {measured:.2}"
        );
    }

    #[test]
    fn a_boosted_band_leaves_a_distant_frequency_alone() {
        let rate = 48_000.0;
        let mut bank = EqBank::new(rate);
        bank.set_gain(5, 9.0); // +9 dB at 1 kHz
        // Three octaves away: the peaking curve has died out.
        let measured = gain_db(rate, 125.0, &mut bank);
        assert!(
            measured.abs() < 1.0,
            "125 Hz should be nearly untouched, measured {measured:+.2} dB"
        );
    }

    #[test]
    fn a_cut_band_lowers_its_frequency() {
        let rate = 48_000.0;
        let mut bank = EqBank::new(rate);
        bank.set_gain(0, -12.0); // 31 Hz
        let measured = gain_db(rate, 31.0, &mut bank);
        assert!(
            measured < -6.0,
            "expected a deep cut at 31 Hz, measured {measured:.2} dB"
        );
    }

    #[test]
    fn gains_are_clamped_to_the_slider_range() {
        let mut bank = EqBank::new(48_000.0);
        bank.set_gains([40.0, -40.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(bank.gains_db[0], MAX_GAIN_DB);
        assert_eq!(bank.gains_db[1], -MAX_GAIN_DB);
        // An out-of-range index is ignored rather than panicking.
        bank.set_gain(99, 3.0);
    }

    #[test]
    fn extreme_settings_stay_finite_and_bounded() {
        let rate = 48_000.0;
        let mut bank = EqBank::new(rate);
        bank.set_gains([MAX_GAIN_DB; 10]);
        let mut buf = sine(rate, 440.0, 48_000);
        bank.process(&mut buf);
        assert!(
            buf.iter().all(|s| s.is_finite()),
            "the filter must not blow up with every band boosted"
        );
        let peak = buf.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak < 40.0, "expected a bounded peak, got {peak}");
    }

    #[test]
    fn a_band_above_nyquist_is_ignored_instead_of_unstable() {
        // 16 kHz does not fit below Nyquist at 22.05 kHz... it does barely;
        // 20 kHz at a 32 kHz rate does not, and must not create a filter.
        let mut bank = EqBank::new(32_000.0);
        bank.set_gain(9, 12.0); // 16 kHz at rate 32k = Nyquist, refused
        let mut buf = sine(32_000.0, 1000.0, 8192);
        let before = rms(&buf);
        bank.process(&mut buf);
        assert!(buf.iter().all(|s| s.is_finite()));
        assert!((rms(&buf) - before).abs() < 0.05);
    }

    #[test]
    fn presets_are_named_and_flat_starts_at_zero() {
        assert_eq!(PRESETS[0].0, "Flat");
        assert_eq!(PRESETS[0].1, [0.0; 10]);
        for (name, gains) in PRESETS {
            assert!(!name.is_empty());
            assert!(gains
                .iter()
                .all(|g| g.abs() <= MAX_GAIN_DB && g.is_finite()));
        }
        let mut bank = EqBank::new(48_000.0);
        bank.apply_preset("Voice");
        assert!(!bank.is_flat());
        bank.apply_preset("Flat");
        assert!(bank.is_flat());
        // An unknown name changes nothing.
        bank.apply_preset("Nonsense");
        assert!(bank.is_flat());
    }

    #[test]
    fn band_labels_read_like_a_graphic_equaliser() {
        assert_eq!(band_label(0), "31");
        assert_eq!(band_label(5), "1k");
        assert_eq!(band_label(9), "16k");
    }
}
