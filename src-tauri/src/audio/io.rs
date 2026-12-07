//! WASAPI stream threads. Each stream runs on its own thread with COM
//! initialised and "Pro Audio" scheduling, and talks to the mixer through a
//! lock (the clock-master output) or a ring buffer (everything else).
//!
//! Every stream is opened as 48 kHz float stereo in shared mode with
//! Windows' own format conversion enabled, so the engine sees one fixed
//! format no matter what the device is set to.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Sender, SyncSender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use wasapi::{AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

use super::devices::init_com;
use super::dsp::{push_frames, DriftReader};
use super::mixer::Mixer;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StreamKind {
    Input,
    Cable,
    Monitor,
    Loopback,
}

#[derive(Debug)]
pub enum StreamEvent {
    /// A stream stopped on its own (device unplugged, driver reset, …).
    Ended { kind: StreamKind, error: String },
}

pub struct StreamHandle {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    /// The endpoint id this stream actually opened (resolved from "default").
    pub device_id: Option<String>,
}

impl StreamHandle {
    pub fn is_finished(&self) -> bool {
        self.join.as_ref().map(|j| j.is_finished()).unwrap_or(true)
    }
}

impl Drop for StreamHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// What an output stream plays.
pub enum OutputSource {
    /// Clock master: drives the mixer and plays the virtual-mic mix.
    Master(Arc<Mutex<Mixer>>),
    /// Clock master when no cable exists: drives the mixer, plays the monitor mix.
    MonitorMaster(Arc<Mutex<Mixer>>),
    /// Follows another clock: plays whatever arrives in the ring.
    Ring(DriftReader),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LoopbackTarget {
    /// Everything the PC is playing, except PatchBay's own output.
    System,
    /// One program (and its child processes).
    Process(u32),
}

fn engine_format() -> WaveFormat {
    WaveFormat::new(32, 32, SampleType::Float, 48_000, 2, None)
}

fn err<E: std::fmt::Display>(what: &str) -> impl Fn(E) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// Ask Windows to schedule this thread as real-time audio. Best effort.
fn boost_thread() {
    use windows::core::w;
    use windows::Win32::System::Threading::AvSetMmThreadCharacteristicsW;
    let mut task_index = 0u32;
    unsafe {
        let _ = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task_index);
    }
}

fn bytes_of(samples: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding and any byte pattern is a valid u8.
    unsafe { std::slice::from_raw_parts(samples.as_ptr().cast(), samples.len() * 4) }
}

fn bytes_of_mut(samples: &mut [f32]) -> &mut [u8] {
    // SAFETY: as above; every byte pattern written back is a valid f32.
    unsafe { std::slice::from_raw_parts_mut(samples.as_mut_ptr().cast(), samples.len() * 4) }
}

type Ready = SyncSender<Result<Option<String>, String>>;

/// Spawn a stream thread and wait for it to report that the device opened.
fn spawn_stream<F>(
    name: &str,
    kind: StreamKind,
    events: Sender<StreamEvent>,
    body: F,
) -> Result<StreamHandle, String>
where
    F: FnOnce(&AtomicBool, Ready) -> Result<(), String> + Send + 'static,
{
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = sync_channel(1);
    let thread_stop = stop.clone();
    let join = std::thread::Builder::new()
        .name(name.to_string())
        .spawn(move || {
            init_com();
            boost_thread();
            let ready_fallback = ready_tx.clone();
            if let Err(error) = body(&thread_stop, ready_tx) {
                // Before "ready" was sent this delivers the open failure to the
                // caller, who handles it. After it, the channel is full or
                // closed, the send fails, and this is a stream that died while
                // running — which the supervisor needs to hear about.
                let open_failure = ready_fallback.try_send(Err(error.clone())).is_ok();
                if !open_failure && !thread_stop.load(Ordering::SeqCst) {
                    let _ = events.send(StreamEvent::Ended { kind, error });
                }
            }
        })
        .map_err(err("could not start audio thread"))?;
    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(device_id)) => Ok(StreamHandle { stop, join: Some(join), device_id }),
        Ok(Err(e)) => {
            let _ = join.join();
            Err(e)
        }
        Err(_) => {
            stop.store(true, Ordering::SeqCst);
            Err("audio device did not respond".to_string())
        }
    }
}

/// Capture a microphone into `tx`. `device_id` None = Windows default input.
pub fn spawn_capture(
    device_id: Option<String>,
    mut tx: rtrb::Producer<f32>,
    events: Sender<StreamEvent>,
) -> Result<StreamHandle, String> {
    spawn_stream("patchbay-mic", StreamKind::Input, events, move |stop, ready| {
        let enumerator = DeviceEnumerator::new().map_err(err("audio system unavailable"))?;
        let device = match &device_id {
            Some(id) => enumerator.get_device(id),
            None => enumerator.get_default_device(Direction::Capture),
        }
        .map_err(err("microphone not found"))?;
        let resolved = device.get_id().ok();
        let mut client = device.get_iaudioclient().map_err(err("could not open microphone"))?;
        // All Windows voice processing stays off: this is a raw shared-mode
        // capture. The downstream app applies its own processing if wanted.
        let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 400_000 };
        client
            .initialize_client(&engine_format(), Direction::Capture, mode, None)
            .map_err(err("could not open microphone"))?;
        let event = client.set_get_eventhandle().map_err(err("mic event"))?;
        let capture = client.get_audiocaptureclient().map_err(err("mic capture"))?;
        client.start_stream().map_err(err("could not start microphone"))?;
        let _ = ready.send(Ok(resolved));

        let result = pump_capture(stop, &capture, &event, &mut tx, true);
        let _ = client.stop_stream();
        result
    })
}

/// Shared pump for mic and loopback capture clients.
fn pump_capture(
    stop: &AtomicBool,
    capture: &wasapi::AudioCaptureClient,
    event: &wasapi::Handle,
    tx: &mut rtrb::Producer<f32>,
    silence_is_a_stall: bool,
) -> Result<(), String> {
    let mut scratch: Vec<f32> = vec![0.0; 4800 * 2];
    let mut quiet_since = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        if event.wait_for_event(200).is_err() {
            // Loopback streams legitimately go quiet when nothing is playing;
            // a microphone that delivers nothing for seconds has gone away.
            if silence_is_a_stall && quiet_since.elapsed() > Duration::from_secs(4) {
                return Err("microphone stopped delivering audio".to_string());
            }
            continue;
        }
        quiet_since = Instant::now();
        loop {
            let frames = capture
                .get_next_packet_size()
                .map_err(err("capture device lost"))?
                .unwrap_or(0) as usize;
            if frames == 0 {
                break;
            }
            if scratch.len() < frames * 2 {
                scratch.resize(frames * 2, 0.0);
            }
            let (got, _info) = capture
                .read_from_device(bytes_of_mut(&mut scratch[..frames * 2]))
                .map_err(err("capture device lost"))?;
            push_frames(tx, &scratch[..got as usize * 2]);
        }
    }
    Ok(())
}

/// Play `source` into an output endpoint. `device_id` None = Windows default output.
pub fn spawn_output(
    device_id: Option<String>,
    mut source: OutputSource,
    kind: StreamKind,
    events: Sender<StreamEvent>,
) -> Result<StreamHandle, String> {
    let name = if kind == StreamKind::Cable { "patchbay-cable" } else { "patchbay-monitor" };
    spawn_stream(name, kind, events, move |stop, ready| {
        let enumerator = DeviceEnumerator::new().map_err(err("audio system unavailable"))?;
        let device = match &device_id {
            Some(id) => enumerator.get_device(id),
            None => enumerator.get_default_device(Direction::Render),
        }
        .map_err(err("output device not found"))?;
        let resolved = device.get_id().ok();
        let mut client = device.get_iaudioclient().map_err(err("could not open output"))?;
        let (period, _min) = client.get_device_period().map_err(err("output period"))?;
        let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: period };
        client
            .initialize_client(&engine_format(), Direction::Render, mode, None)
            .map_err(err("could not open output"))?;
        let event = client.set_get_eventhandle().map_err(err("output event"))?;
        let render = client.get_audiorenderclient().map_err(err("output render"))?;

        let mut scratch: Vec<f32> = Vec::with_capacity(4800 * 2);
        // Start with a buffer of silence so playback begins glitch-free.
        let space = client.get_available_space_in_frames().map_err(err("output space"))? as usize;
        scratch.resize(space * 2, 0.0);
        render.write_to_device(bytes_of(&scratch), None).map_err(err("output write"))?;
        client.start_stream().map_err(err("could not start output"))?;
        let _ = ready.send(Ok(resolved));

        let mut timeouts = 0u32;
        let result = loop {
            if stop.load(Ordering::SeqCst) {
                break Ok(());
            }
            if event.wait_for_event(200).is_err() {
                timeouts += 1;
                if timeouts > 15 {
                    break Err("output device stopped responding".to_string());
                }
                continue;
            }
            timeouts = 0;
            let frames = match client.get_available_space_in_frames() {
                Ok(n) => n as usize,
                Err(e) => break Err(format!("output device lost: {e}")),
            };
            if frames == 0 {
                continue;
            }
            scratch.clear();
            scratch.resize(frames * 2, 0.0);
            match &mut source {
                OutputSource::Master(mixer) => {
                    let mut m = mixer.lock();
                    m.render(frames);
                    scratch.copy_from_slice(&m.master);
                }
                OutputSource::MonitorMaster(mixer) => {
                    let mut m = mixer.lock();
                    m.render(frames);
                    scratch.copy_from_slice(&m.monitor);
                }
                OutputSource::Ring(reader) => reader.read(&mut scratch),
            }
            if let Err(e) = render.write_to_device(bytes_of(&scratch), None) {
                break Err(format!("output device lost: {e}"));
            }
        };
        let _ = client.stop_stream();
        result
    })
}

/// A timer-driven stand-in clock for machines with no usable output device at
/// all, so meters, capture and clip bookkeeping keep running.
pub fn spawn_clock(mixer: Arc<Mutex<Mixer>>) -> StreamHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let join = std::thread::Builder::new()
        .name("patchbay-clock".to_string())
        .spawn(move || {
            let started = Instant::now();
            let mut rendered: u64 = 0;
            while !thread_stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
                let due = (started.elapsed().as_secs_f64() * 48_000.0) as u64;
                let mut todo = due.saturating_sub(rendered).min(48_000);
                rendered = due;
                while todo > 0 {
                    let chunk = todo.min(960) as usize;
                    mixer.lock().render(chunk);
                    todo -= chunk as u64;
                }
            }
        })
        .ok();
    StreamHandle { stop, join, device_id: None }
}

fn open_app_loopback(pid: u32, include_tree: bool) -> Result<AudioClient, String> {
    let mut client = AudioClient::new_application_loopback_client(pid, include_tree)
        .map_err(err("could not attach to program audio"))?;
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 };
    client
        .initialize_client(&engine_format(), Direction::Capture, mode, None)
        .map_err(err("could not start program audio capture"))?;
    Ok(client)
}

fn open_device_loopback() -> Result<AudioClient, String> {
    let enumerator = DeviceEnumerator::new().map_err(err("audio system unavailable"))?;
    let device = enumerator
        .get_default_device(Direction::Render)
        .map_err(err("no default output device to capture"))?;
    let mut client = device.get_iaudioclient().map_err(err("could not open loopback"))?;
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 400_000 };
    client
        .initialize_client(&engine_format(), Direction::Capture, mode, None)
        .map_err(err("could not start loopback capture"))?;
    Ok(client)
}

/// Capture what the PC (or one program) is playing into `tx`.
pub fn spawn_loopback(
    target: LoopbackTarget,
    mut tx: rtrb::Producer<f32>,
    events: Sender<StreamEvent>,
) -> Result<StreamHandle, String> {
    spawn_stream("patchbay-loopback", StreamKind::Loopback, events, move |stop, ready| {
        let client = match target {
            LoopbackTarget::Process(pid) => open_app_loopback(pid, true)?,
            // "Everything except us" (Windows 10 2004+): system audio without
            // PatchBay's own monitor output, so soundboard clips are not
            // captured a second time. Older Windows falls back to plain
            // loopback of the default output device.
            LoopbackTarget::System => open_app_loopback(std::process::id(), false)
                .or_else(|_| open_device_loopback())?,
        };
        let event = client.set_get_eventhandle().map_err(err("loopback event"))?;
        let capture = client.get_audiocaptureclient().map_err(err("loopback capture"))?;
        client.start_stream().map_err(err("could not start loopback"))?;
        let _ = ready.send(Ok(None));

        let result = pump_capture(stop, &capture, &event, &mut tx, false);
        let _ = client.stop_stream();
        result
    })
}
