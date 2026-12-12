import { useEffect, useMemo, useRef, useState } from 'react'
import { motion } from 'framer-motion'
import type { PlaybackMode, Sound } from '@shared/types'
import { useApp } from '@/state/store'
import { api } from '@/api'
import { engine } from '@/audio/engine'
import ShareSounds from './ShareSounds'
import { Button, Field, HotkeyInput, Select, Slider } from './controls'

const COLORS = ['#5b8def', '#34d399', '#f59e0b', '#f87171', '#a78bfa', '#22d3ee', '#f472b6', null]

export default function PadEditor({
  sound,
  onClose
}: {
  sound: Sound
  onClose: () => void
}): JSX.Element {
  const { library, setLibrary, playingIds } = useApp()
  const [draft, setDraft] = useState<Sound>({ ...sound })

  // ── Crop state ─────────────────────────────────────────────────────────────
  // Same key scheme as engine.playSegmentPreview, so playingIds tracks it.
  const previewKey = `preview:${sound.id}`
  const previewing = playingIds.has(previewKey)
  const [previewToMic, setPreviewToMic] = useState(false)
  // Decoded natively: the true length of the file plus a peak overview.
  const [wave, setWave] = useState<{ peaks: number[]; durationSec: number } | null>(null)
  const [decodeFailed, setDecodeFailed] = useState(false)
  const [trim, setTrim] = useState<[number, number] | null>(null)
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const waveRef = useRef<HTMLDivElement>(null)
  const dragging = useRef<'start' | 'end' | null>(null)

  useEffect(() => {
    let alive = true
    api.playback
      .waveform(sound.id, 360)
      .then((w) => {
        if (!alive) return
        setWave(w)
        setTrim([
          Math.min(sound.trimStartSec ?? 0, w.durationSec),
          Math.min(sound.trimEndSec ?? w.durationSec, w.durationSec)
        ])
      })
      .catch(() => alive && setDecodeFailed(true))
    return () => {
      alive = false
      engine.stopClip(previewKey)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sound.id])

  // Playhead position (seconds into the file) while a preview runs, driven by
  // rAF off the engine's sample-accurate clock — not a JS timer.
  const [playPos, setPlayPos] = useState<number | null>(null)
  useEffect(() => {
    if (!previewing) {
      setPlayPos(null)
      return
    }
    let raf = requestAnimationFrame(function tick() {
      setPlayPos(engine.previewPositionSec(sound.id))
      raf = requestAnimationFrame(tick)
    })
    return () => cancelAnimationFrame(raf)
  }, [previewing, sound.id])

  const duration = wave?.durationSec ?? 0
  const wavePeaks = useMemo(() => wave?.peaks ?? null, [wave])

  useEffect(() => {
    if (!wavePeaks || !trim) return
    const canvas = canvasRef.current
    if (!canvas) return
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
      const inside = t >= trim[0] && t <= trim[1]
      const bh = Math.max(1, wavePeaks[i] * (h - 6))
      ctx.fillStyle = inside ? accent : faint
      ctx.globalAlpha = inside ? 0.9 : 0.35
      ctx.fillRect(i * bw, (h - bh) / 2, Math.max(1, bw - 0.5), bh)
    }
    ctx.globalAlpha = 1
  }, [wavePeaks, trim, duration])

  const timeFromEvent = (e: React.PointerEvent): number => {
    const rect = waveRef.current!.getBoundingClientRect()
    const frac = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width))
    return frac * duration
  }

  const preview = (): void => {
    if (previewing) {
      engine.stopClip(previewKey)
      return
    }
    if (!trim) return
    void engine.playSegmentPreview(
      sound.id,
      draft.volume,
      trim[0],
      trim[1],
      previewToMic
    )
  }

  const cropped = !!trim && (trim[0] > 0.01 || trim[1] < duration - 0.01)
  const fmt = (t: number): string => `${t.toFixed(2)}s`

  const save = async (): Promise<void> => {
    engine.stopClip(previewKey)
    const patch = { ...draft }
    if (trim && duration > 0) {
      // Full-length selection stores null so untouched sounds stay untouched.
      patch.trimStartSec = trim[0] > 0.01 ? trim[0] : null
      patch.trimEndSec = trim[1] < duration - 0.01 ? trim[1] : null
    }
    const lib = await window.patchbay.library.updateSound(patch)
    setLibrary(lib)
    onClose()
  }

  const remove = async (): Promise<void> => {
    engine.stopClip(previewKey)
    const lib = await window.patchbay.library.removeSound(sound.id)
    setLibrary(lib)
    onClose()
  }

  const close = (): void => {
    engine.stopClip(previewKey)
    onClose()
  }

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      className="fixed inset-0 z-40 flex items-center justify-center bg-black/50"
      onClick={close}
    >
      <motion.div
        initial={{ scale: 0.96, y: 8 }}
        animate={{ scale: 1, y: 0 }}
        exit={{ scale: 0.97, opacity: 0 }}
        transition={{ type: 'spring', stiffness: 420, damping: 32 }}
        onClick={(e) => e.stopPropagation()}
        className="max-h-[88vh] w-[480px] overflow-y-auto rounded-xl border border-line bg-raised p-5 shadow-2xl"
      >
        <div className="mb-4 text-sm font-semibold">Edit pad</div>
        <div className="space-y-3.5">
          <Field label="Name">
            <input
              value={draft.name}
              onChange={(e) => setDraft({ ...draft, name: e.target.value })}
              className="w-full rounded-md border border-line bg-overlay px-2.5 py-1.5 text-[13px] outline-none focus:border-accent"
            />
          </Field>
          <div className="grid grid-cols-2 gap-3">
            <Field label="Playback">
              <Select
                value={draft.mode}
                onChange={(v) => setDraft({ ...draft, mode: v as PlaybackMode })}
                options={[
                  { value: 'oneshot', label: 'One-shot' },
                  { value: 'loop', label: 'Loop (toggle)' },
                  { value: 'hold', label: 'Hold to play' }
                ]}
              />
            </Field>
            <Field label="Folder">
              <Select
                value={draft.folder}
                onChange={(v) => setDraft({ ...draft, folder: v })}
                options={library.folders.map((f) => ({ value: f, label: f }))}
              />
            </Field>
          </div>
          <Field label={`Volume — ${Math.round(draft.volume * 100)}%`}>
            <Slider value={draft.volume} max={1.5} onChange={(v) => setDraft({ ...draft, volume: v })} />
          </Field>

          <Field
            label={
              trim
                ? `Crop — ${fmt(trim[1] - trim[0])}${cropped ? ` of ${fmt(duration)}` : ' (full length)'}`
                : 'Crop'
            }
            hint="Drag the handles to trim where the sound starts and ends. Non-destructive — the file is never modified."
          >
            {decodeFailed ? (
              <div className="rounded-md border border-line bg-overlay px-2.5 py-3 text-[11px] text-ink-faint">
                Couldn’t load this sound’s audio.
              </div>
            ) : !wave || !trim ? (
              <div className="flex h-20 items-center justify-center rounded-md border border-line bg-overlay text-[11px] text-ink-faint">
                Loading waveform…
              </div>
            ) : (
              <>
                <div
                  ref={waveRef}
                  className="relative cursor-crosshair rounded-md border border-line bg-overlay"
                  onPointerDown={(e) => {
                    const t = timeFromEvent(e)
                    dragging.current =
                      Math.abs(t - trim[0]) < Math.abs(t - trim[1]) ? 'start' : 'end'
                    if (dragging.current === 'start')
                      setTrim([Math.min(t, trim[1] - 0.05), trim[1]])
                    else setTrim([trim[0], Math.max(t, trim[0] + 0.05)])
                    e.currentTarget.setPointerCapture(e.pointerId)
                  }}
                  onPointerMove={(e) => {
                    if (!dragging.current) return
                    const t = timeFromEvent(e)
                    if (dragging.current === 'start')
                      setTrim([Math.max(0, Math.min(t, trim[1] - 0.05)), trim[1]])
                    else setTrim([trim[0], Math.min(duration, Math.max(t, trim[0] + 0.05))])
                  }}
                  onPointerUp={() => (dragging.current = null)}
                >
                  <canvas ref={canvasRef} className="h-20 w-full" />
                  {playPos !== null && duration > 0 && (
                    <div
                      className="pointer-events-none absolute top-0 h-full w-px bg-ink"
                      style={{ left: `${(playPos / duration) * 100}%` }}
                    />
                  )}
                  {[
                    { t: trim[0], kind: 'start' as const },
                    { t: trim[1], kind: 'end' as const }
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
                {/* Progress bar: full width = whole file; the crop region is the
                    track, the accent fill shows how much has been previewed. */}
                <div className="mt-1.5 flex items-center gap-2">
                  <div className="relative h-1 flex-1 overflow-hidden rounded-full bg-overlay">
                    <div
                      className="absolute inset-y-0 rounded-full bg-ink-faint"
                      style={{
                        opacity: 0.35,
                        left: `${(trim[0] / duration) * 100}%`,
                        width: `${((trim[1] - trim[0]) / duration) * 100}%`
                      }}
                    />
                    {playPos !== null && (
                      <div
                        className="absolute inset-y-0 rounded-full bg-accent"
                        style={{
                          left: `${(trim[0] / duration) * 100}%`,
                          width: `${(Math.max(0, playPos - trim[0]) / duration) * 100}%`
                        }}
                      />
                    )}
                  </div>
                  <span className="whitespace-nowrap text-[10px] tabular-nums text-ink-faint">
                    {playPos !== null
                      ? `${fmt(Math.max(0, playPos - trim[0]))} / ${fmt(trim[1] - trim[0])}`
                      : fmt(trim[1] - trim[0])}
                  </span>
                </div>
                <div className="mt-2 flex items-center gap-2">
                  <Button onClick={preview}>{previewing ? 'Stop' : 'Preview'}</Button>
                  <button
                    type="button"
                    onClick={() => setPreviewToMic((v) => !v)}
                    title={
                      previewToMic
                        ? 'Preview plays into your mic — the call hears it. Click for a private preview.'
                        : 'Preview plays to you only. Click to send previews through your mic.'
                    }
                    className={`flex items-center gap-1.5 rounded-md border px-2.5 py-1.5 text-[12px] font-medium transition-colors ${
                      previewToMic
                        ? 'border-accent/50 bg-accent/10 text-ink'
                        : 'border-line bg-overlay text-ink-dim'
                    }`}
                  >
                    <span
                      className={`h-1.5 w-1.5 rounded-full ${
                        previewToMic ? 'bg-accent' : 'bg-ink-faint'
                      }`}
                    />
                    Through mic
                  </button>
                  {cropped && (
                    <Button variant="ghost" onClick={() => setTrim([0, duration])}>
                      Reset
                    </Button>
                  )}
                </div>
              </>
            )}
          </Field>

          <Field label="Global hotkey" hint="Fires even while you're in a game or call.">
            <HotkeyInput value={draft.hotkey} onChange={(v) => setDraft({ ...draft, hotkey: v })} />
          </Field>
          <Field label="Icon (emoji, optional)">
            <input
              value={draft.icon ?? ''}
              maxLength={4}
              onChange={(e) => setDraft({ ...draft, icon: e.target.value || null })}
              className="w-20 rounded-md border border-line bg-overlay px-2.5 py-1.5 text-[13px] outline-none focus:border-accent"
            />
          </Field>
          <Field label="Color">
            <div className="flex gap-2">
              {COLORS.map((c) => (
                <button
                  key={c ?? 'none'}
                  onClick={() => setDraft({ ...draft, color: c })}
                  className={`h-6 w-6 rounded-full border-2 ${
                    draft.color === c ? 'border-ink' : 'border-transparent'
                  }`}
                  style={{ background: c ?? 'var(--border-strong)' }}
                  title={c ?? 'Accent default'}
                />
              ))}
            </div>
          </Field>
          {/* Not a Field: that is a <label>, and clicking its text would press a button. */}
          <div>
            <div className="mb-1.5 text-xs font-medium text-ink-dim">Share with a friend</div>
            <ShareSounds ids={[sound.id]} name={sound.name} keepFolders={false} />
            <div className="mt-1 text-[11px] text-ink-faint">
              Sends the pad as it was last saved: its sound (cropped), name, icon, color and
              volume. Hotkeys stay yours.
            </div>
          </div>
        </div>
        <div className="mt-5 flex justify-between">
          <Button variant="danger" onClick={() => void remove()}>
            Delete
          </Button>
          <div className="flex gap-2">
            <Button onClick={close}>Cancel</Button>
            <Button variant="primary" onClick={() => void save()}>
              Save
            </Button>
          </div>
        </div>
      </motion.div>
    </motion.div>
  )
}
