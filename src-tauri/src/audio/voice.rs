//! The voice changer: a fixed chain of effects on the mic branch only.
//!
//! ```text
//!   mic ─ [vocoder: pitch · formant · layer · robot · whisper] ─ ring mod ─ drive
//!       ─ EQ / band-limit ─ crush ─ tremolo ─ chorus ─ echo ─ reverb ─ gain
//!       ─ [autotune effects: warmth · shine · double · echo · reverb · gain]
//! ```
//!
//! Autotune is a switch of its own that works on top of any voice, or alone:
//! the vocoder corrects the pitch and sings the harmonies (see `autotune.rs`),
//! and its effects follow the voice's own.
//!
//! A voice is nothing but a [`VoiceParams`] value: plain numbers, no code, so
//! voices can be saved and shared as small files. Every stage is skipped when
//! its parameters are neutral, and the vocoder (the only stage that adds
//! latency, ~37 ms) is bypassed entirely by voices that do not need it.
//!
//! The chain is mono: microphones are mono, and the result is written to both
//! channels. Everything is allocated in `new`; `process` never allocates.

use std::f32::consts::TAU;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::{Deserialize, Serialize};

use super::autotune::{Autotune, PitchTracker, Reading, Tuner, HARMONIES};
use super::dsp::{db_to_gain, SAMPLE_RATE};

/// One voice. Neutral values (the default) leave the mic untouched.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct VoiceParams {
    /// Pitch shift in semitones.
    pub pitch: f32,
    /// Formant shift in semitones: the apparent size of the speaker,
    /// independent of pitch. Negative = bigger and darker.
    pub formant: f32,
    /// A second copy of the voice at this pitch (semitones from the input)…
    pub layer_pitch: f32,
    /// …mixed in at this level (0 = off).
    pub layer_mix: f32,
    /// Replace the voice's own pitch with a fixed-pitch buzz (0–1).
    pub robot_mix: f32,
    pub robot_hz: f32,
    /// Replace the voice's pitch with breath noise (0–1).
    pub whisper_mix: f32,
    pub ring_hz: f32,
    pub ring_mix: f32,
    /// Soft-clip distortion amount (0–1).
    pub drive: f32,
    pub low_db: f32,
    pub high_db: f32,
    /// Band-limit (telephone / radio). 0 = that edge is off.
    pub band_low_hz: f32,
    pub band_high_hz: f32,
    /// Low-quality crush: the sample rate the voice is chopped down to, with
    /// no smoothing, so it aliases. 0 = off.
    pub crush_hz: f32,
    /// …and the bit depth it is rounded to. 0 = off.
    pub crush_bits: f32,
    pub tremolo_hz: f32,
    pub tremolo_depth: f32,
    pub chorus_mix: f32,
    pub chorus_rate_hz: f32,
    pub chorus_depth_ms: f32,
    pub echo_ms: f32,
    pub echo_feedback: f32,
    pub echo_mix: f32,
    pub reverb_size: f32,
    pub reverb_mix: f32,
    pub gain_db: f32,
}

impl Default for VoiceParams {
    fn default() -> Self {
        Self {
            pitch: 0.0,
            formant: 0.0,
            layer_pitch: -12.0,
            layer_mix: 0.0,
            robot_mix: 0.0,
            robot_hz: 110.0,
            whisper_mix: 0.0,
            ring_hz: 60.0,
            ring_mix: 0.0,
            drive: 0.0,
            low_db: 0.0,
            high_db: 0.0,
            band_low_hz: 0.0,
            band_high_hz: 0.0,
            crush_hz: 0.0,
            crush_bits: 0.0,
            tremolo_hz: 5.0,
            tremolo_depth: 0.0,
            chorus_mix: 0.0,
            chorus_rate_hz: 1.0,
            chorus_depth_ms: 3.0,
            echo_ms: 250.0,
            echo_feedback: 0.3,
            echo_mix: 0.0,
            reverb_size: 0.5,
            reverb_mix: 0.0,
            gain_db: 0.0,
        }
    }
}

impl VoiceParams {
    /// Every field forced into its valid range (and NaN / infinity replaced by
    /// the neutral value), so a hand-edited or shared voice can never produce
    /// runaway feedback or out-of-range buffer reads.
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let c = |v: f32, lo: f32, hi: f32, fallback: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                fallback
            }
        };
        // "0 = off" settings: anything at or below zero is off, the rest is
        // held to the range the stage can work with.
        let off_or = |v: f32, lo: f32, hi: f32| {
            if v.is_finite() && v > 0.0 {
                v.clamp(lo, hi)
            } else {
                0.0
            }
        };
        Self {
            pitch: c(self.pitch, -12.0, 12.0, d.pitch),
            formant: c(self.formant, -12.0, 12.0, d.formant),
            layer_pitch: c(self.layer_pitch, -12.0, 12.0, d.layer_pitch),
            layer_mix: c(self.layer_mix, 0.0, 1.0, d.layer_mix),
            robot_mix: c(self.robot_mix, 0.0, 1.0, d.robot_mix),
            robot_hz: c(self.robot_hz, 40.0, 400.0, d.robot_hz),
            whisper_mix: c(self.whisper_mix, 0.0, 1.0, d.whisper_mix),
            ring_hz: c(self.ring_hz, 1.0, 2000.0, d.ring_hz),
            ring_mix: c(self.ring_mix, 0.0, 1.0, d.ring_mix),
            drive: c(self.drive, 0.0, 1.0, d.drive),
            low_db: c(self.low_db, -18.0, 18.0, d.low_db),
            high_db: c(self.high_db, -18.0, 18.0, d.high_db),
            band_low_hz: c(self.band_low_hz, 0.0, 4000.0, d.band_low_hz),
            band_high_hz: c(self.band_high_hz, 0.0, 20_000.0, d.band_high_hz),
            crush_hz: off_or(self.crush_hz, 500.0, 20_000.0),
            crush_bits: off_or(self.crush_bits, 2.0, 16.0),
            tremolo_hz: c(self.tremolo_hz, 0.1, 40.0, d.tremolo_hz),
            tremolo_depth: c(self.tremolo_depth, 0.0, 1.0, d.tremolo_depth),
            chorus_mix: c(self.chorus_mix, 0.0, 1.0, d.chorus_mix),
            chorus_rate_hz: c(self.chorus_rate_hz, 0.05, 12.0, d.chorus_rate_hz),
            chorus_depth_ms: c(self.chorus_depth_ms, 0.0, 10.0, d.chorus_depth_ms),
            echo_ms: c(self.echo_ms, 20.0, 1000.0, d.echo_ms),
            echo_feedback: c(self.echo_feedback, 0.0, 0.9, d.echo_feedback),
            echo_mix: c(self.echo_mix, 0.0, 1.0, d.echo_mix),
            reverb_size: c(self.reverb_size, 0.0, 1.0, d.reverb_size),
            reverb_mix: c(self.reverb_mix, 0.0, 1.0, d.reverb_mix),
            gain_db: c(self.gain_db, -24.0, 12.0, d.gain_db),
        }
    }

    fn needs_vocoder(&self) -> bool {
        self.pitch != 0.0
            || self.formant != 0.0
            || self.layer_mix > 0.0
            || self.robot_mix > 0.0
            || self.whisper_mix > 0.0
    }
}

// ── Built-in voices ─────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct VoicePreset {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Delay this voice adds to the mic, for the UI.
    pub delay_ms: u32,
    pub params: VoiceParams,
}

pub fn builtin_voices() -> Vec<VoicePreset> {
    let d = VoiceParams::default();
    let v = |id, name, description, params: VoiceParams| VoicePreset {
        id,
        name,
        description,
        delay_ms: delay_ms(&params),
        params,
    };
    vec![
        v(
            "deep",
            "Deep",
            "Lower and heavier, still natural.",
            VoiceParams { pitch: -3.5, formant: -2.5, low_db: 3.0, ..d },
        ),
        v(
            "demon",
            "Demon",
            "Deep, doubled an octave down, with grit.",
            VoiceParams {
                pitch: -5.0,
                formant: -4.0,
                layer_pitch: -12.0,
                layer_mix: 0.7,
                drive: 0.12,
                low_db: 4.0,
                reverb_size: 0.55,
                reverb_mix: 0.18,
                ..d
            },
        ),
        v(
            "giant",
            "Giant",
            "Huge and slow-sounding.",
            VoiceParams {
                pitch: -8.0,
                formant: -6.0,
                low_db: 5.0,
                reverb_size: 0.45,
                reverb_mix: 0.12,
                ..d
            },
        ),
        v(
            "chipmunk",
            "Chipmunk",
            "Tiny and squeaky.",
            VoiceParams { pitch: 10.0, formant: 6.0, ..d },
        ),
        v(
            "robot",
            "Robot",
            "Flat, buzzing monotone.",
            VoiceParams { robot_mix: 1.0, robot_hz: 105.0, low_db: -2.0, high_db: 5.0, ..d },
        ),
        v(
            "radio",
            "Radio",
            "Thin, crunchy walkie-talkie.",
            VoiceParams { drive: 0.4, band_low_hz: 450.0, band_high_hz: 3000.0, ..d },
        ),
        v(
            "lowquality",
            "Low Quality",
            "The worst mic in the lobby: blown out, tinny and crunchy.",
            VoiceParams {
                drive: 0.6,
                band_low_hz: 300.0,
                band_high_hz: 3400.0,
                crush_hz: 5500.0,
                crush_bits: 5.0,
                ..d
            },
        ),
        v(
            "ghost",
            "Ghost",
            "Breathy whisper with a long tail.",
            VoiceParams {
                pitch: 3.0,
                formant: 1.0,
                whisper_mix: 0.45,
                tremolo_hz: 5.0,
                tremolo_depth: 0.15,
                echo_ms: 260.0,
                echo_feedback: 0.3,
                echo_mix: 0.15,
                reverb_size: 0.75,
                reverb_mix: 0.25,
                ..d
            },
        ),
        v(
            "alien",
            "Alien",
            "Warbling and metallic.",
            VoiceParams {
                pitch: 5.0,
                formant: -3.0,
                ring_hz: 70.0,
                ring_mix: 0.45,
                chorus_mix: 0.6,
                chorus_rate_hz: 6.0,
                chorus_depth_ms: 3.0,
                echo_ms: 90.0,
                echo_feedback: 0.3,
                echo_mix: 0.2,
                ..d
            },
        ),
    ]
}

/// Delay a voice adds to the mic, in milliseconds (0 for voices that only filter).
pub fn delay_ms(params: &VoiceParams) -> u32 {
    if params.sanitized().needs_vocoder() {
        (VOCODER_LATENCY as f32 * 1000.0 / SAMPLE_RATE).round() as u32
    } else {
        0
    }
}

pub fn builtin(id: &str) -> Option<VoiceParams> {
    builtin_voices().into_iter().find(|v| v.id == id).map(|v| v.params)
}

// ── Vocoder ─────────────────────────────────────────────────────────────────

const N: usize = 2048;
const OSAMP: usize = 8;
const HOP: usize = N / OSAMP;
const HALF: usize = N / 2;
/// Delay the vocoder adds, in frames (~37 ms).
pub const VOCODER_LATENCY: usize = N - HOP;
/// Cepstral cutoff for the spectral envelope: quefrencies below this many
/// samples (1.5 ms) are vocal-tract shape, above it is pitch. Lower values
/// blur neighbouring formants into one and make speech hard to understand.
const LIFTER: usize = 72;
/// The robot's buzz cannot carry "s", "f", "t" and friends, which are noise
/// above this frequency; noise is used as the excitation up there instead.
const ROBOT_NOISE_HZ: f32 = 3500.0;
/// Bins either side searched for a harmonic peak when tracing the envelope
/// (±6 bins = ±140 Hz, enough to bridge the harmonics of any speaking voice).
const PEAK_REACH: usize = 6;
/// Hann² overlap-add gain at this overlap, folded into the output scale.
const NORM: f32 = 1.0 / (N as f32 * OSAMP as f32 * 0.375);
/// Loudness matching for the synthetic excitations, set by ear and by the
/// level tests below.
const ROBOT_GAIN: f32 = 0.9;
const WHISPER_GAIN: f32 = 1.4;

fn semitones(st: f32) -> f32 {
    2f32.powf(st / 12.0)
}

struct VocoderCfg {
    /// Semitones, like `layer`.
    pitch: f32,
    layer: f32,
    layer_mix: f32,
    formant: f32,
    voice: f32,
    robot: f32,
    robot_hz: f32,
    whisper: f32,
    tune: Option<Autotune>,
}

/// Every pitched copy of the voice: itself, the second voice, the harmonies.
const LAYERS: usize = 2 + HARMONIES;

/// Phase vocoder with a separated spectral envelope. Each frame is split into
/// envelope (formants, from the cepstrum) and excitation (pitch). The
/// excitation is pitch-shifted, or replaced by a buzz or by noise, and the
/// envelope is put back, optionally warped to move the formants.
struct Vocoder {
    fwd: Arc<dyn Fft<f32>>,
    inv: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex32>,
    window: Vec<f32>,
    in_fifo: Vec<f32>,
    carrier_fifo: Vec<f32>,
    out_fifo: Vec<f32>,
    out_accum: Vec<f32>,
    rover: usize,
    buf: Vec<Complex32>,
    aux: Vec<Complex32>,
    spec: Vec<Complex32>,
    last_phase: Vec<f32>,
    /// Magnitude divided by the envelope: the excitation.
    exc: Vec<f32>,
    peak: Vec<f32>,
    /// Bins that are spectral peaks in the frame being synthesised.
    peaks: Vec<usize>,
    /// True frequency of each bin, in (fractional) bins.
    freq: Vec<f32>,
    env: Vec<f32>,
    env_warped: Vec<f32>,
    syn_mag: Vec<f32>,
    syn_freq: Vec<f32>,
    sum_phase: [Vec<f32>; LAYERS],
    tracker: PitchTracker,
    tuner: Tuner,
    rng: u32,
    /// Smoothed loudness-matching gain for the shifted voice.
    loudness: f32,
    saw_phase: f32,
    saw_prev: f32,
}

impl Vocoder {
    fn new() -> Self {
        let mut planner = FftPlanner::new();
        let fwd = planner.plan_fft_forward(N);
        let inv = planner.plan_fft_inverse(N);
        let scratch_len = fwd.get_inplace_scratch_len().max(inv.get_inplace_scratch_len());
        let zero = Complex32::new(0.0, 0.0);
        let window: Vec<f32> = (0..N).map(|i| 0.5 - 0.5 * (TAU * i as f32 / N as f32).cos()).collect();
        Self {
            tracker: PitchTracker::new(&window),
            tuner: Tuner::new(HOP),
            fwd,
            inv,
            scratch: vec![zero; scratch_len],
            window,
            in_fifo: vec![0.0; N],
            carrier_fifo: vec![0.0; N],
            out_fifo: vec![0.0; N],
            out_accum: vec![0.0; N],
            rover: VOCODER_LATENCY,
            buf: vec![zero; N],
            aux: vec![zero; N],
            spec: vec![zero; N],
            last_phase: vec![0.0; HALF + 1],
            exc: vec![0.0; HALF + 1],
            peak: vec![0.0; HALF + 1],
            peaks: Vec::with_capacity(HALF + 1),
            freq: vec![0.0; HALF + 1],
            env: vec![0.0; HALF + 1],
            env_warped: vec![0.0; HALF + 1],
            syn_mag: vec![0.0; HALF + 1],
            syn_freq: vec![0.0; HALF + 1],
            sum_phase: std::array::from_fn(|_| vec![0.0; HALF + 1]),
            rng: 0x2545_f491,
            loudness: 1.0,
            saw_phase: 0.0,
            saw_prev: 0.0,
        }
    }

    /// Forget everything in flight, so stale audio is never played when the
    /// vocoder comes back into the chain.
    fn reset(&mut self) {
        for buf in [&mut self.in_fifo, &mut self.carrier_fifo, &mut self.out_fifo, &mut self.out_accum]
        {
            buf.fill(0.0);
        }
        self.last_phase.fill(0.0);
        for phase in self.sum_phase.iter_mut() {
            phase.fill(0.0);
        }
        self.reset_tuning();
        self.rover = VOCODER_LATENCY;
        self.saw_prev = 0.0;
    }

    /// Forget the melody, so autotune starts afresh when it is switched on.
    fn reset_tuning(&mut self) {
        self.tracker.reset();
        self.tuner.reset();
    }

    /// Flat-spectrum buzz for the robot voice: the first difference of a
    /// band-limited sawtooth, scaled so each harmonic has unit amplitude.
    fn carrier(&mut self, hz: f32) -> f32 {
        let dt = hz / SAMPLE_RATE;
        self.saw_phase += dt;
        if self.saw_phase >= 1.0 {
            self.saw_phase -= 1.0;
        }
        let t = self.saw_phase;
        let mut saw = 2.0 * t - 1.0;
        // PolyBLEP: round off the reset edge so it does not alias.
        if t < dt {
            let x = t / dt;
            saw -= x + x - x * x - 1.0;
        } else if t > 1.0 - dt {
            let x = (t - 1.0) / dt;
            saw -= x * x + x + x + 1.0;
        }
        let diff = saw - self.saw_prev - 2.0 * dt;
        self.saw_prev = saw;
        diff / (4.0 * dt)
    }

    /// Add envelope-shaped noise to the frame being built, from `first` up.
    fn add_noise(&mut self, first: usize, scale: f32) {
        for k in first..HALF {
            self.rng ^= self.rng << 13;
            self.rng ^= self.rng >> 17;
            self.rng ^= self.rng << 5;
            let phase = (self.rng >> 8) as f32 * (TAU / 16_777_216.0);
            let (sin, cos) = phase.sin_cos();
            let mag = scale * self.env_warped[k];
            self.spec[k] += Complex32::new(mag * cos, mag * sin);
        }
    }

    #[inline]
    fn tick(&mut self, x: f32, cfg: &VocoderCfg) -> f32 {
        self.in_fifo[self.rover] = x;
        self.carrier_fifo[self.rover] =
            if cfg.robot > 0.0 { self.carrier(cfg.robot_hz) } else { 0.0 };
        let out = self.out_fifo[self.rover - VOCODER_LATENCY];
        self.rover += 1;
        if self.rover >= N {
            self.rover = VOCODER_LATENCY;
            self.frame(cfg);
        }
        out
    }

    fn frame(&mut self, cfg: &VocoderCfg) {
        let zero = Complex32::new(0.0, 0.0);
        let expected = TAU / OSAMP as f32;

        // Analysis: magnitude and true frequency of every bin.
        for i in 0..N {
            self.buf[i] = Complex32::new(self.in_fifo[i] * self.window[i], 0.0);
        }
        self.fwd.process_with_scratch(&mut self.buf, &mut self.scratch);
        let mut energy_in = 0.0f32;
        for k in 0..=HALF {
            let c = self.buf[k];
            self.exc[k] = 2.0 * c.norm();
            energy_in += self.exc[k] * self.exc[k];
            let phase = c.im.atan2(c.re);
            let mut delta = phase - self.last_phase[k] - k as f32 * expected;
            self.last_phase[k] = phase;
            delta -= TAU * (delta / TAU).round();
            self.freq[k] = k as f32 + delta * OSAMP as f32 / TAU;
        }

        // Autotune: find the note in this very frame, and how far to move it.
        let tuned = cfg.tune.as_ref().map(|tune| {
            let sung = self.tracker.detect(&self.buf);
            (self.tuner.step(sung, cfg.pitch, tune), tune.harmony_levels())
        });

        // Spectral envelope. Take the local maximum around each bin first, so
        // the envelope rides the tops of the harmonics instead of sagging into
        // the gaps between them, then smooth its log through the cepstrum.
        for k in 0..=HALF {
            let lo = k.saturating_sub(PEAK_REACH);
            let hi = (k + PEAK_REACH).min(HALF);
            self.peak[k] = self.exc[lo..=hi].iter().fold(0f32, |m, v| m.max(*v));
        }
        for i in 0..N {
            let k = if i <= HALF { i } else { N - i };
            self.aux[i] = Complex32::new((self.peak[k] + 1e-9).ln(), 0.0);
        }
        self.inv.process_with_scratch(&mut self.aux, &mut self.scratch);
        for i in 0..N {
            let keep = i <= LIFTER || i >= N - LIFTER;
            self.aux[i] = if keep { self.aux[i] / N as f32 } else { zero };
        }
        self.fwd.process_with_scratch(&mut self.aux, &mut self.scratch);
        for k in 0..=HALF {
            self.env[k] = self.aux[k].re.exp();
            self.exc[k] /= self.env[k];
        }
        // Formant shift: read the envelope from a scaled position.
        for k in 0..=HALF {
            let pos = (k as f32 / cfg.formant).min(HALF as f32);
            let i = (pos as usize).min(HALF - 1);
            let t = pos - i as f32;
            self.env_warped[k] = self.env[i] + (self.env[i + 1] - self.env[i]) * t;
        }

        self.spec.fill(zero);

        // The voice itself, pitch-shifted, plus the optional second layer.
        // (and autotune's harmonies). Each is a pitch and a level.
        let mut layers = [(0.0f32, 0.0f32); LAYERS];
        let correction = tuned.map_or(0.0, |(shift, _)| shift.semitones);
        layers[0] = (cfg.pitch + correction, 1.0);
        layers[1] = (cfg.layer + correction, cfg.layer_mix);
        if let Some((shift, levels)) = tuned {
            for (i, level) in levels.into_iter().enumerate() {
                layers[2 + i] = (layers[0].0 + shift.intervals[i], level * shift.voiced);
            }
        }
        // Make room for the extra singers, so a choir is fuller, not louder.
        let extra: f32 = layers[1..].iter().map(|l| l.1).sum();
        let level = cfg.voice / (1.0 + 0.5 * extra);
        for (n, (pitch, mix)) in layers.into_iter().enumerate() {
            let (ratio, weight) = (semitones(pitch), level * mix);
            if weight <= 1e-4 {
                continue;
            }
            self.syn_mag.fill(0.0);
            self.syn_freq.fill(0.0);
            if ratio > 1.0 {
                // Shifting up spreads the bins apart: pull each output bin
                // from its source so no gaps are left inside a harmonic.
                for idx in 0..=HALF {
                    let k = (idx as f32 / ratio + 0.5) as usize;
                    self.syn_mag[idx] = self.exc[k];
                    self.syn_freq[idx] = self.freq[k] * ratio;
                }
            } else {
                for k in 0..=HALF {
                    let idx = (k as f32 * ratio + 0.5) as usize;
                    self.syn_mag[idx] += self.exc[k];
                    self.syn_freq[idx] = self.freq[k] * ratio;
                }
            }
            // Moving harmonics under a fixed envelope changes how loud the
            // voice is; match the frame's energy back to the input's.
            if n == 0 {
                let energy_out: f32 = self
                    .syn_mag
                    .iter()
                    .zip(&self.env_warped)
                    .map(|(m, e)| (m * e) * (m * e))
                    // (syn_mag still holds bare excitation here)
                    .sum();
                let wanted = if energy_out > 1e-12 && energy_in > 1e-12 {
                    (energy_in / energy_out).sqrt().clamp(0.25, 4.0)
                } else {
                    1.0
                };
                self.loudness += (wanted - self.loudness) * 0.5;
            }
            let weight = weight * self.loudness;
            for k in 0..=HALF {
                self.syn_mag[k] *= self.env_warped[k];
            }
            // Phase locking. A harmonic spans several bins, and they only add
            // up to one clean sinusoid if they agree on its phase. So phase is
            // advanced at spectral peaks only, and every bin around a peak is
            // locked to it. (Measured from the middle of the window all bins of
            // one sinusoid share a phase; measured from its start, as the FFT
            // does, odd bins are inverted, hence the sign.)
            self.peaks.clear();
            for k in 0..=HALF {
                let m = self.syn_mag[k];
                let left = k.saturating_sub(2)..k;
                let right = k + 1..(k + 3).min(HALF + 1);
                if m > 0.0
                    && self.syn_mag[left].iter().all(|v| m > *v)
                    && self.syn_mag[right].iter().all(|v| m >= *v)
                {
                    self.peaks.push(k);
                }
            }
            let sum_phase = &mut self.sum_phase[n];
            for i in 0..self.peaks.len() {
                let p = self.peaks[i];
                let lo = if i == 0 { 0 } else { (self.peaks[i - 1] + p) / 2 + 1 };
                let hi = if i + 1 == self.peaks.len() { HALF } else { (p + self.peaks[i + 1]) / 2 };
                let mut phase = sum_phase[p] + expected * self.syn_freq[p];
                phase -= TAU * (phase / TAU).floor();
                let (sin, cos) = phase.sin_cos();
                for k in lo..=hi {
                    sum_phase[k] = phase;
                    let mag = weight * self.syn_mag[k] * if k % 2 == 0 { 1.0 } else { -1.0 };
                    self.spec[k] += Complex32::new(mag * cos, mag * sin);
                }
            }
        }

        // Robot: a fixed-pitch buzz shaped by the voice's envelope.
        if cfg.robot > 0.0 {
            for i in 0..N {
                self.aux[i] = Complex32::new(self.carrier_fifo[i] * self.window[i], 0.0);
            }
            self.fwd.process_with_scratch(&mut self.aux, &mut self.scratch);
            let scale = cfg.robot * ROBOT_GAIN * 2.0 / HALF as f32;
            for k in 1..HALF {
                self.spec[k] += self.aux[k] * (scale * self.env_warped[k]);
            }
            let first = (ROBOT_NOISE_HZ / SAMPLE_RATE * N as f32) as usize;
            self.add_noise(first, cfg.robot * WHISPER_GAIN);
        }

        // Whisper: noise shaped by the voice's envelope.
        if cfg.whisper > 0.0 {
            self.add_noise(1, cfg.whisper * WHISPER_GAIN);
        }

        // Synthesis: one-sided spectrum back to time, windowed overlap-add.
        self.inv.process_with_scratch(&mut self.spec, &mut self.scratch);
        for i in 0..N {
            self.out_accum[i] += self.window[i] * self.spec[i].re * NORM;
        }
        self.out_fifo[..HOP].copy_from_slice(&self.out_accum[..HOP]);
        self.out_accum.copy_within(HOP.., 0);
        self.out_accum[N - HOP..].fill(0.0);
        self.in_fifo.copy_within(HOP.., 0);
        self.carrier_fifo.copy_within(HOP.., 0);
    }
}

// ── Small effect blocks ─────────────────────────────────────────────────────

/// Values this small only cost CPU (denormals) in a feedback loop.
#[inline]
fn flush(x: f32) -> f32 {
    if x.abs() < 1e-18 {
        0.0
    } else {
        x
    }
}

/// Mono biquad, transposed direct form II. Coefficients can be replaced while
/// running without disturbing the state.
#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn new() -> Self {
        Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, z1: 0.0, z2: 0.0 }
    }

    fn set(&mut self, b: [f32; 3], a: [f32; 3]) {
        self.b0 = b[0] / a[0];
        self.b1 = b[1] / a[0];
        self.b2 = b[2] / a[0];
        self.a1 = a[1] / a[0];
        self.a2 = a[2] / a[0];
    }

    fn set_pass(&mut self, freq: f32, high: bool) {
        let w0 = TAU * freq.clamp(10.0, 0.45 * SAMPLE_RATE) / SAMPLE_RATE;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let a = [1.0 + alpha, -2.0 * cos, 1.0 - alpha];
        if high {
            self.set([(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0], a);
        } else {
            self.set([(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0], a);
        }
    }

    fn set_shelf(&mut self, freq: f32, db: f32, high: bool) {
        let a = 10f32.powf(db / 40.0);
        let w0 = TAU * freq / SAMPLE_RATE;
        let (sin, cos) = w0.sin_cos();
        let beta = 2.0 * a.sqrt() * (sin / 2.0 * std::f32::consts::SQRT_2);
        // The high shelf is the low shelf with the sign of every cosine flipped.
        let c = if high { -cos } else { cos };
        let s = if high { -1.0 } else { 1.0 };
        self.set(
            [
                a * ((a + 1.0) - (a - 1.0) * c + beta),
                s * 2.0 * a * ((a - 1.0) - (a + 1.0) * c),
                a * ((a + 1.0) - (a - 1.0) * c - beta),
            ],
            [
                (a + 1.0) + (a - 1.0) * c + beta,
                s * -2.0 * ((a - 1.0) + (a + 1.0) * c),
                (a + 1.0) + (a - 1.0) * c - beta,
            ],
        );
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = flush(self.b1 * x - self.a1 * y + self.z2);
        self.z2 = flush(self.b2 * x - self.a2 * y);
        y
    }
}

/// Freeverb-style mono reverb: eight damped combs into four allpasses.
struct Reverb {
    combs: Vec<(Vec<f32>, usize, f32)>,
    allpasses: Vec<(Vec<f32>, usize)>,
}

impl Reverb {
    fn new() -> Self {
        let scale = |n: usize| (n as f32 * SAMPLE_RATE / 44_100.0) as usize;
        Self {
            combs: [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617]
                .into_iter()
                .map(|n| (vec![0.0; scale(n)], 0, 0.0))
                .collect(),
            allpasses: [556, 441, 341, 225].into_iter().map(|n| (vec![0.0; scale(n)], 0)).collect(),
        }
    }

    #[inline]
    fn process(&mut self, x: f32, feedback: f32) -> f32 {
        const DAMP: f32 = 0.3;
        let input = x * 0.015;
        let mut out = 0.0;
        for (buf, pos, store) in self.combs.iter_mut() {
            let y = buf[*pos];
            *store = flush(y * (1.0 - DAMP) + *store * DAMP);
            buf[*pos] = input + *store * feedback;
            *pos = (*pos + 1) % buf.len();
            out += y;
        }
        for (buf, pos) in self.allpasses.iter_mut() {
            let y = buf[*pos];
            buf[*pos] = flush(out + y * 0.5);
            *pos = (*pos + 1) % buf.len();
            out = y - out;
        }
        out * 3.0
    }
}

const CHORUS_LEN: usize = 4096;
const CHORUS_BASE_MS: f32 = 12.0;
const ECHO_LEN: usize = 57_600; // 1.2 s

/// A copy of the voice at a slowly wandering delay.
struct Chorus {
    buf: Vec<f32>,
    pos: usize,
    phase: f32,
}

impl Chorus {
    fn new() -> Self {
        Self { buf: vec![0.0; CHORUS_LEN], pos: 0, phase: 0.0 }
    }

    #[inline]
    fn process(&mut self, x: f32, mix: f32, rate_hz: f32, depth_ms: f32) -> f32 {
        self.buf[self.pos] = x;
        self.phase = (self.phase + rate_hz / SAMPLE_RATE).fract();
        let delay_ms = CHORUS_BASE_MS + depth_ms * (TAU * self.phase).sin();
        let delay = delay_ms / 1000.0 * SAMPLE_RATE;
        let whole = delay as usize;
        let t = delay - whole as f32;
        let a = self.buf[(self.pos + CHORUS_LEN - whole) % CHORUS_LEN];
        let b = self.buf[(self.pos + CHORUS_LEN - whole - 1) % CHORUS_LEN];
        self.pos = (self.pos + 1) % CHORUS_LEN;
        x * (1.0 - mix) + (a + (b - a) * t) * mix
    }
}

struct Echo {
    buf: Vec<f32>,
    pos: usize,
    delay: usize,
}

impl Echo {
    fn new() -> Self {
        Self { buf: vec![0.0; ECHO_LEN], pos: 0, delay: 12_000 }
    }

    fn set_time(&mut self, ms: f32) {
        self.delay = ((ms / 1000.0 * SAMPLE_RATE) as usize).clamp(1, ECHO_LEN - 1);
    }

    #[inline]
    fn process(&mut self, x: f32, mix: f32, feedback: f32) -> f32 {
        let delayed = self.buf[(self.pos + ECHO_LEN - self.delay) % ECHO_LEN];
        self.buf[self.pos] = flush(x + delayed * feedback);
        self.pos = (self.pos + 1) % ECHO_LEN;
        x + delayed * mix
    }
}

fn drive_gains(amount: f32) -> (f32, f32) {
    (1.0 + amount * 24.0, 1.0 / (1.0 + amount * 2.5))
}

fn reverb_feedback(size: f32) -> f32 {
    0.7 + 0.28 * size
}

/// What autotune adds after the pitch has been corrected.
struct TuneFx {
    drive: (f32, f32),
    shine: Biquad,
    double: Chorus,
    echo: Echo,
    reverb: Reverb,
    reverb_feedback: f32,
    gain: f32,
}

impl TuneFx {
    fn new() -> Self {
        Self {
            drive: (1.0, 1.0),
            shine: Biquad::new(),
            double: Chorus::new(),
            echo: Echo::new(),
            reverb: Reverb::new(),
            reverb_feedback: reverb_feedback(0.5),
            gain: 1.0,
        }
    }

    /// Silence the tails, so old echoes do not play when it comes back on.
    fn clear(&mut self) {
        self.double.buf.fill(0.0);
        self.echo.buf.fill(0.0);
        for (buf, _, store) in self.reverb.combs.iter_mut() {
            buf.fill(0.0);
            *store = 0.0;
        }
        for (buf, _) in self.reverb.allpasses.iter_mut() {
            buf.fill(0.0);
        }
    }

    fn set(&mut self, t: &Autotune) {
        // Warmth is gentle saturation: a fraction of the distortion effect.
        self.drive = drive_gains(t.warmth * 0.25);
        self.shine.set_shelf(5000.0, t.shine_db, true);
        self.echo.set_time(t.echo_ms);
        self.reverb_feedback = reverb_feedback(t.reverb_size);
        self.gain = db_to_gain(t.gain_db);
    }

    #[inline]
    fn process(&mut self, mut x: f32, t: &Autotune) -> f32 {
        if t.warmth > 0.0 {
            x = (x * self.drive.0).tanh() * self.drive.1;
        }
        if t.shine_db > 0.0 {
            x = self.shine.process(x);
        }
        // These three always run, even at zero, so that turning one up never
        // replays something from the last time it was on.
        x = self.double.process(x, t.double_mix * 0.5, 0.7, 3.0);
        x = self.echo.process(x, t.echo_mix, t.echo_feedback);
        let wet = self.reverb.process(x, self.reverb_feedback);
        x = x * (1.0 - t.reverb_mix) + wet * t.reverb_mix;
        x * self.gain
    }
}
/// Fade-in after the changer is switched on or its latency changes.
const FADE_STEP: f32 = 1.0 / 960.0; // 20 ms

pub struct VoiceChanger {
    p: VoiceParams,
    vocoder: Vocoder,
    vocoder_on: bool,
    cfg: VocoderCfg,
    fade: f32,

    ring_phase: f32,
    drive_pre: f32,
    drive_post: f32,
    low_shelf: Biquad,
    high_shelf: Biquad,
    band_low: [Biquad; 2],
    band_high: [Biquad; 2],
    crush_phase: f32,
    crush_held: f32,
    /// Quantiser steps per unit of amplitude.
    crush_steps: f32,
    tremolo_phase: f32,
    chorus: Chorus,
    echo: Echo,
    reverb: Reverb,
    reverb_feedback: f32,
    gain: f32,
    tune_fx: TuneFx,
}

impl VoiceChanger {
    /// Allocates a few hundred KB: build it off the audio thread.
    pub fn new(params: VoiceParams, tune: Option<Autotune>) -> Self {
        let mut vc = Self {
            p: VoiceParams::default(),
            vocoder: Vocoder::new(),
            vocoder_on: false,
            cfg: VocoderCfg {
                pitch: 0.0,
                layer: 0.0,
                layer_mix: 0.0,
                formant: 1.0,
                voice: 1.0,
                robot: 0.0,
                robot_hz: 110.0,
                whisper: 0.0,
                tune: None,
            },
            fade: 0.0,
            ring_phase: 0.0,
            drive_pre: 1.0,
            drive_post: 1.0,
            low_shelf: Biquad::new(),
            high_shelf: Biquad::new(),
            band_low: [Biquad::new(); 2],
            band_high: [Biquad::new(); 2],
            crush_phase: 1.0,
            crush_held: 0.0,
            crush_steps: 1.0,
            tremolo_phase: 0.0,
            chorus: Chorus::new(),
            echo: Echo::new(),
            reverb: Reverb::new(),
            reverb_feedback: reverb_feedback(0.5),
            gain: 1.0,
            tune_fx: TuneFx::new(),
        };
        vc.set_params(params, tune);
        vc
    }

    /// Switch to another voice, turn autotune on or off, or apply an edit to
    /// either. Cheap and allocation-free, so it is safe to call while holding
    /// the mixer lock.
    pub fn set_params(&mut self, params: VoiceParams, tune: Option<Autotune>) {
        let p = params.sanitized();
        self.p = p;
        let tune = tune.map(Autotune::sanitized);
        if tune.is_some() && self.cfg.tune.is_none() {
            self.vocoder.reset_tuning();
            self.tune_fx.clear();
        }
        if let Some(t) = &tune {
            self.tune_fx.set(t);
        }

        let vocoder_on = p.needs_vocoder() || tune.is_some();
        if vocoder_on != self.vocoder_on {
            // The latency just changed: restart from silence rather than
            // splice two differently delayed signals together.
            self.vocoder.reset();
            self.fade = 0.0;
            self.vocoder_on = vocoder_on;
        }
        self.cfg = VocoderCfg {
            pitch: p.pitch,
            layer: p.layer_pitch,
            layer_mix: p.layer_mix,
            formant: semitones((p.formant + tune.map_or(0.0, |t| t.throat)).clamp(-12.0, 12.0)),
            voice: (1.0 - p.robot_mix - p.whisper_mix).max(0.0),
            robot: p.robot_mix,
            robot_hz: p.robot_hz,
            whisper: p.whisper_mix,
            tune,
        };

        (self.drive_pre, self.drive_post) = drive_gains(p.drive);
        self.low_shelf.set_shelf(250.0, p.low_db, false);
        self.high_shelf.set_shelf(3500.0, p.high_db, true);
        for f in self.band_low.iter_mut() {
            f.set_pass(p.band_low_hz, true);
        }
        for f in self.band_high.iter_mut() {
            f.set_pass(p.band_high_hz, false);
        }
        self.crush_steps = 2f32.powf(p.crush_bits - 1.0);
        self.echo.set_time(p.echo_ms);
        self.reverb_feedback = reverb_feedback(p.reverb_size);
        self.gain = db_to_gain(p.gain_db);
    }

    /// The note being sung and the one it is pulled to, while autotune is on
    /// and someone is singing.
    pub fn reading(&self) -> Option<Reading> {
        self.cfg.tune.and_then(|_| self.vocoder.tuner.reading())
    }

    /// Delay this voice adds, in frames.
    #[cfg(test)]
    pub fn latency_frames(&self) -> usize {
        if self.vocoder_on {
            VOCODER_LATENCY
        } else {
            0
        }
    }

    /// Process interleaved stereo in place.
    pub fn process(&mut self, buf: &mut [f32]) {
        let p = self.p;
        for frame in buf.chunks_exact_mut(2) {
            let mut x = (frame[0] + frame[1]) * 0.5;

            if self.vocoder_on {
                x = self.vocoder.tick(x, &self.cfg);
            }
            if p.ring_mix > 0.0 {
                self.ring_phase = (self.ring_phase + p.ring_hz / SAMPLE_RATE).fract();
                x *= 1.0 - p.ring_mix + p.ring_mix * (TAU * self.ring_phase).sin();
            }
            if p.drive > 0.0 {
                x = (x * self.drive_pre).tanh() * self.drive_post;
            }
            if p.low_db != 0.0 {
                x = self.low_shelf.process(x);
            }
            if p.high_db != 0.0 {
                x = self.high_shelf.process(x);
            }
            if p.band_low_hz > 0.0 {
                x = self.band_low[0].process(x);
                x = self.band_low[1].process(x);
            }
            if p.band_high_hz > 0.0 {
                x = self.band_high[0].process(x);
                x = self.band_high[1].process(x);
            }
            if p.crush_hz > 0.0 {
                // Sample and hold, deliberately without a filter either side:
                // the aliasing is the sound.
                self.crush_phase += p.crush_hz / SAMPLE_RATE;
                if self.crush_phase >= 1.0 {
                    self.crush_phase -= 1.0;
                    self.crush_held = x;
                }
                x = self.crush_held;
            }
            if p.crush_bits > 0.0 {
                // Rounding (not flooring) keeps silence silent.
                x = (x * self.crush_steps).round() / self.crush_steps;
            }
            if p.tremolo_depth > 0.0 {
                self.tremolo_phase = (self.tremolo_phase + p.tremolo_hz / SAMPLE_RATE).fract();
                x *= 1.0 - p.tremolo_depth * (0.5 + 0.5 * (TAU * self.tremolo_phase).sin());
            }
            if p.chorus_mix > 0.0 {
                x = self.chorus.process(x, p.chorus_mix, p.chorus_rate_hz, p.chorus_depth_ms);
            }
            if p.echo_mix > 0.0 {
                x = self.echo.process(x, p.echo_mix, p.echo_feedback);
            }
            if p.reverb_mix > 0.0 {
                let wet = self.reverb.process(x, self.reverb_feedback);
                x = x * (1.0 - p.reverb_mix) + wet * p.reverb_mix;
            }
            x *= self.gain;
            if let Some(tune) = &self.cfg.tune {
                x = self.tune_fx.process(x, tune);
            }

            if self.fade < 1.0 {
                x *= self.fade;
                self.fade = (self.fade + FADE_STEP).min(1.0);
            }
            frame[0] = x;
            frame[1] = x;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f32, frames: usize, amp: f32) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let s = (TAU * hz * i as f32 / SAMPLE_RATE).sin() * amp;
                [s, s]
            })
            .collect()
    }

    /// A buzzy, voice-like test signal: harmonics of `f0` rolling off at 1/h.
    fn voiced(f0: f32, frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let t = i as f32 / SAMPLE_RATE;
                let s: f32 = (1..=24).map(|h| (TAU * f0 * h as f32 * t).sin() / h as f32).sum();
                [s * 0.2, s * 0.2]
            })
            .collect()
    }

    fn left(buf: &[f32]) -> Vec<f32> {
        buf.chunks_exact(2).map(|f| f[0]).collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// Frequency from upward zero crossings.
    fn zero_cross_hz(x: &[f32]) -> f32 {
        let n = x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        n as f32 * SAMPLE_RATE / x.len() as f32
    }

    /// Normalised autocorrelation at `lag`.
    fn autocorr(x: &[f32], lag: usize) -> f32 {
        let a = &x[..x.len() - lag];
        let b = &x[lag..];
        let dot: f32 = a.iter().zip(b).map(|(p, q)| p * q).sum();
        dot / (rms(a) * rms(b) * a.len() as f32)
    }

    fn run(params: VoiceParams, buf: Vec<f32>) -> Vec<f32> {
        run_tuned(params, None, buf)
    }

    fn run_tuned(params: VoiceParams, tune: Option<Autotune>, mut buf: Vec<f32>) -> Vec<f32> {
        let mut vc = VoiceChanger::new(params, tune);
        // Odd block sizes, as the device threads deliver them.
        for block in buf.chunks_mut(2 * 441) {
            vc.process(block);
        }
        left(&buf)
    }

    #[test]
    fn neutral_voice_passes_the_mic_through_untouched() {
        let input = sine(300.0, 9600, 0.4);
        let out = run(VoiceParams::default(), input.clone());
        let tail = 2000;
        assert_eq!(&out[tail..], &left(&input)[tail..], "no vocoder, no effects, no delay");
    }

    #[test]
    fn vocoder_at_unity_keeps_level_and_pitch() {
        let mut v = Vocoder::new();
        let cfg = VocoderCfg {
            pitch: 0.0,
            layer: 0.0,
            layer_mix: 0.0,
            formant: 1.0,
            voice: 1.0,
            robot: 0.0,
            robot_hz: 110.0,
            whisper: 0.0,
            tune: None,
        };
        let input = left(&sine(220.0, 48_000, 0.4));
        let out: Vec<f32> = input.iter().map(|x| v.tick(*x, &cfg)).collect();
        let (a, b) = (rms(&input[24_000..]), rms(&out[24_000..]));
        assert!((b / a - 1.0).abs() < 0.05, "unity gain expected, got {}", b / a);
        assert!((zero_cross_hz(&out[24_000..]) - 220.0).abs() < 3.0);
    }

    #[test]
    fn pitch_shift_moves_the_pitch_by_the_asked_interval() {
        let input = voiced(130.0, 48_000);
        let level = rms(&left(&input)[24_000..]);
        for st in [7.0f32, -5.0, 12.0] {
            let out = run(VoiceParams { pitch: st, ..Default::default() }, input.clone());
            let tail = &out[24_000..];
            let period = (SAMPLE_RATE / (130.0 * semitones(st))).round() as usize;
            let (hit, miss) = (autocorr(tail, period), autocorr(tail, period * 4 / 3));
            assert!(hit > 0.8 && miss < hit - 0.3, "{st} st: new period {hit}, elsewhere {miss}");
            let ratio = rms(tail) / level;
            assert!((0.6..1.6).contains(&ratio), "{st} st: level should hold, got {ratio}");
        }
        // A pure tone lands exactly on the asked interval.
        let out = run(VoiceParams { pitch: 7.0, ..Default::default() }, sine(220.0, 48_000, 0.4));
        let got = zero_cross_hz(&out[24_000..]);
        assert!((got / 329.63 - 1.0).abs() < 0.02, "wanted 329.6 Hz, got {got}");
    }

    #[test]
    fn formant_shift_changes_tone_but_not_pitch() {
        let input = voiced(130.0, 48_000);
        let out = run(VoiceParams { formant: -4.0, ..Default::default() }, input.clone());
        let lag = (SAMPLE_RATE / 130.0).round() as usize;
        assert!(autocorr(&out[24_000..], lag) > 0.8, "pitch period must be unchanged");
        let ratio = rms(&out[24_000..]) / rms(&left(&input)[24_000..]);
        assert!((0.3..3.0).contains(&ratio), "level stays in the same range, got {ratio}");
    }

    #[test]
    fn robot_replaces_the_pitch_with_its_own_at_a_similar_level() {
        let input = voiced(130.0, 48_000);
        let params = VoiceParams { robot_mix: 1.0, robot_hz: 100.0, ..Default::default() };
        let out = run(params, input.clone());
        let tail = &out[24_000..];
        assert!(autocorr(tail, 480) > 0.8, "output repeats every 10 ms (100 Hz)");
        assert!(autocorr(tail, 369) < 0.5, "the speaker's own 130 Hz pitch is gone");
        let ratio = rms(tail) / rms(&left(&input)[24_000..]);
        assert!((0.6..1.6).contains(&ratio), "robot level should match the voice, got {ratio}");
    }

    #[test]
    fn whisper_removes_the_pitch_at_a_similar_level() {
        let input = voiced(130.0, 48_000);
        let out = run(VoiceParams { whisper_mix: 1.0, ..Default::default() }, input.clone());
        let tail = &out[24_000..];
        assert!(autocorr(tail, 369).abs() < 0.3, "noise has no pitch period");
        let ratio = rms(tail) / rms(&left(&input)[24_000..]);
        assert!((0.6..1.6).contains(&ratio), "whisper level should match the voice, got {ratio}");
    }

    #[test]
    fn crush_holds_samples_and_rounds_them_to_a_few_levels() {
        let input = sine(300.0, 9600, 0.8);
        let out = run(VoiceParams { crush_hz: 4800.0, crush_bits: 3.0, ..Default::default() }, input.clone());
        let out = &out[2000..]; // past the fade-in
        // 4800 Hz from 48 kHz: every value is held for ten frames.
        let changes = out.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(changes <= out.len() / 10, "held samples expected, got {changes} changes");
        // 3 bits: steps of a quarter.
        assert!(out.iter().all(|s| (s * 4.0 - (s * 4.0).round()).abs() < 1e-6), "values off the grid");
        let ratio = rms(out) / rms(&left(&input)[2000..]);
        assert!((0.6..1.6).contains(&ratio), "level should hold, got {ratio}");
        // Each half works alone, and "off" really is off.
        let held = run(VoiceParams { crush_hz: 4800.0, ..Default::default() }, input.clone());
        assert!(held[2000..].iter().any(|s| (s * 4.0 - (s * 4.0).round()).abs() > 1e-3), "no rounding asked for");
        let p = VoiceParams { crush_hz: -5.0, crush_bits: f32::NAN, ..Default::default() }.sanitized();
        assert_eq!((p.crush_hz, p.crush_bits), (0.0, 0.0));
        let p = VoiceParams { crush_hz: 3.0, crush_bits: 99.0, ..Default::default() }.sanitized();
        assert_eq!((p.crush_hz, p.crush_bits), (500.0, 16.0));
    }

    #[test]
    fn every_builtin_voice_is_audible_bounded_and_goes_quiet_after_the_mic_does() {
        for voice in builtin_voices() {
            assert_eq!(voice.params, voice.params.sanitized(), "{}: preset out of range", voice.id);
            let mut buf = voiced(130.0, 48_000);
            buf.extend(std::iter::repeat(0.0).take(10 * 96_000)); // then 10 s of silence
            let out = run(voice.params, buf);
            assert!(out.iter().all(|s| s.is_finite()), "{}: non-finite output", voice.id);
            let peak = out.iter().fold(0f32, |m, s| m.max(s.abs()));
            assert!(peak < 4.0, "{}: runaway level {peak}", voice.id);
            let level = rms(&out[24_000..48_000]);
            assert!(level > 0.01, "{}: inaudible ({level})", voice.id);
            let end = rms(&out[out.len() - 4800..]);
            assert!(end < 1e-3, "{}: tail never dies away ({end})", voice.id);
        }
        let ids: Vec<&str> = builtin_voices().iter().map(|v| v.id).collect();
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(ids.len(), unique.len(), "voice ids must be unique");
    }

    #[test]
    fn hostile_parameters_are_forced_into_range() {
        let p = VoiceParams {
            pitch: f32::NAN,
            echo_feedback: 50.0,
            echo_ms: -1.0,
            chorus_depth_ms: 1e9,
            reverb_size: f32::INFINITY,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(p.pitch, 0.0);
        assert!(p.echo_feedback < 1.0, "feedback at or above 1 would never decay");
        assert_eq!((p.echo_ms, p.chorus_depth_ms, p.reverb_size), (20.0, 10.0, 0.5));
        // And the changer itself refuses them, whatever the caller passes in.
        let wild = VoiceParams { echo_feedback: 50.0, echo_mix: 1.0, robot_hz: 0.0, robot_mix: 1.0, ..p };
        assert!(run(wild, voiced(130.0, 24_000)).iter().all(|s| s.is_finite()));
    }

    #[test]
    fn switching_voices_never_clicks_from_stale_audio() {
        let mut vc = VoiceChanger::new(VoiceParams { pitch: 5.0, ..Default::default() }, None);
        let mut loud = sine(220.0, 9600, 0.5);
        vc.process(&mut loud);
        vc.set_params(VoiceParams::default(), None); // vocoder leaves the chain
        vc.set_params(VoiceParams { pitch: -5.0, ..Default::default() }, None); // and comes back
        let mut silence = vec![0.0f32; 9600 * 2];
        vc.process(&mut silence);
        assert!(silence.iter().all(|s| s.abs() < 1e-6), "old audio must not resurface");
        assert_eq!(vc.latency_frames(), VOCODER_LATENCY);
    }

    #[test]
    fn voices_survive_a_settings_file_round_trip_and_tolerate_missing_fields() {
        let p: VoiceParams = serde_json::from_str(r#"{"pitch":4,"layerMix":0.5,"futureField":1}"#).unwrap();
        assert_eq!((p.pitch, p.layer_mix, p.reverb_mix), (4.0, 0.5, 0.0));
        let text = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<VoiceParams>(&text).unwrap(), p);
    }

    // ── Autotune ─────────────────────────────────────────────────────────────

    use crate::audio::autotune::Scale;

    /// Autotune with no effects, so only the pitch work is measured.
    fn dry() -> Autotune {
        Autotune { enabled: true, shine_db: 0.0, reverb_mix: 0.0, ..Default::default() }
    }

    fn note_hz(note: f32) -> f32 {
        440.0 * 2f32.powf((note - 69.0) / 12.0)
    }

    /// Strength of one frequency in a signal.
    fn tone(x: &[f32], hz: f32) -> f32 {
        let (mut re, mut im) = (0.0f32, 0.0f32);
        for (i, s) in x.iter().enumerate() {
            let w = 0.5 - 0.5 * (TAU * i as f32 / x.len() as f32).cos();
            let (sin, cos) = (TAU * ((hz * i as f32 / SAMPLE_RATE).fract())).sin_cos();
            re += s * w * cos;
            im += s * w * sin;
        }
        4.0 * (re * re + im * im).sqrt() / x.len() as f32
    }

    #[test]
    fn autotune_pulls_an_off_key_voice_onto_the_note() {
        // 35 cents flat of A3; the nearest semitone is A3 itself.
        let flat = note_hz(57.0 - 0.35);
        let out = run_tuned(VoiceParams::default(), Some(dry()), voiced(flat, 96_000));
        let tail = &out[48_000..];
        let (on, off) = (tone(tail, 220.0), tone(tail, flat));
        assert!(on > 0.1 && on > 8.0 * off, "A3 {on}, where it was sung {off}");
        let ratio = rms(tail) / rms(&left(&voiced(flat, 96_000))[48_000..]);
        assert!((0.7..1.4).contains(&ratio), "level should hold, got {ratio}");
        // In F major there is no B: a sung B3 has to go elsewhere.
        let tune = Autotune { scale: Scale::Major, key: 5, ..dry() };
        let out = run_tuned(VoiceParams::default(), Some(tune), voiced(note_hz(59.2), 96_000));
        let tail = &out[48_000..];
        assert!(tone(tail, note_hz(60.0)) > 8.0 * tone(tail, note_hz(59.2)), "B must become C");
    }

    #[test]
    fn a_slide_becomes_steps() {
        // One second sliding evenly from A3 up to C4.
        let mut phase = 0.0f32;
        let slide: Vec<f32> = (0..48_000)
            .flat_map(|i| {
                phase = (phase + note_hz(57.0 + 3.0 * i as f32 / 48_000.0) / SAMPLE_RATE).fract();
                let s: f32 = (1..=12).map(|h| (TAU * phase * h as f32).sin() / h as f32).sum();
                [s * 0.2, s * 0.2]
            })
            .collect();
        let tuned = run_tuned(VoiceParams::default(), Some(dry()), slide.clone());
        // Just short of the change of note, the slide is half a semitone away.
        for (at, note) in [(0.28, 58.0), (0.60, 59.0), (0.72, 59.0)] {
            let centre = (at * 48_000.0) as usize + VOCODER_LATENCY - HALF;
            let part = &tuned[centre - 2400..centre + 2400];
            let (on, next) = (tone(part, 3.0 * note_hz(note)), tone(part, 3.0 * note_hz(note + 0.5)));
            assert!(on > 2.0 * next, "at {at}s: note {note} {on}, between notes {next}");
        }
    }

    #[test]
    fn harmonies_add_singers_in_key() {
        let root = voiced(note_hz(60.0), 96_000);
        let c_major = Autotune { scale: Scale::Major, ..dry() };
        let alone = run_tuned(VoiceParams::default(), Some(c_major), root.clone());
        let choir = Autotune { harmony_third: 0.8, harmony_down: 0.8, ..c_major };
        let together = run_tuned(VoiceParams::default(), Some(choir), root);
        // E above, and C below by its third harmonic: a voice carries little
        // at the very bottom, and nobody else here sings that G.
        for (note, harmonic) in [(64.0, 1.0), (48.0, 3.0)] {
            let hz = harmonic * note_hz(note);
            let (without, with) = (tone(&alone[48_000..], hz), tone(&together[48_000..], hz));
            assert!(with > 0.03 && with > 10.0 * without, "note {note}: {without} then {with}");
        }
        assert!(rms(&together[48_000..]) < 1.6 * rms(&alone[48_000..]), "fuller, not louder");
    }

    #[test]
    fn autotune_leaves_breath_alone_and_works_over_every_voice() {
        let hiss: Vec<f32> = {
            let mut rng = 1u32;
            (0..48_000)
                .flat_map(|_| {
                    rng ^= rng << 13;
                    rng ^= rng >> 17;
                    rng ^= rng << 5;
                    let s = (rng as f32 / u32::MAX as f32 - 0.5) * 0.2;
                    [s, s]
                })
                .collect()
        };
        let choir = Autotune { harmony_up: 1.0, harmony_fifth: 1.0, ..dry() };
        let out = run_tuned(VoiceParams::default(), Some(choir), hiss.clone());
        let ratio = rms(&out[24_000..]) / rms(&left(&hiss)[24_000..]);
        assert!((0.7..1.3).contains(&ratio), "breath should pass through, got {ratio}");

        let everything = Autotune {
            harmony_third: 1.0, harmony_fifth: 1.0, harmony_up: 1.0, harmony_down: 1.0,
            vibrato_cents: 200.0, octave: 1, throat: 12.0, warmth: 1.0, shine_db: 12.0, double_mix: 1.0,
            echo_mix: 1.0, echo_feedback: 0.9, reverb_mix: 1.0, reverb_size: 1.0,
            ..dry()
        };
        for voice in builtin_voices() {
            for tune in [dry(), everything] {
                let out = run_tuned(voice.params, Some(tune), voiced(130.0, 96_000));
                assert!(out.iter().all(|s| s.is_finite() && s.abs() < 20.0), "{}: unstable", voice.id);
                assert!(rms(&out[48_000..]) > 0.01, "{}: inaudible", voice.id);
            }
        }
    }

    #[test]
    fn autotune_echo_repeats_and_never_returns_from_the_last_time_it_was_on() {
        let tune = Autotune { echo_mix: 0.8, echo_ms: 400.0, echo_feedback: 0.5, ..dry() };
        let mut buf = voiced(220.0, 9_600); // 0.2 s of voice, then silence
        buf.resize(96_000 * 2, 0.0);
        let mut vc = VoiceChanger::new(VoiceParams::default(), Some(tune));
        let mut first = buf.clone();
        vc.process(&mut first);
        let first = left(&first);
        let start = VOCODER_LATENCY + 19_200; // 400 ms later
        assert!(rms(&first[start + 2400..start + 7200]) > 0.02, "the repeat is missing");
        assert!(rms(&first[14_400..18_000]) < 0.005, "silence between voice and repeat");

        vc.process(&mut buf[..19_200]);
        vc.set_params(VoiceParams::default(), None);
        vc.set_params(VoiceParams::default(), Some(tune));
        let mut silence = vec![0.0f32; 96_000];
        vc.process(&mut silence);
        assert!(silence.iter().all(|s| s.abs() < 1e-6), "an old echo came back");
    }

    #[test]
    fn autotune_reports_the_note_only_while_it_is_on() {
        let mut vc = VoiceChanger::new(VoiceParams::default(), Some(dry()));
        vc.process(&mut voiced(note_hz(57.3), 24_000));
        let r = vc.reading().expect("someone is singing");
        assert!((r.sung - 57.3).abs() < 0.1 && r.note == 57, "{r:?}");
        assert_eq!(vc.latency_frames(), VOCODER_LATENCY);
        vc.set_params(VoiceParams::default(), None);
        assert_eq!((vc.reading(), vc.latency_frames()), (None, 0), "off costs nothing");
    }
}
