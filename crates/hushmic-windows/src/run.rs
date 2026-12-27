//! `hushmic run`: microphone in, cleaned voice into the virtual cable.
//!
//! The pipeline itself lives in [`crate::live`], because the window runs the
//! same one. This module is the command line's share of it: pick the devices,
//! start a session, print what is running, and wait for Ctrl-C.

pub use crate::live::{no_cable, not_found, pick, Targets};

use crate::config::{self, Config};
use crate::engine::Settings;
use crate::live::{Controls, Session};
use crate::paths::Layout;

/// Run the live pipeline until Ctrl-C.
pub fn run(
    cfg: &Config,
    layout: &Layout,
    settings: &Settings,
    targets: Targets,
) -> Result<(), String> {
    let controls = Controls::from_config(cfg);
    // Read the controls into words before they go into the session: the
    // session owns them from then on, and only it can change them.
    let strength_db = cfg.attenuation_db.unwrap_or(config::STRENGTH_STRONG_DB);
    let strength = format!(
        "{} ({} dB)",
        config::strength_label(strength_db),
        strength_db as i32
    );
    let equaliser = if controls.eq.is_bypassed() {
        "off"
    } else if controls.eq.is_flat() {
        "on, flat"
    } else {
        "on, not flat"
    };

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
    println!("  strength    {strength}");
    println!("  equaliser   {equaliser}");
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
