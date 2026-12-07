//! Small DSP blocks used by the mixer. Everything here works on interleaved
//! stereo f32 at the engine rate (48 kHz) and is allocation-free once built.

use std::collections::VecDeque;

use nnnoiseless::DenoiseState;

pub const SAMPLE_RATE: f32 = 48_000.0;

/// Soundboard faders read 0–150% but loudness is perceived roughly
/// logarithmically, so a raw linear gain makes even "low" settings sound loud.
/// Square the 0–1 range into an audio taper (50% → −12 dB, 25% → −24 dB);
/// values above unity stay linear so the up-to-150% boost is unchanged.
pub fn clip_volume_curve(v: f32) -> f32 {
    if v <= 1.0 {
        v * v
    } else {
        v
    }
}

/// A gain that glides to its target with a 20 ms time constant, so slider
/// moves never produce zipper noise or clicks.
pub struct SmoothGain {
    current: f32,
    target: f32,
    coef: f32,
}

impl SmoothGain {
    pub fn new(value: f32) -> Self {
        Self {
            current: value,
            target: value,
            coef: 1.0 - (-1.0 / (0.02 * SAMPLE_RATE)).exp(),
        }
    }

    pub fn set(&mut self, target: f32) {
        self.target = target;
    }

    #[inline]
    pub fn next(&mut self) -> f32 {
        self.current += (self.target - self.current) * self.coef;
        self.current
    }

    /// True when the gain sits at zero and is staying there.
    pub fn is_silent(&self) -> bool {
        self.target == 0.0 && self.current.abs() < 1e-5
    }

    pub fn apply(&mut self, buf: &mut [f32]) {
        for frame in buf.chunks_exact_mut(2) {
            let g = self.next();
            frame[0] *= g;
            frame[1] *= g;
        }
    }
}

/// DC / subsonic blocker: 2nd-order Butterworth highpass at 80 Hz. Always in
/// the mic chain. Mic ADCs leave a tiny DC offset or sub-bass rumble that is
/// inaudible but is a constant non-zero level, which pegs the noise gate open
/// and makes Discord's voice detector think you are talking forever.
pub struct Highpass {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z: [[f32; 2]; 2],
}

impl Highpass {
    pub fn new(freq: f32, q: f32) -> Self {
        let w0 = 2.0 * std::f32::consts::PI * freq / SAMPLE_RATE;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 + cos) / 2.0 / a0,
            b1: -(1.0 + cos) / a0,
            b2: (1.0 + cos) / 2.0 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z: [[0.0; 2]; 2],
        }
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        for frame in buf.chunks_exact_mut(2) {
            for ch in 0..2 {
                // Transposed direct form II.
                let x = frame[ch];
                let y = self.b0 * x + self.z[ch][0];
                self.z[ch][0] = self.b1 * x - self.a1 * y + self.z[ch][1];
                self.z[ch][1] = self.b2 * x - self.a2 * y;
                frame[ch] = y;
            }
        }
        // Flush denormals so a silent mic does not burn CPU.
        for ch in 0..2 {
            for s in 0..2 {
                if self.z[ch][s].abs() < 1e-20 {
                    self.z[ch][s] = 0.0;
                }
            }
        }
    }
}

/// Noise gate: envelope follower with hysteresis (closes 6 dB below the open
/// threshold) and gentle 2 ms / 120 ms attack / release, so gating never
/// sounds choppy.
pub struct Gate {
    envelope: f32,
    gain: f32,
    attack: f32,
    release: f32,
    threshold: f32,
}

impl Gate {
    pub fn new(threshold_db: f32) -> Self {
        Self {
            envelope: 0.0,
            gain: 1.0,
            attack: (-1.0 / (0.002 * SAMPLE_RATE)).exp(),
            release: (-1.0 / (0.12 * SAMPLE_RATE)).exp(),
            threshold: db_to_gain(threshold_db),
        }
    }

    pub fn set_threshold_db(&mut self, db: f32) {
        self.threshold = db_to_gain(db);
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let close = self.threshold * 0.5;
        for frame in buf.chunks_exact_mut(2) {
            let peak = frame[0].abs().max(frame[1].abs());
            self.envelope = peak.max(self.envelope * 0.9995);
            let open = self.envelope > if self.gain > 0.5 { close } else { self.threshold };
            let target = if open { 1.0 } else { 0.0 };
            let coef = if target > self.gain { self.attack } else { self.release };
            self.gain = target + (self.gain - target) * coef;
            frame[0] *= self.gain;
            frame[1] *= self.gain;
        }
        if self.gain < 1e-12 {
            self.gain = 0.0;
        }
    }
}

pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Master-bus limiter. Overlapping clips plus voice easily sum past 0 dBFS;
/// without this they clip harshly in the call. Threshold −1.5 dB, 20:1, 1 ms
/// attack, 120 ms release, stereo-linked, with a 2 ms look-ahead so the gain
/// is already down when a transient arrives. Speech alone rarely reaches it.
pub struct Limiter {
    delay: Vec<f32>,
    pos: usize,
    env_db: f32,
    attack: f32,
    release: f32,
}

const LIMITER_THRESHOLD_DB: f32 = -1.5;
const LIMITER_RATIO: f32 = 20.0;
const LIMITER_LOOKAHEAD: usize = 96; // frames = 2 ms

impl Limiter {
    pub fn new() -> Self {
        Self {
            delay: vec![0.0; LIMITER_LOOKAHEAD * 2],
            pos: 0,
            env_db: 0.0,
            attack: (-1.0 / (0.001 * SAMPLE_RATE)).exp(),
            release: (-1.0 / (0.12 * SAMPLE_RATE)).exp(),
        }
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        for frame in buf.chunks_exact_mut(2) {
            let peak = frame[0].abs().max(frame[1].abs());
            // Gain reduction (in dB, >= 0) this input sample asks for.
            let over = if peak > 1e-6 {
                (20.0 * peak.log10() - LIMITER_THRESHOLD_DB).max(0.0)
            } else {
                0.0
            };
            let wanted = over * (1.0 - 1.0 / LIMITER_RATIO);
            let coef = if wanted > self.env_db { self.attack } else { self.release };
            self.env_db = wanted + (self.env_db - wanted) * coef;
            if self.env_db < 1e-6 {
                self.env_db = 0.0;
            }
            let gain = if self.env_db > 0.0 { db_to_gain(-self.env_db) } else { 1.0 };

            let i = self.pos * 2;
            let (dl, dr) = (self.delay[i], self.delay[i + 1]);
            self.delay[i] = frame[0];
            self.delay[i + 1] = frame[1];
            self.pos = (self.pos + 1) % LIMITER_LOOKAHEAD;
            // Final safety clamp: nothing above full scale ever reaches the cable.
            frame[0] = (dl * gain).clamp(-1.0, 1.0);
            frame[1] = (dr * gain).clamp(-1.0, 1.0);
        }
    }
}

/// RNNoise neural noise suppression (the `nnnoiseless` port), mic path only.
/// RNNoise works on fixed 480-sample frames, so input is collected into
/// frames and output is delayed by one frame (10 ms) — the same latency the
/// browser worklet version had.
pub struct Denoiser {
    states: [Box<DenoiseState<'static>>; 2],
    input: [Vec<f32>; 2],
    frame_out: [f32; DenoiseState::FRAME_SIZE],
    output: [VecDeque<f32>; 2],
}

impl Denoiser {
    pub fn new() -> Self {
        let frame = DenoiseState::FRAME_SIZE;
        let prefilled = || {
            let mut q = VecDeque::with_capacity(frame * 4);
            q.extend(std::iter::repeat(0.0).take(frame));
            q
        };
        Self {
            states: [DenoiseState::new(), DenoiseState::new()],
            input: [Vec::with_capacity(frame), Vec::with_capacity(frame)],
            frame_out: [0.0; DenoiseState::FRAME_SIZE],
            output: [prefilled(), prefilled()],
        }
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        const SCALE: f32 = 32768.0; // RNNoise expects 16-bit-range samples
        for frame in buf.chunks_exact_mut(2) {
            self.input[0].push(frame[0] * SCALE);
            self.input[1].push(frame[1] * SCALE);
            if self.input[0].len() == DenoiseState::FRAME_SIZE {
                self.states[0].process_frame(&mut self.frame_out, &self.input[0]);
                self.output[0].extend(self.frame_out.iter().map(|s| s / SCALE));
                // Nearly every microphone is mono, delivered as two identical
                // channels: run the network once and reuse the result, which
                // halves the engine's largest CPU cost.
                if self.input[0] != self.input[1] {
                    self.states[1].process_frame(&mut self.frame_out, &self.input[1]);
                }
                self.output[1].extend(self.frame_out.iter().map(|s| s / SCALE));
                self.input[0].clear();
                self.input[1].clear();
            }
            frame[0] = self.output[0].pop_front().unwrap_or(0.0);
            frame[1] = self.output[1].pop_front().unwrap_or(0.0);
        }
    }
}

/// Reads interleaved stereo frames out of a ring buffer that is filled by a
/// different audio device, compensating for the two devices' clocks drifting
/// apart. Devices that both claim "48 kHz" differ by tens of ppm; without
/// correction the ring slowly empties or overflows and clicks every few
/// minutes. A slow control loop nudges the read rate (at most ±0.2%, far below
/// audible pitch change) to hold the ring near its target fill, interpolating
/// with a 4-point Hermite spline.
pub struct DriftReader {
    rx: rtrb::Consumer<f32>,
    hist: [[f32; 2]; 4],
    frac: f64,
    ratio: f64,
    target: usize,
    fill_avg: f64,
    primed: bool,
}

impl DriftReader {
    /// `target_frames` is the fill level to hold — the latency this hop adds.
    pub fn new(rx: rtrb::Consumer<f32>, target_frames: usize) -> Self {
        Self {
            rx,
            hist: [[0.0; 2]; 4],
            frac: 0.0,
            ratio: 1.0,
            target: target_frames,
            fill_avg: target_frames as f64,
            primed: false,
        }
    }

    fn available_frames(&self) -> usize {
        self.rx.slots() / 2
    }

    fn pull(&mut self) -> Option<[f32; 2]> {
        let l = self.rx.pop().ok()?;
        let r = self.rx.pop().ok()?;
        Some([l, r])
    }

    /// Fill `out` (interleaved stereo). Outputs silence while the ring is
    /// (re)building its cushion.
    pub fn read(&mut self, out: &mut [f32]) {
        let mut avail = self.available_frames();

        // A long stall on our side (or a burst on theirs) left far more than
        // the cushion: drop the excess rather than play it late forever.
        if avail > self.target * 4 + 4800 {
            let drop = avail - self.target;
            for _ in 0..drop {
                self.pull();
            }
            avail = self.available_frames();
            self.fill_avg = self.target as f64;
        }

        if !self.primed {
            if avail < self.target.max(4) {
                out.fill(0.0);
                return;
            }
            for i in 0..4 {
                self.hist[i] = self.pull().unwrap_or([0.0; 2]);
            }
            self.frac = 0.0;
            self.fill_avg = self.target as f64;
            self.primed = true;
        }

        self.fill_avg += (self.available_frames() as f64 - self.fill_avg) * 0.02;
        let err = (self.fill_avg - self.target as f64) / self.target as f64;
        self.ratio = 1.0 + (err * 0.002).clamp(-0.002, 0.002);

        let frames = out.len() / 2;
        for f in 0..frames {
            let t = self.frac as f32;
            for ch in 0..2 {
                out[f * 2 + ch] = hermite(
                    self.hist[0][ch],
                    self.hist[1][ch],
                    self.hist[2][ch],
                    self.hist[3][ch],
                    t,
                );
            }
            self.frac += self.ratio;
            while self.frac >= 1.0 {
                self.frac -= 1.0;
                match self.pull() {
                    Some(next) => {
                        self.hist[0] = self.hist[1];
                        self.hist[1] = self.hist[2];
                        self.hist[2] = self.hist[3];
                        self.hist[3] = next;
                    }
                    None => {
                        // Underrun: go quiet and rebuild the cushion.
                        self.primed = false;
                        self.hist = [[0.0; 2]; 4];
                        out[(f + 1) * 2..].fill(0.0);
                        return;
                    }
                }
            }
        }
    }
}

/// 4-point, 3rd-order Hermite interpolation between y1 and y2.
#[inline]
fn hermite(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c0 = y1;
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + c0
}

/// Push interleaved stereo frames into a ring, dropping whole frames (never
/// half of one) when the reader has fallen behind.
pub fn push_frames(tx: &mut rtrb::Producer<f32>, samples: &[f32]) {
    for frame in samples.chunks_exact(2) {
        if tx.slots() < 2 {
            return;
        }
        let _ = tx.push(frame[0]);
        let _ = tx.push(frame[1]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_curve_is_audio_taper_below_unity() {
        assert!((clip_volume_curve(0.5) - 0.25).abs() < 1e-6);
        assert!((clip_volume_curve(1.0) - 1.0).abs() < 1e-6);
        assert!((clip_volume_curve(1.5) - 1.5).abs() < 1e-6);
    }

    #[test]
    fn highpass_removes_dc() {
        let mut hp = Highpass::new(80.0, 0.707);
        let mut buf = vec![0.5f32; 48_000 * 2];
        hp.process(&mut buf);
        let tail = &buf[buf.len() - 200..];
        assert!(tail.iter().all(|s| s.abs() < 1e-3), "DC should decay to ~0");
    }

    #[test]
    fn highpass_passes_voice_band() {
        let mut hp = Highpass::new(80.0, 0.707);
        let mut buf: Vec<f32> = (0..48_000)
            .flat_map(|i| {
                let s = (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / SAMPLE_RATE).sin() * 0.5;
                [s, s]
            })
            .collect();
        hp.process(&mut buf);
        let peak = buf[48_000..].iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!((peak - 0.5).abs() < 0.01, "1 kHz should pass unchanged, got {peak}");
    }

    #[test]
    fn gate_closes_on_silence_and_opens_on_signal() {
        let mut gate = Gate::new(-50.0);
        let mut quiet = vec![0.0005f32; 48_000 * 2]; // −66 dB, below threshold
        gate.process(&mut quiet);
        assert!(quiet[quiet.len() - 1].abs() < 1e-6, "gate should be closed");
        let mut loud = vec![0.1f32; 4800 * 2];
        gate.process(&mut loud);
        assert!((loud[loud.len() - 1] - 0.1).abs() < 1e-3, "gate should be open");
    }

    #[test]
    fn limiter_holds_peaks_under_full_scale_and_leaves_quiet_audio_alone() {
        let mut lim = Limiter::new();
        let mut loud = vec![2.0f32; 9600 * 2];
        lim.process(&mut loud);
        assert!(loud.iter().all(|s| s.abs() <= 1.0));
        let settled = loud[loud.len() - 1];
        assert!(settled < 0.9, "sustained +6 dB input should be held near threshold, got {settled}");

        let mut lim = Limiter::new();
        let mut quiet = vec![0.25f32; 4800 * 2];
        lim.process(&mut quiet);
        assert!((quiet[quiet.len() - 1] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn drift_reader_passes_audio_through_and_survives_underrun() {
        let (mut tx, rx) = rtrb::RingBuffer::new(48_000);
        let mut reader = DriftReader::new(rx, 480);
        let mut out = vec![1.0f32; 480 * 2];
        reader.read(&mut out);
        assert!(out.iter().all(|s| *s == 0.0), "silent until primed");

        let ramp: Vec<f32> = (0..2000).flat_map(|i| [i as f32, i as f32]).collect();
        push_frames(&mut tx, &ramp);
        reader.read(&mut out);
        // A linear ramp must come out as a linear ramp (Hermite is exact on lines).
        let step = out[4] - out[2];
        assert!((step - 1.0).abs() < 0.01, "expected unit steps, got {step}");

        // Drain it dry: must go silent, not panic or repeat stale samples.
        let mut big = vec![0.0f32; 4000 * 2];
        reader.read(&mut big);
        assert_eq!(big[big.len() - 1], 0.0);
    }

    #[test]
    fn denoiser_shares_work_for_mono_but_treats_real_stereo_per_channel() {
        let noise = |seed: u32, n: usize| -> Vec<f32> {
            let mut x = seed;
            (0..n)
                .map(|_| {
                    x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    ((x >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.2
                })
                .collect()
        };
        let (a, b) = (noise(1, 4800), noise(2, 4800));

        let mut mono: Vec<f32> = a.iter().flat_map(|s| [*s, *s]).collect();
        Denoiser::new().process(&mut mono);
        assert!(mono.chunks_exact(2).all(|f| f[0] == f[1]), "mono in, identical channels out");

        let mut stereo: Vec<f32> = a.iter().zip(&b).flat_map(|(l, r)| [*l, *r]).collect();
        Denoiser::new().process(&mut stereo);
        assert!(stereo.chunks_exact(2).any(|f| f[0] != f[1]), "different channels stay different");
        // The left channel is processed the same way in both cases.
        assert!(mono.chunks_exact(2).zip(stereo.chunks_exact(2)).all(|(m, s)| m[0] == s[0]));
    }

    #[test]
    fn denoiser_keeps_length_and_stays_finite() {
        let mut dn = Denoiser::new();
        let mut buf: Vec<f32> = (0..4800)
            .flat_map(|i| {
                let s = (2.0 * std::f32::consts::PI * 300.0 * i as f32 / SAMPLE_RATE).sin() * 0.2;
                [s, s]
            })
            .collect();
        dn.process(&mut buf);
        assert_eq!(buf.len(), 9600);
        assert!(buf.iter().all(|s| s.is_finite() && s.abs() <= 1.5));
    }
}
