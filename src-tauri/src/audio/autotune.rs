//! Autotune: which note is being sung, and how far to move it.
//!
//! This module only decides. The audio is moved by the vocoder in `voice.rs`,
//! which hands over the spectrum of every frame it is about to process, so the
//! pitch is measured on exactly the audio it corrects and tracking adds no
//! delay of its own.
//!
//! ```text
//!   frame spectrum ─ PitchTracker ─ sung note ─ Tuner ─ shift + harmonies ─▶ vocoder
//! ```

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::{Deserialize, Serialize};

use super::dsp::SAMPLE_RATE;

/// The notes autotune may pull to, relative to the key.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", from = "String")]
pub enum Scale {
    /// Every semitone: no need to know the key.
    Chromatic,
    Major,
    Minor,
    HarmonicMinor,
    Dorian,
    Mixolydian,
    MajorPentatonic,
    MinorPentatonic,
    Blues,
    MajorChord,
    MinorChord,
    /// The notes picked by hand (`Autotune::custom_notes`).
    Custom,
}

/// A scale this version does not know must not make the whole settings file
/// unreadable, so it falls back to every note.
impl From<String> for Scale {
    fn from(s: String) -> Self {
        match s.as_str() {
            "major" => Self::Major,
            "minor" => Self::Minor,
            "harmonicMinor" => Self::HarmonicMinor,
            "dorian" => Self::Dorian,
            "mixolydian" => Self::Mixolydian,
            "majorPentatonic" => Self::MajorPentatonic,
            "minorPentatonic" => Self::MinorPentatonic,
            "blues" => Self::Blues,
            "majorChord" => Self::MajorChord,
            "minorChord" => Self::MinorChord,
            "custom" => Self::Custom,
            _ => Self::Chromatic,
        }
    }
}

const ALL_NOTES: u16 = 0x0fff;

/// The autotune settings, as stored in the settings file.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Autotune {
    pub enabled: bool,
    /// Root of the scale: 0 = C … 11 = B.
    pub key: u8,
    pub scale: Scale,
    /// Bit n = pitch class n (0 = C) may be sung. Used by `Scale::Custom`.
    pub custom_notes: u16,
    /// Time taken to reach the right note. 0 = instantly, the hard-tune sound.
    pub speed_ms: f32,
    /// How much of the way to the right note to go (0–1).
    pub amount: f32,
    /// How much of the singer's own wobble survives (0–1).
    pub humanize: f32,
    /// Added vibrato: depth in cents (0 = off) and speed.
    pub vibrato_cents: f32,
    pub vibrato_hz: f32,
    /// Octaves to move the result by (−1, 0, 1).
    pub octave: i8,
    /// Formant shift in semitones: bigger or smaller throat, same note.
    pub throat: f32,
    /// Extra singers in key, each at this level (0 = off).
    pub harmony_third: f32,
    pub harmony_fifth: f32,
    pub harmony_up: f32,
    pub harmony_down: f32,
    pub warmth: f32,
    pub shine_db: f32,
    pub double_mix: f32,
    pub echo_mix: f32,
    pub echo_ms: f32,
    pub echo_feedback: f32,
    pub reverb_mix: f32,
    pub reverb_size: f32,
    pub gain_db: f32,
}

impl Default for Autotune {
    /// Off, and set to "Hard tune" on every note: switching it on is
    /// immediately audible without knowing what key a song is in.
    fn default() -> Self {
        Self {
            enabled: false,
            key: 0,
            scale: Scale::Chromatic,
            custom_notes: ALL_NOTES,
            speed_ms: 0.0,
            amount: 1.0,
            humanize: 0.0,
            vibrato_cents: 0.0,
            vibrato_hz: 5.5,
            octave: 0,
            throat: 0.0,
            harmony_third: 0.0,
            harmony_fifth: 0.0,
            harmony_up: 0.0,
            harmony_down: 0.0,
            warmth: 0.0,
            shine_db: 3.0,
            double_mix: 0.0,
            echo_mix: 0.0,
            echo_ms: 300.0,
            echo_feedback: 0.3,
            reverb_mix: 0.1,
            reverb_size: 0.5,
            gain_db: 0.0,
        }
    }
}

pub const HARMONIES: usize = 4;

impl Autotune {
    /// Every field forced into its valid range, like `VoiceParams::sanitized`:
    /// the settings file can be edited by hand.
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let c = |v: f32, lo: f32, hi: f32, fallback: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                fallback
            }
        };
        Self {
            enabled: self.enabled,
            key: self.key % 12,
            scale: self.scale,
            custom_notes: self.custom_notes & ALL_NOTES,
            speed_ms: c(self.speed_ms, 0.0, 500.0, d.speed_ms),
            amount: c(self.amount, 0.0, 1.0, d.amount),
            humanize: c(self.humanize, 0.0, 1.0, d.humanize),
            vibrato_cents: c(self.vibrato_cents, 0.0, 200.0, d.vibrato_cents),
            vibrato_hz: c(self.vibrato_hz, 1.0, 12.0, d.vibrato_hz),
            octave: self.octave.clamp(-1, 1),
            throat: c(self.throat, -12.0, 12.0, d.throat),
            harmony_third: c(self.harmony_third, 0.0, 1.0, 0.0),
            harmony_fifth: c(self.harmony_fifth, 0.0, 1.0, 0.0),
            harmony_up: c(self.harmony_up, 0.0, 1.0, 0.0),
            harmony_down: c(self.harmony_down, 0.0, 1.0, 0.0),
            warmth: c(self.warmth, 0.0, 1.0, 0.0),
            shine_db: c(self.shine_db, 0.0, 12.0, 0.0),
            double_mix: c(self.double_mix, 0.0, 1.0, 0.0),
            echo_mix: c(self.echo_mix, 0.0, 1.0, 0.0),
            echo_ms: c(self.echo_ms, 20.0, 1000.0, d.echo_ms),
            echo_feedback: c(self.echo_feedback, 0.0, 0.9, d.echo_feedback),
            reverb_mix: c(self.reverb_mix, 0.0, 1.0, 0.0),
            reverb_size: c(self.reverb_size, 0.0, 1.0, d.reverb_size),
            gain_db: c(self.gain_db, -24.0, 12.0, d.gain_db),
        }
    }

    /// The pitch classes that may be sung (bit 0 = C). Never empty: with no
    /// note picked there would be nowhere to go, so that means every note.
    pub fn allowed(&self) -> u16 {
        let steps: &[u8] = match self.scale {
            Scale::Chromatic => return ALL_NOTES,
            Scale::Custom => {
                let picked = self.custom_notes & ALL_NOTES;
                return if picked == 0 { ALL_NOTES } else { picked };
            }
            Scale::Major => &[0, 2, 4, 5, 7, 9, 11],
            Scale::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Scale::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
            Scale::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Scale::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
            Scale::MajorPentatonic => &[0, 2, 4, 7, 9],
            Scale::MinorPentatonic => &[0, 3, 5, 7, 10],
            Scale::Blues => &[0, 3, 5, 6, 7, 10],
            Scale::MajorChord => &[0, 4, 7],
            Scale::MinorChord => &[0, 3, 7],
        };
        steps.iter().fold(0, |mask, s| mask | 1 << ((self.key + s) % 12))
    }

    pub fn harmony_levels(&self) -> [f32; HARMONIES] {
        [self.harmony_third, self.harmony_fifth, self.harmony_up, self.harmony_down]
    }
}

fn allows(mask: u16, note: i32) -> bool {
    mask >> note.rem_euclid(12) & 1 == 1
}

/// A note must be this much closer (semitones) than the current one to take
/// over, so a voice sitting between two notes does not flicker.
const NOTE_STICKINESS: f32 = 0.2;

fn nearest_note(pitch: f32, mask: u16, current: Option<i32>) -> i32 {
    let middle = pitch.round() as i32;
    let distance = |n: i32| (n as f32 - pitch).abs();
    let best = (middle - 12..=middle + 12)
        .filter(|n| allows(mask, *n))
        .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
        .unwrap_or(middle);
    match current {
        Some(n) if allows(mask, n) && distance(n) <= distance(best) + NOTE_STICKINESS => n,
        _ => best,
    }
}

/// Semitones from `note` to each harmony. Thirds and fifths take whichever
/// size belongs to the scale, which is what makes them sound in key.
fn harmony_intervals(note: i32, mask: u16) -> [f32; HARMONIES] {
    let pick = |sizes: [i32; 3]| {
        sizes.into_iter().find(|s| allows(mask, note + s)).unwrap_or(sizes[0]) as f32
    };
    [pick([4, 3, 5]), pick([7, 6, 8]), 12.0, -12.0]
}

// ── Pitch tracking ──────────────────────────────────────────────────────────

/// Lowest and highest notes followed: below a bass, above a soprano.
const MIN_HZ: f32 = 65.0;
const MAX_HZ: f32 = 1100.0;
/// Only this band is listened to for pitch. Above it there is mostly hiss.
const BAND_HZ: (f32, f32) = (50.0, 4000.0);
/// Mean square level below which a frame counts as silence (−60 dBFS).
const SILENCE: f32 = 1e-6;
/// Share of the energy that must be in the band: "s" and "sh" fail this.
const MIN_BAND_SHARE: f32 = 0.15;
/// How repetitive (0–1) a frame must be to count as sung: to start, and,
/// once singing, to carry on.
const VOICED_START: f32 = 0.55;
const VOICED_KEEP: f32 = 0.42;
/// A tone repeats at twice its period too; prefer the shorter, by this much
/// per octave.
const OCTAVE_COST: f32 = 0.03;
/// Preference for staying near the last pitch, per octave of distance.
const JUMP_COST: f32 = 0.08;

fn hz_to_note(hz: f32) -> f32 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

/// Finds the pitch of a frame from its autocorrelation, divided by that of the
/// analysis window (Boersma's method, as used by Praat): accurate to a few
/// cents on a frame only three periods long.
pub struct PitchTracker {
    n: usize,
    inv: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex32>,
    buf: Vec<Complex32>,
    /// 1 / normalised autocorrelation of the window, per lag.
    window_gain: Vec<f32>,
    last: Option<f32>,
}

impl PitchTracker {
    /// `window` is the one applied to the frames whose spectra are passed in.
    pub fn new(window: &[f32]) -> Self {
        let n = window.len();
        let inv = FftPlanner::new().plan_fft_inverse(n);
        let max_lag = (SAMPLE_RATE / MIN_HZ) as usize + 2;
        let acf = |lag: usize| (0..n - lag).map(|i| window[i] * window[i + lag]).sum::<f32>();
        let zero_lag = acf(0);
        Self {
            n,
            scratch: vec![Complex32::new(0.0, 0.0); inv.get_inplace_scratch_len()],
            inv,
            buf: vec![Complex32::new(0.0, 0.0); n],
            window_gain: (0..=max_lag).map(|lag| zero_lag / acf(lag)).collect(),
            last: None,
        }
    }

    /// The pitch of a frame as a (fractional) MIDI note, or None for silence,
    /// breath and consonants. `spectrum` is the FFT of the windowed frame.
    pub fn detect(&mut self, spectrum: &[Complex32]) -> Option<f32> {
        self.last = self.find(spectrum);
        self.last
    }

    fn find(&mut self, spectrum: &[Complex32]) -> Option<f32> {
        let n = self.n;
        let bin = |hz: f32| (hz * n as f32 / SAMPLE_RATE) as usize;
        let (lo, hi) = (bin(BAND_HZ.0), bin(BAND_HZ.1));
        let (mut total, mut band) = (0.0f32, 0.0f32);
        self.buf.fill(Complex32::new(0.0, 0.0));
        for (k, c) in spectrum.iter().enumerate().take(n / 2).skip(1) {
            let power = c.norm_sqr();
            total += power;
            if k >= lo && k <= hi {
                band += power;
                self.buf[k].re = power;
                self.buf[n - k].re = power;
            }
        }
        // 0.375 = mean square of the Hann window.
        let mean_square = 2.0 * total / (n as f32 * n as f32 * 0.375);
        if mean_square < SILENCE || band < MIN_BAND_SHARE * total {
            return None;
        }
        self.inv.process_with_scratch(&mut self.buf, &mut self.scratch);

        let zero_lag = self.buf[0].re;
        let r = |lag: usize| self.buf[lag].re / zero_lag * self.window_gain[lag];
        let first = (SAMPLE_RATE / MAX_HZ) as usize;
        let last = self.window_gain.len() - 2;
        let threshold = if self.last.is_some() { VOICED_KEEP } else { VOICED_START };
        let mut best: Option<(f32, f32)> = None; // (score, note)
        for lag in first..=last {
            let (a, b, c) = (r(lag - 1), r(lag), r(lag + 1));
            if b < threshold || b < a || b <= c {
                continue;
            }
            // The true peak lies between samples: fit a parabola.
            let curve = a - 2.0 * b + c;
            let offset = if curve < 0.0 { (0.5 * (a - c) / curve).clamp(-0.5, 0.5) } else { 0.0 };
            let height = (b - 0.25 * (a - c) * offset).min(1.0);
            let period = lag as f32 + offset;
            let note = hz_to_note(SAMPLE_RATE / period);
            let jump = self.last.map_or(0.0, |l| ((note - l).abs() / 12.0).min(1.0));
            let score = height - OCTAVE_COST * (period / first as f32).log2() - JUMP_COST * jump;
            if best.map_or(true, |(s, _)| score > s) {
                best = Some((score, note));
            }
        }
        best.map(|(_, note)| note)
    }

    pub fn reset(&mut self) {
        self.last = None;
    }
}

// ── Correction ──────────────────────────────────────────────────────────────

/// Keep going through gaps this short (ms): a momentary loss of tracking in
/// the middle of a note should not be heard.
const HOLD_MS: f32 = 60.0;
/// Return to the natural pitch this fast (ms) once the voice has stopped.
const RELEASE_MS: f32 = 30.0;
/// The singer's steady pitch is the average over about this long (ms);
/// movement faster than that is their wobble.
const WOBBLE_MS: f32 = 150.0;
/// A jump bigger than this (semitones) is distrusted for a few frames: it is
/// more likely a tracking slip than singing.
const SLIP: f32 = 9.0;
const SLIP_FRAMES: u32 = 3;

/// What the vocoder should do to one frame.
#[derive(Clone, Copy, Debug)]
pub struct Shift {
    /// Semitones to add to whatever pitch shift the voice itself asks for.
    pub semitones: f32,
    /// Distance of each harmony from the main voice, in semitones.
    pub intervals: [f32; HARMONIES],
    /// 0–1: fades the harmonies out on breaths and consonants.
    pub voiced: f32,
}

/// The note being sung and the one it is pulled to, for the UI.
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// MIDI note, with a fraction for how far off it is.
    pub sung: f32,
    pub note: i32,
}

pub struct Tuner {
    /// Time between frames, ms.
    step_ms: f32,
    /// Semitones of correction currently applied.
    correction: f32,
    steady: f32,
    last: f32,
    note: Option<i32>,
    unvoiced_ms: f32,
    slips: u32,
    vibrato_phase: f32,
    vibrato_level: f32,
    intervals: [f32; HARMONIES],
    voiced: f32,
    reading: Option<Reading>,
}

impl Tuner {
    pub fn new(hop: usize) -> Self {
        Self {
            step_ms: hop as f32 * 1000.0 / SAMPLE_RATE,
            correction: 0.0,
            steady: 0.0,
            last: 0.0,
            note: None,
            unvoiced_ms: f32::MAX,
            slips: 0,
            vibrato_phase: 0.0,
            vibrato_level: 0.0,
            intervals: [4.0, 7.0, 12.0, -12.0],
            voiced: 0.0,
            reading: None,
        }
    }

    pub fn reset(&mut self) {
        *self = Self { step_ms: self.step_ms, ..Self::new(0) };
    }

    pub fn reading(&self) -> Option<Reading> {
        self.reading
    }

    /// Fraction of the way to a target to move in one frame.
    fn rate(&self, time_ms: f32) -> f32 {
        if time_ms <= 0.0 {
            1.0
        } else {
            1.0 - (-self.step_ms / time_ms).exp()
        }
    }

    /// `sung` is the tracked pitch; `voice_pitch` is the shift the selected
    /// voice adds. It is the sum that must land on a note, so a deep or squeaky
    /// voice ends up in key too.
    pub fn step(&mut self, sung: Option<f32>, voice_pitch: f32, tune: &Autotune) -> Shift {
        match sung {
            Some(sung) => self.follow(sung, voice_pitch, tune),
            None => {
                self.unvoiced_ms = (self.unvoiced_ms + self.step_ms).min(1e6);
                self.voiced -= self.voiced * self.rate(RELEASE_MS);
                if self.unvoiced_ms > HOLD_MS {
                    self.correction -= self.correction * self.rate(RELEASE_MS);
                    self.vibrato_level -= self.vibrato_level * self.rate(RELEASE_MS);
                    self.note = None;
                    self.reading = None;
                }
            }
        }
        self.vibrato_phase = (self.vibrato_phase + tune.vibrato_hz * self.step_ms / 1000.0).fract();
        let vibrato = (std::f32::consts::TAU * self.vibrato_phase).sin()
            * self.vibrato_level
            * tune.vibrato_cents
            / 100.0;
        Shift {
            semitones: self.correction + vibrato + 12.0 * tune.octave as f32,
            intervals: self.intervals,
            voiced: self.voiced,
        }
    }

    fn follow(&mut self, sung: f32, voice_pitch: f32, tune: &Autotune) {
        let fresh = self.unvoiced_ms > HOLD_MS;
        if fresh {
            // A new phrase starts from its own pitch, not where the last ended.
            self.correction = 0.0;
            self.steady = sung;
            self.note = None;
        } else if (sung - self.last).abs() > SLIP && self.slips < SLIP_FRAMES {
            self.slips += 1;
            return;
        }
        self.slips = 0;
        self.unvoiced_ms = 0.0;
        self.last = sung;

        // Never far behind, so moving to another note is not taken for wobble.
        self.steady += (sung - self.steady) * self.rate(WOBBLE_MS);
        self.steady = self.steady.clamp(sung - 0.5, sung + 0.5);
        let wobble = sung - self.steady;

        let mask = tune.allowed();
        let pitch = sung + voice_pitch - tune.humanize * wobble;
        let note = nearest_note(pitch, mask, self.note);
        let wanted = tune.amount * (note as f32 - pitch);
        // About 95% there after three time constants: call that arriving.
        self.correction += (wanted - self.correction) * self.rate(tune.speed_ms / 3.0);

        let rate = if fresh { 1.0 } else { self.rate(10.0) };
        for (now, want) in self.intervals.iter_mut().zip(harmony_intervals(note, mask)) {
            *now += (want - *now) * rate;
        }
        // Vibrato blooms once a note is held, as a singer's does.
        if self.note != Some(note) {
            self.vibrato_level *= 0.3;
        }
        self.vibrato_level += (1.0 - self.vibrato_level) * self.rate(200.0);
        self.voiced += (1.0 - self.voiced) * self.rate(8.0);
        self.note = Some(note);
        self.reading = Some(Reading { sung, note });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const N: usize = 2048;
    const HOP: usize = 256;


    fn track(signal: impl Fn(usize) -> f32) -> Option<f32> {
        let window: Vec<f32> =
            (0..N).map(|i| 0.5 - 0.5 * (TAU * i as f32 / N as f32).cos()).collect();
        let mut buf: Vec<Complex32> =
            (0..N).map(|i| Complex32::new(signal(i) * window[i], 0.0)).collect();
        FftPlanner::new().plan_fft_forward(N).process(&mut buf);
        PitchTracker::new(&window).detect(&buf)
    }

    /// Harmonics rolling off at 1/h, with the phases scattered.
    fn voiced(f0: f32, i: usize) -> f32 {
        let t = i as f32 / SAMPLE_RATE;
        (1..=20).map(|h| (TAU * f0 * h as f32 * t + (h * h) as f32).sin() / h as f32).sum::<f32>() * 0.1
    }

    fn noise(i: usize) -> f32 {
        let mut x = (i as u32 + 1).wrapping_mul(0x9e37_79b9);
        x ^= x >> 15;
        x = x.wrapping_mul(0x85eb_ca6b);
        x ^= x >> 13;
        x as f32 / u32::MAX as f32 - 0.5
    }

    #[test]
    fn tracks_every_singing_voice_within_a_few_cents() {
        for f0 in [75.0f32, 98.3, 130.0, 187.7, 261.6, 440.0, 622.0, 880.0, 1040.0] {
            let got = track(|i| voiced(f0, i)).unwrap_or_else(|| panic!("{f0} Hz not heard"));
            let cents = (got - hz_to_note(f0)) * 100.0;
            assert!(cents.abs() < 8.0, "{f0} Hz: off by {cents} cents");
        }
        assert!((hz_to_note(440.0) - 69.0).abs() < 1e-4);
    }

    #[test]
    fn a_missing_fundamental_and_background_noise_do_not_fool_the_tracker() {
        // Small mics drop the fundamental of a low voice entirely.
        let thin = track(|i| voiced(110.0, i) - (TAU * 110.0 * i as f32 / SAMPLE_RATE + 1.0).sin() * 0.1);
        assert!((thin.unwrap() - 45.0).abs() < 0.1, "got {thin:?}");
        let noisy = track(|i| voiced(150.0, i) + noise(i) * 0.1);
        assert!((noisy.unwrap() - hz_to_note(150.0)).abs() < 0.15, "got {noisy:?}");
    }

    #[test]
    fn silence_and_breath_have_no_pitch() {
        assert_eq!(track(|_| 0.0), None);
        assert_eq!(track(|i| voiced(150.0, i) * 1e-4), None, "far too quiet to be singing");
        assert_eq!(track(|i| noise(i) * 0.3), None);
        // "sss": nothing but high-frequency hiss.
        assert_eq!(track(|i| (noise(i + 1) - noise(i)) * 0.3), None);
    }

    fn names(t: Autotune) -> Vec<u8> {
        let mask = t.allowed();
        (0..12).filter(|n| mask >> n & 1 == 1).collect()
    }

    #[test]
    fn scales_follow_the_key() {
        let t = |key, scale| Autotune { key, scale, ..Default::default() };
        assert_eq!(names(t(0, Scale::Major)), [0, 2, 4, 5, 7, 9, 11]);
        assert_eq!(names(t(9, Scale::Minor)), names(t(0, Scale::Major)), "A minor is C major");
        assert_eq!(names(t(7, Scale::Major)), [0, 2, 4, 6, 7, 9, 11], "G major has an F sharp");
        assert_eq!(names(t(3, Scale::Chromatic)).len(), 12);
        let mine = Autotune { scale: Scale::Custom, custom_notes: 0b1001, key: 5, ..Default::default() };
        assert_eq!(names(mine), [0, 3], "picked notes are absolute, whatever the key");
        let none = Autotune { custom_notes: 0, ..mine };
        assert_eq!(names(none).len(), 12, "no notes picked cannot mean nowhere to go");
    }

    #[test]
    fn notes_snap_to_the_scale_and_do_not_flicker() {
        let c_major = Autotune { scale: Scale::Major, ..Default::default() }.allowed();
        assert_eq!(nearest_note(61.3, c_major, None), 62);
        assert_eq!(nearest_note(60.9, c_major, None), 60);
        // Just past half way: whoever holds the note keeps it.
        assert_eq!(nearest_note(61.05, c_major, Some(60)), 60);
        assert_eq!(nearest_note(61.05, c_major, None), 62);
        assert_eq!(nearest_note(61.5, c_major, Some(60)), 62);
        assert_eq!(nearest_note(61.0, c_major, Some(61)), 60, "a note outside the scale has no hold");
        assert_eq!(nearest_note(66.4, 1, None), 72, "one note: nearest octave of it");
    }

    #[test]
    fn harmonies_stay_in_key() {
        let c_major = Autotune { scale: Scale::Major, ..Default::default() }.allowed();
        assert_eq!(harmony_intervals(60, c_major), [4.0, 7.0, 12.0, -12.0], "C: E and G");
        assert_eq!(harmony_intervals(62, c_major)[0], 3.0, "D: F, not F sharp");
        assert_eq!(harmony_intervals(71, c_major)[1], 6.0, "B: F, not F sharp");
        for scale in [Scale::Major, Scale::Minor, Scale::MajorPentatonic, Scale::MinorPentatonic] {
            let mask = Autotune { scale, key: 2, ..Default::default() }.allowed();
            for note in (48..72).filter(|n| allows(mask, *n)) {
                assert!(allows(mask, note + harmony_intervals(note, mask)[0] as i32), "{scale:?} {note}");
            }
        }
    }

    /// Resulting pitch for each frame of a sung melody.
    fn tuned(tune: Autotune, sung: impl Iterator<Item = f32>) -> Vec<f32> {
        let mut tuner = Tuner::new(HOP);
        sung.map(|s| s + tuner.step(Some(s), 0.0, &tune).semitones).collect()
    }

    /// A held note, a third of a semitone flat, with a 5 Hz wobble.
    fn wobbly() -> impl Iterator<Item = f32> {
        (0..400).map(|i| 56.7 + 0.25 * (TAU * 5.0 * i as f32 * HOP as f32 / SAMPLE_RATE).sin())
    }

    fn spread(x: &[f32]) -> f32 {
        x.iter().fold(f32::MIN, |a, b| a.max(*b)) - x.iter().fold(f32::MAX, |a, b| a.min(*b))
    }

    #[test]
    fn hard_tune_is_dead_flat_from_the_first_frame() {
        let out = tuned(Autotune::default(), wobbly());
        assert!(out.iter().all(|p| (p - 57.0).abs() < 1e-3), "wobble must be gone: {:?}", &out[..5]);
    }

    #[test]
    fn speed_amount_and_wobble_each_do_their_job() {
        let flat = || std::iter::repeat(56.7).take(400);
        // 300 ms: audibly still on its way at 50 ms, arrived by 300.
        let slow = tuned(Autotune { speed_ms: 300.0, ..Default::default() }, flat());
        assert!(slow[9] < 56.9 && slow[56] > 56.97, "{} then {}", slow[9], slow[56]);
        let half = tuned(Autotune { amount: 0.5, ..Default::default() }, flat());
        assert!((half[399] - 56.85).abs() < 1e-3);
        let off = tuned(Autotune { amount: 0.0, ..Default::default() }, wobbly());
        assert!(off.iter().zip(wobbly()).all(|(a, b)| (a - b).abs() < 1e-4));
        // Keeping the wobble still centres the note.
        let natural = tuned(Autotune { humanize: 1.0, ..Default::default() }, wobbly());
        let tail = &natural[150..];
        assert!(spread(tail) > 0.3, "wobble should survive, spread {}", spread(tail));
        let mean = tail.iter().sum::<f32>() / tail.len() as f32;
        assert!((mean - 57.0).abs() < 0.05, "centred on the note, got {mean}");
    }

    #[test]
    fn vibrato_and_octave_are_added_on_top() {
        let tune = Autotune { vibrato_cents: 50.0, octave: 1, ..Default::default() };
        let out = tuned(tune, std::iter::repeat(57.2).take(600));
        let tail = &out[300..];
        assert!((spread(tail) - 1.0).abs() < 0.05, "±50 cents expected, got {}", spread(tail));
        let mean = tail.iter().sum::<f32>() / tail.len() as f32;
        assert!((mean - 69.0).abs() < 0.1, "an octave above, got {mean}");
    }

    #[test]
    fn a_pitched_voice_still_lands_in_key() {
        let tune = Autotune { scale: Scale::Major, ..Default::default() };
        let mut tuner = Tuner::new(HOP);
        let out = 60.0 - 3.5 + tuner.step(Some(60.0), -3.5, &tune).semitones;
        assert!((out - 57.0).abs() < 1e-3 || (out - 55.0).abs() < 1e-3, "got {out}");
    }

    #[test]
    fn short_gaps_are_bridged_and_silence_lets_go() {
        let tune = Autotune::default();
        let mut tuner = Tuner::new(HOP);
        for _ in 0..50 {
            tuner.step(Some(56.7), 0.0, &tune);
        }
        assert!((tuner.step(None, 0.0, &tune).semitones - 0.3).abs() < 1e-3);
        assert!(tuner.reading().is_some());
        // One wild frame (an octave slip) is ignored…
        let slip = tuner.step(Some(68.7), 0.0, &tune);
        assert!((slip.semitones - 0.3).abs() < 1e-3);
        // …and after a real pause nothing is left applied.
        let mut last = slip;
        for _ in 0..80 {
            last = tuner.step(None, 0.0, &tune);
        }
        assert!(last.semitones.abs() < 0.01 && last.voiced < 0.01);
        assert_eq!(tuner.reading(), None);
    }

    #[test]
    fn hostile_or_unknown_settings_are_made_safe() {
        let t: Autotune = serde_json::from_str(
            r#"{"enabled":true,"scale":"klingon","key":200,"speedMs":-5,"octave":9,"echoFeedback":40,"new":1}"#,
        )
        .unwrap();
        let t = t.sanitized();
        assert_eq!((t.scale, t.key, t.speed_ms, t.octave, t.echo_feedback), (Scale::Chromatic, 8, 0.0, 1, 0.9));
        let text = serde_json::to_string(&Autotune { scale: Scale::MinorPentatonic, ..t }).unwrap();
        assert!(text.contains(r#""scale":"minorPentatonic""#), "{text}");
        assert_eq!(serde_json::from_str::<Autotune>(&text).unwrap().scale, Scale::MinorPentatonic);
        assert_eq!(Autotune::default(), Autotune::default().sanitized());
    }
}
