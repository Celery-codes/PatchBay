// The audio engine itself is native (src-tauri/src/audio). This module is the
// UI's view of it: cached meter frames for the rAF-driven meters, and the few
// playback calls components make directly.

import { api } from '@/api'
import type { MeterFrame } from '@shared/types'

export const SPECTRUM_BARS = 64

let levels: MeterFrame = { mic: 0, master: 0, shared: 0, capture: 0, tuning: null }
let lastFrameAt = 0
const spectrum = new Uint8Array(SPECTRUM_BARS)
let spectrumUsers = 0

/** Where an editor preview is in its file, tracked by wall clock from the
    moment the native side confirmed it started. */
const previews = new Map<string, { startSec: number; endSec: number; startedAt: number }>()

api.playback.onMeters((frame) => {
  levels = frame
  lastFrameAt = performance.now()
  if (frame.spectrum) spectrum.set(frame.spectrum.slice(0, SPECTRUM_BARS))
})

export const engine = {
  /** Latest RMS levels (0..1). Falls to zero if frames stop arriving. */
  getLevels(): MeterFrame {
    if (performance.now() - lastFrameAt > 500) {
      levels = { mic: 0, master: 0, shared: 0, capture: 0, tuning: null }
    }
    return levels
  },

  /** Copy the latest mic spectrum (64 bar heights, 0-255) into `out`. */
  getMicSpectrum(out: Uint8Array): void {
    if (performance.now() - lastFrameAt > 500) spectrum.fill(0)
    out.set(spectrum.subarray(0, out.length))
  },

  /** The spectrum is only computed while something is showing it. */
  retainSpectrum(): () => void {
    if (spectrumUsers++ === 0) void api.playback.spectrum(true)
    return () => {
      if (--spectrumUsers === 0) {
        void api.playback.spectrum(false)
        spectrum.fill(0)
      }
    }
  },

  stopClip(key: string): void {
    previews.delete(key.startsWith('preview:') ? key.slice(8) : '')
    void api.playback.stop(key)
  },

  stopAllClips(): void {
    previews.clear()
    void api.playback.stopAll()
  },

  /** Audition a segment from the pad editor (key `preview:<id>`): always heard
      locally, in the virtual mic only when `throughMic`. */
  async playSegmentPreview(
    soundId: string,
    volume: number,
    startSec: number,
    endSec: number,
    throughMic: boolean
  ): Promise<void> {
    const range = await api.playback.previewSegment(soundId, startSec, endSec, volume, throughMic)
    previews.set(soundId, { ...range, startedAt: performance.now() })
  },

  /** Seconds into the file of a running editor preview, or null. */
  previewPositionSec(soundId: string): number | null {
    const p = previews.get(soundId)
    if (!p) return null
    const pos = p.startSec + (performance.now() - p.startedAt) / 1000
    return pos > p.endSec ? null : pos
  },

  /** "Test mic": hear yourself for a moment regardless of the saved setting. */
  setMonitorOverride(on: boolean): Promise<void> {
    return api.playback.monitorOverride(on)
  }
}
