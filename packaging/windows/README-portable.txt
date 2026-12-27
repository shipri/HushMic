HushMic for Windows - portable
==============================

Removes keyboard, fan and background noise from your voice, on your processor.
Nothing is uploaded, and nothing is installed: this folder is the whole app.

1. Unpack the zip anywhere (your Desktop is fine).
2. Install VB-CABLE, free, from https://vb-audio.com/Cable/ - HushMic needs it
   because Windows does not let a program make a microphone by itself. Run
   VBCABLE_Setup_x64.exe as administrator and restart Windows if the setup
   asks; a restart can wait until later.
3. In Zoom, Google Meet, Teams, Discord, OBS or your browser, choose
   "CABLE Output (VB-Audio Virtual Cable)" as the microphone.
4. Start HushMic - double-click hushmic.exe, or run it with no arguments:

       hushmic.exe

   A window opens and cleaning starts: strength, an equaliser, the meters and
   the settings are all in it. Your cleaned voice is in that cable from then
   on. Closing the window stops it.

   With no window, for a script or a shortcut:

       hushmic.exe run

   Same pipeline, same settings; press Ctrl-C to stop.

Checking it first
-----------------
    hushmic.exe selftest     the engine on a synthetic signal: no microphone,
                             no cable, no sound card needed
    hushmic.exe doctor       what this computer has, and whether HushMic can
                             use it
    hushmic.exe devices      the microphones and playback devices Windows has

Cleaning a file
---------------
    hushmic.exe clean noisy.wav cleaned.wav

WAV only so far (the Linux version also takes MP3, M4A, FLAC, Opus, OGG and
video). The output is 48 kHz mono float WAV, which every program accepts.

Settings
--------
The folder is portable: hushmic.toml sits next to hushmic.exe, and copying the
folder copies your settings. Write one with

    hushmic.exe init

Every option is described in:

    hushmic.exe --help

What this build is
------------------
This is the 1.2.0 Windows port. The window, the audio engine, the live
microphone path and WAV file cleaning work. The Linux app's tray icon and its
own virtual microphone driver are not part of it yet, so the port plays into
VB-CABLE instead. Expect it to be labelled as such in the release notes.

Everything runs on the CPU: the DPDFNet model (by Ceva, Apache-2.0) through
ONNX Runtime (MIT). Expect roughly 80 ms of added latency and a fraction of one
CPU core, like the Linux build. If the machine cannot keep up, `--model light`
runs the smaller model.

Licences
--------
HushMic is MIT or Apache-2.0 (LICENSE-MIT, LICENSE-APACHE). The model is
DPDFNet by Ceva; ONNX Runtime is MIT. VB-CABLE is by VB-Audio and is not
included: install it from its maker.
