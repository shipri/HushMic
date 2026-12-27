//! `hushmic run`: microphone in, cleaned voice into the virtual cable.
//!
//! The pipeline itself lives in [`crate::live`], because the window runs the
//! same one. This module is the command line's share of it: pick the devices,
//! start a session, print what is running, and wait for Ctrl-C.

pub use crate::live::{pick, no_cable, not_found, Targets};

use crate::config::{self, Config};
use crate::engine::Settings;
use crate::live::{Controls, Session};
use crate::paths::Layout;

/// Run the live pipeline until Ctrl-C.
pub fn run(cfg: &Config, layout: &Layout, settings: &Settings, targets: Targets) -> Result<(), String> {
    let controls = Controls::from_config(cfg);
    let mut session = Session::start(layout, settings, targets, controls)?;

    println!("hushmic - cleaning your microphone");
    println!(
        "  microphone  {}  ({})",
        session.input_name, session.input_desc
    );
    println!(
        "  output      {}  ({})",
        session.output_name, session.output_desc
    );
    println!(
        "  engine      {} - {:.0} ms",
        session.engine_name, session.latency_ms
    );
    println!(
        "  strength    {} ({} dB)",
        config::strength_label(cfg.attenuation_db.unwrap_or(config::STRENGTH_STRONG_DB)),
        cfg.attenuation_db.unwrap_or(config::STRENGTH_STRONG_DB) as i32
    );
    let eq = &controls.eq;
    if eq.is_bypassed() {
        println!("  equaliser   off");
    } else if eq.is_flat() {
        println!("  equaliser   on, flat");
    } else {
        println!("  equaliser   on, not flat");
    }
    println!("Press Ctrl-C to stop. `hushmic` with no arguments opens the window.");

    let (tx, rx) = std::sync::mpsc::channel();
    ctrlc::set_handler(move || {
        let _ = tx.send(());
    })
    .map_err(|e| format!("cannot watch for Ctrl-C: {e}"))?;
    // A closed channel means the handler was replaced (another library in the
    // process); treat it as a stop request rather than spinning.
    let _ = rx.recv();

    let (dropped, underruns) = session.stats();
    session.stop();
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
