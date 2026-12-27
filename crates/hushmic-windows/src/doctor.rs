//! `hushmic doctor`: what this computer has, and whether HushMic can use it.
//!
//! The Linux build prints a report to attach to a bug report; this is the
//! same idea for the Windows port: no audio is played, and every line answers
//! a question a user would otherwise ask on an issue tracker.

use crate::config::Config;
use crate::devices;
use crate::engine::{self, Settings};
use crate::paths::Layout;
use hushmic_denoiser::Mode;

fn file_size(path: &std::path::Path) -> String {
    match std::fs::metadata(path) {
        Ok(m) => format!("{:.1} MB", m.len() as f64 / (1024.0 * 1024.0)),
        Err(_) => "size unknown".to_string(),
    }
}

/// Print the report; the exit code is 0 when the engine runs.
pub fn run(layout: &Layout, cfg: &Config) -> i32 {
    let mut problems: Vec<String> = Vec::new();

    println!("HushMic {} for Windows", env!("CARGO_PKG_VERSION"));
    println!("  exe          {}", std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "?".into()));
    println!(
        "  portable     {}",
        if layout.portable() {
            "yes (portable.txt beside the exe; settings stay in this folder)"
        } else {
            "no (settings in %APPDATA%)"
        }
    );
    println!("  config       {}", Config::describe_path(layout));

    // --- engine ---
    println!("\nEngine");
    let model = cfg.model_kind();
    match layout.model(model) {
        Ok(path) => println!(
            "  model        {} ({})",
            path.display(),
            file_size(&path)
        ),
        Err(e) => problems.push(e),
    }
    match layout.onnxruntime() {
        Some(path) => println!("  runtime      {}", path.display()),
        None => println!("  runtime      Windows' own search path (onnxruntime.dll not beside the exe)"),
    }
    let settings = Settings::from_config(cfg, Mode::Process);
    match engine::timed_open(layout, &settings) {
        Ok((engine, load_secs)) => {
            println!(
                "  loaded       {} - {:.0} ms latency - {:.2} s to load",
                engine.engine_name(),
                engine.latency_ms(),
                load_secs
            );
        }
        Err(e) => {
            println!("  loaded       no - the engine does not run");
            problems.push(e);
        }
    }

    // --- devices ---
    println!("\nSound devices");
    match devices::inputs() {
        Ok(list) => {
            let default = devices::default_input().ok().map(|d| d.name);
            println!("  microphones  {}", list.len());
            for (i, d) in list.iter().enumerate() {
                let is_default = default.as_deref() == Some(d.name.as_str());
                println!("{}", devices::line(i, &d.name, is_default));
            }
            if list.is_empty() {
                problems.push(
                    "Windows reports no microphone (Settings > System > Sound > Input)".into(),
                );
            }
        }
        Err(e) => problems.push(e),
    }
    match devices::outputs() {
        Ok(list) => {
            let default = devices::default_output().ok().map(|d| d.name);
            println!("  playback     {}", list.len());
            for (i, d) in list.iter().enumerate() {
                let is_default = default.as_deref() == Some(d.name.as_str());
                println!("{}", devices::line(i, &d.name, is_default));
            }
            match devices::find_cable(&list) {
                Some(cable) => println!("  virtual cable  {}", cable.name),
                None => problems.push(
                    "no virtual cable: install VB-CABLE so your apps can pick HushMic up \
                     (the Linux build makes its own microphone; Windows needs one)"
                        .into(),
                ),
            }
        }
        Err(e) => problems.push(e),
    }

    // --- verdict ---
    println!("\nVerdict");
    if problems.is_empty() {
        println!("  no problem found - `hushmic run` can clean your microphone");
        println!("  (pick the cable's CABLE Output in your app, not in Windows' default)");
        0
    } else {
        for p in &problems {
            println!("  - {p}");
        }
        println!(
            "  {} problem{}",
            problems.len(),
            if problems.len() == 1 { "" } else { "s" }
        );
        if problems.iter().any(|p| p.contains("virtual cable")) {
            // A missing cable still allows `clean` and `selftest`, which is
            // worth saying: the engine may be perfectly fine.
            println!("  the engine and `clean` still work without a cable");
        }
        1
    }
}
