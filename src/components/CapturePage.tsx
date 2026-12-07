import { useEffect, useRef, useState } from 'react'
import { motion } from 'framer-motion'
import { useApp } from '@/state/store'
import { engine } from '@/audio/engine'
import { levelToPct } from './Meter'
import { Button, Field, Select, Toggle } from './controls'
import type { CaptureSource } from '@shared/types'

export default function CapturePage(): JSX.Element {
  const {
    settings,
    updateSettings,
    sidecar,
    processes,
    refreshProcesses,
    captureState,
    setCaptureArmed
  } = useApp()
  const [elapsed, setElapsed] = useState(0)
  const [error, setError] = useState<string | null>(null)
  const levelRef = useRef<HTMLDivElement>(null)

  const cfg = settings.capture
  // The buffer and recorder live in the native engine, so they keep running
  // (and the hotkeys keep working) whichever page is open — or none.
  const { armed, recording, recordStartedAt } = captureState

  // Live level of the captured source.
  useEffect(() => {
    let raf = requestAnimationFrame(function tick() {
      if (levelRef.current) {
        levelRef.current.style.width = `${armed ? levelToPct(engine.getLevels().capture) : 0}%`
      }
      raf = requestAnimationFrame(tick)
    })
    return () => cancelAnimationFrame(raf)
  }, [armed])

  // Record timer.
  useEffect(() => {
    if (!recordStartedAt) {
      setElapsed(0)
      return
    }
    const update = (): void => setElapsed((Date.now() - recordStartedAt) / 1000)
    update()
    const timer = setInterval(update, 200)
    return () => clearInterval(timer)
  }, [recordStartedAt])

  const setArmed = async (on: boolean): Promise<void> => {
    setError(null)
    try {
      await setCaptureArmed(on)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    }
  }

  // The same actions the global hotkeys trigger; a finished clip opens the
  // trim dialog from wherever it was grabbed.
  const clipThat = (): void => void window.patchbay.capture.clipThat()
  const toggleRecord = (): void => void window.patchbay.capture.toggleRecord()

  useEffect(() => {
    if (cfg.source === 'shared' && settings.share.mode === 'process') void refreshProcesses()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cfg.source])

  const captureError = error ?? (armed && cfg.source === 'shared' ? sidecar?.error ?? null : null)

  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-4 text-base font-semibold tracking-tight">Live capture</h1>
      <div className="grid max-w-3xl gap-4">
        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="flex items-center justify-between">
            <div>
              <div className="text-[13px] font-semibold">Rolling buffer</div>
              <div className="text-[11px] text-ink-faint">
                Keeps the last {cfg.rollingSeconds}s of the source in memory so you can clip things
                after they happen.
              </div>
            </div>
            <Toggle checked={armed} onChange={(v) => void setArmed(v)} />
          </div>

          {captureError && (
            <div className="mt-3 rounded-md border border-danger/30 bg-danger/10 px-3 py-2 text-[12px] text-danger">
              {captureError}
            </div>
          )}

          <div className="mt-4 grid grid-cols-3 gap-4">
            <Field label="Source">
              <Select
                value={cfg.source}
                onChange={(v) =>
                  void updateSettings({ capture: { ...cfg, source: v as CaptureSource } })
                }
                options={[
                  { value: 'shared', label: 'Computer audio (loopback)' },
                  { value: 'mic', label: 'My microphone' }
                ]}
              />
            </Field>
            <Field label="Buffer length">
              <Select
                value={String(cfg.rollingSeconds)}
                onChange={(v) =>
                  void updateSettings({ capture: { ...cfg, rollingSeconds: parseInt(v, 10) } })
                }
                options={[15, 30, 60, 120].map((s) => ({ value: String(s), label: `${s}s` }))}
              />
            </Field>
            <Field label="“Clip that” grabs">
              <Select
                value={String(cfg.clipSeconds)}
                onChange={(v) =>
                  void updateSettings({ capture: { ...cfg, clipSeconds: parseInt(v, 10) } })
                }
                options={[5, 10, 15, 30].map((s) => ({ value: String(s), label: `last ${s}s` }))}
              />
            </Field>
          </div>

          {cfg.source === 'shared' && settings.share.mode === 'process' && (
            <div className="mt-3">
              <Field label="Captured program (shared with Audio sharing)">
                <Select
                  value={settings.share.pid ? String(settings.share.pid) : ''}
                  onChange={(v) => {
                    const pid = v ? parseInt(v, 10) : null
                    const name = processes.find((p) => p.pid === pid)?.name ?? null
                    void updateSettings({ share: { ...settings.share, pid, processName: name } })
                  }}
                  options={[
                    { value: '', label: 'Whole system' },
                    ...processes.map((p) => ({ value: String(p.pid), label: `${p.name} (${p.pid})` }))
                  ]}
                />
              </Field>
            </div>
          )}

          <div className="mt-4">
            <div className="relative h-1.5 overflow-hidden rounded-full bg-line">
              <div
                ref={levelRef}
                className="h-full rounded-full bg-accent transition-[width] duration-75"
                style={{ width: 0 }}
              />
            </div>
            <div className="mt-1 text-[11px] text-ink-faint">
              {armed ? 'Buffering…' : 'Buffer off'}
            </div>
          </div>
        </section>

        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="mb-3 text-[13px] font-semibold">Grab a clip</div>
          <div className="flex items-center gap-2.5">
            <Button variant="primary" onClick={clipThat} disabled={!armed}>
              Clip the last {cfg.clipSeconds}s
            </Button>
            <Button onClick={toggleRecord} disabled={!armed}>
              <span className="flex items-center gap-2">
                <motion.span
                  animate={recording ? { opacity: [1, 0.3, 1] } : { opacity: 1 }}
                  transition={recording ? { repeat: Infinity, duration: 1.2 } : undefined}
                  className={`h-2 w-2 rounded-full ${recording ? 'bg-danger' : 'bg-ink-faint'}`}
                />
                {recording ? `Stop (${elapsed.toFixed(0)}s)` : 'Record'}
              </span>
            </Button>
            <div className="text-[11px] text-ink-faint">
              Hotkeys: {settings.hotkeys.clipThat?.replaceAll('Control', 'Ctrl') ?? '—'} clip ·{' '}
              {settings.hotkeys.recordToggle?.replaceAll('Control', 'Ctrl') ?? '—'} record
            </div>
          </div>
        </section>

        <p className="px-1 text-[11px] leading-relaxed text-ink-faint">
          Recording other people (for example on a call) may require their consent depending on your
          jurisdiction. You are responsible for how you use captured audio.
        </p>
      </div>
    </div>
  )
}
