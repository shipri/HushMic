//! HushMic for Windows: the port of the Linux app's engine, its window, its
//! noise suppression and its virtual microphone, without PipeWire.
//!
//! What is here, in one place, so nobody has to guess:
//!
//! * `gui`     the window: strength, equaliser, levels and settings
//! * `run`     the same pipeline with no window: microphone -> DPDFNet ->
//!             a virtual cable (VB-CABLE), until Ctrl-C
//! * `clean`   a WAV file through the same engine
//! * `doctor`  what this machine has and whether it works
//! * `selftest` the engine on a synthetic signal (this is what CI runs)
//!
//! What is not here yet: the tray icon, "clean a file" for anything but WAV,
//! and the translations. The Linux build has them.

mod audio;
mod clean;
mod cli;
mod config;
mod console;
mod devices;
mod doctor;
mod engine;
mod eq;
mod gui;
mod live;
mod meters;
mod paths;
mod run;
mod selftest;

use cli::{Command, Options};
use config::Config;
use engine::Settings;
use hushmic_denoiser::Mode;
use paths::Layout;
use std::path::PathBuf;
use std::process::ExitCode;

/// Exit codes: 0 fine, 1 the program ran and found a problem (`doctor`,
/// `selftest`), 2 it could not run at all (bad arguments, missing files).
const COULD_NOT_RUN: u8 = 2;

fn main() -> ExitCode {
    match real_main() {
        Ok(code) => code,
        Err(message) => {
            eprintln!("hushmic: {message}");
            ExitCode::from(COULD_NOT_RUN)
        }
    }
}

fn real_main() -> Result<ExitCode, String> {
    let cli = cli::parse(std::env::args().skip(1))?;

    // These two must work on a machine where nothing else does: no assets, no
    // config, no sound card.
    match cli.command {
        Command::Help => {
            print!("{}", cli::HELP);
            return Ok(ExitCode::SUCCESS);
        }
        Command::Version => {
            println!(
                "hushmic {} (Windows, {})",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::ARCH
            );
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }

    // The window is the default; a console left over from a double-click is
    // just a black rectangle next to it.
    if cli.command == Command::Gui {
        console::hide_own();
    }

    let layout = Layout::discover()?;
    let config_path = match &cli.options.config {
        Some(path) => path.clone(),
        None => layout.config_file()?,
    };
    let mut cfg = Config::load(&config_path)?;
    apply_options(&mut cfg, &cli.options);
    let mode = cli.options.mode.unwrap_or(Mode::Process);
    let settings = Settings::from_config(&cfg, mode);

    match cli.command {
        Command::Devices => {
            devices::print_all();
            Ok(ExitCode::SUCCESS)
        }
        Command::Doctor => Ok(if doctor::run(&layout, &cfg) == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }),
        Command::Selftest => {
            let report = selftest::run(&layout, &settings)?;
            Ok(if selftest::report_and_pass(&report) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        Command::Clean => {
            let input = PathBuf::from(&cli.positional[0]);
            let output = PathBuf::from(&cli.positional[1]);
            let summary = clean::clean_file(&layout, &settings, &input, &output)?;
            println!(
                "cleaned {} -> {}",
                input.display(),
                output.display()
            );
            println!(
                "  {:.1} s - {} - {:.0} ms latency - peak {:.1} dBFS - 48 kHz mono float WAV",
                summary.seconds,
                summary.engine_name,
                summary.engine_ms,
                20.0 * summary.peak_out.max(1e-6).log10()
            );
            Ok(ExitCode::SUCCESS)
        }
        Command::Init => {
            let path = if cli.options.portable {
                layout.root().join("hushmic.toml")
            } else {
                config_path.clone()
            };
            if path.exists() {
                println!("{} already exists; left as it is", path.display());
                return Ok(ExitCode::SUCCESS);
            }
            cfg.save(&path)?;
            println!("wrote {}", path.display());
            if cli.options.portable {
                println!(
                    "  the settings live beside hushmic.exe now: copy the folder \
                     and the settings go with it"
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Gui => {
            gui::run(layout, config_path, cfg, cli.options.gui_smoke)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Run => {
            let targets = run::pick(
                &cfg,
                cli.options.input.as_deref(),
                cli.options.output.as_deref(),
            )?;
            run::run(&cfg, &layout, &settings, targets)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Help | Command::Version => unreachable!("handled above"),
    }
}

/// The command line wins over the file, which wins over the defaults.
fn apply_options(cfg: &mut Config, opts: &Options) {
    if let Some(v) = &opts.input {
        cfg.input = Some(v.clone());
    }
    if let Some(v) = &opts.output {
        cfg.output = Some(v.clone());
    }
    if let Some(model) = opts.model {
        cfg.model = Some(model.name().to_string());
    }
    if let Some(db) = opts.attenuation_db {
        cfg.attenuation_db = Some(db);
    }
    if let Some(hold) = opts.voice_hold {
        cfg.voice_hold = Some(hold);
    }
}
