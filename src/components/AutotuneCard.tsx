import { CSSProperties, useEffect, useRef, useState } from 'react'
import { useApp } from '@/state/store'
import { engine } from '@/audio/engine'
import { AUTOTUNE_SCALES } from '@shared/types'
import type { AutotuneSettings, VoiceParams } from '@shared/types'
import { Field, HotkeyInput, Select, Slider, Toggle } from './controls'

/** Everything a style sets: all but the switch and the song's notes, so
    trying another style never loses the key. */
type Sound = Omit<AutotuneSettings, 'enabled' | 'key' | 'scale' | 'customNotes'>

const PLAIN: Sound = {
  speedMs: 0,
  amount: 1,
  humanize: 0,
  vibratoCents: 0,
  vibratoHz: 5.5,
  octave: 0,
  throat: 0,
  harmonyThird: 0,
  harmonyFifth: 0,
  harmonyUp: 0,
  harmonyDown: 0,
  warmth: 0,
  shineDb: 0,
  doubleMix: 0,
  echoMix: 0,
  echoMs: 300,
  echoFeedback: 0.3,
  reverbMix: 0,
  reverbSize: 0.5,
  gainDb: 0
}

/** `gainDb` evens the styles out to the loudness of the plain voice. */
const STYLES: { name: string; hint: string; sound: Sound }[] = [
  {
    name: 'Natural',
    hint: 'Quietly fixes your notes',
    sound: { ...PLAIN, speedMs: 180, amount: 0.85, humanize: 0.8, reverbMix: 0.08 }
  },
  {
    name: 'Pop',
    hint: 'Polished and bright',
    sound: {
      ...PLAIN,
      gainDb: 2,
      speedMs: 45,
      humanize: 0.35,
      doubleMix: 0.3,
      shineDb: 3,
      echoMix: 0.12,
      echoMs: 280,
      reverbMix: 0.15
    }
  },
  {
    // Also what a fresh install starts on: see `Autotune::default` in autotune.rs.
    name: 'Hard tune',
    hint: 'The classic snap',
    sound: { ...PLAIN, shineDb: 3, reverbMix: 0.1 }
  },
  {
    name: 'Trap',
    hint: 'Hard tune with echo',
    sound: {
      ...PLAIN,
      gainDb: -2.5,
      warmth: 0.2,
      shineDb: 4,
      doubleMix: 0.35,
      echoMix: 0.28,
      echoMs: 375,
      echoFeedback: 0.35,
      reverbMix: 0.25,
      reverbSize: 0.7
    }
  },
  {
    name: 'Duet',
    hint: 'A second singer in key',
    sound: { ...PLAIN, gainDb: 2, speedMs: 40, humanize: 0.3, harmonyThird: 0.8, reverbMix: 0.15 }
  },
  {
    name: 'Choir',
    hint: 'You, five times over',
    sound: {
      ...PLAIN,
      gainDb: 4,
      speedMs: 60,
      harmonyThird: 0.6,
      harmonyFifth: 0.5,
      harmonyUp: 0.25,
      harmonyDown: 0.4,
      doubleMix: 0.6,
      reverbMix: 0.4,
      reverbSize: 0.85
    }
  },
  {
    name: 'Dreamy',
    hint: 'Long echoes, soft edges',
    sound: {
      ...PLAIN,
      gainDb: -1,
      speedMs: 90,
      humanize: 0.5,
      harmonyUp: 0.2,
      doubleMix: 0.7,
      echoMix: 0.35,
      echoMs: 450,
      echoFeedback: 0.5,
      reverbMix: 0.45,
      reverbSize: 0.9
    }
  },
  {
    name: 'Robotic',
    hint: 'Low, doubled machine',
    sound: { ...PLAIN, gainDb: 2, throat: -2, harmonyDown: 0.6, doubleMix: 0.4, shineDb: 5 }
  }
]

const NOTES = ['C', 'C♯', 'D', 'D♯', 'E', 'F', 'F♯', 'G', 'G♯', 'A', 'A♯', 'B']
const KEYS = ['C', 'C♯ / D♭', 'D', 'D♯ / E♭', 'E', 'F', 'F♯ / G♭', 'G', 'G♯ / A♭', 'A', 'A♯ / B♭', 'B']
const WHITE = [0, 2, 4, 5, 7, 9, 11]
/** Black keys, by how many white keys are to their left. */
const BLACK: [note: number, after: number][] = [
  [1, 1],
  [3, 2],
  [6, 4],
  [8, 5],
  [10, 6]
]
const ALL_NOTES = 0xfff

/** The notes that may be sung, one bit each. Mirrors `Autotune::allowed`. */
function allowedNotes(tune: AutotuneSettings): number {
  if (tune.scale === 'custom') return tune.customNotes || ALL_NOTES
  const steps = AUTOTUNE_SCALES.find((s) => s.id === tune.scale)?.steps
  if (!steps) return ALL_NOTES
  return steps.reduce<number>((mask, step) => mask | (1 << ((tune.key + step) % 12)), 0)
}

const noteName = (midi: number): string => `${NOTES[midi % 12]}${Math.floor(midi / 12) - 1}`

const percent = (v: number): string => `${Math.round(v * 100)}%`
const signed = (unit: string) => (v: number): string => `${v > 0 ? '+' : ''}${v} ${unit}`
const plain = (unit: string) => (v: number): string => `${v} ${unit}`

interface SliderSpec {
  key: keyof Sound
  label: string
  max: number
  min?: number
  step?: number
  format?: (v: number) => string
}

const TABS: { id: string; label: string; hint: string; sliders: SliderSpec[] }[] = [
  {
    id: 'tuning',
    label: 'Tuning',
    hint: 'Snap time at 0 is the hard, robotic jump. Higher glides into each note.',
    sliders: [
      {
        key: 'speedMs',
        label: 'Snap time',
        max: 500,
        step: 5,
        format: (v) => (v === 0 ? 'Instant' : `${v} ms`)
      },
      { key: 'amount', label: 'Strength', max: 1 },
      { key: 'humanize', label: 'Keep my natural wobble', max: 1 },
      {
        key: 'octave',
        label: 'Octave',
        min: -1,
        max: 1,
        step: 1,
        format: (v) => (v === 0 ? 'Same' : v > 0 ? '1 up' : '1 down')
      },
      { key: 'vibratoCents', label: 'Vibrato', max: 200, step: 5, format: plain('cents') },
      { key: 'vibratoHz', label: 'Vibrato speed', min: 1, max: 12, step: 0.1, format: plain('Hz') },
      { key: 'throat', label: 'Throat (bigger ↔ smaller)', min: -12, max: 12, step: 0.5, format: signed('st') }
    ]
  },
  {
    id: 'harmonies',
    label: 'Harmonies',
    hint: 'Extra copies of you singing other notes. Pick a key above so they fit the song.',
    sliders: [
      { key: 'harmonyThird', label: 'Third above', max: 1 },
      { key: 'harmonyFifth', label: 'Fifth above', max: 1 },
      { key: 'harmonyUp', label: 'Octave above', max: 1 },
      { key: 'harmonyDown', label: 'Octave below', max: 1 },
      { key: 'doubleMix', label: 'Doubler', max: 1 }
    ]
  },
  {
    id: 'effects',
    label: 'Echo and effects',
    hint: '',
    sliders: [
      { key: 'echoMix', label: 'Echo', max: 1 },
      { key: 'echoMs', label: 'Echo time', min: 20, max: 1000, step: 5, format: plain('ms') },
      { key: 'echoFeedback', label: 'Echo repeats', max: 0.9 },
      { key: 'reverbMix', label: 'Reverb', max: 1 },
      { key: 'reverbSize', label: 'Room size', max: 1 },
      { key: 'warmth', label: 'Warmth', max: 1 },
      { key: 'shineDb', label: 'Shine', max: 12, step: 0.5, format: plain('dB') },
      { key: 'gainDb', label: 'Volume', min: -24, max: 12, step: 0.5, format: signed('dB') }
    ]
  }
]

/** One octave of keys: which notes are allowed (click to change them), and,
    lit up live, the one the voice is being pulled to. */
function Piano({
  allowed,
  onToggle
}: {
  allowed: number
  onToggle: (note: number) => void
}): JSX.Element {
  const keys = useRef<(HTMLButtonElement | null)[]>([])
  const sungRef = useRef<HTMLSpanElement>(null)
  const noteRef = useRef<HTMLSpanElement>(null)

  useEffect(() => {
    let raf = 0
    let lit = -1
    const tick = (): void => {
      const reading = engine.getLevels().tuning
      const note = reading ? reading.note % 12 : -1
      if (note !== lit) {
        keys.current[lit]?.removeAttribute('data-lit')
        keys.current[note]?.setAttribute('data-lit', '')
        lit = note
      }
      if (sungRef.current && noteRef.current) {
        const nearest = reading ? Math.round(reading.sung) : 0
        const cents = reading ? Math.round((reading.sung - nearest) * 100) : 0
        const sung = reading ? `${noteName(nearest)} ${cents > 0 ? '+' : ''}${cents}` : '–'
        const tuned = reading ? noteName(reading.note) : '–'
        if (sungRef.current.textContent !== sung) sungRef.current.textContent = sung
        if (noteRef.current.textContent !== tuned) noteRef.current.textContent = tuned
      }
      raf = requestAnimationFrame(tick)
    }
    raf = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(raf)
  }, [])

  const key = (note: number, className: string, style?: CSSProperties): JSX.Element => {
    const on = ((allowed >> note) & 1) === 1
    return (
      <button
        key={note}
        ref={(el) => {
          keys.current[note] = el
        }}
        aria-pressed={on}
        aria-label={`${NOTES[note]} ${on ? 'allowed' : 'skipped'}`}
        onClick={() => onToggle(note)}
        style={style}
        className={`flex items-end justify-center rounded-b-md border pb-1 text-[10px] transition-colors data-[lit]:!border-accent data-[lit]:!bg-accent data-[lit]:!text-white ${className} ${
          on
            ? 'border-accent/60 bg-[color-mix(in_srgb,var(--accent)_22%,var(--bg-overlay))] text-ink'
            : 'border-line bg-bg text-ink-faint hover:border-line-strong'
        }`}
      >
        {NOTES[note]}
      </button>
    )
  }

  return (
    <div>
      <div className="relative flex h-20 gap-0.5">
        {WHITE.map((note) => key(note, 'h-full flex-1'))}
        {BLACK.map(([note, after]) =>
          key(note, 'absolute top-0 z-10 h-12 w-[9%]', {
            left: `${(after / WHITE.length) * 100}%`,
            transform: 'translateX(-50%)'
          })
        )}
      </div>
      <div className="mt-2 flex gap-5 text-[11px] text-ink-faint">
        <span>
          You <span ref={sungRef} className="ml-1 font-medium tabular-nums text-ink-dim" />
        </span>
        <span>
          Tuned to <span ref={noteRef} className="ml-1 font-medium tabular-nums text-accent" />
        </span>
        <span className="ml-auto">Click keys to choose which notes are allowed.</span>
      </div>
    </div>
  )
}

export default function AutotuneCard({
  voice
}: {
  /** The voice that is on right now, if any. */
  voice: { name: string; delayMs: number; params: VoiceParams } | null
}): JSX.Element {
  const { settings, updateSettings } = useApp()
  const [tab, setTab] = useState(TABS[0].id)
  /** Changes not yet confirmed by the native side, so sliders follow the
      mouse instead of waiting for the round trip. */
  const [draft, setDraft] = useState<Partial<AutotuneSettings>>({})
  const unsent = useRef<Partial<AutotuneSettings>>({})
  const sending = useRef(false)
  const tune = { ...settings.autotune, ...draft }

  /** One update at a time, each with everything changed since the last: the
      sound follows a slider while it is dragged, without a queue building up. */
  const send = async (): Promise<void> => {
    if (sending.current) return
    sending.current = true
    while (Object.keys(unsent.current).length > 0) {
      const patch = unsent.current
      unsent.current = {}
      await updateSettings({ autotune: patch }).catch(() => undefined)
    }
    sending.current = false
    setDraft({})
  }

  const change = (patch: Partial<AutotuneSettings>): void => {
    setDraft((d) => ({ ...d, ...patch }))
    unsent.current = { ...unsent.current, ...patch }
    void send()
  }

  const toggleNote = (note: number): void => {
    const next = allowedNotes(tune) ^ (1 << note)
    // Something has to be left to sing.
    if (next !== 0) change({ scale: 'custom', customNotes: next })
  }

  const style = STYLES.find((s) =>
    (Object.keys(s.sound) as (keyof Sound)[]).every((k) => Math.abs(s.sound[k] - tune[k]) < 1e-4)
  )
  const keyless = tune.scale === 'chromatic' || tune.scale === 'custom'
  const open = TABS.find((t) => t.id === tab) ?? TABS[0]
  const pitchless = voice && voice.params.robotMix + voice.params.whisperMix >= 1

  return (
    <section className="rounded-xl border border-line bg-raised p-4">
      <div className="flex items-center justify-between gap-3">
        <div>
          <div className="text-[13px] font-semibold">Autotune</div>
          <div className="text-[11px] text-ink-faint">
            Pulls your singing onto the right notes. Works with any voice, or on its own.
          </div>
        </div>
        <Toggle checked={tune.enabled} onChange={(enabled) => change({ enabled })} />
      </div>

      {tune.enabled && (
        <>
          <div className="mt-3 grid grid-cols-4 gap-2">
            {STYLES.map((s) => {
              const active = s === style
              return (
                <button
                  key={s.name}
                  aria-pressed={active}
                  onClick={() => change(s.sound)}
                  className={`rounded-lg border bg-overlay px-3 py-2 text-left transition-colors ${
                    active ? 'border-accent' : 'border-line hover:border-line-strong'
                  }`}
                >
                  <div className={`text-[13px] font-medium ${active ? 'text-accent' : ''}`}>{s.name}</div>
                  <div className="mt-0.5 text-[11px] text-ink-faint">{s.hint}</div>
                </button>
              )
            })}
          </div>

          <div className="mt-4 grid grid-cols-2 gap-4">
            <Field label="Scale">
              <Select
                value={tune.scale}
                onChange={(v) => {
                  const scale = v as AutotuneSettings['scale']
                  // Picking by hand starts from the notes already lit.
                  change(scale === 'custom' ? { scale, customNotes: allowedNotes(tune) } : { scale })
                }}
                options={AUTOTUNE_SCALES.map((s) => ({ value: s.id, label: s.label }))}
              />
            </Field>
            {!keyless && (
              <Field label="Key of the song">
                <Select
                  value={String(tune.key)}
                  onChange={(v) => change({ key: Number(v) })}
                  options={KEYS.map((label, i) => ({ value: String(i), label }))}
                />
              </Field>
            )}
          </div>
          <div className="mt-3">
            <Piano allowed={allowedNotes(tune)} onToggle={toggleNote} />
          </div>

          {pitchless && (
            <div className="mt-2 text-[11px] text-warn">
              {voice.name} has no melody to tune, so only the echo and effects are heard with it.
            </div>
          )}

          <div className="mt-4 rounded-lg border border-line bg-overlay p-3">
            <div className="mb-3 flex gap-1" role="tablist" aria-label="Autotune settings">
              {TABS.map((t) => (
                <button
                  key={t.id}
                  role="tab"
                  aria-selected={t.id === open.id}
                  onClick={() => setTab(t.id)}
                  className={`rounded-md px-2.5 py-1 text-[12px] font-medium transition-colors ${
                    t.id === open.id ? 'bg-line-strong text-ink' : 'text-ink-dim hover:text-ink'
                  }`}
                >
                  {t.label}
                </button>
              ))}
            </div>
            {open.hint && <div className="mb-2 text-[11px] text-ink-faint">{open.hint}</div>}
            <div className="grid grid-cols-2 gap-x-4 gap-y-2">
              {open.sliders.map((s) => (
                <label key={s.key} className="block">
                  <div className="mb-1 flex justify-between text-[11px] text-ink-dim">
                    <span>{s.label}</span>
                    <span className="tabular-nums">{(s.format ?? percent)(tune[s.key])}</span>
                  </div>
                  <Slider
                    value={tune[s.key]}
                    min={s.min}
                    max={s.max}
                    step={s.step}
                    onChange={(v) => change({ [s.key]: v })}
                  />
                </label>
              ))}
            </div>
          </div>

          {!voice?.delayMs && (
            <div className="mt-2 text-[11px] text-ink-faint">
              Autotune adds about 37 ms of delay to your mic.
            </div>
          )}
        </>
      )}

      <div className="mt-3 max-w-xs">
        <Field label="On / off hotkey">
          <HotkeyInput
            value={settings.hotkeys.autotuneToggle}
            onChange={(v) => void updateSettings({ hotkeys: { autotuneToggle: v } })}
          />
        </Field>
      </div>
    </section>
  )
}
