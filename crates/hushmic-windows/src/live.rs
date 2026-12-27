//! A running pipeline: microphone -> engine -> equaliser -> virtual cable.
//!
//! One `Session` is one run. The window and `hushmic run` both use it, so the
//! two cannot drift apart in behaviour: the CLI simply has no UI to change the
//! controls with.
//!
//! Threads:
//!
//! ```text
//!  WASAPI capture -> CaptureSink -> ring -> worker -> engine -> EQ -> ring -> WASAPI render
//!                                            |
//!                                            +-> levels/spectrum -> Shared -> UI
//! ```
//!
//! The worker reads `Shared::controls` once per hop, so a slider moves the
//! sound within 10 ms and a mute is a ramp the engine already implements.

use crate::audio::{self, CaptureSink, MonoRing, OutputSource, RATE};
use crate::config::Config;
use crate::devices::{self, NamedDevice};
use crate::engine::{Engine, Settings};
use crate::eq::EqBank;
use crate::meters::{LevelMeter, Spectrum};
use crate::paths::Layout;
use hushmic_denoiser::{Mode, HOP};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Everything the user can change while the pipeline runs.
#[derive(Clone, Debug)]
pub struct Controls {
    pub muted: bool,
    pub bypass: bool,
    /// How much quieter everything that is not the voice may get, in dB
    /// (the "strength" of the Linux app: Gentle 6, Medium 12, Strong 24,
    /// Maximum 100).
    pub attenuation_db: f32,
    /// Keep voices farther from the microphone out (the engine's voice hold).
    pub voice_hold: bool,
    pub eq: EqBank,
}

impl Controls {
    /// Defaults from the settings file.
    pub fn from_config(cfg: &Config) -> Controls {
        Controls {
            muted: false,
            bypass: false,
            attenuation_db: cfg.attenuation_db.unwrap_or(crate::config::STRENGTH_STRONG_DB),
            voice_hold: cfg.voice_hold.unwrap_or(false),
            eq: cfg.eq_bank(),
        }
    }

    fn mode(&self) -> Mode {
        if self.muted {
            Mode::Mute
        } else if self.bypass {
            Mode::Bypass
        } else {
            Mode::Process
        }
    }
}

/// What the UI draws, refreshed once per hop by the worker.
#[derive(Clone, Default, Debug)]
pub struct Levels {
    pub input_rms_db: f32,
    pub input_peak_db: f32,
    pub input_hold_db: f32,
    pub output_rms_db: f32,
    pub output_peak_db: f32,
    pub output_hold_db: f32,
    pub input_bars: Vec<f32>,
    pub output_bars: Vec<f32>,
    pub dropped: u64,
    pub underruns: u64,
    /// The engine failed on a hop; the show goes on, but the UI says so.
    pub engine_error: Option<String>,
}

impl Levels {
    fn with_bars(bars: usize) -> Levels {
        Levels {
            input_bars: vec![0.0; bars],
            output_bars: vec![0.0; bars],
            ..Levels::default()
        }
    }
}

/// The pieces both threads share.
pub struct Shared {
    controls: Mutex<Controls>,
    levels: Mutex<Levels>,
}

impl Shared {
    pub fn controls(&self) -> Controls {
        self.controls.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_controls(&self, controls: Controls) {
        let mut slot = self.controls.lock().unwrap_or_else(|e| e.into_inner());
        *slot = controls;
    }

    pub fn levels(&self) -> Levels {
        self.levels.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// The two endpoints a live run needs.
pub struct Targets {
    pub input: NamedDevice,
    pub output: NamedDevice,
}

/// Which microphone to listen to and which endpoint to feed.
///
/// A name from the command line or the config is a piece of the device's
/// name; without one, Windows' default microphone and the first virtual cable
/// are used. A cable is not optional: playing the cleaned voice into the
/// speakers would feed it straight back into the microphone.
pub fn pick(cfg: &Config, input: Option<&str>, output: Option<&str>) -> Result<Targets, String> {
    let want_input = input.or(cfg.input.as_deref());
    let inputs = devices::inputs()?;
    let input = match want_input {
        Some(needle) => match devices::find(&inputs, needle) {
            Some(d) => d.clone(),
            None => return Err(not_found("microphone", needle, &inputs)),
        },
        None => devices::default_input()?,
    };

    let want_output = output.or(cfg.output.as_deref());
    let outputs = devices::outputs()?;
    let output = match want_output {
        Some(needle) => match devices::find(&outputs, needle) {
            Some(d) => d.clone(),
            None => return Err(not_found("playback device", needle, &outputs)),
        },
        None => match devices::find_cable(&outputs) {
            Some(d) => d.clone(),
            None => return Err(no_cable(&outputs)),
        },
    };

    if input.name == output.name {
        return Err(format!(
            "{} is both the microphone and the output - pick another output \
             (`hushmic devices` lists them)",
            output.name
        ));
    }
    Ok(Targets { input, output })
}

pub fn not_found(what: &str, needle: &str, list: &[NamedDevice]) -> String {
    let mut s = format!("no {what} with \"{needle}\" in its name. Windows has:\n");
    for (i, d) in list.iter().enumerate() {
        s.push_str(&devices::line(i, &d.name, false));
        s.push('\n');
    }
    s
}

pub fn no_cable(outputs: &[NamedDevice]) -> String {
    let mut s = String::from(
        "no virtual cable found: HushMic needs one to reach your apps.\n\
         Install VB-CABLE (free, from vb-audio.com), restart Windows if its setup \
         asks, then try again. Or name the device to play into with `--output` \
         (the window's Settings list them too).\n\
         Windows' playback devices:\n",
    );
    for (i, d) in outputs.iter().enumerate() {
        s.push_str(&devices::line(i, &d.name, false));
        s.push('\n');
    }
    s
}

/// One running pipeline. Dropping it stops everything.
pub struct Session {
    shared: Arc<Shared>,
    /// Both streams stay here until `stop`: dropping them stops the callbacks.
    streams: Option<(cpal::Stream, cpal::Stream)>,
    worker: Option<std::thread::JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    input_ring: Arc<MonoRing>,
    source: Arc<OutputSource>,
    pub input_name: String,
    pub output_name: String,
    pub input_desc: String,
    pub output_desc: String,
    pub engine_name: &'static str,
    pub latency_ms: f32,
}

impl Session {
    /// Open both devices and start cleaning.
    pub fn start(
        layout: &Layout,
        settings: &Settings,
        targets: Targets,
        controls: Controls,
    ) -> Result<Session, String> {
        let in_plan = audio::plan_input(&targets.input.device)
            .map_err(|e| format!("{}: {e}", targets.input.name))?;
        let out_plan = audio::plan_output(&targets.output.device)
            .map_err(|e| format!("{}: {e}", targets.output.name))?;

        let engine = Engine::open(layout, settings)?;
        let engine_name = engine.engine_name();
        let latency_ms = engine.latency_ms();

        let bars = crate::meters::BARS;
        let shared = Arc::new(Shared {
            controls: Mutex::new(controls),
            levels: Mutex::new(Levels::with_bars(bars)),
        });

        let input_ring = MonoRing::new(4800);
        let output_ring = MonoRing::new(4800);
        let sink = CaptureSink::new(in_plan.channels, in_plan.rate, Arc::clone(&input_ring));
        let source = OutputSource::new(out_plan.channels, out_plan.rate, Arc::clone(&output_ring));

        let input_stream = audio::build_input(&targets.input.device, &in_plan, sink)?;
        let output_stream =
            audio::build_output(&targets.output.device, &out_plan, Arc::clone(&source))?;

        let stop = Arc::new(AtomicBool::new(false));
        let worker = {
            let stop = Arc::clone(&stop);
            let input_ring = Arc::clone(&input_ring);
            let output_ring = Arc::clone(&output_ring);
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("hushmic-engine".into())
                // The engine keeps its scratch on the stack and wants 1 MiB;
                // the rest is headroom for a debug build.
                .stack_size(8 * 1024 * 1024)
                .spawn(move || worker_loop(engine, stop, input_ring, output_ring, shared))
                .map_err(|e| format!("cannot start the engine thread: {e}"))?
        };

        // Either stream failing must take the worker with it: it holds the
        // model and would otherwise spin for the life of the process.
        if let Err(e) = audio::start(&input_stream, "microphone") {
            stop.store(true, Ordering::Release);
            let _ = worker.join();
            return Err(e);
        }
        if let Err(e) = audio::start(&output_stream, "output") {
            stop.store(true, Ordering::Release);
            let _ = worker.join();
            return Err(e);
        }

        Ok(Session {
            shared,
            streams: Some((input_stream, output_stream)),
            worker: Some(worker),
            stop,
            input_ring,
            source,
            input_name: targets.input.name,
            output_name: targets.output.name,
            input_desc: in_plan.describe(),
            output_desc: out_plan.describe(),
            engine_name,
            latency_ms,
        })
    }

    pub fn shared(&self) -> Arc<Shared> {
        Arc::clone(&self.shared)
    }

    pub fn levels(&self) -> Levels {
        self.shared.levels()
    }

    /// Samples the rings had to throw away, and gaps the render side padded.
    pub fn stats(&self) -> (u64, u64) {
        (self.input_ring.dropped(), self.source.underruns())
    }

    /// Stop and join. Idempotent, and also runs from `Drop`.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Drop the streams first: that ends the callbacks, so nothing can push
        // into a ring after the worker has gone.
        drop(self.streams.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The engine thread: whole hops in, cleaned and equalised hops out.
fn worker_loop(
    mut engine: Engine,
    stop: Arc<AtomicBool>,
    input_ring: Arc<MonoRing>,
    output_ring: Arc<MonoRing>,
    shared: Arc<Shared>,
) {
    let mut carry: Vec<f32> = Vec::with_capacity(HOP * 4);
    let mut hop = [0.0f32; HOP];
    let mut cleaned: Vec<f32> = Vec::with_capacity(HOP);
    let mut eq = shared.controls().eq;
    let mut applied_db = f32::NAN;
    let mut applied_hold: Option<bool> = None;
    let mut applied_mode: Option<Mode> = None;

    let mut in_meter = LevelMeter::new();
    let mut out_meter = LevelMeter::new();
    let mut in_spec = Spectrum::new(RATE as f32, 40.0, 16_000.0);
    let mut out_spec = Spectrum::new(RATE as f32, 40.0, 16_000.0);

    while !stop.load(Ordering::Acquire) {
        // Pick up UI changes. Cheap: one uncontended lock per hop.
        let controls = shared.controls();
        // NaN is the "nothing applied yet" sentinel, and never compares equal.
        if applied_db.is_nan() || (controls.attenuation_db - applied_db).abs() > 0.01 {
            engine.set_attenuation_limit_db(controls.attenuation_db);
            applied_db = controls.attenuation_db;
        }
        if applied_hold != Some(controls.voice_hold) {
            engine.set_voice_hold(controls.voice_hold);
            applied_hold = Some(controls.voice_hold);
        }
        let mode = controls.mode();
        if applied_mode != Some(mode) {
            engine.set_mode(mode);
            applied_mode = Some(mode);
        }
        if controls.eq.gains_db != eq.gains_db || controls.eq.enabled != eq.enabled {
            // Keep the filter state: a slider drag must not click.
            eq.set_gains(controls.eq.gains_db);
            eq.enabled = controls.eq.enabled;
        }

        if carry.len() < HOP {
            let want = HOP - carry.len();
            input_ring.pop_into(&mut carry, want);
            if carry.len() < HOP {
                // No full hop yet: sleep off the CPU, and keep the meters
                // moving so a silent microphone still shows as silent.
                std::thread::sleep(Duration::from_millis(2));
                publish(
                    &shared,
                    &in_meter,
                    &out_meter,
                    &in_spec,
                    &out_spec,
                    &input_ring,
                );
                continue;
            }
        }
        hop.copy_from_slice(&carry[..HOP]);
        carry.drain(..HOP);

        in_meter.push(&hop);
        in_spec.push(&hop);

        cleaned.clear();
        cleaned.extend_from_slice(engine.process(&hop));
        if let Some(err) = engine.take_error() {
            let mut levels = shared.levels.lock().unwrap_or_else(|e| e.into_inner());
            levels.engine_error = Some(err);
        }

        if !cleaned.is_empty() {
            eq.process(&mut cleaned);
            out_meter.push(&cleaned);
            out_spec.push(&cleaned);
            output_ring.push(&cleaned);
        }

        publish(
            &shared,
            &in_meter,
            &out_meter,
            &in_spec,
            &out_spec,
            &input_ring,
        );
    }
}

/// Copy the meters into the shared snapshot the UI reads.
fn publish(
    shared: &Shared,
    in_meter: &LevelMeter,
    out_meter: &LevelMeter,
    in_spec: &Spectrum,
    out_spec: &Spectrum,
    input_ring: &MonoRing,
) {
    let mut levels = shared.levels.lock().unwrap_or_else(|e| e.into_inner());
    levels.input_rms_db = in_meter.rms_db();
    levels.input_peak_db = in_meter.peak_db();
    levels.input_hold_db = in_meter.hold_db();
    levels.output_rms_db = out_meter.rms_db();
    levels.output_peak_db = out_meter.peak_db();
    levels.output_hold_db = out_meter.hold_db();
    let bars = in_spec.bars();
    if levels.input_bars.len() == bars.len() {
        levels.input_bars.copy_from_slice(bars);
    }
    let out_bars = out_spec.bars();
    if levels.output_bars.len() == out_bars.len() {
        levels.output_bars.copy_from_slice(out_bars);
    }
    levels.dropped = input_ring.dropped();
}
