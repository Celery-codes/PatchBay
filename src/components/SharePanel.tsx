import { useEffect } from 'react'
import { motion } from 'framer-motion'
import { useApp } from '@/state/store'
import Meter from './Meter'
import { Field, Select, Slider, Toggle } from './controls'

/** Route system or per-app audio into the virtual mic via WASAPI loopback.
    PatchBay's own sounds are excluded from "all system audio", so clips are
    never sent twice. */
export default function SharePanel(): JSX.Element {
  const { settings, updateSettings, sidecar, processes, refreshProcesses } = useApp()
  const share = settings.share

  useEffect(() => {
    if (share.mode === 'process') void refreshProcesses()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [share.mode])

  return (
    <section className="rounded-xl border border-line bg-raised p-4">
      <div className="flex items-center justify-between">
        <div>
          <div className="text-[13px] font-semibold">Audio sharing</div>
          <div className="text-[11px] text-ink-faint">
            Mix computer audio into your virtual mic so everyone in the call hears it.
          </div>
        </div>
        <Toggle
          checked={share.enabled}
          onChange={(v) => void updateSettings({ share: { ...share, enabled: v } })}
        />
      </div>

      {sidecar?.error && share.enabled && (
        <div className="mt-3 rounded-md border border-danger/30 bg-danger/10 px-3 py-2 text-[12px] text-danger">
          {sidecar.error}
        </div>
      )}

      {share.enabled && (
        <motion.div
          initial={{ opacity: 0, height: 0 }}
          animate={{ opacity: 1, height: 'auto' }}
          className="overflow-hidden"
        >
          <div className="mt-4 grid grid-cols-2 gap-4">
            <Field label="Source">
              <Select
                value={share.mode}
                onChange={(v) =>
                  void updateSettings({ share: { ...share, mode: v as 'system' | 'process' } })
                }
                options={[
                  { value: 'system', label: 'All system audio' },
                  { value: 'process', label: 'Specific program' }
                ]}
              />
            </Field>
            {share.mode === 'process' && (
              <Field label="Program">
                <Select
                  value={share.pid ? String(share.pid) : ''}
                  onChange={(v) => {
                    const pid = v ? parseInt(v, 10) : null
                    const name = processes.find((p) => p.pid === pid)?.name ?? null
                    void updateSettings({ share: { ...share, pid, processName: name } })
                  }}
                  options={[
                    { value: '', label: 'Choose a program…' },
                    ...processes.map((p) => ({ value: String(p.pid), label: `${p.name} (${p.pid})` }))
                  ]}
                />
              </Field>
            )}
          </div>
          <div className="mt-3">
            <Field
              label={`Shared audio volume — ${Math.round(settings.sharedGain * 100)}%`}
              hint="Kept lower than your voice by default so you stay dominant in the mix."
            >
              <Slider
                value={settings.sharedGain}
                max={1.2}
                onChange={(v) => void updateSettings({ sharedGain: v })}
              />
            </Field>
          </div>
          <div className="mt-2 flex items-center gap-2">
            <span
              className={`h-1.5 w-1.5 rounded-full ${sidecar?.running ? 'bg-ok' : 'bg-ink-faint'}`}
            />
            <span className="text-[11px] text-ink-faint">
              {sidecar?.running
                ? `Sharing ${share.mode === 'system' ? 'system audio' : share.processName ?? 'program audio'}`
                : 'Waiting for audio…'}
            </span>
            <Meter source="shared" className="flex-1" />
          </div>
        </motion.div>
      )}
    </section>
  )
}
