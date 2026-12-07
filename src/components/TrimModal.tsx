import { useEffect, useMemo, useRef, useState } from 'react'
import { motion } from 'framer-motion'
import type { CapturedClip } from '@/audio/capture'
import { trimClip } from '@/audio/capture'
import { encodeWav, peaks } from '@/audio/wav'
import { useApp } from '@/state/store'
import { Button } from './controls'

// Preview plays through the DEFAULT output device (a separate AudioContext),
// not the virtual mic — people in a call never hear you trimming a clip.
let previewCtx: AudioContext | null = null
function getPreviewCtx(): AudioContext {
  if (!previewCtx) previewCtx = new AudioContext()
  return previewCtx
}

export default function TrimModal({
  clip,
  onClose
}: {
  clip: CapturedClip
  onClose: () => void
}): JSX.Element {
  const { library, setLibrary, activeFolder } = useApp()
  const duration = clip.left.length / clip.sampleRate
  const [name, setName] = useState('')
  const [start, setStart] = useState(0)
  const [end, setEnd] = useState(duration)
  const [saving, setSaving] = useState(false)
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const containerRef = useRef<HTMLDivElement>(null)
  const previewSrc = useRef<AudioBufferSourceNode | null>(null)
  const dragging = useRef<'start' | 'end' | null>(null)

  const wavePeaks = useMemo(() => peaks(clip.left, 400), [clip])

  useEffect(() => {
    const canvas = canvasRef.current!
    const ctx = canvas.getContext('2d')!
    const dpr = window.devicePixelRatio || 1
    const w = canvas.clientWidth
    const h = canvas.clientHeight
    canvas.width = w * dpr
    canvas.height = h * dpr
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, w, h)
    const accent = getComputedStyle(document.documentElement).getPropertyValue('--accent').trim()
    const faint = getComputedStyle(document.documentElement)
      .getPropertyValue('--text-faint')
      .trim()
    const bw = w / wavePeaks.length
    for (let i = 0; i < wavePeaks.length; i++) {
      const t = (i / wavePeaks.length) * duration
      const inside = t >= start && t <= end
      const bh = Math.max(1, wavePeaks[i] * (h - 8))
      ctx.fillStyle = inside ? accent : faint
      ctx.globalAlpha = inside ? 0.9 : 0.35
      ctx.fillRect(i * bw, (h - bh) / 2, Math.max(1, bw - 0.5), bh)
    }
    ctx.globalAlpha = 1
  }, [wavePeaks, start, end, duration])

  const timeFromEvent = (e: React.PointerEvent): number => {
    const rect = containerRef.current!.getBoundingClientRect()
    const frac = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width))
    return frac * duration
  }

  const stopPreview = (): void => {
    try {
      previewSrc.current?.stop()
    } catch {
      /* not playing */
    }
    previewSrc.current = null
  }

  const preview = (): void => {
    stopPreview()
    const ctx = getPreviewCtx()
    void ctx.resume()
    const trimmed = trimClip(clip, start, end)
    const buffer = ctx.createBuffer(2, trimmed.left.length, trimmed.sampleRate)
    buffer.copyToChannel(new Float32Array(trimmed.left), 0)
    buffer.copyToChannel(new Float32Array(trimmed.right), 1)
    const src = ctx.createBufferSource()
    src.buffer = buffer
    src.connect(ctx.destination)
    src.start()
    previewSrc.current = src
  }

  const save = async (): Promise<void> => {
    setSaving(true)
    stopPreview()
    const trimmed = trimClip(clip, start, end)
    const wav = encodeWav(trimmed.left, trimmed.right, trimmed.sampleRate)
    const folder = activeFolder === 'All' ? library.folders[0] : activeFolder
    const lib = await window.patchbay.library.addCapture(
      wav,
      name.trim() || 'Captured clip',
      folder,
      trimmed.left.length / trimmed.sampleRate
    )
    setLibrary(lib)
    onClose()
  }

  const fmt = (t: number): string => `${t.toFixed(2)}s`

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      className="fixed inset-0 z-40 flex items-center justify-center bg-black/50"
      onClick={() => {
        stopPreview()
        onClose()
      }}
    >
      <motion.div
        initial={{ scale: 0.96, y: 8 }}
        animate={{ scale: 1, y: 0 }}
        transition={{ type: 'spring', stiffness: 420, damping: 32 }}
        onClick={(e) => e.stopPropagation()}
        className="w-[560px] rounded-xl border border-line bg-raised p-5 shadow-2xl"
      >
        <div className="mb-1 text-sm font-semibold">Trim &amp; save</div>
        <div className="mb-4 text-[11px] text-ink-faint">
          {fmt(end - start)} selected of {fmt(duration)} captured
        </div>

        <div
          ref={containerRef}
          className="relative cursor-crosshair rounded-md border border-line bg-overlay"
          onPointerDown={(e) => {
            const t = timeFromEvent(e)
            dragging.current = Math.abs(t - start) < Math.abs(t - end) ? 'start' : 'end'
            if (dragging.current === 'start') setStart(Math.min(t, end - 0.05))
            else setEnd(Math.max(t, start + 0.05))
            e.currentTarget.setPointerCapture(e.pointerId)
          }}
          onPointerMove={(e) => {
            if (!dragging.current) return
            const t = timeFromEvent(e)
            if (dragging.current === 'start') setStart(Math.max(0, Math.min(t, end - 0.05)))
            else setEnd(Math.min(duration, Math.max(t, start + 0.05)))
          }}
          onPointerUp={() => (dragging.current = null)}
        >
          <canvas ref={canvasRef} className="h-28 w-full" />
          {/* trim handles */}
          {[
            { t: start, kind: 'start' as const },
            { t: end, kind: 'end' as const }
          ].map(({ t, kind }) => (
            <div
              key={kind}
              className="absolute top-0 h-full w-[3px] cursor-ew-resize rounded bg-accent"
              style={{ left: `calc(${(t / duration) * 100}% - 1.5px)` }}
            >
              <div className="absolute -top-0 left-1/2 h-3 w-3 -translate-x-1/2 rounded-sm bg-accent" />
            </div>
          ))}
        </div>

        <div className="mt-4 flex items-center gap-2">
          <input
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="Clip name"
            autoFocus
            className="flex-1 rounded-md border border-line bg-overlay px-2.5 py-1.5 text-[13px] outline-none placeholder:text-ink-faint focus:border-accent"
            onKeyDown={(e) => e.key === 'Enter' && void save()}
          />
          <Button onClick={preview}>Preview</Button>
          <Button
            variant="ghost"
            onClick={() => {
              stopPreview()
              onClose()
            }}
          >
            Discard
          </Button>
          <Button variant="primary" onClick={() => void save()} disabled={saving}>
            {saving ? 'Saving…' : 'Add to soundboard'}
          </Button>
        </div>
      </motion.div>
    </motion.div>
  )
}
