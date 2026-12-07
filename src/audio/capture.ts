// Live capture runs in the native engine (rolling buffer, "clip that", manual
// record). The UI only receives a finished clip to trim and save.

export interface CapturedClip {
  left: Float32Array
  right: Float32Array
  sampleRate: number
}

/** Split the engine's raw clip (little-endian f32 interleaved stereo, 48 kHz). */
export function decodeClip(raw: ArrayBuffer): CapturedClip | null {
  const interleaved = new Float32Array(raw, 0, Math.floor(raw.byteLength / 4))
  const frames = Math.floor(interleaved.length / 2)
  if (frames === 0) return null
  const left = new Float32Array(frames)
  const right = new Float32Array(frames)
  for (let i = 0; i < frames; i++) {
    left[i] = interleaved[i * 2]
    right[i] = interleaved[i * 2 + 1]
  }
  return { left, right, sampleRate: 48000 }
}

export function trimClip(clip: CapturedClip, startSec: number, endSec: number): CapturedClip {
  const start = Math.max(0, Math.floor(startSec * clip.sampleRate))
  const end = Math.min(clip.left.length, Math.ceil(endSec * clip.sampleRate))
  return {
    left: clip.left.slice(start, end),
    right: clip.right.slice(start, end),
    sampleRate: clip.sampleRate
  }
}
