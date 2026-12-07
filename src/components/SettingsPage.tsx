import { useApp } from '@/state/store'
import { Button, Field, HotkeyInput, Select, Slider, Toggle } from './controls'

const ACCENTS = ['#5b8def', '#7c6ff0', '#34d399', '#f59e0b', '#f472b6', '#22d3ee']

export default function SettingsPage(): JSX.Element {
  const {
    settings,
    updateSettings,
    router,
    tools,
    setShowWizard,
    appVersion,
    update,
    updateProgress,
    checkForUpdate,
    installUpdate
  } = useApp()
  const updateBusy =
    updateProgress?.phase === 'checking' ||
    updateProgress?.phase === 'downloading' ||
    updateProgress?.phase === 'installing'

  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-4 text-base font-semibold tracking-tight">Settings</h1>
      <div className="grid max-w-3xl gap-4">
        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="mb-3 text-[13px] font-semibold">Appearance</div>
          <div className="grid grid-cols-2 gap-4">
            <Field label="Theme">
              <Select
                value={settings.theme}
                onChange={(v) => void updateSettings({ theme: v as 'dark' | 'light' })}
                options={[
                  { value: 'dark', label: 'Dark' },
                  { value: 'light', label: 'Light' }
                ]}
              />
            </Field>
            <Field label="Pad size">
              <Select
                value={settings.padSize}
                onChange={(v) => void updateSettings({ padSize: v as 'sm' | 'md' | 'lg' })}
                options={[
                  { value: 'sm', label: 'Compact' },
                  { value: 'md', label: 'Default' },
                  { value: 'lg', label: 'Large' }
                ]}
              />
            </Field>
          </div>
          <Field label="Accent">
            <div className="flex items-center gap-2">
              {ACCENTS.map((c) => (
                <button
                  key={c}
                  onClick={() => void updateSettings({ accent: c })}
                  className={`h-6 w-6 rounded-full border-2 transition-transform hover:scale-110 ${
                    settings.accent === c ? 'border-ink' : 'border-transparent'
                  }`}
                  style={{ background: c }}
                />
              ))}
              <input
                type="color"
                value={settings.accent}
                onChange={(e) => void updateSettings({ accent: e.target.value })}
                className="h-6 w-8 cursor-pointer rounded border border-line bg-transparent"
                title="Custom accent"
              />
            </div>
          </Field>
        </section>

        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="mb-3 text-[13px] font-semibold">Levels</div>
          <div className="grid grid-cols-2 gap-4">
            <Field
              label={`Master volume — ${Math.round(settings.clipGain * 100)}%`}
              hint="Scales every soundboard sound and Discover preview at once — what you and the call both hear."
            >
              <Slider
                value={settings.clipGain}
                max={1.5}
                onChange={(v) => void updateSettings({ clipGain: v })}
              />
            </Field>
            <Field
              label={`Output to call — ${Math.round(settings.masterGain * 100)}%`}
              hint="Overall level of everything sent through the virtual mic to your call."
            >
              <Slider
                value={settings.masterGain}
                max={1.5}
                onChange={(v) => void updateSettings({ masterGain: v })}
              />
            </Field>
          </div>
        </section>

        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="mb-3 text-[13px] font-semibold">Background &amp; startup</div>
          <div className="space-y-2">
            <div className="flex items-center justify-between gap-4 rounded-md border border-line bg-overlay px-3 py-2.5">
              <div>
                <div className="text-[13px]">Launch when Windows starts</div>
                <div className="text-[11px] text-ink-faint">
                  Starts hidden in the system tray, so the virtual mic and hotkeys are ready before
                  your first call.
                </div>
              </div>
              <Toggle
                checked={settings.launchOnStartup}
                onChange={(v) => void updateSettings({ launchOnStartup: v })}
              />
            </div>
            <div className="flex items-center justify-between gap-4 rounded-md border border-line bg-overlay px-3 py-2.5">
              <div>
                <div className="text-[13px]">Keep running in the background when closed</div>
                <div className="text-[11px] text-ink-faint">
                  Closing the window hides PatchBay to the tray — sounds, hotkeys, and the virtual
                  mic stay live at near-zero CPU. Quit from the tray icon&apos;s right-click menu.
                </div>
              </div>
              <Toggle
                checked={settings.closeToTray}
                onChange={(v) => void updateSettings({ closeToTray: v })}
              />
            </div>
          </div>
        </section>

        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="mb-3 text-[13px] font-semibold">Updates</div>
          <div className="flex items-center justify-between gap-4 rounded-md border border-line bg-overlay px-3 py-2.5">
            <div className="min-w-0">
              <div className="text-[13px]">
                {update ? `Version ${update.version} is available` : `PatchBay ${appVersion}`}
              </div>
              <div className="text-[11px] text-ink-faint">
                {updateProgress?.phase === 'checking'
                  ? 'Checking for updates…'
                  : updateProgress?.phase === 'downloading'
                    ? `Downloading… ${Math.round((updateProgress.percent ?? 0) * 100)}%`
                    : updateProgress?.phase === 'installing'
                      ? 'Installing — PatchBay will restart.'
                      : updateProgress?.phase === 'error'
                        ? `Update failed: ${updateProgress.error ?? 'unknown error'}`
                        : updateProgress?.phase === 'none'
                          ? 'You’re on the latest version.'
                          : update
                            ? `You have ${update.currentVersion}. Installing takes a few seconds and restarts the app.`
                            : 'Updates are downloaded from the PatchBay releases page.'}
              </div>
            </div>
            {update ? (
              <Button variant="primary" disabled={updateBusy} onClick={() => void installUpdate()}>
                Install &amp; restart
              </Button>
            ) : (
              <Button disabled={updateBusy} onClick={() => void checkForUpdate()}>
                Check for updates
              </Button>
            )}
          </div>
          {update?.notes && (
            <div className="mt-2 max-h-28 overflow-y-auto whitespace-pre-wrap rounded-md border border-line bg-overlay px-3 py-2 text-[11px] leading-relaxed text-ink-dim">
              {update.notes}
            </div>
          )}
          <div className="mt-2 flex items-center justify-between gap-4 px-1">
            <div className="text-[12px] text-ink-dim">Check automatically when PatchBay starts</div>
            <Toggle
              checked={settings.autoCheckUpdates}
              onChange={(v) => void updateSettings({ autoCheckUpdates: v })}
            />
          </div>
        </section>

        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="mb-3 text-[13px] font-semibold">Capture hotkeys</div>
          <div className="grid grid-cols-2 gap-4">
            <Field label="Clip that (retroactive)">
              <HotkeyInput
                value={settings.hotkeys.clipThat}
                onChange={(v) => void updateSettings({ hotkeys: { ...settings.hotkeys, clipThat: v } })}
              />
            </Field>
            <Field label="Record start / stop">
              <HotkeyInput
                value={settings.hotkeys.recordToggle}
                onChange={(v) =>
                  void updateSettings({ hotkeys: { ...settings.hotkeys, recordToggle: v } })
                }
              />
            </Field>
          </div>
          <div className="mt-2 text-[11px] text-ink-faint">
            Per-pad hotkeys are set on each pad (right-click a pad). Hold-to-play pads work from
            hotkeys too: the sound plays while the keys are held.
          </div>
        </section>

        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="mb-3 text-[13px] font-semibold">Virtual microphone</div>
          <div className="flex items-center justify-between rounded-md border border-line bg-overlay px-3 py-2.5">
            <div>
              <div className="text-[13px]">
                VB-CABLE {router?.installed ? 'installed' : 'not detected'}
              </div>
              <div className="text-[11px] text-ink-faint">
                {router?.installed
                  ? `Apps select “${router.micLabel}” as their mic.`
                  : 'Required for the virtual microphone to exist.'}
              </div>
            </div>
            <span className={`h-2 w-2 rounded-full ${router?.installed ? 'bg-ok' : 'bg-danger'}`} />
          </div>
          <div className="mt-3">
            <Button onClick={() => setShowWizard(true)}>Open setup guide</Button>
          </div>
        </section>

        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="mb-3 text-[13px] font-semibold">Discord &amp; call apps</div>
          <div className="space-y-2 text-[12px] text-ink-dim">
            <p>
              Discord processes its mic input before others hear it, and two of its defaults eat
              soundboard audio — short sounds especially. In Discord, open{' '}
              <span className="text-ink">Settings → Voice &amp; Video</span> and:
            </p>
            <ul className="list-disc space-y-1 pl-5">
              <li>
                Set <span className="text-ink">Noise Suppression</span> to{' '}
                <span className="text-ink">None</span> — Krisp passes voices and silences
                everything else, so short sound effects get removed entirely. To keep your
                background noise out of calls anyway, enable{' '}
                <span className="text-ink">Noise suppression</span> on the PatchBay Mic page: it
                cleans only your voice, never the soundboard.
              </li>
              <li>
                Under Input Sensitivity, turn off{' '}
                <span className="text-ink">Automatically determine input sensitivity</span> and drag
                the slider all the way left — the automatic gate opens too slowly and clips or
                swallows short sounds.
              </li>
              <li>
                Also disable <span className="text-ink">Echo Cancellation</span> and{' '}
                <span className="text-ink">Automatic Gain Control</span> for the cleanest
                passthrough.
              </li>
            </ul>
            <p className="text-[11px] text-ink-faint">
              These only affect the PatchBay virtual mic if it is the selected input device; switch
              your input back to your real mic and Discord restores its usual processing.
            </p>
          </div>
        </section>

        <section className="rounded-xl border border-line bg-raised p-4">
          <div className="mb-3 text-[13px] font-semibold">Import tools</div>
          <div className="space-y-1.5 text-[12px] text-ink-dim">
            <div>
              ffmpeg:{' '}
              {tools?.ffmpeg ? (
                <span className="text-ok">found</span>
              ) : (
                <span className="text-warn">missing — only needed for unusual formats (Opus, WebM)</span>
              )}
            </div>
            <div>
              yt-dlp:{' '}
              {tools?.ytdlp ? (
                <span className="text-ok">found</span>
              ) : (
                <span className="text-warn">missing — URL import disabled</span>
              )}
            </div>
            <div className="pt-1 text-[11px] text-ink-faint">
              Common formats (MP3, WAV, FLAC, OGG, M4A) import with no extra tools. ffmpeg and
              yt-dlp are downloaded automatically on first launch; restart PatchBay to retry.
            </div>
          </div>
        </section>
      </div>
    </div>
  )
}
