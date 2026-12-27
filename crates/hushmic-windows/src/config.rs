//! `hushmic.toml`: what the user chose, kept between runs.
//!
//! Portable mode keeps this beside `hushmic.exe` (so the folder is the whole
//! app); otherwise it lives in `%APPDATA%\hushmic\config.toml`. Every key is
//! optional: a missing key means "the default", which is what a hand-edited
//! file and an older version's file both get.

use crate::eq::EqBank;
use crate::paths::{Layout, ModelKind};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// The strengths of the Linux app, in dB: how much quieter than your voice
/// everything else may get. `Maximum` silences the pauses too; a limit of 0
/// suppresses nothing at all.
pub const STRENGTH_GENTLE_DB: f32 = 6.0;
pub const STRENGTH_MEDIUM_DB: f32 = 12.0;
pub const STRENGTH_STRONG_DB: f32 = 24.0;
pub const STRENGTH_MAXIMUM_DB: f32 = 100.0;

/// The strengths the window offers, in the order it shows them, with the
/// Linux app's values: `Off` is a limit of 0 dB, which does not suppress at
/// all (apps hear the raw microphone), `Maximum` is no limit.
pub const STRENGTHS: [(&str, f32); 5] = [
    ("Off", 0.0),
    ("Gentle", STRENGTH_GENTLE_DB),
    ("Medium", STRENGTH_MEDIUM_DB),
    ("Strong", STRENGTH_STRONG_DB),
    ("Maximum", STRENGTH_MAXIMUM_DB),
];

/// Which of the strengths a stored value is nearest to.
///
/// A file written by hand may hold, say, 20 dB; the window has five buttons,
/// so it shows the nearest one and leaves the file's value alone until a button
/// is pressed. A value exactly between two (18 dB is) takes the lower: a
/// hand-written number should not be shown as more suppression than it is.
pub fn strength_index(db: f32) -> usize {
    let mut best = 0;
    let mut best_err = f32::MAX;
    for (i, (_, value)) in STRENGTHS.iter().enumerate() {
        let err = (value - db).abs();
        if err < best_err {
            best_err = err;
            best = i;
        }
    }
    best
}

pub fn strength_label(db: f32) -> &'static str {
    STRENGTHS[strength_index(db)].0
}

const HEADER: &str = "\
# HushMic for Windows - settings.
# Every key is optional; delete a line to go back to the default.
#   input / output: part of the device's name, e.g. \"USB\" or \"CABLE Input\"
#   model: \"best\" (dpdfnet8, what the Linux app uses) or \"light\" (dpdfnet2)
#   attenuation_db: how much quieter than your voice everything else may get
#   voice_hold: true keeps voices farther from the microphone out
#   eq_enabled / eq_gains: the ten-band equaliser, one gain per band in dB
#   theme: dark or light
";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Microphone to capture from: a piece of its name.
    pub input: Option<String>,
    /// Playback endpoint to feed: a piece of its name.
    pub output: Option<String>,
    /// `best` or `light`.
    pub model: Option<String>,
    /// Attenuation limit in dB, as on the Linux build's Settings page.
    pub attenuation_db: Option<f32>,
    /// Keep to the talker's voice.
    pub voice_hold: Option<bool>,
    /// `dark` or `light`; anything else is dark.
    pub theme: Option<String>,
    /// The equaliser's on/off switch.
    pub eq_enabled: Option<bool>,
    /// One gain per band, in dB, the order of `eq::BANDS_HZ`.
    pub eq_gains: Option<Vec<f32>>,
}

impl Config {
    /// Read the config, or the defaults when there is no file yet. A file
    /// that exists but cannot be parsed is an error: silently ignoring what
    /// the user wrote would be worse than saying what is wrong with it.
    pub fn load(path: &Path) -> Result<Config, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                toml::from_str(&text).map_err(|e| format!("{} is not valid: {e}", path.display()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(format!("cannot read {}: {e}", path.display())),
        }
    }

    /// Write the config, creating its directory when portable mode put it
    /// next to the exe (which always exists) or `%APPDATA%` did not yet.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        }
        let body = toml::to_string_pretty(self)
            .map_err(|e| format!("cannot write the settings: {e}"))?;
        std::fs::write(path, format!("{HEADER}\n{body}"))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    }

    /// The model to run, with an unreadable value falling back to the default
    /// (the `init` command validates what it writes).
    pub fn model_kind(&self) -> ModelKind {
        self.model
            .as_deref()
            .and_then(ModelKind::parse)
            .unwrap_or(ModelKind::Best)
    }

    /// The equaliser as the settings file describes it: flat when the file
    /// says nothing, and a list of the wrong length is ignored rather than
    /// half-applied.
    pub fn eq_bank(&self) -> EqBank {
        let mut bank = EqBank::new(crate::audio::RATE as f32);
        if let Some(gains) = &self.eq_gains {
            if gains.len() == crate::eq::BANDS_HZ.len() {
                let mut fixed = [0.0f32; crate::eq::BANDS_HZ.len()];
                for (slot, gain) in fixed.iter_mut().zip(gains.iter()) {
                    *slot = *gain;
                }
                bank.set_gains(fixed);
            }
        }
        bank.enabled = self.eq_enabled.unwrap_or(true);
        bank
    }

    /// Dark unless the file says light.
    pub fn dark(&self) -> bool {
        !matches!(self.theme.as_deref(), Some("light"))
    }

    /// Store the equaliser back into the file's shape.
    pub fn set_eq(&mut self, bank: &EqBank) {
        self.eq_enabled = Some(bank.enabled);
        self.eq_gains = Some(bank.gains_db.to_vec());
    }

    /// Where this config lives, for messages.
    pub fn describe_path(layout: &Layout) -> String {
        match layout.config_file() {
            Ok(p) => p.display().to_string(),
            Err(e) => e,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_config_means_the_defaults() {
        let cfg: Config = toml::from_str("").unwrap();
        assert_eq!(cfg.input, None);
        assert_eq!(cfg.model_kind(), ModelKind::Best);
    }

    #[test]
    fn partial_configs_keep_the_other_defaults() {
        let cfg: Config = toml::from_str("output = \"CABLE Input\"").unwrap();
        assert_eq!(cfg.output.as_deref(), Some("CABLE Input"));
        assert_eq!(cfg.model_kind(), ModelKind::Best);
        assert_eq!(cfg.voice_hold, None);
    }

    #[test]
    fn the_model_name_is_parsed_leniently() {
        let cfg: Config = toml::from_str("model = \"light\"").unwrap();
        assert_eq!(cfg.model_kind(), ModelKind::Light);
        let cfg: Config = toml::from_str("model = \"nonsense\"").unwrap();
        assert_eq!(cfg.model_kind(), ModelKind::Best);
    }

    #[test]
    fn a_strength_rounds_to_the_nearest_button() {
        assert_eq!(strength_index(0.0), 0, "no limit is Off");
        assert_eq!(strength_index(6.0), 1);
        assert_eq!(strength_index(100.0), 4);
        assert_eq!(strength_index(20.0), 3, "20 dB is nearer Strong than Medium");
        assert_eq!(strength_index(18.0), 2, "18 dB is a tie, and takes the lower");
        assert_eq!(strength_index(-5.0), 0, "below Off is still Off");
        assert_eq!(strength_label(24.0), "Strong");
        assert_eq!(strength_label(0.0), "Off");
    }

    #[test]
    fn the_equaliser_defaults_to_flat_and_on() {
        let cfg: Config = toml::from_str("").unwrap();
        let bank = cfg.eq_bank();
        assert!(bank.enabled);
        assert!(bank.is_flat());
    }

    #[test]
    fn a_stored_equaliser_comes_back() {
        let mut bank = crate::eq::EqBank::new(crate::audio::RATE as f32);
        bank.set_gains([1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0]);
        bank.enabled = false;
        let mut cfg = Config::default();
        cfg.set_eq(&bank);
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.eq_bank().gains_db, bank.gains_db);
        assert!(!back.eq_bank().enabled);
    }

    #[test]
    fn an_equaliser_of_the_wrong_length_is_ignored() {
        let cfg: Config = toml::from_str("eq_gains = [1.0, 2.0]").unwrap();
        assert!(cfg.eq_bank().is_flat());
    }

    #[test]
    fn a_round_trip_preserves_every_key() {
        let cfg = Config {
            input: Some("USB".into()),
            output: Some("CABLE Input".into()),
            model: Some("light".into()),
            attenuation_db: Some(-20.0),
            voice_hold: Some(true),
            theme: Some("light".into()),
            eq_enabled: Some(true),
            eq_gains: Some(vec![0.0; 10]),
        };
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.input, cfg.input);
        assert_eq!(back.output, cfg.output);
        assert_eq!(back.model, cfg.model);
        assert_eq!(back.attenuation_db, cfg.attenuation_db);
        assert_eq!(back.voice_hold, cfg.voice_hold);
        assert_eq!(back.eq_enabled, cfg.eq_enabled);
        assert_eq!(back.eq_gains, cfg.eq_gains);
        assert_eq!(back.theme, cfg.theme);
    }
}
