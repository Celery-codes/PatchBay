//! The native audio engine: owns the mixer, the WASAPI streams feeding and
//! draining it, and the decoded clip cache.

pub mod autotune;
pub mod decode;
pub mod devices;
pub mod dsp;
pub mod io;
pub mod mixer;
pub mod voice;

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use parking_lot::{Mutex, MutexGuard};
use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

use dsp::{clip_volume_curve, Denoiser, DriftReader};
use io::{LoopbackTarget, OutputSource, StreamEvent, StreamHandle, StreamKind};
use mixer::{CaptureSource, Levels, Mixer, Route, Voice, SPECTRUM_SIZE};
use autotune::Autotune;
use voice::{VoiceChanger, VoiceParams};

const RATE: f64 = 48_000.0;
/// Cushion (frames) held in each cross-device ring = latency added per hop.
const MIC_CUSHION: usize = 960; // 20 ms
const MONITOR_CUSHION: usize = 960;
const LOOPBACK_CUSHION: usize = 1920; // 40 ms — bursty, not latency-critical
const RING_SAMPLES: usize = 48_000 * 2; // 1 s of stereo

pub const SPECTRUM_BARS: usize = 64;
/// The UI shows 64 bars sampled every 11th FFT bin (the lower 70% of the band).
const SPECTRUM_BIN_STEP: usize = 11;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayMode {
    OneShot,
    Loop,
    Hold,
}

impl PlayMode {
    pub fn parse(s: &str) -> Self {
        match s {
            "loop" => Self::Loop,
            "hold" => Self::Hold,
            _ => Self::OneShot,
        }
    }
}

#[derive(Default)]
struct Streams {
    input: Option<StreamHandle>,
    cable: Option<StreamHandle>,
    monitor: Option<StreamHandle>,
    /// True when the monitor device is the clock master (no cable present).
    monitor_is_master: bool,
    clock: Option<StreamHandle>,
    loopback: Option<StreamHandle>,
    loopback_target: Option<LoopbackTarget>,
}

struct Spectrum {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    time: Vec<f32>,
    freq: Vec<Complex32>,
    smoothed: Vec<f32>,
}

pub struct Engine {
    mixer: Arc<Mutex<Mixer>>,
    streams: Mutex<Streams>,
    stream_events: Sender<StreamEvent>,
    buffers: Mutex<HashMap<String, Arc<Vec<f32>>>>,
    spectrum: Mutex<Spectrum>,
    /// The voice and autotune currently in the mixer (None = that one is off).
    voice: Mutex<(Option<VoiceParams>, Option<Autotune>)>,
}

fn alive(handle: &Option<StreamHandle>) -> bool {
    handle.as_ref().map(|h| !h.is_finished()).unwrap_or(false)
}

impl Engine {
    pub fn new(stream_events: Sender<StreamEvent>, clips_changed: Sender<()>) -> Self {
        let window = (0..SPECTRUM_SIZE)
            .map(|i| {
                // Blackman window, as the Web Audio AnalyserNode uses.
                let x = i as f32 / SPECTRUM_SIZE as f32;
                let tau = 2.0 * std::f32::consts::PI;
                0.42 - 0.5 * (tau * x).cos() + 0.08 * (2.0 * tau * x).cos()
            })
            .collect();
        Self {
            mixer: Arc::new(Mutex::new(Mixer::new(clips_changed))),
            streams: Mutex::new(Streams::default()),
            stream_events,
            buffers: Mutex::new(HashMap::new()),
            spectrum: Mutex::new(Spectrum {
                fft: FftPlanner::new().plan_fft_forward(SPECTRUM_SIZE),
                window,
                time: vec![0.0; SPECTRUM_SIZE],
                freq: vec![Complex32::new(0.0, 0.0); SPECTRUM_SIZE],
                smoothed: vec![0.0; SPECTRUM_SIZE / 2],
            }),
            voice: Mutex::new((None, None)),
        }
    }

    /// Direct access for parameter changes. Hold it briefly: the audio thread
    /// takes the same lock once per ~10 ms block.
    pub fn mixer(&self) -> MutexGuard<'_, Mixer> {
        self.mixer.lock()
    }

    // ── Devices ──────────────────────────────────────────────────────────────

    /// Make sure the mic stream is open on `want` (None = Windows default).
    /// A no-op when it already is, so it is safe to call on every device change.
    pub fn ensure_input(&self, want: Option<String>) -> Result<(), String> {
        let resolved =
            want.clone().or_else(|| devices::default_device_id(wasapi::Direction::Capture));
        let mut s = self.streams.lock();
        if alive(&s.input) && s.input.as_ref().and_then(|h| h.device_id.clone()) == resolved {
            return Ok(());
        }
        s.input = None;
        self.mixer.lock().mic_in = None;
        if resolved.is_none() {
            return Err("No microphone found.".to_string());
        }
        let (tx, rx) = rtrb::RingBuffer::new(RING_SAMPLES);
        self.mixer.lock().mic_in = Some(DriftReader::new(rx, MIC_CUSHION));
        match io::spawn_capture(want, tx, self.stream_events.clone()) {
            Ok(handle) => {
                s.input = Some(handle);
                Ok(())
            }
            Err(e) => {
                self.mixer.lock().mic_in = None;
                Err(e)
            }
        }
    }

    /// Make sure the output side matches: the mix into `cable` (the virtual
    /// cable's playback endpoint; None = no cable, mix goes nowhere) and the
    /// local monitor into `monitor` (None = Windows default output).
    ///
    /// Returns whether the virtual mic is live. The mix is ONLY ever rendered
    /// into the cable endpoint it was given — never a default device — so the
    /// user's own mic cannot leak into their speakers.
    pub fn ensure_outputs(&self, cable: Option<String>, monitor: Option<String>) -> bool {
        let mut monitor_id =
            monitor.or_else(|| devices::default_device_id(wasapi::Direction::Render));
        // Monitoring into the cable would put clips into the call twice (and
        // the user's voice, with "hear myself"). Happens when the cable is the
        // Windows default output; refuse it.
        if monitor_id.is_some() && monitor_id == cable {
            monitor_id = None;
        }

        let mut s = self.streams.lock();
        let cable_ok = cable.is_some()
            && alive(&s.cable)
            && s.cable.as_ref().and_then(|h| h.device_id.clone()) == cable;
        let monitor_matches = |s: &Streams| match (&s.monitor, &monitor_id) {
            (None, None) => true,
            (Some(h), Some(id)) => !h.is_finished() && h.device_id.as_ref() == Some(id),
            _ => false,
        };

        if cable_ok {
            // The call-facing stream is healthy: leave it untouched and only
            // repair the monitor, so the call never hears a dropout.
            if !(monitor_matches(&s) && !s.monitor_is_master) {
                s.monitor = None;
                self.mixer.lock().monitor_out = None;
                self.spawn_monitor_follower(&mut s, monitor_id);
            }
            return true;
        }
        if cable.is_none()
            && s.cable.is_none()
            && ((s.monitor_is_master && monitor_matches(&s) && s.monitor.is_some())
                || (s.monitor.is_none() && monitor_id.is_none() && alive(&s.clock)))
        {
            return false;
        }

        // Rebuild the whole output side.
        s.cable = None;
        s.monitor = None;
        s.clock = None;
        s.monitor_is_master = false;
        self.mixer.lock().monitor_out = None;

        if let Some(id) = cable {
            match io::spawn_output(
                Some(id),
                OutputSource::Master(self.mixer.clone()),
                StreamKind::Cable,
                self.stream_events.clone(),
            ) {
                Ok(handle) => s.cable = Some(handle),
                Err(e) => eprintln!("[audio] virtual cable output failed: {e}"),
            }
        }
        if s.cable.is_some() {
            self.spawn_monitor_follower(&mut s, monitor_id);
            return true;
        }

        // No cable: the monitor device becomes the clock so the soundboard is
        // still audible locally; failing that, a timer keeps the engine alive.
        if let Some(id) = monitor_id {
            match io::spawn_output(
                Some(id),
                OutputSource::MonitorMaster(self.mixer.clone()),
                StreamKind::Monitor,
                self.stream_events.clone(),
            ) {
                Ok(handle) => {
                    s.monitor = Some(handle);
                    s.monitor_is_master = true;
                }
                Err(e) => eprintln!("[audio] monitor output failed: {e}"),
            }
        }
        if s.monitor.is_none() {
            s.clock = Some(io::spawn_clock(self.mixer.clone()));
        }
        false
    }

    fn spawn_monitor_follower(&self, s: &mut Streams, monitor_id: Option<String>) {
        s.monitor_is_master = false;
        let Some(id) = monitor_id else { return };
        let (tx, rx) = rtrb::RingBuffer::new(RING_SAMPLES);
        self.mixer.lock().monitor_out = Some(tx);
        match io::spawn_output(
            Some(id),
            OutputSource::Ring(DriftReader::new(rx, MONITOR_CUSHION)),
            StreamKind::Monitor,
            self.stream_events.clone(),
        ) {
            Ok(handle) => s.monitor = Some(handle),
            Err(e) => {
                self.mixer.lock().monitor_out = None;
                eprintln!("[audio] monitor output failed: {e}");
            }
        }
    }

    /// Start, retarget or stop (None) the loopback capture feeding the shared bus.
    pub fn set_loopback(&self, target: Option<LoopbackTarget>) -> Result<(), String> {
        let mut s = self.streams.lock();
        if s.loopback_target == target && (target.is_none() || alive(&s.loopback)) {
            return Ok(());
        }
        s.loopback = None;
        s.loopback_target = None;
        self.mixer.lock().shared_in = None;
        let Some(target) = target else { return Ok(()) };
        let (tx, rx) = rtrb::RingBuffer::new(RING_SAMPLES * 2);
        self.mixer.lock().shared_in = Some(DriftReader::new(rx, LOOPBACK_CUSHION));
        match io::spawn_loopback(target, tx, self.stream_events.clone()) {
            Ok(handle) => {
                s.loopback = Some(handle);
                s.loopback_target = Some(target);
                Ok(())
            }
            Err(e) => {
                self.mixer.lock().shared_in = None;
                Err(e)
            }
        }
    }

    /// Endpoint id of the microphone actually open (after resolving "default").
    pub fn input_device_id(&self) -> Option<String> {
        let s = self.streams.lock();
        s.input.as_ref().filter(|h| !h.is_finished()).and_then(|h| h.device_id.clone())
    }

    pub fn loopback_running(&self) -> bool {
        alive(&self.streams.lock().loopback)
    }

    pub fn set_noise_suppression(&self, enabled: bool) {
        if enabled == self.mixer.lock().suppression_enabled() {
            return;
        }
        // Built here, off the audio thread: the RNNoise state is a few MB.
        let denoiser = enabled.then(Denoiser::new);
        self.mixer.lock().set_suppression(denoiser);
    }

    /// Set the voice and autotune on the mic; None turns that one off. A no-op
    /// when nothing changed, so it is safe to call after every settings write.
    pub fn set_voice(&self, params: Option<VoiceParams>, tune: Option<Autotune>) {
        let mut current = self.voice.lock();
        if *current == (params, tune) {
            return;
        }
        // Autotune without a voice runs over one that changes nothing.
        match params.or(tune.map(|_| VoiceParams::default())) {
            None => {
                // Taken out under the lock, freed after it is released.
                let old = self.mixer.lock().set_voice(None);
                drop(old);
            }
            Some(p) => {
                let switched = self.mixer.lock().voice_mut().map(|v| v.set_params(p, tune)).is_some();
                if !switched {
                    // Built here, off the audio thread: it allocates its buffers.
                    let changer = Box::new(VoiceChanger::new(p, tune));
                    let old = self.mixer.lock().set_voice(Some(changer));
                    drop(old);
                }
            }
        }
        *current = (params, tune);
    }

    // ── Clips ────────────────────────────────────────────────────────────────

    /// Decoded audio for a sound, from cache or by decoding `path` once.
    pub fn load(&self, id: &str, path: &Path) -> Result<Arc<Vec<f32>>, String> {
        if let Some(buf) = self.buffers.lock().get(id) {
            return Ok(buf.clone());
        }
        let data = Arc::new(decode::decode_file(path)?);
        self.buffers.lock().insert(id.to_string(), data.clone());
        Ok(data)
    }

    pub fn cached(&self, id: &str) -> Option<Arc<Vec<f32>>> {
        self.buffers.lock().get(id).cloned()
    }

    pub fn cache(&self, id: &str, data: Arc<Vec<f32>>) {
        self.buffers.lock().insert(id.to_string(), data);
    }

    pub fn invalidate(&self, id: &str) {
        self.buffers.lock().remove(id);
    }

    /// Drop decoded audio for sounds that are not playing. Called when the
    /// window closes to the tray so background memory stays flat — decoded
    /// 48 kHz stereo costs ~375 KB per second of audio.
    pub fn release_idle_buffers(&self) {
        let active = self.mixer.lock().active_keys();
        self.buffers.lock().retain(|id, _| {
            active.iter().any(|k| {
                k == id || k.strip_prefix("preview:") == Some(id) || k.strip_prefix("tuna:") == Some(id)
            })
        });
    }

    /// Clamp a stored trim against the decoded length — the file may have been
    /// replaced since the trim was saved. Returns (start, end, cropped) frames.
    pub fn clamp_trim(frames: usize, start: Option<f64>, end: Option<f64>) -> (usize, usize, bool) {
        let duration = frames as f64 / RATE;
        let start_s = start.unwrap_or(0.0).clamp(0.0, duration);
        let end_s = end.unwrap_or(duration).clamp(start_s, duration);
        let cropped = start_s > 0.001 || end_s < duration - 0.001;
        let start_f = ((start_s * RATE) as usize).min(frames);
        let end_f = ((end_s * RATE).ceil() as usize).clamp(start_f, frames);
        (start_f, end_f, cropped)
    }

    /// Play a pad (or Discover preview). One-shot retriggers restart, loop
    /// acts as a toggle, hold stacks until released with `stop_clip`.
    pub fn play_clip(
        &self,
        key: &str,
        data: Arc<Vec<f32>>,
        volume: f32,
        mode: PlayMode,
        trim: (Option<f64>, Option<f64>),
    ) {
        let frames = data.len() / 2;
        let (start, end, cropped) = Self::clamp_trim(frames, trim.0, trim.1);
        let mut m = self.mixer.lock();
        if mode != PlayMode::Hold && m.is_playing(key) {
            m.stop_key(key);
            if mode == PlayMode::Loop {
                return;
            }
        }
        let looping = mode == PlayMode::Loop;
        let (start, end) = if cropped {
            (start, end.max((start + 480).min(frames)))
        } else {
            (0, frames)
        };
        if end <= start {
            return;
        }
        m.add_voice(Voice::new(
            key.to_string(),
            data,
            start,
            end,
            looping,
            clip_volume_curve(volume),
            Route::ClipBus,
        ));
    }

    /// Preview a segment from the pad editor: always audible locally, in the
    /// virtual mic only when `through_mic`. Keyed `preview:<id>` so it never
    /// collides with the pad's own playback. Returns the clamped
    /// (start, end) in seconds for the editor's playhead.
    pub fn play_segment_preview(
        &self,
        sound_id: &str,
        data: Arc<Vec<f32>>,
        volume: f32,
        start_sec: f64,
        end_sec: f64,
        through_mic: bool,
    ) -> (f64, f64) {
        let key = format!("preview:{sound_id}");
        let frames = data.len() / 2;
        let (start, end, _) = Self::clamp_trim(frames, Some(start_sec), Some(end_sec));
        let end = end.max((start + 480).min(frames));
        let mut m = self.mixer.lock();
        m.stop_key(&key);
        if end > start {
            m.add_voice(Voice::new(
                key,
                data,
                start,
                end,
                false,
                clip_volume_curve(volume),
                Route::Preview { through_mic },
            ));
        }
        (start as f64 / RATE, end as f64 / RATE)
    }

    pub fn stop_clip(&self, key: &str) {
        self.mixer.lock().stop_key(key);
    }

    pub fn stop_all_clips(&self) {
        self.mixer.lock().stop_all();
    }

    pub fn is_playing(&self, key: &str) -> bool {
        self.mixer.lock().is_playing(key)
    }

    pub fn active_keys(&self) -> Vec<String> {
        self.mixer.lock().active_keys()
    }

    // ── Capture ──────────────────────────────────────────────────────────────

    pub fn arm_capture(&self, source: CaptureSource, rolling_seconds: u32) {
        let ring = vec![0.0f32; (rolling_seconds.max(1) as usize) * 48_000 * 2];
        self.mixer.lock().arm_capture(source, ring);
    }

    pub fn disarm_capture(&self) {
        self.mixer.lock().disarm_capture();
    }

    pub fn clip_that(&self, seconds: u32) -> Option<Vec<f32>> {
        self.mixer.lock().capture_tail(seconds as usize * 48_000)
    }

    pub fn start_record(&self) -> bool {
        // Room for a minute up front, so the audio thread rarely has to grow it.
        let reserve = Vec::with_capacity(60 * 48_000 * 2);
        self.mixer.lock().start_record(reserve)
    }

    pub fn stop_record(&self) -> Option<Vec<f32>> {
        self.mixer.lock().stop_record()
    }

    // ── Metering ─────────────────────────────────────────────────────────────

    pub fn take_levels(&self) -> Levels {
        self.mixer.lock().take_levels()
    }

    /// Mic spectrum as 64 bar heights (0–255), matching what the browser's
    /// AnalyserNode produced: Blackman window, 2048-point FFT, 0.5 smoothing,
    /// −100…−30 dB mapped to 0…255.
    pub fn spectrum_bars(&self) -> Vec<u8> {
        let mut guard = self.spectrum.lock();
        let sp = &mut *guard;
        self.mixer.lock().copy_spectrum_window(&mut sp.time);
        for i in 0..SPECTRUM_SIZE {
            sp.freq[i] = Complex32::new(sp.time[i] * sp.window[i], 0.0);
        }
        sp.fft.process(&mut sp.freq);
        let mut bars = Vec::with_capacity(SPECTRUM_BARS);
        for bin in 0..SPECTRUM_SIZE / 2 {
            let mag = sp.freq[bin].norm() / SPECTRUM_SIZE as f32;
            sp.smoothed[bin] = 0.5 * sp.smoothed[bin] + 0.5 * mag;
        }
        for bar in 0..SPECTRUM_BARS {
            let v = sp.smoothed[bar * SPECTRUM_BIN_STEP];
            let db = if v > 1e-10 { 20.0 * v.log10() } else { -200.0 };
            bars.push((((db + 100.0) / 70.0).clamp(0.0, 1.0) * 255.0) as u8);
        }
        bars
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_is_clamped_to_the_decoded_length() {
        // 2 s file, trim saved for a longer one.
        let (s, e, cropped) = Engine::clamp_trim(96_000, Some(0.5), Some(9.0));
        assert_eq!((s, e, cropped), (24_000, 96_000, true));
        let (s, e, cropped) = Engine::clamp_trim(96_000, None, None);
        assert_eq!((s, e, cropped), (0, 96_000, false));
        let (s, e, _) = Engine::clamp_trim(96_000, Some(5.0), Some(1.0));
        assert_eq!((s, e), (96_000, 96_000));
    }

    #[test]
    fn voice_changer_turns_on_switches_and_turns_off() {
        let (ev, _evr) = std::sync::mpsc::channel();
        let (cc, _ccr) = std::sync::mpsc::channel();
        let engine = Engine::new(ev, cc);
        assert!(engine.mixer().voice_mut().is_none());
        engine.set_voice(voice::builtin("deep"), None);
        assert!(engine.mixer().voice_mut().unwrap().latency_frames() > 0);
        engine.set_voice(voice::builtin("radio"), None);
        assert_eq!(engine.mixer().voice_mut().unwrap().latency_frames(), 0, "radio adds no delay");
        // Autotune works over a voice, and on its own.
        let tune = Some(Autotune::default());
        engine.set_voice(voice::builtin("radio"), tune);
        assert!(engine.mixer().voice_mut().unwrap().latency_frames() > 0);
        engine.set_voice(None, tune);
        assert!(engine.mixer().voice_mut().unwrap().latency_frames() > 0);
        engine.set_voice(None, None);
        assert!(engine.mixer().voice_mut().is_none());
    }

    #[test]
    fn loop_mode_toggles_and_oneshot_restarts() {
        let (ev, _evr) = std::sync::mpsc::channel();
        let (cc, _ccr) = std::sync::mpsc::channel();
        let engine = Engine::new(ev, cc);
        let data = Arc::new(vec![0.1f32; 48_000 * 2]);
        engine.play_clip("a", data.clone(), 1.0, PlayMode::Loop, (None, None));
        assert!(engine.is_playing("a"));
        engine.play_clip("a", data.clone(), 1.0, PlayMode::Loop, (None, None));
        assert!(!engine.is_playing("a"), "second loop trigger stops it");

        engine.play_clip("b", data.clone(), 1.0, PlayMode::OneShot, (None, None));
        engine.play_clip("b", data.clone(), 1.0, PlayMode::OneShot, (None, None));
        assert!(engine.is_playing("b"), "one-shot retrigger restarts");
        assert_eq!(engine.active_keys(), vec!["b".to_string()]);
    }
}
