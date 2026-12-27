//! The audio plumbing between WASAPI and the engine.
//!
//! The engine's contract is narrow: 48 kHz mono `f32`, ten-millisecond hops
//! (`hushmic_denoiser::HOP`). WASAPI's is not: a device hands over its own
//! rate, its own channel count and one of four sample formats, in buffers of
//! whatever length the audio engine chose.
//!
//! So the two ends are stitched together here:
//!
//! ```text
//!  mic --> CaptureSink --> MonoRing --> worker thread --> engine
//!          downmix +         (HOP-sized          |
//!          resample 48k      hops)               |
//!  CABLE Input <-- OutputSource <-- MonoRing <----+
//!                  upmix + resample
//!
//! The rings are the clock-domain boundary: the microphone's clock and the
//! output device's clock drift apart, so one of them has to give. A full ring
//! drops its oldest samples (the audio is late, not the wall clock), an empty
//! one is padded with silence; the streams themselves never block on a lock
//! for longer than a `VecDeque` operation.
//!
//! Both callbacks run on WASAPI's own threads. Nothing here allocates on a
//! steady-state callback except the resampler's carry buffer, which keeps its
//! capacity after the first buffers.

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{
    Device, InputCallbackInfo, OutputCallbackInfo, SampleFormat, Stream, StreamConfig,
    SupportedStreamConfig,
};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// The engine's rate, and the rate everything between mic and cable is
/// carried at.
pub const RATE: u32 = 48_000;

/// A bounded queue of 48 kHz mono samples, the one hand-off that both the
/// audio callbacks and the worker touch.
pub struct MonoRing {
    inner: Mutex<RingInner>,
    capacity: usize,
}

struct RingInner {
    buf: VecDeque<f32>,
    /// Samples thrown away because nothing read them in time (latency guard).
    dropped: u64,
}

impl MonoRing {
    /// `capacity` in samples; a hundred milliseconds is 4800.
    pub fn new(capacity: usize) -> Arc<MonoRing> {
        Arc::new(MonoRing {
            inner: Mutex::new(RingInner {
                buf: VecDeque::with_capacity(capacity),
                dropped: 0,
            }),
            capacity,
        })
    }

    /// Append samples, dropping the oldest when full: a reader that stalled
    /// must come back to live audio, never to a growing backlog.
    pub fn push(&self, samples: &[f32]) {
        let mut inner = self.lock();
        for &s in samples {
            if inner.buf.len() == self.capacity {
                inner.buf.pop_front();
                inner.dropped += 1;
            }
            inner.buf.push_back(s);
        }
    }

    /// Move up to `max` samples into `out`; returns how many.
    pub fn pop_into(&self, out: &mut Vec<f32>, max: usize) -> usize {
        let mut inner = self.lock();
        let n = max.min(inner.buf.len());
        out.extend(inner.buf.drain(..n));
        n
    }

    pub fn len(&self) -> usize {
        self.lock().buf.len()
    }

    /// Samples dropped so far, for `doctor` and for the warning `run` prints
    /// when the machine cannot keep up.
    pub fn dropped(&self) -> u64 {
        self.lock().dropped
    }

    pub fn clear(&self) {
        self.lock().buf.clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RingInner> {
        // A poisoned ring only means some other thread panicked mid-push; the
        // samples in it are still valid audio, so carry on.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Linear-interpolating sample-rate converter for mono audio.
///
/// The engine only speaks 48 kHz. Devices that are not at 48 kHz are the
/// exception (VB-CABLE and Windows' shared-mode mix are 48 kHz), and for
/// those a windowed-sinc converter's extra cost buys little: the signal is
/// about to be run through a neural network. The interpolator carries its
/// fractional position and the tail of the last buffer across calls, so a
/// stream split at arbitrary points stays continuous.
#[derive(Debug)]
pub struct LinResampler {
    from: u32,
    to: u32,
    /// Position in `carry`, in samples, fractional.
    pos: f64,
    carry: Vec<f32>,
}

impl LinResampler {
    pub fn new(from: u32, to: u32) -> LinResampler {
        LinResampler {
            from,
            to,
            pos: 0.0,
            carry: Vec::with_capacity(1024),
        }
    }

    pub fn is_identity(&self) -> bool {
        self.from == self.to
    }

    /// Convert `input`, appending the result to `out`.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.is_identity() {
            out.extend_from_slice(input);
            return;
        }
        self.carry.extend_from_slice(input);
        let step = self.from as f64 / self.to as f64;
        let n = self.carry.len();
        while self.pos + 1.0 < n as f64 {
            let i = self.pos.floor() as usize;
            let frac = (self.pos - i as f64) as f32;
            let a = self.carry[i];
            let b = self.carry[i + 1];
            out.push(a + (b - a) * frac);
            self.pos += step;
        }
        // Keep the sample after `pos` as the next buffer's starting point.
        let consumed = (self.pos.floor() as usize).min(self.carry.len());
        if consumed > 0 {
            self.carry.drain(..consumed);
            self.pos -= consumed as f64;
        }
    }
}

/// Average interleaved frames down to mono.
fn downmix_into(interleaved: &[f32], channels: usize, out: &mut Vec<f32>) {
    if channels <= 1 {
        out.extend_from_slice(interleaved);
        return;
    }
    let scale = 1.0 / channels as f32;
    for frame in interleaved.chunks_exact(channels) {
        out.push(frame.iter().sum::<f32>() * scale);
    }
}

/// How a stream is opened: the device's own default configuration, which in
/// WASAPI shared mode is the mix format - the one the audio engine will not
/// argue about.
#[derive(Clone, Debug)]
pub struct Plan {
    pub config: StreamConfig,
    pub format: SampleFormat,
    pub channels: usize,
    pub rate: u32,
}

impl Plan {
    fn new(cfg: SupportedStreamConfig) -> Plan {
        Plan {
            channels: cfg.channels() as usize,
            rate: cfg.sample_rate().0,
            format: cfg.sample_format(),
            config: cfg.config(),
        }
    }

    /// Human-readable summary, e.g. `48000 Hz, 2 ch, F32`.
    pub fn describe(&self) -> String {
        format!(
            "{} Hz, {} ch, {:?}",
            self.rate, self.channels, self.format
        )
    }
}

fn open_error(what: &str, err: impl std::fmt::Display) -> String {
    format!("Windows did not open the {what}: {err}")
}

/// The microphone's default configuration.
pub fn plan_input(device: &Device) -> Result<Plan, String> {
    device
        .default_input_config()
        .map(Plan::new)
        .map_err(|e| open_error("microphone", e))
}

/// The output device's default configuration (for VB-CABLE, the format its
/// `CABLE Input` endpoint runs at).
pub fn plan_output(device: &Device) -> Result<Plan, String> {
    device
        .default_output_config()
        .map(Plan::new)
        .map_err(|e| open_error("output", e))
}

/// The microphone side of the hand-off: whatever the device delivers, turned
/// into 48 kHz mono in the ring.
pub struct CaptureSink {
    state: Mutex<CaptureState>,
    ring: Arc<MonoRing>,
    channels: usize,
}

struct CaptureState {
    resampler: LinResampler,
    /// Converted to f32 when the device is not f32.
    scratch: Vec<f32>,
    mono: Vec<f32>,
    converted: Vec<f32>,
}

impl CaptureSink {
    pub fn new(channels: usize, rate: u32, ring: Arc<MonoRing>) -> Arc<CaptureSink> {
        Arc::new(CaptureSink {
            state: Mutex::new(CaptureState {
                resampler: LinResampler::new(rate, RATE),
                scratch: Vec::new(),
                mono: Vec::new(),
                converted: Vec::new(),
            }),
            ring,
            channels,
        })
    }

    pub fn push_f32(&self, data: &[f32]) {
        let mut st = self.lock();
        let CaptureState {
            resampler,
            mono,
            converted,
            ..
        } = &mut *st;
        mono.clear();
        downmix_into(data, self.channels, mono);
        converted.clear();
        resampler.push(mono, converted);
        self.ring.push(converted);
    }

    pub fn push_i16(&self, data: &[i16]) {
        let mut st = self.lock();
        let CaptureState {
            resampler,
            scratch,
            mono,
            converted,
        } = &mut *st;
        scratch.clear();
        scratch.extend(data.iter().map(|&s| s as f32 / 32768.0));
        mono.clear();
        downmix_into(scratch, self.channels, mono);
        converted.clear();
        resampler.push(mono, converted);
        self.ring.push(converted);
    }

    pub fn push_u16(&self, data: &[u16]) {
        let mut st = self.lock();
        let CaptureState {
            resampler,
            scratch,
            mono,
            converted,
        } = &mut *st;
        scratch.clear();
        scratch.extend(data.iter().map(|&s| (s as f32 - 32768.0) / 32768.0));
        mono.clear();
        downmix_into(scratch, self.channels, mono);
        converted.clear();
        resampler.push(mono, converted);
        self.ring.push(converted);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CaptureState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The cable side: 48 kHz mono out of the ring, in the device's own format
/// and channel count.
pub struct OutputSource {
    state: Mutex<OutputState>,
    ring: Arc<MonoRing>,
    channels: usize,
    rate: u32,
}

struct OutputState {
    resampler: LinResampler,
    /// Converted samples not yet consumed, at the device's rate.
    pending: VecDeque<f32>,
    pulled: Vec<f32>,
    converted: Vec<f32>,
    underruns: u64,
}

impl OutputSource {
    pub fn new(channels: usize, rate: u32, ring: Arc<MonoRing>) -> Arc<OutputSource> {
        Arc::new(OutputSource {
            state: Mutex::new(OutputState {
                resampler: LinResampler::new(RATE, rate),
                pending: VecDeque::new(),
                pulled: Vec::new(),
                converted: Vec::new(),
                underruns: 0,
            }),
            ring,
            channels,
            rate,
        })
    }

    /// Fill one interleaved buffer. Underruns become silence: a cable that
    /// clicks once is better than a call that stutters.
    pub fn fill_f32(&self, data: &mut [f32]) {
        if self.channels == 0 {
            return;
        }
        let frames = data.len() / self.channels;
        if frames == 0 {
            return;
        }
        let mut st = self.lock();
        if st.pending.len() < frames {
            let want = frames - st.pending.len();
            // 48 kHz samples needed for `want` at the device's rate, plus the
            // resampler's own carry.
            let need = if self.rate == RATE {
                want
            } else {
                (want as f64 * RATE as f64 / self.rate as f64).ceil() as usize + 2
            };
            let OutputState {
                resampler,
                pending,
                pulled,
                converted,
                underruns,
            } = &mut *st;
            pulled.clear();
            let got = self.ring.pop_into(pulled, need);
            if got < need {
                *underruns = underruns.saturating_add(1);
            }
            converted.clear();
            resampler.push(pulled, converted);
            pending.extend(converted.iter().copied());
            // A reader that stalled must not come back to a growing backlog.
            let ceiling = frames * 4;
            while pending.len() > ceiling {
                pending.pop_front();
            }
        }
        for frame in data.chunks_mut(self.channels) {
            let s = st.pending.pop_front().unwrap_or(0.0);
            frame.fill(s);
        }
    }

    pub fn underruns(&self) -> u64 {
        self.lock().underruns
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, OutputState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn on_stream_error(e: cpal::StreamError) {
    eprintln!("hushmic: audio device error: {e}");
}

fn unsupported(plan: &Plan, what: &str) -> String {
    format!(
        "the {what} runs {:?}, and HushMic cannot read that sample format - \
         set it to 16-bit or 32-bit float in Windows' sound settings",
        plan.format
    )
}

/// Open the microphone.
pub fn build_input(
    device: &Device,
    plan: &Plan,
    sink: Arc<CaptureSink>,
) -> Result<Stream, String> {
    let err = on_stream_error;
    let stream = match plan.format {
        SampleFormat::F32 => device.build_input_stream(
            &plan.config,
            move |d: &[f32], _: &InputCallbackInfo| sink.push_f32(d),
            err,
            None,
        ),
        SampleFormat::I16 => {
            let sink = Arc::clone(&sink);
            device.build_input_stream(
                &plan.config,
                move |d: &[i16], _: &InputCallbackInfo| sink.push_i16(d),
                err,
                None,
            )
        }
        SampleFormat::U16 => {
            let sink = Arc::clone(&sink);
            device.build_input_stream(
                &plan.config,
                move |d: &[u16], _: &InputCallbackInfo| sink.push_u16(d),
                err,
                None,
            )
        }
        _ => return Err(unsupported(plan, "microphone")),
    };
    stream.map_err(|e| open_error("microphone", e))
}

/// Open the output device (the virtual cable's playback side).
pub fn build_output(
    device: &Device,
    plan: &Plan,
    source: Arc<OutputSource>,
) -> Result<Stream, String> {
    let err = on_stream_error;
    let stream = match plan.format {
        SampleFormat::F32 => device.build_output_stream(
            &plan.config,
            move |d: &mut [f32], _: &OutputCallbackInfo| source.fill_f32(d),
            err,
            None,
        ),
        SampleFormat::I16 => {
            let source = Arc::clone(&source);
            device.build_output_stream(
                &plan.config,
                move |d: &mut [i16], _: &OutputCallbackInfo| {
                    // WASAPI shared mode is float; this is the safety net for
                    // a device that reports integers.
                    let mut tmp = vec![0.0f32; d.len()];
                    source.fill_f32(&mut tmp);
                    for (dst, s) in d.iter_mut().zip(tmp.iter()) {
                        *dst = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                    }
                },
                err,
                None,
            )
        }
        _ => return Err(unsupported(plan, "output")),
    };
    stream.map_err(|e| open_error("output", e))
}

/// Start a stream. Separate from building it so the failure carries the right
/// device name.
pub fn start(stream: &Stream, what: &str) -> Result<(), String> {
    stream
        .play()
        .map_err(|e| format!("Windows did not start the {what}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_resampler_passes_samples_through_untouched() {
        let mut r = LinResampler::new(48_000, 48_000);
        assert!(r.is_identity());
        let mut out = Vec::new();
        r.push(&[0.25, -0.5, 1.0], &mut out);
        assert_eq!(out, vec![0.25, -0.5, 1.0]);
    }

    #[test]
    fn downmix_averages_the_channels() {
        let mut out = Vec::new();
        // (0.5, -0.5) -> 0.0; (1.0, 1.0) -> 1.0
        downmix_into(&[0.5, -0.5, 1.0, 1.0], 2, &mut out);
        assert_eq!(out, vec![0.0, 1.0]);
    }

    #[test]
    fn downmix_of_mono_is_a_copy() {
        let mut out = Vec::new();
        downmix_into(&[0.1, 0.2], 1, &mut out);
        assert_eq!(out, vec![0.1, 0.2]);
    }

    #[test]
    fn upsampling_doubles_the_rate_with_interpolated_points() {
        // 24 kHz -> 48 kHz: a ramp keeps its shape, twice as many samples.
        let mut r = LinResampler::new(24_000, 48_000);
        let mut out = Vec::new();
        let ramp: Vec<f32> = (0..100).map(|i| i as f32).collect();
        r.push(&ramp, &mut out);
        assert!(out.len() >= 190, "got {} samples", out.len());
        // The middle of an integer ramp interpolates to half steps.
        let i = out.iter().position(|&s| s >= 10.0).unwrap();
        assert!((out[i - 1] - 9.5).abs() < 1e-3, "got {}", out[i - 1]);
    }

    #[test]
    fn downsampling_halves_the_rate() {
        let mut r = LinResampler::new(48_000, 24_000);
        let mut out = Vec::new();
        let ramp: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        r.push(&ramp, &mut out);
        assert!((490..=500).contains(&out.len()), "got {}", out.len());
    }

    #[test]
    fn resampler_stays_continuous_across_buffers() {
        // Feeding the same signal in two halves must give the same output as
        // feeding it in one piece: no click at the boundary.
        let signal: Vec<f32> = (0..480).map(|i| (i as f32 / 480.0).sin()).collect();

        let mut whole = Vec::new();
        LinResampler::new(44_100, 48_000).push(&signal, &mut whole);

        let mut split = Vec::new();
        let mut r = LinResampler::new(44_100, 48_000);
        r.push(&signal[..240], &mut split);
        r.push(&signal[240..], &mut split);

        assert_eq!(whole.len(), split.len());
        for (a, b) in whole.iter().zip(split.iter()) {
            assert!((a - b).abs() < 1e-6, "{a} vs {b}");
        }
    }

    #[test]
    fn tiny_buffers_do_not_panic_or_invent_samples() {
        let mut r = LinResampler::new(44_100, 48_000);
        let mut out = Vec::new();
        r.push(&[], &mut out);
        r.push(&[0.5], &mut out);
        // One input sample cannot make an interpolated pair.
        assert!(out.is_empty(), "got {out:?}");
    }

    #[test]
    fn ring_drops_the_oldest_when_full() {
        let ring = MonoRing::new(3);
        ring.push(&[1.0, 2.0, 3.0]);
        ring.push(&[4.0]);
        assert_eq!(ring.dropped(), 1);
        let mut out = Vec::new();
        assert_eq!(ring.pop_into(&mut out, 10), 3);
        assert_eq!(out, vec![2.0, 3.0, 4.0]);
        assert_eq!(ring.pop_into(&mut out, 10), 0);
    }

    #[test]
    fn output_fills_silence_when_the_ring_is_empty() {
        let source = OutputSource::new(2, RATE, MonoRing::new(4800));
        let mut buf = vec![9.0f32; 8];
        source.fill_f32(&mut buf);
        assert_eq!(buf, vec![0.0; 8]);
        assert!(source.underruns() > 0);
    }

    #[test]
    fn output_duplicates_mono_into_every_channel() {
        let ring = MonoRing::new(4800);
        ring.push(&[0.5, -0.5]);
        let source = OutputSource::new(2, RATE, Arc::clone(&ring));
        let mut buf = vec![0.0f32; 4];
        source.fill_f32(&mut buf);
        assert_eq!(buf, vec![0.5, 0.5, -0.5, -0.5]);
    }
}
