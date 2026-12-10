import { useEffect, useRef, useState } from 'react'
import { api } from '@/api'
import type { VoiceParams } from '@shared/types'
import { Button, Slider, Toggle } from './controls'

type Key = keyof VoiceParams

interface SliderSpec {
  key: Key
  label: string
  min: number
  max: number
  step: number
  format: (v: number) => string
}

interface ModuleSpec {
  id: string
  label: string
  hint: string
  /** Modules without a switch (pitch, EQ, volume) are neutral at zero. */
  toggle?: {
    isOn: (p: VoiceParams) => boolean
    /** Values applied the first time the module is switched on. */
    on: Partial<VoiceParams>
    off: Partial<VoiceParams>
  }
  sliders: SliderSpec[]
}

const percent = (v: number): string => `${Math.round(v * 100)}%`
const signed = (unit: string) => (v: number): string => `${v > 0 ? '+' : ''}${v} ${unit}`
const plain = (unit: string) => (v: number): string => `${v} ${unit}`

/** The fixed effect chain, in the order the audio passes through it. */
const MODULES: ModuleSpec[] = [
  {
    id: 'pitch',
    label: 'Pitch and tone',
    hint: 'Pitch is how high the voice is. Tone is how big the speaker sounds, independent of pitch.',
    sliders: [
      { key: 'pitch', label: 'Pitch', min: -12, max: 12, step: 0.5, format: signed('st') },
      { key: 'formant', label: 'Tone (smaller ↔ bigger)', min: -12, max: 12, step: 0.5, format: signed('st') }
    ]
  },
  {
    id: 'layer',
    label: 'Second voice',
    hint: 'A copy of your voice at another pitch, mixed underneath.',
    toggle: { isOn: (p) => p.layerMix > 0, on: { layerMix: 0.5 }, off: { layerMix: 0 } },
    sliders: [
      { key: 'layerMix', label: 'Level', min: 0, max: 1, step: 0.01, format: percent },
      { key: 'layerPitch', label: 'Pitch', min: -12, max: 12, step: 0.5, format: signed('st') }
    ]
  },
  {
    id: 'robot',
    label: 'Robot',
    hint: 'Replaces the melody of your voice with one flat buzzing note.',
    toggle: { isOn: (p) => p.robotMix > 0, on: { robotMix: 1 }, off: { robotMix: 0 } },
    sliders: [
      { key: 'robotMix', label: 'Amount', min: 0, max: 1, step: 0.01, format: percent },
      { key: 'robotHz', label: 'Note', min: 40, max: 400, step: 1, format: plain('Hz') }
    ]
  },
  {
    id: 'whisper',
    label: 'Whisper',
    hint: 'Replaces your voice with breath.',
    toggle: { isOn: (p) => p.whisperMix > 0, on: { whisperMix: 0.5 }, off: { whisperMix: 0 } },
    sliders: [{ key: 'whisperMix', label: 'Amount', min: 0, max: 1, step: 0.01, format: percent }]
  },
  {
    id: 'ring',
    label: 'Ring modulation',
    hint: 'Metallic, bell-like wobble.',
    toggle: { isOn: (p) => p.ringMix > 0, on: { ringMix: 0.5 }, off: { ringMix: 0 } },
    sliders: [
      { key: 'ringMix', label: 'Amount', min: 0, max: 1, step: 0.01, format: percent },
      { key: 'ringHz', label: 'Speed', min: 1, max: 2000, step: 1, format: plain('Hz') }
    ]
  },
  {
    id: 'drive',
    label: 'Distortion',
    hint: 'Grit and crunch.',
    toggle: { isOn: (p) => p.drive > 0, on: { drive: 0.3 }, off: { drive: 0 } },
    sliders: [{ key: 'drive', label: 'Amount', min: 0, max: 1, step: 0.01, format: percent }]
  },
  {
    id: 'eq',
    label: 'Bass and treble',
    hint: '',
    sliders: [
      { key: 'lowDb', label: 'Bass', min: -18, max: 18, step: 0.5, format: signed('dB') },
      { key: 'highDb', label: 'Treble', min: -18, max: 18, step: 0.5, format: signed('dB') }
    ]
  },
  {
    id: 'band',
    label: 'Radio band',
    hint: 'Cuts everything outside a narrow band, like a phone or walkie-talkie.',
    toggle: {
      isOn: (p) => p.bandLowHz > 0 || p.bandHighHz > 0,
      on: { bandLowHz: 400, bandHighHz: 3200 },
      off: { bandLowHz: 0, bandHighHz: 0 }
    },
    sliders: [
      { key: 'bandLowHz', label: 'Cut below', min: 0, max: 4000, step: 10, format: plain('Hz') },
      { key: 'bandHighHz', label: 'Cut above', min: 0, max: 20000, step: 50, format: plain('Hz') }
    ]
  },
  {
    id: 'crush',
    label: 'Low quality',
    hint: 'A cheap, broken-sounding mic. Lower numbers sound worse.',
    toggle: {
      isOn: (p) => p.crushHz > 0 || p.crushBits > 0,
      on: { crushHz: 6000, crushBits: 6 },
      off: { crushHz: 0, crushBits: 0 }
    },
    sliders: [
      { key: 'crushHz', label: 'Sample rate', min: 500, max: 20000, step: 100, format: plain('Hz') },
      { key: 'crushBits', label: 'Bit depth', min: 2, max: 16, step: 1, format: plain('bit') }
    ]
  },
  {
    id: 'tremolo',
    label: 'Tremolo',
    hint: 'Volume wobble.',
    toggle: { isOn: (p) => p.tremoloDepth > 0, on: { tremoloDepth: 0.5 }, off: { tremoloDepth: 0 } },
    sliders: [
      { key: 'tremoloDepth', label: 'Depth', min: 0, max: 1, step: 0.01, format: percent },
      { key: 'tremoloHz', label: 'Speed', min: 0.1, max: 40, step: 0.1, format: plain('Hz') }
    ]
  },
  {
    id: 'chorus',
    label: 'Chorus',
    hint: 'Shimmering pitch wobble. At full mix it becomes vibrato.',
    toggle: { isOn: (p) => p.chorusMix > 0, on: { chorusMix: 0.5 }, off: { chorusMix: 0 } },
    sliders: [
      { key: 'chorusMix', label: 'Mix', min: 0, max: 1, step: 0.01, format: percent },
      { key: 'chorusRateHz', label: 'Speed', min: 0.05, max: 12, step: 0.05, format: plain('Hz') },
      { key: 'chorusDepthMs', label: 'Depth', min: 0, max: 10, step: 0.1, format: plain('ms') }
    ]
  },
  {
    id: 'echo',
    label: 'Echo',
    hint: '',
    toggle: { isOn: (p) => p.echoMix > 0, on: { echoMix: 0.3 }, off: { echoMix: 0 } },
    sliders: [
      { key: 'echoMix', label: 'Level', min: 0, max: 1, step: 0.01, format: percent },
      { key: 'echoMs', label: 'Time', min: 20, max: 1000, step: 5, format: plain('ms') },
      { key: 'echoFeedback', label: 'Repeats', min: 0, max: 0.9, step: 0.01, format: percent }
    ]
  },
  {
    id: 'reverb',
    label: 'Reverb',
    hint: 'Room sound.',
    toggle: { isOn: (p) => p.reverbMix > 0, on: { reverbMix: 0.3 }, off: { reverbMix: 0 } },
    sliders: [
      { key: 'reverbMix', label: 'Mix', min: 0, max: 1, step: 0.01, format: percent },
      { key: 'reverbSize', label: 'Room size', min: 0, max: 1, step: 0.01, format: percent }
    ]
  },
  {
    id: 'gain',
    label: 'Volume',
    hint: 'Evens out a voice that came out louder or quieter than your normal one.',
    sliders: [{ key: 'gainDb', label: 'Output', min: -24, max: 12, step: 0.5, format: signed('dB') }]
  }
]

export interface EditorTarget {
  /** Null: a new voice (or a copy of a built-in one). */
  id: string | null
  name: string
  params: VoiceParams
}

export default function VoiceEditor({
  target,
  onClose
}: {
  target: EditorTarget
  /** `savedId` is set when the voice was saved, absent on cancel. */
  onClose: (savedId?: string) => void
}): JSX.Element {
  const [name, setName] = useState(target.name)
  const [params, setParams] = useState<VoiceParams>(target.params)
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  /** What each module was set to before it was switched off. */
  const remembered = useRef<Record<string, Partial<VoiceParams>>>({})

  // Audition every change on the live mic, a few times a second at most.
  useEffect(() => {
    const t = setTimeout(() => void api.voices.preview(params).catch(() => undefined), 30)
    return () => clearTimeout(t)
  }, [params])
  // Whatever way the editor closes, the audition ends with it.
  useEffect(() => () => void api.voices.preview(null).catch(() => undefined), [])

  const switchModule = (mod: ModuleSpec, on: boolean): void => {
    if (!mod.toggle) return
    if (on) {
      setParams({ ...params, ...(remembered.current[mod.id] ?? mod.toggle.on) })
    } else {
      const now: Partial<VoiceParams> = {}
      for (const key of Object.keys(mod.toggle.off) as Key[]) now[key] = params[key]
      remembered.current[mod.id] = now
      setParams({ ...params, ...mod.toggle.off })
    }
  }

  const save = async (): Promise<void> => {
    setSaving(true)
    try {
      const { id } = await api.voices.save(target.id, name, params)
      onClose(id)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
      setSaving(false)
    }
  }

  return (
    <section className="rounded-xl border border-line bg-raised p-4">
      <div className="mb-3 flex items-center gap-3">
        <input
          value={name}
          maxLength={40}
          placeholder="Voice name"
          aria-label="Voice name"
          onChange={(e) => setName(e.target.value)}
          className="min-w-0 flex-1 rounded-md border border-line bg-overlay px-2.5 py-1.5 text-[13px] outline-none focus:border-accent"
        />
        <Button variant="ghost" onClick={() => onClose()}>
          Cancel
        </Button>
        <Button variant="primary" disabled={saving || !name.trim()} onClick={() => void save()}>
          {target.id ? 'Save' : 'Save as new voice'}
        </Button>
      </div>
      {error && <div className="mb-2 text-[12px] text-danger">{error}</div>}
      <p className="mb-3 text-[11px] text-ink-faint">
        Changes are live on your mic while this is open, so anyone in a call hears them too. Turn on
        &ldquo;Hear myself&rdquo; below to listen as you tune.
      </p>

      <div className="grid gap-2">
        {MODULES.map((mod) => {
          const on = mod.toggle ? mod.toggle.isOn(params) : true
          return (
            <div key={mod.id} className="rounded-lg border border-line bg-overlay px-3 py-2.5">
              <div className="flex items-center justify-between gap-3">
                <div>
                  <div className="text-[13px] font-medium">{mod.label}</div>
                  {mod.hint && <div className="text-[11px] text-ink-faint">{mod.hint}</div>}
                </div>
                {mod.toggle && (
                  <Toggle checked={on} onChange={(v) => switchModule(mod, v)} />
                )}
              </div>
              {on && (
                <div className="mt-2 grid grid-cols-2 gap-x-4 gap-y-2">
                  {mod.sliders.map((s) => (
                    <label key={s.key} className="block">
                      <div className="mb-1 flex justify-between text-[11px] text-ink-dim">
                        <span>{s.label}</span>
                        <span className="tabular-nums">{s.format(params[s.key])}</span>
                      </div>
                      <Slider
                        value={params[s.key]}
                        min={s.min}
                        max={s.max}
                        step={s.step}
                        onChange={(v) => setParams({ ...params, [s.key]: v })}
                      />
                    </label>
                  ))}
                </div>
              )}
            </div>
          )
        })}
      </div>
    </section>
  )
}
