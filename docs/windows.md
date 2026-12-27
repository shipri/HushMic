# HushMic on Windows

HushMic was a Linux application, and the Linux version is still the reference:
PipeWire for the audio, a window, a tray icon, and every format ffmpeg can read.
This page covers the **Windows port**, which is younger and smaller, and says
exactly where the differences are.

Start with the caveat, because it sets expectations for everything below:

> The Windows port is at the stage where **the window, the engine, the live
> microphone and WAV file cleaning work**. It is a portable zip with no
> installer and no admin rights: a window with a strength control, a ten-band
> equaliser, level meters and settings. It still has no tray icon and no USB
> microphone driver of its own, and it cleans WAV files only. If you want the
> finished product today, run Linux; if you want your microphone cleaned on
> Windows, this works.

## Install

There is nothing to install. The zip is the whole program.

1. Download `hushmic-<version>-windows-x86_64.zip` from the
   [releases](https://github.com/Fovty/hushmic/releases) (`sha256sums-windows.txt`
   sits next to it) and unpack it anywhere; your Desktop is fine.
2. Install [VB-CABLE](https://vb-audio.com/Cable/) (free). Run
   `VBCABLE_Setup_x64.exe` as administrator. If the setup asks for a restart,
   it can wait.
3. Run `hushmic.exe`: a window opens, and HushMic starts cleaning straight
   away. (From a terminal, `hushmic.exe` with no arguments opens the same
   window; `hushmic.exe run` runs with no window at all, which is what a
   script or a login task wants.)

4. In Zoom, Google Meet, Teams, Discord, OBS or your browser, pick
   **CABLE Output (VB-Audio Virtual Cable)** as the microphone.

Keep the folder: `hushmic.toml` (your settings) lives in it, because the zip
ships `portable.txt`. Delete the folder and every trace is gone; nothing is
written to the registry, no service is installed, nothing starts with Windows.

## The window

One window, three pages, and nothing that needs a manual.

**Live** is what a call needs:

* **Strength**, the same five steps as the Linux app's tray menu: *Off* (apps
  hear the raw microphone), *Gentle* (6 dB), *Medium* (12 dB), *Strong* (24 dB,
  the default) and *Maximum* (100 dB: the pauses go silent too). A step is a
  cap on how far everything that is not your voice may drop, so the same
  setting behaves the same way whatever the room is doing.
* **Mute** and **Bypass**. Mute sends silence; bypass sends your raw voice. The
  engine keeps running either way, so flipping back is instant.
* **Meters**: the microphone and the cable, each with a spectrum and a level bar
  with a peak-hold marker. They are what tells you whether Windows is picking
  up the right microphone at a sane level.

**Equaliser** is ten bands (31 Hz to 16 kHz, ±12 dB) with five presets —
Flat, Voice, Warm, Broadcast, Laptop mic. Drag a band off a preset and the
dropdown says *Custom*. The filter keeps its state while you drag, so moving a
slider does not click.

**Settings** is everything else: the microphone and output device, Best
(DPDFNet 8) or Light (DPDFNet 2) model, the voice-hold switch for keeping
voices farther from the microphone out, a dark or light window, and where this
copy and its files are. *Restore defaults* puts the settings back.

Every change is saved to `hushmic.toml` a second after you stop dragging, so
the next start is the same as the last one. The window talks to the audio
through one pipeline: a slow frame cannot glitch the microphone, and closing the
window stops it.

### Why a virtual cable at all

On Linux, HushMic can create a microphone out of nothing: it runs a PipeWire
filter chain and a node appears. Windows does not allow that from a normal
program. A program needs either a signed kernel driver of its own (the port
does not have one yet) or somebody else's virtual audio device to play into.
So the port plays your cleaned voice into VB-CABLE, and your apps record from
the other end of it.

The visible consequence: **in Windows' own sound settings, do not set the
default microphone to the cable.** Windows' default microphone should stay your
real one, so other programs (and HushMic's own `--input`) still see it. You pick
the cable inside the app that should hear the cleaned voice.

## Checking it works

```powershell
.\hushmic.exe selftest     # the engine on a synthetic signal
.\hushmic.exe doctor       # what this computer has, and whether HushMic can use it
.\hushmic.exe devices      # microphones and playback devices, defaults marked
```

`selftest` needs no microphone, no cable and no sound card: it synthesizes a
voice with hiss, runs it through the real model, and checks that the noise
floor drops while the voice survives. It exits non-zero when that does not
happen, which is also what CI runs on every change to the port.

`doctor` answers the questions that end up in bug reports: which model and
ONNX Runtime were found, whether the engine loaded, how long that took, which
devices exist, and whether a virtual cable is among them. Exit code 0 means the
engine runs (a missing cable is reported but does not fail it, because `clean`
and `selftest` work without one).

## Commands

```powershell
hushmic                        # the window
hushmic run                    # the same pipeline with no window, until Ctrl-C
hushmic run --model light      # the smaller model: about half the CPU
hushmic run --input usb        # part of the microphone's name
hushmic run --output "CABLE Input"
hushmic run --mute             # start muted; Ctrl-C to stop
hushmic clean noisy.wav clean.wav
hushmic init                   # write hushmic.toml next to the exe
```

`hushmic --help` lists every option. The Linux build's command words that talk
to PipeWire or to its tray (`status`, `watch`, `mode`, `toggle`, `quit`,
`open-files`, `--tray`) do not exist here yet: there is no daemon to talk to.

## Settings

The window's Settings page writes these; by hand, `hushmic.toml` beside the exe
(written by `hushmic init`) takes the same keys:

### Settings

`hushmic.toml` beside the exe, written by `hushmic init` and edited by hand:

```toml
input = "usb"              # part of the microphone's name
output = "CABLE Input"     # where the cleaned voice goes
model = "best"             # best = dpdfnet8, light = dpdfnet2
attenuation_db = 24.0      # strength, in dB: 0 off, 6 gentle, 12 medium,
                           # 24 strong, 100 maximum
voice_hold = true          # keep voices farther from the microphone out
theme = "dark"             # dark or light
eq_enabled = true          # the ten-band equaliser
eq_gains = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]  # 31 Hz .. 16 kHz
```

Command-line options win over the file, the file wins over the defaults. A
window that is running owns the file: it writes it a second after the last
change, so editing it by hand while HushMic runs is pointless.

## What is different from the Linux build

| | Linux | Windows (this port) |
| --- | --- | --- |
| Microphone appears by itself | yes (PipeWire node) | no: plays into VB-CABLE |
| Window | yes (live/settings/equaliser pages) | yes: strength, ten-band equaliser, meters, settings |
| Tray icon, first-run walkthrough | yes | **no** |
| Strength control | tray menu, five steps | window, the same five steps |
| Equaliser | yes | yes: ten bands, five presets |
| Latency | 80 ms | about 80-100 ms (engine's 50 ms plus device buffers) |
| Model | DPDFNet 8, falls back to DPDFNet 2 when the CPU is busy | DPDFNet 8, or DPDFNet 2 with `--model light`; no automatic switch yet |
| Native inference engine (about half the CPU of ONNX) | yes on x86-64 Linux | **no**: that engine is GCC/Linux-only, so the port runs ONNX Runtime |
| File cleaning | MP3, M4A, FLAC, Opus, OGG, WAV, video via ffmpeg | **WAV only**, 48 kHz mono float out |
| `hushmic` commands | full set, control socket, `--json` | `gui`, `run`, `clean`, `devices`, `doctor`, `selftest`, `init` |
| Translations | 9 languages | English only: the texts of this port are not in the Fluent catalogues yet |
| Autostart, global shortcuts, EasyEffects plugin, KDE/GNOME integration | yes | no |

The engine itself — the DPDFNet model, the same `hushmic-denoiser` crate — is
identical, so the audio quality is the same as Linux's.

## Troubleshooting

**The window does not open** — it needs Direct3D 12, which every Windows 10
and 11 machine has; in a remote session or a virtual machine with no GPU,
Windows' own software renderer (WARP) is used instead, which is slower but
works. If the message names an adapter, update the graphics driver. Meanwhile
`hushmic run` is the same pipeline without a window.

**Apps hear nothing though the meters move** — they are recording from your
real microphone rather than the cable: pick **CABLE Output** inside the app,
and leave Windows' *default* microphone alone.

**`no virtual cable found`** — VB-CABLE is not installed, or Windows has it
disabled: run `hushmic devices`, check `CABLE Input` is listed, and look for it
in the Device Manager under *Sound, video and game controllers*.

**`no microphone with "…" in its name`** — the message lists what Windows
actually has. Copy a piece of the name you want.

**`cannot load …dpdfnet8_48khz_hr.onnx`, or `onnxruntime.dll` complaints** — the
zip was probably unpacked only partly (or `hushmic.exe` was moved out of the
folder). Unpack the whole zip again: `hushmic.exe`, `onnxruntime.dll` and
`assets\models\` belong in one folder.

**The voice sounds metallic or cut off** — try `--attenuation -10` (quieter
limit on everything else) or `--model best`. Speech far from the microphone is
weaker by design: the model keeps speech, and `--voice-hold` narrows that to
the person closest to it.

**Crackling, or the report at the end says samples were dropped** — the machine
is not keeping up. `--model light` is the fix; see
[comparison.md](comparison.md) for what the models cost.

**Apps still record raw noise** — the app is recording the real microphone, not
`CABLE Output`. Some apps (browsers in particular) keep the device they opened;
restart them after starting `hushmic run`.

## Building it yourself

Needs Rust (stable, 1.88 or newer) with the MSVC toolchain, and network access
for the pinned downloads:

```powershell
git clone https://github.com/Fovty/hushmic; cd hushmic
.\packaging\windows\build.ps1
.\packaging\windows\test-portable.ps1
```

`build.ps1` fetches the two DPDFNet models and ONNX Runtime, each verified
against a sha256 pin (`scripts/setup-assets.sh` pins the same model files for
the Linux build), builds `crates/hushmic-windows` — its own workspace, so the
Linux tree's `Cargo.lock` and CI are untouched — and stages
`dist\windows\hushmic-<version>-windows-x86_64\` plus the zip and
`sha256sums-windows.txt`.

`test-portable.ps1` then unpacks that zip into a temporary folder and runs it
the way this page's install section says to: `--version`, `init`, `doctor`,
`selftest`, and a generated WAV through `clean`, checking that the result is a
48 kHz mono float WAV and that the checksum file matches.

The port cannot be built on Linux: cpal's WASAPI backend and the MSVC
toolchain are Windows-only, which is why
[.github/workflows/windows.yml](../.github/workflows/windows.yml) is the only
place the port is compiled and tested. That workflow runs on every change that
touches the port, and attaches the zip to a release only when it is started by
hand with a tag — the job that publishes is the only one with a write token.

### Layout of what the zip ships

```text
hushmic-1.2.0-windows-x86_64\
  hushmic.exe
  onnxruntime.dll            ONNX Runtime 1.27.0, CPU, x64 (MIT)
  portable.txt               keeps the settings in this folder
  hushmic.toml               after `hushmic init`
  README.txt                 the quick start
  LICENSE-MIT, LICENSE-APACHE
  assets\models\dpdfnet8_48khz_hr.onnx   DPDFNet by Ceva (Apache-2.0)
  assets\models\dpdfnet2_48khz_hr.onnx
```

## Where the zip comes from

The zip is built by [.github/workflows/windows.yml](../.github/workflows/windows.yml)
for every change that touches the port, and attached to a release by the same
workflow when it is started by hand with a tag:

```bash
gh workflow run windows.yml --ref main -f tag=windows-portable-v1.2.0
```

Windows releases use a `windows-portable-v<version>` tag, deliberately not a
`v<version>` one: tags starting with `v` run the Linux release pipeline (the
`.deb`, AppImage and tarball), and a Windows-only release should not start, or
join, that. `windows-portable-v1.2.0` is the one with the window;
`windows-portable-v1.1.0` was the command-line build before it. Both are marked
as prereleases, because that is what this port is so far.

Only the job that uploads holds a write token, and it exists only for that
hand-started run: a pull request or a push never has one.

## What would come next

In the order that would help most:

1. The USB microphone driver (`usbip-win2` plus a signed audio driver, as the
   Windows texts in the translation catalogues describe), so no VB-CABLE is
   needed and the voice arrives as *HushMic microphone*.
2. The tray icon: turn the cleaning off, change the strength and see whether
   apps are hearing you without the window in the way.
3. Every format the Linux build cleans: the decoding is already pure Rust in
   the Linux crate (`symphonia`), and saving keeps a video's picture through
   ffmpeg.
4. The other nine languages: the English texts of this port are not in the
   catalogues yet, which is why the port is English only.
