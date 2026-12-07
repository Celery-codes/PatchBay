// Minimal WAV encoding for captured clips. Captures are saved as 48 kHz
// 16-bit stereo WAV — the same standard format imports are converted to —
// so library entries are uniform regardless of where they came from.

export function encodeWav(left: Float32Array, right: Float32Array, sampleRate = 48000): ArrayBuffer {
  const frames = Math.min(left.length, right.length)
  const blockAlign = 4 // 2 channels × 16-bit
  const dataSize = frames * blockAlign
  const buffer = new ArrayBuffer(44 + dataSize)
  const view = new DataView(buffer)

  const writeStr = (offset: number, s: string): void => {
    for (let i = 0; i < s.length; i++) view.setUint8(offset + i, s.charCodeAt(i))
  }

  writeStr(0, 'RIFF')
  view.setUint32(4, 36 + dataSize, true)
  writeStr(8, 'WAVE')
  writeStr(12, 'fmt ')
  view.setUint32(16, 16, true)
  view.setUint16(20, 1, true) // PCM
  view.setUint16(22, 2, true) // stereo
  view.setUint32(24, sampleRate, true)
  view.setUint32(28, sampleRate * blockAlign, true)
  view.setUint16(32, blockAlign, true)
  view.setUint16(34, 16, true)
  writeStr(36, 'data')
  view.setUint32(40, dataSize, true)

  let offset = 44
  for (let i = 0; i < frames; i++) {
    view.setInt16(offset, clamp16(left[i]), true)
    view.setInt16(offset + 2, clamp16(right[i]), true)
    offset += 4
  }
  return buffer
}

function clamp16(v: number): number {
  const c = Math.max(-1, Math.min(1, v))
  return c < 0 ? c * 0x8000 : c * 0x7fff
}

/** Downsample a channel into N peak buckets for waveform drawing. */
export function peaks(data: Float32Array, buckets: number): Float32Array {
  const out = new Float32Array(buckets)
  const per = Math.max(1, Math.floor(data.length / buckets))
  for (let b = 0; b < buckets; b++) {
    let peak = 0
    const start = b * per
    const end = Math.min(data.length, start + per)
    for (let i = start; i < end; i++) {
      const v = Math.abs(data[i])
      if (v > peak) peak = v
    }
    out[b] = peak
  }
  return out
}
