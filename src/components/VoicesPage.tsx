import { useEffect, useState } from 'react'
import { useApp } from '@/state/store'
import { api } from '@/api'
import { NEUTRAL_VOICE } from '@shared/types'
import type { VoicePreset } from '@shared/types'
import AutotuneCard from './AutotuneCard'
import Meter from './Meter'
import VoiceEditor, { EditorTarget } from './VoiceEditor'
import { Button, Field, HotkeyInput, Toggle } from './controls'

const message = (err: unknown): string => (err instanceof Error ? err.message : String(err))
const showKeys = (hotkey: string): string => hotkey.replaceAll('Control', 'Ctrl')

function VoiceCard({
  voice,
  selected,
  active,
  onPick
}: {
  voice: VoicePreset
  selected: boolean
  active: boolean
  onPick: () => void
}): JSX.Element {
  return (
    <button
      aria-pressed={active}
      onClick={onPick}
      className={`rounded-lg border px-3 py-2.5 text-left transition-colors ${
        active
          ? 'border-accent bg-overlay'
          : selected
            ? 'border-line-strong bg-overlay'
            : 'border-line bg-overlay hover:border-line-strong'
      }`}
    >
      <div className="flex items-baseline justify-between gap-2">
        <span className={`truncate text-[13px] font-medium ${active ? 'text-accent' : ''}`}>
          {voice.name}
        </span>
        {voice.hotkey && (
          <span className="shrink-0 text-[10px] text-ink-faint">{showKeys(voice.hotkey)}</span>
        )}
      </div>
      <div className="mt-0.5 text-[11px] text-ink-faint">{voice.description}</div>
    </button>
  )
}

export default function VoicesPage(): JSX.Element {
  const { settings, updateSettings } = useApp()
  const [voices, setVoices] = useState<VoicePreset[]>([])
  const [error, setError] = useState<string | null>(null)
  const [editing, setEditing] = useState<EditorTarget | null>(null)
  const [importing, setImporting] = useState(false)
  const [importText, setImportText] = useState('')
  /** Shown after "Copy code": the code itself if the clipboard refused it. */
  const [shared, setShared] = useState<{ copied: boolean; code: string } | null>(null)
  const [confirmDelete, setConfirmDelete] = useState(false)
  const { enabled, voiceId } = settings.voice

  useEffect(() => {
    api.voices
      .list()
      .then(setVoices)
      .catch((err) => setError(message(err)))
    return api.voices.onChanged(setVoices)
  }, [])

  // Sharing feedback and the delete confirmation belong to one voice.
  useEffect(() => {
    setShared(null)
    setConfirmDelete(false)
  }, [voiceId])

  const current = voices.find((v) => v.id === voiceId)
  const builtin = voices.filter((v) => v.builtin)
  const custom = voices.filter((v) => !v.builtin)

  /** Run a voice action, showing its error (or clearing the last one). */
  const run = async (action: () => Promise<void>): Promise<void> => {
    try {
      await action()
      setError(null)
    } catch (err) {
      setError(message(err))
    }
  }

  const pick = (id: string): Promise<void> => updateSettings({ voice: { enabled: true, voiceId: id } })

  const added = async (result: { id: string; voices: VoicePreset[] }): Promise<void> => {
    setVoices(result.voices)
    setImporting(false)
    setImportText('')
    await pick(result.id)
  }

  const copyCode = (voice: VoicePreset): Promise<void> =>
    run(async () => {
      const code = await api.voices.exportCode(voice.id)
      const copied = await navigator.clipboard.writeText(code).then(
        () => true,
        () => false
      )
      setShared({ copied, code })
    })

  const grid = (list: VoicePreset[]): JSX.Element => (
    <div className="grid grid-cols-3 gap-2">
      {list.map((voice) => (
        <VoiceCard
          key={voice.id}
          voice={voice}
          selected={voice.id === voiceId}
          active={voice.id === voiceId && enabled}
          onPick={() => void pick(voice.id)}
        />
      ))}
    </div>
  )

  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-4 text-base font-semibold tracking-tight">Voices</h1>
      <div className="grid max-w-3xl gap-4">
        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="flex items-center justify-between">
            <div>
              <div className="text-[13px] font-semibold">Voice changer</div>
              <div className="text-[11px] text-ink-faint">
                Changes your mic only. Soundboard sounds and shared audio are never affected.
              </div>
            </div>
            <Toggle
              checked={enabled}
              onChange={(v) => void updateSettings({ voice: { enabled: v } })}
            />
          </div>
          <div className="mt-3">
            <Meter source="mic" />
          </div>
          {enabled && current && current.delayMs > 0 && !editing && (
            <div className="mt-2 text-[11px] text-ink-faint">
              {current.name} adds about {current.delayMs} ms of delay to your mic.
            </div>
          )}
          <div className="mt-3 max-w-xs">
            <Field label="On / off hotkey">
              <HotkeyInput
                value={settings.hotkeys.voiceToggle}
                onChange={(v) =>
                  void updateSettings({ hotkeys: { ...settings.hotkeys, voiceToggle: v } })
                }
              />
            </Field>
          </div>
        </section>

        <AutotuneCard voice={enabled && current ? current : null} />

        {error && (
          <div role="alert" className="rounded-lg border border-danger/40 px-3 py-2 text-[12px] text-danger">
            {error}
          </div>
        )}

        {editing ? (
          <VoiceEditor
            // A different voice is a different editor, not the same one updated.
            key={editing.id ?? `new:${editing.name}`}
            target={editing}
            onClose={(savedId) => {
              setEditing(null)
              if (savedId) void pick(savedId)
            }}
          />
        ) : (
          <>
            <section className="rounded-xl border border-line bg-raised p-4">
              <div className="mb-3 flex items-center justify-between">
                <div className="text-[13px] font-semibold">Voice</div>
                <div className="flex gap-2">
                  <Button onClick={() => setImporting(!importing)}>Import</Button>
                  <Button
                    onClick={() => setEditing({ id: null, name: 'My voice', params: NEUTRAL_VOICE })}
                  >
                    New voice
                  </Button>
                </div>
              </div>

              {importing && (
                <div className="mb-3 rounded-lg border border-line bg-overlay p-3">
                  <div className="mb-1.5 text-xs font-medium text-ink-dim">
                    Paste a voice code someone sent you
                  </div>
                  <textarea
                    value={importText}
                    onChange={(e) => setImportText(e.target.value)}
                    rows={2}
                    placeholder="PBV1:…"
                    aria-label="Voice code"
                    className="w-full resize-none rounded-md border border-line bg-raised px-2.5 py-1.5 font-mono text-[11px] outline-none focus:border-accent"
                  />
                  <div className="mt-2 flex gap-2">
                    <Button
                      variant="primary"
                      disabled={!importText.trim()}
                      onClick={() =>
                        void run(async () => added(await api.voices.importCode(importText)))
                      }
                    >
                      Add voice
                    </Button>
                    <Button
                      onClick={() =>
                        void run(async () => {
                          const result = await api.voices.importFile()
                          if (result) await added(result)
                        })
                      }
                    >
                      Open a voice file…
                    </Button>
                  </div>
                </div>
              )}

              {grid(builtin)}
              {custom.length > 0 && (
                <>
                  <div className="mb-2 mt-4 text-xs font-medium text-ink-dim">Your voices</div>
                  {grid(custom)}
                </>
              )}
            </section>

            {current && (
              <section className="rounded-xl border border-line bg-raised p-4">
                <div className="mb-3 text-[13px] font-semibold">{current.name}</div>
                <div className="grid grid-cols-2 gap-4">
                  <Field
                    label="Hotkey"
                    hint="Switches to this voice. Press it again to turn the voice changer off."
                  >
                    <HotkeyInput
                      value={current.hotkey}
                      onChange={(v) =>
                        void run(async () => setVoices(await api.voices.setHotkey(current.id, v)))
                      }
                    />
                  </Field>
                  <div>
                    <div className="mb-1.5 text-xs font-medium text-ink-dim">Share</div>
                    <div className="flex gap-2">
                      <Button onClick={() => void copyCode(current)}>Copy code</Button>
                      <Button
                        onClick={() =>
                          void run(async () => void (await api.voices.exportFile(current.id)))
                        }
                      >
                        Save to file…
                      </Button>
                    </div>
                    {shared && (
                      <div className="mt-1.5 text-[11px] text-ink-faint">
                        {shared.copied ? (
                          'Code copied. Paste it to a friend; they add it with Import.'
                        ) : (
                          <input
                            readOnly
                            value={shared.code}
                            aria-label="Voice code"
                            onFocus={(e) => e.target.select()}
                            className="w-full rounded-md border border-line bg-overlay px-2 py-1 font-mono text-[11px] outline-none"
                          />
                        )}
                      </div>
                    )}
                  </div>
                </div>
                <div className="mt-4 flex gap-2">
                  {current.builtin ? (
                    <Button
                      onClick={() =>
                        setEditing({
                          id: null,
                          name: `My ${current.name}`,
                          params: current.params
                        })
                      }
                    >
                      Customize a copy
                    </Button>
                  ) : (
                    <>
                      <Button
                        onClick={() =>
                          setEditing({ id: current.id, name: current.name, params: current.params })
                        }
                      >
                        Edit
                      </Button>
                      <Button
                        variant="danger"
                        onClick={() => {
                          if (!confirmDelete) return setConfirmDelete(true)
                          void run(async () => setVoices(await api.voices.remove(current.id)))
                        }}
                      >
                        {confirmDelete ? 'Click again to delete' : 'Delete'}
                      </Button>
                    </>
                  )}
                </div>
              </section>
            )}
          </>
        )}

        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="flex items-center justify-between">
            <div>
              <div className="text-[13px]">Hear myself</div>
              <div className="text-[11px] text-ink-faint">
                Play your changed voice back to you so you can hear what others hear. Use
                headphones, or your speakers will feed back into the mic.
              </div>
            </div>
            <Toggle
              checked={settings.monitorEnabled}
              onChange={(v) => void updateSettings({ monitorEnabled: v })}
            />
          </div>
        </section>
      </div>
    </div>
  )
}
