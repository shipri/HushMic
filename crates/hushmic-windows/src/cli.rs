//! Argument parsing, by hand: the Linux build's command words, minus the ones
//! that talk to PipeWire.
//!
//! Kept dependency-free on purpose - the whole program is one binary that
//! ships in a zip, and a grammar of six commands does not need a parser
//! crate to disagree with it.

use crate::paths::ModelKind;
use hushmic_denoiser::Mode;
use std::path::PathBuf;

pub const HELP: &str = "\
hushmic - removes keyboard, fan and background noise from your voice.

USAGE:
    hushmic [COMMAND] [OPTIONS]

COMMANDS:
    gui                 Open the window. This is the default when no command
                        is given, and what double-clicking hushmic.exe does.
    run                 Clean your microphone with no window, into a virtual
                        cable, until Ctrl-C.
    devices             List the microphones and playback devices Windows has.
    clean IN OUT        Clean a WAV file (48 kHz mono float WAV out).
    doctor              Print what this computer has and whether HushMic can
                        use it. Nothing is recorded or played.
    selftest            Run the engine on a synthetic signal: no microphone,
                        no cable, no sound card needed.
    init                Write a settings file with today's defaults.
    help                This text. `hushmic --version` prints the version.

OPTIONS:
    --input NAME        Microphone to use: part of its name, e.g. \"USB\".
    --output NAME       Playback device to feed, e.g. \"CABLE Input\".
    --model BEST|LIGHT  best: dpdfnet8, the Linux app's model (default).
                        light: dpdfnet2, about half the CPU.
    --attenuation DB    Quiet-limit in dB for everything that is not your
                        voice: 0 hears everything, 6 Gentle, 12 Medium,
                        24 Strong (default), 100 Maximum.
    --voice-hold        Keep voices farther from the microphone out.
    --no-voice-hold     Turn that off again.
    --mute              Start muted (the engine still runs; the cable is
                        silent). --bypass starts on your raw voice.
    --config PATH       Use this settings file instead of the default one.
    --portable          With init: write the settings beside hushmic.exe.
    --gui-smoke N       Close the window after N frames, so a script can prove
                        it opens. Not meant for people.
    -h, --help          This text.
    -V, --version       The version.

WINDOWS NOTES (this is the 1.1.0 port, not the Linux app):
  * HushMic cannot make a microphone by itself on Windows, so it plays your
    cleaned voice into a virtual cable: install VB-CABLE (free, vb-audio.com)
    and pick CABLE Output in Zoom, Meet, Teams, Discord or OBS.
  * Only WAV files can be cleaned so far; the Linux app also takes MP3, M4A,
    FLAC, Opus, OGG and video.
  * `hushmic run` is the same pipeline as the window, with nobody to move the
    sliders: for scripts, shortcuts and login tasks.
";

/// Which command to run.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Gui,
    Run,
    Devices,
    Clean,
    Doctor,
    Selftest,
    Init,
    Help,
    Version,
}

/// Everything a command may be told on the command line.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub input: Option<String>,
    pub output: Option<String>,
    pub model: Option<ModelKind>,
    pub attenuation_db: Option<f32>,
    pub voice_hold: Option<bool>,
    pub mode: Option<Mode>,
    pub config: Option<PathBuf>,
    pub portable: bool,
    /// `--gui-smoke N`: the window closes itself after N frames.
    pub gui_smoke: Option<u32>,
}

#[derive(Debug)]
pub struct Cli {
    pub command: Command,
    pub options: Options,
    /// Arguments after the command word (`clean`'s two paths).
    pub positional: Vec<String>,
}

fn take_value(
    key: &str,
    inline: Option<String>,
    argv: &[String],
    i: &mut usize,
) -> Result<String, String> {
    if let Some(v) = inline {
        return Ok(v);
    }
    *i += 1;
    argv.get(*i)
        .cloned()
        .ok_or_else(|| format!("--{key} needs a value after it"))
}

/// Parse `std::env::args().skip(1)`.
pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Cli, String> {
    let argv: Vec<String> = args.into_iter().collect();
    let mut command: Option<Command> = None;
    let mut options = Options::default();
    let mut positional: Vec<String> = Vec::new();

    let mut i = 0;
    while i < argv.len() {
        let arg = argv[i].clone();
        if let Some(rest) = arg.strip_prefix("--") {
            let (key, inline) = match rest.split_once('=') {
                Some((k, v)) => (k, Some(v.to_string())),
                None => (rest, None),
            };
            match key {
                "help" => {
                    return Ok(Cli {
                        command: Command::Help,
                        options,
                        positional,
                    })
                }
                "version" => {
                    return Ok(Cli {
                        command: Command::Version,
                        options,
                        positional,
                    })
                }
                "input" => options.input = Some(take_value("input", inline, &argv, &mut i)?),
                "output" => options.output = Some(take_value("output", inline, &argv, &mut i)?),
                "config" => {
                    options.config = Some(PathBuf::from(take_value("config", inline, &argv, &mut i)?))
                }
                "model" => {
                    let v = take_value("model", inline, &argv, &mut i)?;
                    options.model = Some(
                        ModelKind::parse(&v)
                            .ok_or_else(|| format!("--model takes best or light, not \"{v}\""))?,
                    );
                }
                "attenuation" => {
                    let v = take_value("attenuation", inline, &argv, &mut i)?;
                    let db: f32 = v
                        .parse()
                        .map_err(|_| format!("--attenuation takes a number of dB, not \"{v}\""))?;
                    // The denoiser's limit is a positive dB cap: 0 is no
                    // suppression, 100 is none at all.
                    if !(0.0..=100.0).contains(&db) {
                        return Err(format!(
                            "--attenuation must be between 0 and 100 dB, not {db}"
                        ));
                    }
                    options.attenuation_db = Some(db);
                }
                "voice-hold" => options.voice_hold = Some(true),
                "no-voice-hold" => options.voice_hold = Some(false),
                "mute" => options.mode = Some(Mode::Mute),
                "bypass" => options.mode = Some(Mode::Bypass),
                "portable" => options.portable = true,
                "gui-smoke" => {
                    let v = take_value("gui-smoke", inline, &argv, &mut i)?;
                    let frames: u32 = v
                        .parse()
                        .map_err(|_| format!("--gui-smoke takes a frame count, not \"{v}\""))?;
                    if frames == 0 {
                        return Err("--gui-smoke needs at least one frame".to_string());
                    }
                    options.gui_smoke = Some(frames);
                }
                _ => return Err(format!("unknown option --{key} (try `hushmic --help`)")),
            }
        } else if arg == "-h" {
            return Ok(Cli {
                command: Command::Help,
                options,
                positional,
            });
        } else if arg == "-V" {
            return Ok(Cli {
                command: Command::Version,
                options,
                positional,
            });
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(format!("unknown option {arg} (try `hushmic --help`)"));
        } else if command.is_none() {
            command = Some(match arg.as_str() {
                "gui" | "window" => Command::Gui,
                "run" => Command::Run,
                "devices" => Command::Devices,
                "clean" => Command::Clean,
                "doctor" => Command::Doctor,
                "selftest" => Command::Selftest,
                "init" => Command::Init,
                "help" => Command::Help,
                "version" => Command::Version,
                other => {
                    return Err(format!(
                        "unknown command \"{other}\" (try `hushmic --help`)"
                    ))
                }
            });
        } else {
            positional.push(arg);
        }
        i += 1;
    }

    // No arguments: the window, because that is what this program is for now.
    let command = command.unwrap_or(Command::Gui);
    match command {
        Command::Clean => {
            if positional.len() != 2 {
                return Err(
                    "clean needs an input and an output file: `hushmic clean in.wav out.wav`"
                        .to_string(),
                );
            }
        }
        Command::Help | Command::Version => {}
        _ => {
            if !positional.is_empty() {
                return Err(format!(
                    "unexpected argument \"{}\" (try `hushmic --help`)",
                    positional[0]
                ));
            }
        }
    }
    Ok(Cli {
        command,
        options,
        positional,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Cli {
        parse(list.iter().map(|s| s.to_string())).expect("parses")
    }

    fn err(list: &[&str]) -> String {
        parse(list.iter().map(|s| s.to_string())).expect_err("must fail")
    }

    #[test]
    fn no_arguments_opens_the_window() {
        assert_eq!(args(&[]).command, Command::Gui);
    }

    #[test]
    fn every_command_word_is_recognised() {
        for (word, expected) in [
            ("gui", Command::Gui),
            ("window", Command::Gui),
            ("run", Command::Run),
            ("devices", Command::Devices),
            ("doctor", Command::Doctor),
            ("selftest", Command::Selftest),
            ("init", Command::Init),
            ("help", Command::Help),
            ("version", Command::Version),
        ] {
            assert_eq!(args(&[word]).command, expected, "{word}");
        }
    }

    #[test]
    fn clean_takes_exactly_two_paths() {
        let cli = args(&["clean", "in.wav", "out.wav"]);
        assert_eq!(cli.command, Command::Clean);
        assert_eq!(cli.positional, vec!["in.wav", "out.wav"]);
        assert!(err(&["clean", "in.wav"]).contains("input and an output"));
        assert!(err(&["clean", "a", "b", "c"]).contains("input and an output"));
    }

    #[test]
    fn values_work_with_and_without_an_equals_sign() {
        assert_eq!(args(&["run", "--input", "USB"]).options.input.as_deref(), Some("USB"));
        assert_eq!(args(&["run", "--input=USB"]).options.input.as_deref(), Some("USB"));
        assert_eq!(
            args(&["--output", "CABLE Input", "run"])
                .options
                .output
                .as_deref(),
            Some("CABLE Input")
        );
    }

    #[test]
    fn a_missing_value_is_an_error_not_a_panic() {
        assert!(err(&["run", "--input"]).contains("needs a value"));
        assert!(err(&["--model"]).contains("needs a value"));
    }

    #[test]
    fn bad_values_name_the_option() {
        assert!(err(&["run", "--model", "medium"]).contains("best or light"));
        assert!(err(&["run", "--attenuation", "loud"]).contains("number of dB"));
        assert!(err(&["run", "--attenuation", "120"]).contains("between 0 and 100"));
        assert_eq!(
            args(&["run", "--attenuation", "24"]).options.attenuation_db,
            Some(24.0)
        );
        assert!(err(&["run", "--nonsense"]).contains("unknown option"));
        assert!(err(&["dance"]).contains("unknown command"));
    }

    #[test]
    fn modes_voice_hold_and_portable_are_flags() {
        let cli = args(&["run", "--mute", "--voice-hold", "--portable"]);
        assert_eq!(cli.options.mode, Some(Mode::Mute));
        assert_eq!(cli.options.voice_hold, Some(true));
        assert!(cli.options.portable);

        let cli = args(&["run", "--bypass", "--no-voice-hold"]);
        assert_eq!(cli.options.mode, Some(Mode::Bypass));
        assert_eq!(cli.options.voice_hold, Some(false));
    }

    #[test]
    fn help_and_version_short_circuit_everything_after_them() {
        assert_eq!(args(&["run", "--help"]).command, Command::Help);
        assert_eq!(args(&["-V"]).command, Command::Version);
        assert_eq!(args(&["clean", "--help"]).command, Command::Help);
    }

    #[test]
    fn the_gui_smoke_flag_counts_frames() {
        assert_eq!(args(&["--gui-smoke", "30"]).options.gui_smoke, Some(30));
        assert_eq!(
            args(&["gui", "--gui-smoke=5"]).options.gui_smoke,
            Some(5)
        );
        assert!(err(&["--gui-smoke", "0"]).contains("at least one frame"));
        assert!(err(&["--gui-smoke", "soon"]).contains("frame count"));
    }

    #[test]
    fn a_stray_argument_is_rejected() {
        assert!(err(&["run", "extra"]).contains("unexpected argument"));
        assert!(err(&["doctor", "extra"]).contains("unexpected argument"));
    }
}
