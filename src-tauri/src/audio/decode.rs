//! Decode audio files to the engine format (48 kHz interleaved stereo f32)
//! and write the library-standard 48 kHz 16-bit stereo WAV.
//!
//! Decoding is pure Rust (Symphonia): mp3, wav, flac, ogg/vorbis, m4a/aac.
//! Anything else (Opus, some WebM) is handed to ffmpeg by the caller.

use std::io::Cursor;
use std::path::Path;

use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub const ENGINE_RATE: u32 = 48_000;

/// Decode a whole file held in memory. Returns interleaved stereo at 48 kHz.
pub fn decode_bytes(bytes: Vec<u8>, extension: Option<&str>) -> Result<Vec<f32>, String> {
    let stream = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = extension {
        hint.with_extension(ext.trim_start_matches('.'));
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, stream, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| format!("unrecognised audio format: {e}"))?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or("no audio track found")?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("unsupported audio codec: {e}"))?;

    let mut stereo: Vec<f32> = Vec::new();
    let mut rate = track.codec_params.sample_rate.unwrap_or(ENGINE_RATE);
    let mut sample_buf: Option<(SampleBuffer<f32>, usize)> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            // End of stream is reported as an IO error by design.
            Err(SymphoniaError::IoError(_)) | Err(SymphoniaError::ResetRequired) => break,
            Err(e) => return Err(format!("could not read audio: {e}")),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            // A corrupt packet is skipped; the rest of the file still plays.
            Err(SymphoniaError::DecodeError(_)) | Err(SymphoniaError::IoError(_)) => continue,
            Err(e) => return Err(format!("could not decode audio: {e}")),
        };
        let spec = *decoded.spec();
        rate = spec.rate;
        let channels = spec.channels.count().max(1);
        let capacity = decoded.capacity();
        if sample_buf.as_ref().map(|(_, cap)| *cap < capacity).unwrap_or(true) {
            sample_buf = Some((SampleBuffer::<f32>::new(capacity as u64, spec), capacity));
        }
        let (buf, _) = sample_buf.as_mut().unwrap();
        buf.copy_interleaved_ref(decoded);
        append_as_stereo(&mut stereo, buf.samples(), channels);
    }

    if stereo.is_empty() {
        return Err("the file contains no audio".to_string());
    }
    if rate != ENGINE_RATE {
        stereo = resample(&stereo, rate, ENGINE_RATE)?;
    }
    Ok(stereo)
}

pub fn decode_file(path: &Path) -> Result<Vec<f32>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_string);
    decode_bytes(bytes, ext.as_deref())
}

/// Mono is duplicated; anything wider than stereo is folded down by
/// averaging the even channels into left and the odd ones into right.
fn append_as_stereo(out: &mut Vec<f32>, interleaved: &[f32], channels: usize) {
    match channels {
        1 => {
            for &s in interleaved {
                out.push(s);
                out.push(s);
            }
        }
        2 => out.extend_from_slice(interleaved),
        n => {
            let left_count = n.div_ceil(2) as f32;
            let right_count = (n / 2).max(1) as f32;
            for frame in interleaved.chunks_exact(n) {
                let (mut l, mut r) = (0.0f32, 0.0f32);
                for (ch, &s) in frame.iter().enumerate() {
                    if ch % 2 == 0 {
                        l += s;
                    } else {
                        r += s;
                    }
                }
                out.push(l / left_count);
                out.push(r / right_count);
            }
        }
    }
}

/// High-quality one-off sample-rate conversion (import / first load only —
/// never during playback).
fn resample(stereo: &[f32], from: u32, to: u32) -> Result<Vec<f32>, String> {
    let frames = stereo.len() / 2;
    let ratio = to as f64 / from as f64;
    let params = SincInterpolationParameters {
        sinc_len: 128,
        f_cutoff: 0.95,
        interpolation: SincInterpolationType::Linear,
        oversampling_factor: 128,
        window: WindowFunction::BlackmanHarris2,
    };
    const CHUNK: usize = 4096;
    let mut resampler = SincFixedIn::<f32>::new(ratio, 1.0, params, CHUNK, 2)
        .map_err(|e| format!("resampler: {e}"))?;
    // Measured, not taken from `output_delay()`: this resampler's first output
    // frame already lines up with the first input frame (the reported delay
    // is consumed by its internal pre-padding). The round-trip test below
    // pins this, so a library change that shifts it cannot slip through.
    let delay = 0usize;
    let expected = (frames as f64 * ratio).round() as usize;

    let mut out_l: Vec<f32> = Vec::with_capacity(expected + CHUNK);
    let mut out_r: Vec<f32> = Vec::with_capacity(expected + CHUNK);
    let mut input = [vec![0.0f32; CHUNK], vec![0.0f32; CHUNK]];
    let mut pos = 0usize;
    // Keep feeding (zeros once the input runs out) until the filter's delay
    // has been flushed and every real output frame has come out.
    while out_l.len() < expected + delay {
        for i in 0..CHUNK {
            let f = pos + i;
            if f < frames {
                input[0][i] = stereo[f * 2];
                input[1][i] = stereo[f * 2 + 1];
            } else {
                input[0][i] = 0.0;
                input[1][i] = 0.0;
            }
        }
        pos += CHUNK;
        let chunk = resampler.process(&input, None).map_err(|e| format!("resampler: {e}"))?;
        out_l.extend_from_slice(&chunk[0]);
        out_r.extend_from_slice(&chunk[1]);
    }

    let mut out = Vec::with_capacity(expected * 2);
    for i in delay..delay + expected {
        out.push(out_l[i]);
        out.push(out_r[i]);
    }
    Ok(out)
}

/// Write interleaved stereo f32 as 48 kHz 16-bit stereo WAV.
pub fn write_wav(path: &Path, stereo: &[f32]) -> Result<(), String> {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: ENGINE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).map_err(|e| format!("write wav: {e}"))?;
    for &s in stereo {
        let c = s.clamp(-1.0, 1.0);
        let v = if c < 0.0 { c * 32768.0 } else { c * 32767.0 };
        writer.write_sample(v as i16).map_err(|e| format!("write wav: {e}"))?;
    }
    writer.finalize().map_err(|e| format!("write wav: {e}"))
}

/// Downsample the left channel into `buckets` peak values for waveform drawing.
pub fn peaks(stereo: &[f32], buckets: usize) -> Vec<f32> {
    let frames = stereo.len() / 2;
    let per = (frames / buckets.max(1)).max(1);
    (0..buckets)
        .map(|b| {
            let start = b * per;
            let end = (start + per).min(frames);
            (start..end).fold(0.0f32, |m, f| m.max(stereo[f * 2].abs()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, seconds: f32, freq: f32) -> Vec<f32> {
        let n = (rate as f32 * seconds) as usize;
        (0..n)
            .flat_map(|i| {
                let s = (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin() * 0.5;
                [s, s]
            })
            .collect()
    }

    #[test]
    fn wav_round_trip_preserves_length_and_level() {
        let dir = std::env::temp_dir().join(format!("pb-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.wav");
        let src = sine(48_000, 0.5, 440.0);
        write_wav(&path, &src).unwrap();
        let back = decode_file(&path).unwrap();
        assert_eq!(back.len(), src.len());
        let peak = back.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!((peak - 0.5).abs() < 0.01);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn resample_44k1_to_48k_keeps_duration_pitch_and_level() {
        let src = sine(44_100, 1.0, 1000.0);
        let out = resample(&src, 44_100, 48_000).unwrap();
        assert_eq!(out.len() / 2, 48_000);
        // Count zero crossings in the middle half-second: 1 kHz → ~1000.
        let mid = &out[24_000..72_000];
        let crossings = mid
            .chunks_exact(2)
            .map(|f| f[0])
            .collect::<Vec<_>>()
            .windows(2)
            .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
            .count();
        assert!((495..=505).contains(&crossings), "got {crossings} cycles in 0.5 s");
        let peak = mid.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!((peak - 0.5).abs() < 0.02, "level changed: {peak}");
        // No start-up delay left in: the first samples are the start of the sine.
        assert!(out[0].abs() < 0.05 && out[2] > 0.02, "starts at the sine's rising zero");
    }

    #[test]
    fn mono_and_surround_fold_to_stereo() {
        let mut out = Vec::new();
        append_as_stereo(&mut out, &[0.5, -0.5], 1);
        assert_eq!(out, vec![0.5, 0.5, -0.5, -0.5]);
        let mut out = Vec::new();
        append_as_stereo(&mut out, &[1.0, 0.0, 1.0, 0.0], 4);
        assert_eq!(out, vec![1.0, 0.0]);
    }

    #[test]
    fn garbage_is_rejected_not_panicked_on() {
        assert!(decode_bytes(vec![0x7d, 0x54, 0x50, 0x35, 1, 2, 3, 4, 5, 6, 7, 8], Some("ogg")).is_err());
    }
}
