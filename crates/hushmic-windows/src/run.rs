//! `hushmic run`: microphone in, cleaned voice into the virtual cable.
//!
//! Three threads, no shared state beyond the two rings:
//!
//! * WASAPI's capture callback -> `CaptureSink` -> 48 kHz mono ring
//! * this program's worker -> the engine, one 10 ms hop at a time -> ring
//! * WASAPI's render callback <- `OutputSource` <- that ring
//!
//! The worker is deliberately not the audio callback: ONNX Runtime's first
//! inference on a cold model takes far longer than one callback deadline, and
//! a slow callback is a glitch in every program using the microphone.

use crate::audio::{self, CaptureSink, MonoRing, OutputSource};
use crate::config::Config;
use crate::devices::{self, NamedDevice};
use crate::engine::{Engine, Settings};
use crate::paths::Layout;
use hushmic_denoiser::HOP;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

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

    // Playing into the microphone's own endpoint would be a feedback loop.
    if input.name == output.name {
        return Err(format!(
            "{} is both the microphone and the output - pick another output \
             (`hushmic devices` lists them)",
            output.name
        ));
    }
    Ok(Targets { input, output })
}

fn not_found(what: &str, needle: &str, list: &[NamedDevice]) -> String {
    let mut s = format!("no {what} with \"{needle}\" in its name. Windows has:\n");
    for (i, d) in list.iter().enumerate() {
        s.push_str(&devices::line(i, &d.name, false));
        s.push('\n');
    }
    s
}

fn no_cable(outputs: &[NamedDevice]) -> String {
    let mut s = String::from(
        "no virtual cable found: HushMic needs one to reach your apps.\n\
         Install VB-CABLE (free, from vb-audio.com), restart Windows if its setup \
         asks, then run this again. Or name the device to play into with \
         `--output`.\n\
         Windows' playback devices:\n",
    );
    for (i, d) in outputs.iter().enumerate() {
        s.push_str(&devices::line(i, &d.name, false));
        s.push('\n');
    }
    s
}

/// Run the live pipeline until Ctrl-C.
pub fn run(
    layout: &Layout,
    settings: &Settings,
    targets: Targets,
) -> Result<(), String> {
    let in_plan = audio::plan_input(&targets.input.device)
        .map_err(|e| format!("{}: {e}", targets.input.name))?;
    let out_plan = audio::plan_output(&targets.output.device)
        .map_err(|e| format!("{}: {e}", targets.output.name))?;

    let engine = Engine::open(layout, settings)?;
    println!("hushmic - cleaning your microphone");
    println!("  microphone  {}  ({})", targets.input.name, in_plan.describe());
    println!("  output      {}  ({})", targets.output.name, out_plan.describe());
    println!(
        "  engine      {} - {} - {:.0} ms",
        engine.engine_name(),
        engine
            .model_path()
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        engine.latency_ms()
    );
    println!("Press Ctrl-C to stop.");

    let input_ring = MonoRing::new(4800);
    let output_ring = MonoRing::new(4800);
    let sink = CaptureSink::new(in_plan.channels, in_plan.rate, Arc::clone(&input_ring));
    let source = OutputSource::new(out_plan.channels, out_plan.rate, Arc::clone(&output_ring));

    let input_stream = audio::build_input(&targets.input.device, &in_plan, sink)?;
    let output_stream = audio::build_output(&targets.output.device, &out_plan, Arc::clone(&source))?;

    let stop = Arc::new(AtomicBool::new(false));
    let worker = {
        let stop = Arc::clone(&stop);
        let input_ring = Arc::clone(&input_ring);
        let output_ring = Arc::clone(&output_ring);
        std::thread::Builder::new()
            .name("hushmic-engine".into())
            // The engine keeps its scratch on the stack and wants 1 MiB; the
            // rest is headroom for a debug build.
            .stack_size(8 * 1024 * 1024)
            .spawn(move || worker_loop(engine, stop, input_ring, output_ring))
            .map_err(|e| format!("cannot start the engine thread: {e}"))?
    };

    audio::start(&input_stream, "microphone")?;
    if let Err(e) = audio::start(&output_stream, "output") {
        // Nothing is listening: report it, but still shut down cleanly.
        stop.store(true, Ordering::Release);
        let _ = worker.join();
        return Err(e);
    }

    let (tx, rx) = std::sync::mpsc::channel();
    ctrlc::set_handler(move || {
        let _ = tx.send(());
    })
    .map_err(|e| format!("cannot watch for Ctrl-C: {e}"))?;
    // A closed channel means the handler was replaced (another library in the
    // process); treat it as a stop request rather than spinning.
    let _ = rx.recv();

    stop.store(true, Ordering::Release);
    drop(input_stream);
    drop(output_stream);
    worker
        .join()
        .map_err(|_| "the engine thread panicked".to_string())?;

    let dropped = input_ring.dropped();
    let underruns = source.underruns();
    println!("Stopped.");
    if dropped > 0 || underruns > 0 {
        println!(
            "  {} audio samples dropped, {} gaps in the output",
            dropped, underruns
        );
        if dropped > 48_000 {
            println!(
                "  That is more than a second of audio: the machine cannot keep up \
                 with this model. Try `--model light`."
            );
        }
    }
    Ok(())
}

/// The engine thread: whole hops in, whole hops out.
fn worker_loop(
    mut engine: Engine,
    stop: Arc<AtomicBool>,
    input_ring: Arc<MonoRing>,
    output_ring: Arc<MonoRing>,
) {
    let mut carry: Vec<f32> = Vec::with_capacity(HOP * 4);
    let mut hop = vec![0.0f32; HOP];
    while !stop.load(Ordering::Acquire) {
        if carry.len() < HOP {
            // Read the length first: `&mut carry` and `carry.len()` in one call
            // would borrow it twice.
            let want = HOP - carry.len();
            input_ring.pop_into(&mut carry, want);
            if carry.len() < HOP {
                // No full hop yet. Sleeping keeps the thread off the CPU;
                // the ring is the buffer, not this loop's timing.
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
        }
        hop.copy_from_slice(&carry[..HOP]);
        carry.drain(..HOP);
        let cleaned = engine.process(&hop);
        if !cleaned.is_empty() {
            output_ring.push(cleaned);
        }
        if let Some(err) = engine.take_error() {
            eprintln!("hushmic: the engine failed on one hop: {err}");
        }
    }
}
