# hushmic-windows

The Windows port of HushMic: DPDFNet noise suppression for a microphone, in a
portable zip. User-facing documentation is [docs/windows.md](../../docs/windows.md);
this file is for whoever works on the code.

## Why a separate crate

The Linux app is PipeWire, Wayland, egui and a LADSPA plugin. None of that
builds on Windows, and none of it should be made to: `cargo build --workspace`
on a Linux runner must keep meaning exactly what it meant before this port
existed.

So this crate is **its own workspace** (the empty `[workspace]` table below the
package, and `exclude` in the root `Cargo.toml`). The Linux workspace never
resolves it, so no ALSA headers appear in Linux CI, no `Cargo.lock` churn, no
Windows-only dependency at all. It depends on `../hushmic-denoiser` by path,
which is a member of the root workspace — that is fine: a path dependency may
belong to another workspace.

## Building and running

Windows (MSVC), Rust 1.88 or newer:

```powershell
# from the repository root
.\packaging\windows\build.ps1          # models + ONNX Runtime + exe + zip
.\packaging\windows\test-portable.ps1  # unpacks the zip and runs it
```

Faster inner loop, once the assets from `.build-tools` and `assets\models` are
in place:

```powershell
cargo run --manifest-path crates\hushmic-windows\Cargo.toml -- selftest
```

`selftest` is the one to use on a build machine: it runs the model on a
synthetic signal, needs no audio hardware, and exits non-zero when the noise
does not drop.

There is no way to build this on Linux — cpal's WASAPI backend and the MSVC
toolchain are the point — which is why
[.github/workflows/windows.yml](../../.github/workflows/windows.yml) compiles
it on a Windows runner for every change that touches it.

## What the program is made of

```text
src/main.rs      command dispatch, exit codes (0 fine, 1 found a problem, 2 could not run)
src/cli.rs       the command words and options, parsed by hand (no dependency)
src/paths.rs     portable layout: where the exe, assets, DLL and config are
src/config.rs    hushmic.toml (portable: beside the exe)
src/devices.rs   WASAPI endpoint enumeration and name matching
src/audio.rs     the 48 kHz mono contract: downmix, resample, rings, stream building
src/engine.rs    hushmic-denoiser on ONNX Runtime, hop feeding, whole-buffer cleaning
src/live.rs      the running pipeline: capture -> worker -> engine -> EQ -> cable,
                 with the controls and meters the window and `run` share
src/run.rs       `hushmic run`: that pipeline with no window, until Ctrl-C
src/eq.rs        the ten-band equaliser (RBJ peaking biquads, five presets)
src/meters.rs    levels with VU ballistics and the spectrum (rustfft)
src/gui.rs       the window: strength, equaliser, meters, settings (eframe/egui)
src/console.rs   hides the console window when it is only in the way
src/clean.rs     WAV in, WAV out
src/selftest.rs  synthetic signal, measured in dBFS (what CI runs)
src/doctor.rs    the report to attach to a bug report
```

### The three decisions worth knowing

**The engine is fed hops, not callbacks.** WASAPI hands over buffers of
whatever size the audio engine chose; `hushmic-denoiser` wants 48 kHz mono and
thinks in 10 ms hops. The capture callback only converts (downmix, resample)
and pushes into a bounded ring; a worker thread takes whole hops out of it, runs
inference, and pushes the cleaned hops into a second ring the render callback
drains. ONNX Runtime's first inference on a cold model takes far longer than a
callback deadline, and a slow audio callback is a glitch in every program
using the device.

**The two clocks drift, so the rings decide.** The microphone's clock and the
cable's clock are not the same clock. A full ring drops its oldest samples
(late audio loses, the wall clock wins), an empty one becomes silence, and both
counters end up in `run`'s farewell line and in `doctor`. That is also why the
resampler carries its fractional position across buffers: a discontinuity at a
buffer boundary is a click.

**Always ONNX Runtime.** `hushmic-denoiser`'s other engine (`native`) is the
DPDFNet authors' C runtime, which its `build.rs` compiles with GCC for x86-64
Linux; on MSVC that feature is not even built. So `Engine::engine_name` says
`onnx` and there is nothing to choose. The cost is real — roughly twice the CPU
per hop of the native engine — and it is written down in
[docs/windows.md](../../docs/windows.md) rather than hidden.

## Tests

`cargo test` runs the unit tests: the resampler (identity, up/down, continuity
across buffer splits, tiny buffers), ring overflow, the output path's silence
on underrun, CLI parsing, config round-trip, device-name matching, and
`clean`'s WAV path.

The WAV test loads the real model, so it **skips** when no `assets\models`
sits next to the test binary. CI sets `HUSHMIC_MODEL_PATH` and `ORT_DYLIB_PATH`
at the unpacked zip, which is what makes it run for real instead of skipping:
a green CI run must mean the engine actually loaded, not that every asset test
quietly opted out.

## Style

Same as the Linux crates: ASCII in user-visible output (Windows consoles still
default to OEM code pages, so UTF-8 typography arrives as mojibake unless the
codepage is changed, and this program does not change the user's console),
`//!` module docs that explain *why*, and no dependency that a std type can
replace.
