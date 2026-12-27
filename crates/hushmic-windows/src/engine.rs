//! The engine: DPDFNet on ONNX Runtime, the same crate the Linux builds use.
//!
//! `hushmic-denoiser` derives everything it needs from the model file, so the
//! only Windows-specific part is where the two files come from: the model
//! from `assets\models\`, ONNX Runtime from `onnxruntime.dll` beside the exe
//! (or from `ORT_DYLIB_PATH`). `init_runtime` must run before the first
//! `Denoiser`, because ONNX Runtime's environment is process-global and
//! first-wins.

use crate::config::Config;
use crate::paths::{Layout, ModelKind};
use hushmic_denoiser::{Denoiser, Mode, StreamDenoiser, HOP, LATENCY_SAMPLES};
use std::path::Path;
use std::time::Instant;

/// How the engine is configured for one run.
#[derive(Clone, Debug)]
pub struct Settings {
    pub model: ModelKind,
    pub attenuation_db: Option<f32>,
    pub voice_hold: Option<bool>,
    pub mode: Mode,
}

impl Settings {
    /// The settings file, with `None` meaning "leave the engine's default".
    pub fn from_config(cfg: &Config, mode: Mode) -> Settings {
        Settings {
            model: cfg.model_kind(),
            attenuation_db: cfg.attenuation_db,
            voice_hold: cfg.voice_hold,
            mode,
        }
    }
}

/// A loaded model, fed in hops.
pub struct Engine {
    stream: StreamDenoiser,
    model_path: std::path::PathBuf,
}

impl Engine {
    /// Load the model and prepare the engine. Every failure here is one the
    /// user can act on, so the messages say which file was wanted.
    pub fn open(layout: &Layout, settings: &Settings) -> Result<Engine, String> {
        let model_path = layout.model(settings.model)?;
        if let Some(dll) = layout.onnxruntime() {
            match hushmic_denoiser::init_runtime(&dll) {
                Ok(_) => {}
                Err(e) => {
                    return Err(format!(
                        "cannot use ONNX Runtime at {}: {e}",
                        dll.display()
                    ))
                }
            }
        }
        let mut denoiser = Denoiser::from_file(&model_path).map_err(|e| {
            format!(
                "cannot load {}: {e}\n\
                 The zip must be unpacked whole: hushmic.exe, onnxruntime.dll and \
                 assets\\models\\ belong in the same folder.",
                model_path.display()
            )
        })?;
        if let Some(db) = settings.attenuation_db {
            denoiser.set_attenuation_limit_db(db);
        }
        if let Some(hold) = settings.voice_hold {
            denoiser.set_voice_hold(hold);
        }
        denoiser.set_mode(settings.mode);
        Ok(Engine {
            stream: StreamDenoiser::new(denoiser),
            model_path,
        })
    }

    /// What the audio is running on.
    ///
    /// Always ONNX Runtime here: the crate's other engine (`Denoiser::engine`,
    /// `native_kernels`) exists only behind its `native` feature, which is the
    /// DPDFNet authors' C runtime built with GCC for x86-64 Linux. On MSVC
    /// that feature is not even compiled, so there is nothing to choose
    /// between and nothing to report.
    pub fn engine_name(&self) -> &'static str {
        "onnx"
    }

    /// The engine's own latency, which is what `run` reports.
    pub fn latency_ms(&self) -> f32 {
        self.stream.denoiser().latency_samples() as f32 * 1000.0 / crate::audio::RATE as f32
    }

    pub fn model_path(&self) -> &Path {
        &self.model_path
    }

    /// Feed a chunk (any length); returns whatever whole hops became
    /// available, which trails the input by the engine's latency.
    pub fn process(&mut self, input: &[f32]) -> &[f32] {
        self.stream.process(input)
    }

    /// How much quieter than the voice everything else may get, in dB. Takes
    /// effect on the next hop, so a slider moves the sound as it is dragged.
    pub fn set_attenuation_limit_db(&mut self, db: f32) {
        self.stream.denoiser_mut().set_attenuation_limit_db(db);
    }

    /// Process, mute, or pass straight through.
    pub fn set_mode(&mut self, mode: Mode) {
        self.stream.denoiser_mut().set_mode(mode);
    }

    /// Keep only the talker's own voice (the second model in the model file's
    /// speaker set is a stand-in for "someone further away").
    pub fn set_voice_hold(&mut self, on: bool) {
        self.stream.denoiser_mut().set_voice_hold(on);
    }

    /// The most recent inference error, if one happened.
    pub fn take_error(&mut self) -> Option<String> {
        self.stream.take_error().map(|e| e.to_string())
    }

    /// Clean a whole buffer at once (the file path, `selftest`).
    ///
    /// The engine trails its input by its latency, so the buffer goes in with
    /// trailing silence and the silence the engine emits first is dropped
    /// again: sample `i` of the result is sample `i` of the input, cleaned.
    pub fn process_whole(&mut self, input: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(input.len() + HOP * 8);
        for chunk in input.chunks(HOP * 8) {
            out.extend_from_slice(self.process(chunk));
        }
        out.extend_from_slice(self.process(&vec![0.0f32; LATENCY_SAMPLES]));
        if out.len() > LATENCY_SAMPLES {
            out.drain(..LATENCY_SAMPLES);
        }
        out.truncate(input.len());
        out
    }

}

/// Time a model load, for `doctor`: a first run that has to unpack a 15 MB
/// model onto a cold cache takes noticeably longer than the next one.
pub fn timed_open(layout: &Layout, settings: &Settings) -> Result<(Engine, f32), String> {
    let started = Instant::now();
    let engine = Engine::open(layout, settings)?;
    Ok((engine, started.elapsed().as_secs_f32()))
}
