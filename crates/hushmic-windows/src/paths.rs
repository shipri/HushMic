//! Where the portable zip puts its files, and where HushMic looks for them.
//!
//! A portable release has no installer, so everything is resolved relative to
//! `hushmic.exe` first:
//!
//! ```text
//! hushmic-1.1.0-windows-x86_64\
//!   hushmic.exe
//!   onnxruntime.dll            <- beside the exe is ort's first choice
//!   portable.txt               <- makes the zip self-contained (config beside the exe)
//!   assets\models\dpdfnet8_48khz_hr.onnx
//!   assets\models\dpdfnet2_48khz_hr.onnx
//! ```
//!
//! Environment overrides win over the layout, so a user can point HushMic at
//! models and a runtime somewhere else without moving files:
//! `HUSHMIC_MODEL_PATH`, `HUSHMIC_MODEL_PATH_LIGHT`, `ORT_DYLIB_PATH`,
//! `HUSHMIC_CONFIG`, `HUSHMIC_PORTABLE`.

use std::path::{Path, PathBuf};

/// Which DPDFNet model to run.
///
/// `Best` is `dpdfnet8_48khz_hr.onnx` (the model the Linux app uses), `Light`
/// is `dpdfnet2_48khz_hr.onnx`, the one the Linux app falls back to when the
/// CPU is busy.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ModelKind {
    Best,
    Light,
}

impl ModelKind {
    pub fn file_stem(self) -> &'static str {
        match self {
            ModelKind::Best => "dpdfnet8_48khz_hr",
            ModelKind::Light => "dpdfnet2_48khz_hr",
        }
    }

    /// The environment variable that overrides the model file.
    fn env_var(self) -> &'static str {
        match self {
            ModelKind::Best => "HUSHMIC_MODEL_PATH",
            ModelKind::Light => "HUSHMIC_MODEL_PATH_LIGHT",
        }
    }

    pub fn parse(s: &str) -> Option<ModelKind> {
        match s.trim().to_ascii_lowercase().as_str() {
            "best" | "8" | "dpdfnet8" | "dpdfnet8_48khz_hr" => Some(ModelKind::Best),
            "light" | "2" | "dpdfnet2" | "dpdfnet2_48khz_hr" => Some(ModelKind::Light),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ModelKind::Best => "best",
            ModelKind::Light => "light",
        }
    }
}

/// The directory tree HushMic was unpacked into.
#[derive(Clone, Debug)]
pub struct Layout {
    /// The directory holding `hushmic.exe`.
    root: PathBuf,
    /// `root\portable.txt`'s presence, decided once at startup.
    portable: bool,
}

impl Layout {
    /// Resolve the layout from the running executable. `Err` carries the
    /// reason when the exe's own directory cannot be found, which would make
    /// every relative lookup guesswork.
    pub fn discover() -> Result<Layout, String> {
        let exe = std::env::current_exe()
            .map_err(|e| format!("cannot find where hushmic.exe lives: {e}"))?;
        let root = exe
            .parent()
            .ok_or_else(|| format!("{} has no directory", exe.display()))?
            .to_path_buf();
        let portable = std::env::var_os("HUSHMIC_PORTABLE").is_some()
            || root.join("portable.txt").is_file();
        Ok(Layout { root, portable })
    }

    /// A layout rooted at `root`, for tests and for code that has already
    /// resolved the folder (no executable to look at).
    pub fn at(root: PathBuf, portable: bool) -> Layout {
        Layout { root, portable }
    }

    /// The exe's directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A zip is portable when `portable.txt` sits beside the exe (or
    /// `HUSHMIC_PORTABLE` is set): the config then lives in the zip's own
    /// directory instead of `%APPDATA%`, so deleting the folder removes
    /// every trace.
    pub fn portable(&self) -> bool {
        self.portable
    }

    /// `root\assets` - what the zip ships.
    pub fn assets(&self) -> PathBuf {
        self.root.join("assets")
    }

    /// Every directory a model may live in, in the order it is looked for.
    pub fn model_dirs(&self) -> Vec<PathBuf> {
        vec![self.assets().join("models"), self.root.join("models")]
    }

    /// The model file to run, or the paths that were tried.
    pub fn model(&self, kind: ModelKind) -> Result<PathBuf, String> {
        if let Some(p) = std::env::var_os(kind.env_var()).filter(|v| !v.is_empty()) {
            let p = PathBuf::from(p);
            if p.is_file() {
                return Ok(p);
            }
            return Err(format!(
                "{} points at {}, which is not a file",
                kind.env_var(),
                p.display()
            ));
        }
        let name = format!("{}.onnx", kind.file_stem());
        for dir in self.model_dirs() {
            let candidate = dir.join(&name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        Err(format!(
            "no DPDFNet model found: {} was not in {} (unpack the whole zip, or set {})",
            name,
            self.model_dirs()
                .iter()
                .map(|d| d.display().to_string())
                .collect::<Vec<_>>()
                .join(" or "),
            kind.env_var()
        ))
    }

    /// The ONNX Runtime to load: `ORT_DYLIB_PATH` if set, else the copy beside
    /// the exe. `None` means "let the loader search", which finds an
    /// ONNX Runtime installed elsewhere on the machine.
    pub fn onnxruntime(&self) -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("ORT_DYLIB_PATH").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(p));
        }
        let beside = self.root.join("onnxruntime.dll");
        beside.is_file().then_some(beside)
    }

    /// The config file: `HUSHMIC_CONFIG`, else beside the exe when portable,
    /// else `%APPDATA%\hushmic\config.toml`.
    pub fn config_file(&self) -> Result<PathBuf, String> {
        if let Some(p) = std::env::var_os("HUSHMIC_CONFIG").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(p));
        }
        if self.portable {
            return Ok(self.root.join("hushmic.toml"));
        }
        let dirs = directories::ProjectDirs::from("org", "hushmic", "hushmic")
            .ok_or_else(|| "Windows has no %APPDATA%, so there is nowhere to keep the settings (set HUSHMIC_CONFIG)".to_string())?;
        Ok(dirs.config_dir().join("config.toml"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_kind_parses_the_names_users_type() {
        assert_eq!(ModelKind::parse("best"), Some(ModelKind::Best));
        assert_eq!(ModelKind::parse("BEST"), Some(ModelKind::Best));
        assert_eq!(ModelKind::parse("8"), Some(ModelKind::Best));
        assert_eq!(ModelKind::parse("light"), Some(ModelKind::Light));
        assert_eq!(ModelKind::parse("dpdfnet2_48khz_hr"), Some(ModelKind::Light));
        assert_eq!(ModelKind::parse("medium"), None);
    }

    #[test]
    fn model_kinds_name_their_own_files() {
        assert_eq!(ModelKind::Best.file_stem(), "dpdfnet8_48khz_hr");
        assert_eq!(ModelKind::Light.file_stem(), "dpdfnet2_48khz_hr");
    }
}
