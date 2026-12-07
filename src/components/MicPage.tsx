import { useMemo, useState } from 'react'
import { useApp } from '@/state/store'
import { engine } from '@/audio/engine'
import { isCableCapture, isCableEndpoint, isCableRender } from '@/audio/router'
import type { AudioDevice } from '@shared/types'
import Meter from './Meter'
import Spectrum from './Spectrum'
import SharePanel from './SharePanel'
import { Button, Field, Select, Slider, Toggle } from './controls'

interface Devices {
  /** Real microphones — the cable's own recording side is never offered. */
  inputs: AudioDevice[]
  outputs: AudioDevice[]
}

/** Audio endpoints as Windows reports them, kept current by the store. */
export function useDevices(): Devices {
  const all = useApp((s) => s.devices)
  return useMemo(
    () => ({
      inputs: all.filter((d) => d.kind === 'audioinput' && !isCableCapture(d)),
      outputs: all.filter((d) => d.kind === 'audiooutput')
    }),
    [all]
  )
}

export default function MicPage(): JSX.Element {
  const { settings, updateSettings, router } = useApp()
  const devices = useDevices()
  const [testing, setTesting] = useState(false)

  // "Test mic": momentarily enable self-monitor for 4 seconds.
  const testMic = async (): Promise<void> => {
    setTesting(true)
    await engine.setMonitorOverride(true)
    setTimeout(() => {
      void engine.setMonitorOverride(false)
      setTesting(false)
    }, 4000)
  }

  const gainDb = Math.round(20 * Math.log10(Math.max(0.01, settings.micGain)) * 10) / 10

  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-4 text-base font-semibold tracking-tight">Mic</h1>
      <div className="grid max-w-3xl gap-4">
        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="mb-3 flex items-center justify-between">
            <div className="text-[13px] font-semibold">Input</div>
            <Button onClick={() => void testMic()} disabled={testing}>
              {testing ? 'Listening…' : 'Test mic'}
            </Button>
          </div>
          <Spectrum height={88} />
          <div className="mt-3">
            <Meter source="mic" />
          </div>
          <div className="mt-4 grid grid-cols-2 gap-4">
            <Field label="Microphone">
              <Select
                value={settings.inputDeviceId ?? ''}
                onChange={(v) => void updateSettings({ inputDeviceId: v || null })}
                options={[
                  { value: '', label: 'System default' },
                  ...devices.inputs.map((d) => ({ value: d.deviceId, label: d.label || 'Microphone' }))
                ]}
              />
            </Field>
            <Field label={`Input gain — ${gainDb > 0 ? '+' : ''}${gainDb} dB`}>
              <Slider
                value={settings.micGain}
                min={0}
                max={2}
                onChange={(v) => void updateSettings({ micGain: v })}
              />
            </Field>
          </div>
        </section>

        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="mb-1 text-[13px] font-semibold">Voice processing</div>
          <p className="mb-3 text-[11px] text-ink-faint">
            Light cleanup is on by default: noise suppression strips background hiss and hum, and
            the gate keeps the mic silent until you talk — so Discord only lights you up as
            &ldquo;speaking&rdquo; when you actually are. Turn both off for a fully raw mic.
            Everything here applies to your mic only; soundboard sounds are never processed.
          </p>
          <div className="flex items-center justify-between py-1.5">
            <div>
              <div className="text-[13px]">Noise suppression</div>
              <div className="text-[11px] text-ink-faint">
                AI background-noise removal (RNNoise) — fans, keyboards, hum. Lets you turn
                Discord&apos;s suppression off without bringing the noise back.
              </div>
            </div>
            <Toggle
              checked={settings.noiseSuppression}
              onChange={(v) => void updateSettings({ noiseSuppression: v })}
            />
          </div>
          <div className="flex items-center justify-between py-1.5">
            <div>
              <div className="text-[13px]">Noise gate</div>
              <div className="text-[11px] text-ink-faint">
                Mutes the mic below the threshold so silence is truly silent. This is what stops
                Discord showing the green &ldquo;speaking&rdquo; ring around your avatar when
                you&apos;re not talking. Raise the threshold if quiet noise keeps it open.
              </div>
            </div>
            <Toggle
              checked={settings.gateEnabled}
              onChange={(v) => void updateSettings({ gateEnabled: v })}
            />
          </div>
          {settings.gateEnabled && (
            <Field label={`Gate threshold — ${settings.gateThresholdDb} dB`}>
              <Slider
                value={settings.gateThresholdDb}
                min={-90}
                max={-20}
                step={1}
                onChange={(v) => void updateSettings({ gateThresholdDb: v })}
              />
            </Field>
          )}
        </section>

        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="mb-3 text-[13px] font-semibold">Monitoring</div>
          <div className="flex items-center justify-between py-1.5">
            <div>
              <div className="text-[13px]">Hear myself</div>
              <div className="text-[11px] text-ink-faint">
                Also play your own mic into the monitor output. Your soundboard clips are always
                heard here regardless — never into the virtual cable, so no feedback.
              </div>
            </div>
            <Toggle
              checked={settings.monitorEnabled}
              onChange={(v) => void updateSettings({ monitorEnabled: v })}
            />
          </div>
          <Field
            label="Monitor output"
            hint="Where you hear your soundboard (and your mic, if enabled above)."
          >
            <Select
              value={settings.monitorDeviceId ?? ''}
              onChange={(v) => void updateSettings({ monitorDeviceId: v || null })}
              options={[
                { value: '', label: 'System default output' },
                ...devices.outputs
                  .filter((d) => !isCableRender(d))
                  .map((d) => ({ value: d.deviceId, label: d.label || 'Output' }))
              ]}
            />
          </Field>
        </section>

        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="mb-3 text-[13px] font-semibold">Virtual mic output</div>
          <Field
            label="Render mixed audio into"
            hint={
              router?.installed
                ? `Other apps should select “${router.micLabel}” as their microphone.`
                : 'VB-CABLE not detected — run setup from Settings.'
            }
          >
            <Select
              value={settings.outputDeviceId ?? ''}
              onChange={(v) => void updateSettings({ outputDeviceId: v || null })}
              options={[
                { value: '', label: 'Not set' },
                // Cable endpoints only: rendering the mix into a real output
                // (speakers/headphones) plays the user's own mic back at them.
                ...devices.outputs
                  .filter(isCableEndpoint)
                  .map((d) => ({ value: d.deviceId, label: d.label || 'Output' }))
              ]}
            />
          </Field>
          <div className="mt-3">
            <div className="mb-1.5 text-xs font-medium text-ink-dim">Virtual mic level</div>
            <Meter source="master" />
          </div>
        </section>

        <SharePanel />
      </div>
    </div>
  )
}
