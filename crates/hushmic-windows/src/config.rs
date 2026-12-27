//! `hushmic.toml`: what the user chose, kept between runs.
//!
//! Portable mode keeps this beside `hushmic.exe` (so the folder is the whole
//! app); otherwise it lives in `%APPDATA%\hushmic\config.toml`. Every key is
//! optional: a missing key means "the default", which is what a hand-edited
//! file and an older version's file both get.

use crate::paths::{Layout, ModelKind};
use serde::{Deserialize, Serialize};
use std::path::Path;

const HEADER: &str = "\
# HushMic for Windows - settings.
# Every key is optional; delete a line to go back to the default.
#   input / output: part of the device's name, e.g. \"USB\" or \"CABLE Input\"
#   model: \"best\" (dpdfnet8, what the Linux app uses) or \"light\" (dpdfnet2)
#   attenuation_db: how much quieter than your voice everything else may get
#   voice_hold: true keeps voices farther from the microphone out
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
    fn a_round_trip_preserves_every_key() {
        let cfg = Config {
            input: Some("USB".into()),
            output: Some("CABLE Input".into()),
            model: Some("light".into()),
            attenuation_db: Some(-20.0),
            voice_hold: Some(true),
        };
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.input, cfg.input);
        assert_eq!(back.output, cfg.output);
        assert_eq!(back.model, cfg.model);
        assert_eq!(back.attenuation_db, cfg.attenuation_db);
        assert_eq!(back.voice_hold, cfg.voice_hold);
    }
}
