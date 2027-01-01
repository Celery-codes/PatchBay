//! The mix bus. Everything audible in the virtual mic flows through here.
//!
//! ```text
//!   mic (WASAPI capture) ─ micGain ─[RNNoise?]─ highpass ─[gate?]─[voice changer?]─ micBus ─┐
//!   clip voices ─ per-pad gain ─ clipBus (× clipGain) ─[Soundboard→mic ON]───────────┤
//!   shared audio (WASAPI loopback) ─ sharedGain ─[Audio Sharing ON only]─────────────┤
//!                                                                                    ▼
//!                                                    masterGain → limiter → CABLE Input
//!
//!   local monitor (headphones) = clipBus + editor previews + micBus × "hear myself"
//! ```
//!
//! Design constraints, deliberately:
//!
//! * The whole graph runs at a fixed 48 kHz. Windows endpoints, WASAPI
//!   loopback and VB-CABLE all default to 48 kHz, so one fixed rate end to end
//!   means no resampler stages in the voice path.
//! * Voice processing (RNNoise, gate, voice changer) lives on the mic branch only and is
//!   bypassed — not just zeroed — when disabled. Clips and shared audio can
//!   never be eaten by voice processing.
//! * Shared (loopback) audio is NOT sent to the local monitor: it is the
//!   user's own system audio, already coming out of their speakers.
//! * Shared audio reaches the virtual mic only while Audio Sharing is on.
//!   Live Capture arms the same loopback stream for its rolling buffer, and
//!   capture alone must never feed the call's own output back into the call.
//!
//! `render` is called by whichever output device thread is the clock master
//! (the virtual cable when present). It must not block or allocate in the
//! steady state.

use std::sync::mpsc::Sender;
use std::sync::Arc;

use super::dsp::{
    clip_volume_curve, push_frames, Denoiser, DriftReader, Gate, Highpass, Limiter, SmoothGain,
};
use super::autotune::Reading;
use super::voice::VoiceChanger;

pub const SPECTRUM_SIZE: usize = 2048;
/// Fade applied when a clip is stopped by hand, so it never ends on a click.
const STOP_FADE_FRAMES: u32 = 240; // 5 ms

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Route {
    /// Soundboard pad or Discover preview: through the clip bus, so the
    /// master clip volume and the "through mic" toggle both apply.
    ClipBus,
    /// Pad-editor segment preview: straight to the local monitor, and into
    /// the virtual mic only when asked — independent of the global toggle.
    Preview { through_mic: bool },
}

pub struct Voice {
    pub key: String,
    pub data: Arc<Vec<f32>>,
    /// Current frame.
    pub pos: usize,
    /// Frame to stop (or loop back) at.
    pub end: usize,
    /// Frame a loop restarts from.
    pub loop_start: usize,
    pub looping: bool,
    pub gain: f32,
    pub route: Route,
    /// `Some(n)`: fading out, n frames of fade left.
    fade: Option<u32>,
}

impl Voice {
    pub fn new(
        key: String,
        data: Arc<Vec<f32>>,
        start: usize,
        end: usize,
        looping: bool,
        gain: f32,
        route: Route,
    ) -> Self {
        Self { key, data, pos: start, end, loop_start: start, looping, gain, route, fade: None }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaptureSource {
    Shared,
    Mic,
}

/// Rolling buffer + manual recording, tapped inside the audio thread.
struct Capture {
    source: Option<CaptureSource>,
    ring: Vec<f32>,
    pos: usize,
    filled: usize,
    recording: bool,
    record: Vec<f32>,
    level_sum: f64,
    level_n: u64,
}

impl Capture {
    fn push(&mut self, block: &[f32]) {
        if self.ring.is_empty() {
            return;
        }
        let cap = self.ring.len();
        for &s in block {
            self.ring[self.pos] = s;
            self.pos += 1;
            if self.pos == cap {
                self.pos = 0;
            }
        }
        self.filled = (self.filled + block.len()).min(cap);
        if self.recording {
            self.record.extend_from_slice(block);
        }
        for frame in block.chunks_exact(2) {
            self.level_sum += (frame[0] as f64) * (frame[0] as f64);
        }
        self.level_n += (block.len() / 2) as u64;
    }
}

#[derive(Default, Clone, Copy)]
struct LevelAcc {
    sum: f64,
    n: u64,
}

impl LevelAcc {
    fn add(&mut self, block: &[f32]) {
        for frame in block.chunks_exact(2) {
            let m = (frame[0] + frame[1]) as f64 * 0.5;
            self.sum += m * m;
        }
        self.n += (block.len() / 2) as u64;
    }

    fn take(&mut self) -> f32 {
        let rms = if self.n == 0 { 0.0 } else { (self.sum / self.n as f64).sqrt() as f32 };
        *self = Self::default();
        rms
    }
}

#[derive(Default, Clone, Copy, serde::Serialize)]
pub struct Levels {
    pub mic: f32,
    pub master: f32,
    pub shared: f32,
    pub capture: f32,
    /// While autotune hears singing: the sung note and the one it is pulled to.
    pub tuning: Option<Reading>,
}

pub struct Mixer {
    mic_gain: SmoothGain,
    clip_gain: SmoothGain,
    shared_gain: SmoothGain,
    master_gain: SmoothGain,
    mic_monitor: SmoothGain,
    clips_to_mic: bool,
    shared_to_mic: bool,

    highpass: Highpass,
    gate: Gate,
    gate_enabled: bool,
    denoiser: Option<Denoiser>,
    suppression: bool,
    voice: Option<Box<VoiceChanger>>,
    limiter: Limiter,

    pub mic_in: Option<DriftReader>,
    pub shared_in: Option<DriftReader>,
    /// When the monitor device is not the clock master, the monitor mix is
    /// handed to its thread through this ring.
    pub monitor_out: Option<rtrb::Producer<f32>>,

    voices: Vec<Voice>,
    /// Signalled (cheaply) whenever the set of playing clips changes.
    clips_changed: Sender<()>,

    capture: Capture,
    mic_level: LevelAcc,
    master_level: LevelAcc,
    shared_level: LevelAcc,
    spectrum_ring: Vec<f32>,
    spectrum_pos: usize,

    // Scratch buffers, grown on demand and then reused.
    mic: Vec<f32>,
    shared: Vec<f32>,
    clip: Vec<f32>,
    preview_mon: Vec<f32>,
    preview_mic: Vec<f32>,
    pub master: Vec<f32>,
    pub monitor: Vec<f32>,
}

impl Mixer {
    pub fn new(clips_changed: Sender<()>) -> Self {
        Self {
            mic_gain: SmoothGain::new(1.0),
            clip_gain: SmoothGain::new(clip_volume_curve(0.9)),
            shared_gain: SmoothGain::new(0.5),
            master_gain: SmoothGain::new(1.0),
            mic_monitor: SmoothGain::new(0.0),
            clips_to_mic: true,
            shared_to_mic: false,
            highpass: Highpass::new(80.0, 0.707),
            gate: Gate::new(-50.0),
            gate_enabled: false,
            denoiser: None,
            suppression: false,
            voice: None,
            limiter: Limiter::new(),
            mic_in: None,
            shared_in: None,
            monitor_out: None,
            voices: Vec::with_capacity(32),
            clips_changed,
            capture: Capture {
                source: None,
                ring: Vec::new(),
                pos: 0,
                filled: 0,
                recording: false,
                record: Vec::new(),
                level_sum: 0.0,
                level_n: 0,
            },
            mic_level: LevelAcc::default(),
            master_level: LevelAcc::default(),
            shared_level: LevelAcc::default(),
            spectrum_ring: vec![0.0; SPECTRUM_SIZE],
            spectrum_pos: 0,
            mic: Vec::new(),
            shared: Vec::new(),
            clip: Vec::new(),
            preview_mon: Vec::new(),
            preview_mic: Vec::new(),
            master: Vec::new(),
            monitor: Vec::new(),
        }
    }

    // ── Parameters ───────────────────────────────────────────────────────────

    pub fn set_mic_gain(&mut self, v: f32) {
        self.mic_gain.set(v);
    }
    /// `v` is the slider position; the audio taper is applied here.
    pub fn set_clip_gain(&mut self, v: f32) {
        self.clip_gain.set(clip_volume_curve(v));
    }
    pub fn set_shared_gain(&mut self, v: f32) {
        self.shared_gain.set(v);
    }
    pub fn set_master_gain(&mut self, v: f32) {
        self.master_gain.set(v);
    }
    pub fn set_clips_to_mic(&mut self, on: bool) {
        self.clips_to_mic = on;
    }
    pub fn set_shared_to_mic(&mut self, on: bool) {
        self.shared_to_mic = on;
    }
    /// "Hear myself": gates ONLY the mic into the local monitor.
    pub fn set_mic_monitor(&mut self, on: bool) {
        self.mic_monitor.set(if on { 1.0 } else { 0.0 });
    }
    pub fn set_gate(&mut self, enabled: bool, threshold_db: f32) {
        self.gate.set_threshold_db(threshold_db);
        if enabled && !self.gate_enabled {
            self.gate = Gate::new(threshold_db);
        }
        self.gate_enabled = enabled;
    }
    /// The denoiser is built by the caller (off the audio thread) and handed in.
    pub fn set_suppression(&mut self, denoiser: Option<Denoiser>) {
        self.suppression = denoiser.is_some();
        self.denoiser = denoiser;
    }
    pub fn suppression_enabled(&self) -> bool {
        self.suppression
    }
    /// Install or remove the voice changer. Like the denoiser it is built by
    /// the caller, and the old one is handed back so it is also freed off the
    /// audio thread's lock.
    pub fn set_voice(&mut self, voice: Option<Box<VoiceChanger>>) -> Option<Box<VoiceChanger>> {
        std::mem::replace(&mut self.voice, voice)
    }
    pub fn voice_mut(&mut self) -> Option<&mut VoiceChanger> {
        self.voice.as_deref_mut()
    }

    // ── Clips ────────────────────────────────────────────────────────────────

    pub fn is_playing(&self, key: &str) -> bool {
        self.voices.iter().any(|v| v.key == key && v.fade.is_none())
    }

    /// Keys with at least one audible (not fading-out) voice.
    pub fn active_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = Vec::new();
        for v in &self.voices {
            if v.fade.is_none() && !keys.contains(&v.key) {
                keys.push(v.key.clone());
            }
        }
        keys
    }

    pub fn add_voice(&mut self, voice: Voice) {
        self.voices.push(voice);
        let _ = self.clips_changed.send(());
    }

    pub fn stop_key(&mut self, key: &str) {
        let mut any = false;
        for v in self.voices.iter_mut().filter(|v| v.key == key && v.fade.is_none()) {
            v.fade = Some(STOP_FADE_FRAMES);
            any = true;
        }
        if any {
            let _ = self.clips_changed.send(());
        }
    }

    pub fn stop_all(&mut self) {
        let mut any = false;
        for v in self.voices.iter_mut().filter(|v| v.fade.is_none()) {
            v.fade = Some(STOP_FADE_FRAMES);
            any = true;
        }
        if any {
            let _ = self.clips_changed.send(());
        }
    }

    // ── Capture ──────────────────────────────────────────────────────────────

    /// `ring` is allocated by the caller so the audio thread never allocates it.
    pub fn arm_capture(&mut self, source: CaptureSource, ring: Vec<f32>) {
        self.capture.source = Some(source);
        self.capture.ring = ring;
        self.capture.pos = 0;
        self.capture.filled = 0;
        self.capture.recording = false;
        self.capture.record = Vec::new();
    }

    pub fn disarm_capture(&mut self) {
        self.capture.source = None;
        self.capture.ring = Vec::new();
        self.capture.filled = 0;
        self.capture.recording = false;
        self.capture.record = Vec::new();
    }

    pub fn capture_source(&self) -> Option<CaptureSource> {
        self.capture.source
    }

    pub fn is_recording(&self) -> bool {
        self.capture.recording
    }

    /// The most recent `frames` of the rolling buffer, oldest first.
    pub fn capture_tail(&self, frames: usize) -> Option<Vec<f32>> {
        self.capture.source?;
        let cap = self.capture.ring.len();
        let want = (frames * 2).min(self.capture.filled);
        let mut out = Vec::with_capacity(want);
        let start = (self.capture.pos + cap - want) % cap.max(1);
        let first = (cap - start).min(want);
        out.extend_from_slice(&self.capture.ring[start..start + first]);
        out.extend_from_slice(&self.capture.ring[..want - first]);
        Some(out)
    }

    pub fn start_record(&mut self, reserve: Vec<f32>) -> bool {
        if self.capture.source.is_none() {
            return false;
        }
        self.capture.record = reserve;
        self.capture.record.clear();
        self.capture.recording = true;
        true
    }

    pub fn stop_record(&mut self) -> Option<Vec<f32>> {
        if !self.capture.recording {
            return None;
        }
        self.capture.recording = false;
        let rec = std::mem::take(&mut self.capture.record);
        if rec.is_empty() {
            None
        } else {
            Some(rec)
        }
    }

    // ── Metering ─────────────────────────────────────────────────────────────

    /// RMS of each bus since the last call.
    pub fn take_levels(&mut self) -> Levels {
        let capture = if self.capture.level_n == 0 {
            0.0
        } else {
            (self.capture.level_sum / self.capture.level_n as f64).sqrt() as f32
        };
        self.capture.level_sum = 0.0;
        self.capture.level_n = 0;
        Levels {
            mic: self.mic_level.take(),
            master: self.master_level.take(),
            shared: self.shared_level.take(),
            capture,
            tuning: self.voice.as_ref().and_then(|v| v.reading()),
        }
    }

    /// The last `SPECTRUM_SIZE` mono mic samples, oldest first.
    pub fn copy_spectrum_window(&self, out: &mut [f32]) {
        let n = SPECTRUM_SIZE;
        let first = n - self.spectrum_pos;
        out[..first].copy_from_slice(&self.spectrum_ring[self.spectrum_pos..]);
        out[first..n].copy_from_slice(&self.spectrum_ring[..self.spectrum_pos]);
    }

    // ── Rendering ────────────────────────────────────────────────────────────

    /// Produce `frames` frames into `self.master` (virtual mic) and
    /// `self.monitor` (local monitor). If a monitor ring is attached the
    /// monitor mix is also pushed into it.
    pub fn render(&mut self, frames: usize) {
        let n = frames * 2;
        for buf in [
            &mut self.mic,
            &mut self.shared,
            &mut self.clip,
            &mut self.preview_mon,
            &mut self.preview_mic,
            &mut self.master,
            &mut self.monitor,
        ] {
            buf.clear();
            buf.resize(n, 0.0);
        }

        // Mic branch.
        if let Some(reader) = self.mic_in.as_mut() {
            reader.read(&mut self.mic);
        }
        self.mic_gain.apply(&mut self.mic);
        if self.capture.source == Some(CaptureSource::Mic) {
            self.capture.push(&self.mic);
        }
        if self.suppression {
            if let Some(dn) = self.denoiser.as_mut() {
                dn.process(&mut self.mic);
            }
        }
        // Highpass sits after suppression but before the gate, so the gate
        // thresholds a DC-free signal and can actually close during silence.
        self.highpass.process(&mut self.mic);
        if self.gate_enabled {
            self.gate.process(&mut self.mic);
        }
        // After the gate, so echo and reverb tails ring out naturally when the
        // gate closes; before the meters, so they show what the call hears.
        if let Some(voice) = self.voice.as_mut() {
            voice.process(&mut self.mic);
        }
        self.mic_level.add(&self.mic);
        for frame in self.mic.chunks_exact(2) {
            self.spectrum_ring[self.spectrum_pos] = (frame[0] + frame[1]) * 0.5;
            self.spectrum_pos = (self.spectrum_pos + 1) % SPECTRUM_SIZE;
        }

        // Shared (loopback) branch. The capture tap is pre-gain.
        if let Some(reader) = self.shared_in.as_mut() {
            reader.read(&mut self.shared);
        }
        if self.capture.source == Some(CaptureSource::Shared) {
            self.capture.push(&self.shared);
        }
        self.shared_gain.apply(&mut self.shared);
        self.shared_level.add(&self.shared);

        // Clip voices.
        let mut ended = false;
        for v in self.voices.iter_mut() {
            let dst_mon;
            let mut dst_mic: Option<&mut Vec<f32>> = None;
            match v.route {
                Route::ClipBus => dst_mon = &mut self.clip,
                Route::Preview { through_mic } => {
                    dst_mon = &mut self.preview_mon;
                    if through_mic {
                        dst_mic = Some(&mut self.preview_mic);
                    }
                }
            }
            let data = &v.data[..];
            let end = v.end.min(data.len() / 2);
            for f in 0..frames {
                if v.pos >= end {
                    if v.looping && end > v.loop_start {
                        v.pos = v.loop_start;
                    } else {
                        v.fade = Some(0);
                        break;
                    }
                }
                let mut g = v.gain;
                if let Some(left) = v.fade.as_mut() {
                    if *left == 0 {
                        break;
                    }
                    g *= *left as f32 / STOP_FADE_FRAMES as f32;
                    *left -= 1;
                }
                let l = data[v.pos * 2] * g;
                let r = data[v.pos * 2 + 1] * g;
                dst_mon[f * 2] += l;
                dst_mon[f * 2 + 1] += r;
                if let Some(mic) = dst_mic.as_mut() {
                    mic[f * 2] += l;
                    mic[f * 2 + 1] += r;
                }
                v.pos += 1;
            }
            // A one-shot that played its last frame exactly at the block edge.
            if v.fade.is_none() && v.pos >= end && !(v.looping && end > v.loop_start) {
                v.fade = Some(0);
            }
            if v.fade == Some(0) {
                ended = true;
            }
        }
        if ended {
            self.voices.retain(|v| v.fade != Some(0));
            let _ = self.clips_changed.send(());
        }
        self.clip_gain.apply(&mut self.clip);

        // Master (virtual mic) and local monitor mixes.
        for i in 0..n {
            let mut m = self.mic[i] + self.preview_mic[i];
            if self.clips_to_mic {
                m += self.clip[i];
            }
            if self.shared_to_mic {
                m += self.shared[i];
            }
            self.master[i] = m;
        }
        self.master_gain.apply(&mut self.master);
        self.limiter.process(&mut self.master);
        self.master_level.add(&self.master);

        let mic_audible = !self.mic_monitor.is_silent();
        for f in 0..frames {
            let g = if mic_audible { self.mic_monitor.next() } else { 0.0 };
            for ch in 0..2 {
                let i = f * 2 + ch;
                self.monitor[i] =
                    (self.clip[i] + self.preview_mon[i] + self.mic[i] * g).clamp(-1.0, 1.0);
            }
        }
        if let Some(tx) = self.monitor_out.as_mut() {
            push_frames(tx, &self.monitor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn tone(frames: usize, amp: f32) -> Arc<Vec<f32>> {
        Arc::new(
            (0..frames)
                .flat_map(|i| {
                    let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin() * amp;
                    [s, s]
                })
                .collect(),
        )
    }

    fn peak(buf: &[f32]) -> f32 {
        buf.iter().fold(0.0, |m, s| m.max(s.abs()))
    }

    #[test]
    fn clip_reaches_cable_and_monitor_then_ends() {
        let (tx, rx) = channel();
        let mut m = Mixer::new(tx);
        m.set_clip_gain(1.0);
        m.render(4800); // let the gain glide settle
        m.add_voice(Voice::new("a".into(), tone(960, 0.5), 0, 960, false, 1.0, Route::ClipBus));
        assert!(m.is_playing("a"));
        m.render(480);
        assert!(peak(&m.master) > 0.3, "clip should be in the virtual mic");
        assert!(peak(&m.monitor) > 0.3, "clip should be in the local monitor");
        m.render(480);
        m.render(480);
        assert!(!m.is_playing("a"), "one-shot should have ended");
        assert!(rx.try_iter().count() >= 2, "start and end are both signalled");
    }

    #[test]
    fn preview_only_keeps_clips_out_of_the_call() {
        let (tx, _rx) = channel();
        let mut m = Mixer::new(tx);
        m.set_clip_gain(1.0);
        m.set_clips_to_mic(false);
        m.render(4800);
        m.add_voice(Voice::new("a".into(), tone(4800, 0.5), 0, 4800, false, 1.0, Route::ClipBus));
        m.render(480);
        assert!(peak(&m.master) < 1e-4, "call must not hear preview-only clips");
        assert!(peak(&m.monitor) > 0.3, "user must still hear them");
    }

    #[test]
    fn editor_preview_respects_its_own_through_mic_switch() {
        let (tx, _rx) = channel();
        let mut m = Mixer::new(tx);
        m.set_clips_to_mic(true);
        m.add_voice(Voice::new(
            "preview:a".into(),
            tone(4800, 0.5),
            0,
            4800,
            false,
            1.0,
            Route::Preview { through_mic: false },
        ));
        m.render(480);
        assert!(peak(&m.master) < 1e-4);
        assert!(peak(&m.monitor) > 0.3);
    }

    #[test]
    fn shared_audio_only_reaches_the_call_while_sharing_and_never_the_monitor() {
        let (tx, _rx) = channel();
        let mut m = Mixer::new(tx);
        let (mut ptx, prx) = rtrb::RingBuffer::new(96_000);
        m.shared_in = Some(DriftReader::new(prx, 480));
        m.set_shared_gain(1.0);
        let noise = tone(9600, 0.5);
        push_frames(&mut ptx, &noise);
        m.render(2400);
        assert!(peak(&m.master) < 1e-4, "capture alone must not leak into the call");
        assert!(peak(&m.monitor) < 1e-4, "shared audio is never monitored");
        m.set_shared_to_mic(true);
        push_frames(&mut ptx, &noise);
        m.render(2400);
        assert!(peak(&m.master) > 0.2, "sharing on: call hears it");
        assert!(peak(&m.monitor) < 1e-4);
    }

    #[test]
    fn mic_is_monitored_only_with_hear_myself() {
        let (tx, _rx) = channel();
        let mut m = Mixer::new(tx);
        let (mut ptx, prx) = rtrb::RingBuffer::new(96_000);
        m.mic_in = Some(DriftReader::new(prx, 2400));
        push_frames(&mut ptx, &tone(7200, 0.5));
        m.render(4800);
        assert!(peak(&m.master) > 0.2, "mic goes to the virtual mic");
        assert!(peak(&m.monitor) < 1e-4, "but not to the monitor by default");
        m.set_mic_monitor(true);
        push_frames(&mut ptx, &tone(7200, 0.5));
        m.render(4800);
        assert!(peak(&m.monitor) > 0.2);
    }

    #[test]
    fn voice_changer_alters_the_mic_but_never_the_soundboard() {
        use crate::audio::voice::{VoiceChanger, VoiceParams};
        let (tx, _rx) = channel();
        let mut m = Mixer::new(tx);
        m.set_clip_gain(1.0);
        // Slow ring modulation at full depth turns a steady tone into a pulsing one.
        let params = VoiceParams { ring_hz: 5.0, ring_mix: 1.0, ..Default::default() };
        m.set_voice(Some(Box::new(VoiceChanger::new(params, None))));
        m.render(4800);
        let steady = |buf: &[f32]| {
            let peaks: Vec<f32> = buf.chunks(480).map(peak).collect();
            peaks.iter().fold(f32::MAX, |a, b| a.min(*b)) / peaks.iter().fold(0f32, |a, b| a.max(*b))
        };
        m.add_voice(Voice::new("a".into(), tone(9600, 0.5), 0, 9600, false, 1.0, Route::ClipBus));
        m.render(4800);
        assert!(steady(&m.master) > 0.9, "clips pass through unprocessed");
        m.stop_all();
        m.render(4800);

        let (mut ptx, prx) = rtrb::RingBuffer::new(96_000);
        m.mic_in = Some(DriftReader::new(prx, 2400));
        push_frames(&mut ptx, &tone(7200, 0.5));
        m.render(4800);
        assert!(peak(&m.master) > 0.2, "mic still reaches the call");
        assert!(steady(&m.master) < 0.5, "and is processed by the voice changer");
        assert!(m.set_voice(None).is_some(), "the old changer is handed back for disposal");
    }

    #[test]
    fn loop_repeats_inside_its_crop_and_stop_fades_out() {
        let (tx, _rx) = channel();
        let mut m = Mixer::new(tx);
        m.add_voice(Voice::new("l".into(), tone(4800, 0.5), 480, 960, true, 1.0, Route::ClipBus));
        for _ in 0..10 {
            m.render(480);
        }
        assert!(m.is_playing("l"), "loop keeps going past its length");
        m.stop_key("l");
        assert!(!m.is_playing("l"), "stopped clips read as not playing at once");
        m.render(480);
        m.render(480);
        assert!(peak(&m.monitor) < 1e-4, "fully faded out");
    }

    #[test]
    fn capture_tail_returns_most_recent_audio_in_order() {
        let (tx, _rx) = channel();
        let mut m = Mixer::new(tx);
        let (mut ptx, prx) = rtrb::RingBuffer::new(96_000);
        m.shared_in = Some(DriftReader::new(prx, 480));
        m.arm_capture(CaptureSource::Shared, vec![0.0; 1000 * 2]);
        let ramp: Vec<f32> = (0..6000).flat_map(|i| [i as f32 / 6000.0; 2]).collect();
        push_frames(&mut ptx, &ramp);
        m.render(4800);
        let tail = m.capture_tail(500).unwrap();
        assert_eq!(tail.len(), 1000);
        assert!(tail.windows(4).all(|w| w[2] >= w[0]), "chronological order");
        assert!(tail[998] > tail[0]);
    }
}
