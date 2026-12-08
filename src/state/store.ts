import { create } from 'zustand'
import type {
  AppSettings,
  AudioDevice,
  CaptureState,
  DeepPartial,
  DepsProgress,
  Library,
  ProcessInfo,
  RouterStatus,
  SidecarStatus,
  Sound,
  ToolStatus,
  UpdateInfo,
  UpdateProgress
} from '@shared/types'
import { DEFAULT_SETTINGS } from '@shared/types'
import { api } from '@/api'
import { engine } from '@/audio/engine'
import { CapturedClip, decodeClip } from '@/audio/capture'

export type Page = 'soundboard' | 'discover' | 'capture' | 'voices' | 'mic' | 'settings'

// React StrictMode double-mounts effects in dev; subscribe to native events once.
let initStarted = false

interface AppState {
  ready: boolean
  page: Page
  settings: AppSettings
  library: Library
  router: RouterStatus | null
  devices: AudioDevice[]
  sidecar: SidecarStatus | null
  tools: ToolStatus | null
  /** Live progress of the automatic tool download, null when idle. */
  depsProgress: DepsProgress | null
  processes: ProcessInfo[]
  /** Keys of everything playing: pad ids, `preview:<id>`, `tuna:<id>`. */
  playingIds: Set<string>
  outputLive: boolean
  captureState: CaptureState
  activeFolder: string
  search: string
  showWizard: boolean
  /** Clip waiting in the trim/save modal (from the UI or a global hotkey). */
  pendingClip: CapturedClip | null
  /** Last playback / background error worth showing, cleared on next action. */
  lastError: string | null
  appVersion: string
  update: UpdateInfo | null
  updateProgress: UpdateProgress | null

  init: () => Promise<void>
  setPage: (p: Page) => void
  setActiveFolder: (f: string) => void
  setSearch: (s: string) => void
  setShowWizard: (v: boolean) => void
  setPendingClip: (c: CapturedClip | null) => void
  updateSettings: (patch: DeepPartial<AppSettings>) => Promise<void>
  setLibrary: (lib: Library) => void
  refreshRouter: () => Promise<void>
  refreshProcesses: () => Promise<void>
  triggerPad: (sound: Sound, hold?: 'down' | 'up') => Promise<void>
  stopAll: () => void
  setCaptureArmed: (on: boolean) => Promise<void>
  checkForUpdate: () => Promise<void>
  installUpdate: () => Promise<void>
}

const IDLE_CAPTURE: CaptureState = {
  armed: false,
  recording: false,
  recordStartedAt: null,
  pending: false
}

export const useApp = create<AppState>((set, get) => {
  /** Fetch a clip the engine is holding for the trim dialog. */
  const takePendingClip = async (): Promise<void> => {
    const clip = decodeClip(await api.capture.takePending())
    if (clip) set({ pendingClip: clip })
  }

  return {
    ready: false,
    page: 'soundboard',
    settings: DEFAULT_SETTINGS,
    library: { folders: ['General'], sounds: [] },
    router: null,
    devices: [],
    sidecar: null,
    tools: null,
    depsProgress: null,
    processes: [],
    playingIds: new Set<string>(),
    outputLive: false,
    captureState: IDLE_CAPTURE,
    activeFolder: 'All',
    search: '',
    showWizard: false,
    pendingClip: null,
    lastError: null,
    appVersion: '',
    update: null,
    updateProgress: null,

    init: async () => {
      if (initStarted) return
      initStarted = true

      // Subscribe before the first fetch so nothing pushed in between is lost.
      api.settings.onChanged((settings) => set({ settings }))
      api.library.onChanged((library) => set({ library }))
      api.router.onChanged((router) => set({ router, outputLive: router.live }))
      api.loopback.onStatus((sidecar) => set({ sidecar }))
      api.playback.onChanged((keys) => set({ playingIds: new Set(keys) }))
      api.devices.onChanged(async () => set({ devices: await api.devices.list() }))
      api.capture.onState(async () => set({ captureState: await api.capture.state() }))
      api.capture.onPending(() => void takePendingClip())
      api.update.onAvailable((update) => set({ update }))
      api.app.onNotice((lastError) => set({ lastError }))
      api.update.onProgress((p) => {
        // "No update" and errors are momentary notices; clear them after a bit.
        set({ updateProgress: p })
        if (p.phase === 'none' || p.phase === 'error') {
          setTimeout(() => {
            if (get().updateProgress === p) set({ updateProgress: null })
          }, 6000)
        }
      })
      api.tools.onDepsProgress(async (p) => {
        if (p.tool === 'all') {
          // Install pass finished — refresh tool paths and clear the indicator.
          set({ depsProgress: null, tools: await api.tools.status() })
        } else {
          set({ depsProgress: p })
        }
      })

      const [settings, library, tools, sidecar, router, devices, active, captureState, version, update] =
        await Promise.all([
          api.settings.get(),
          api.library.get(),
          api.tools.status(),
          api.loopback.status(),
          api.router.status(),
          api.devices.list(),
          api.playback.active(),
          api.capture.state(),
          api.app.version(),
          api.update.info()
        ])
      set({
        settings,
        library,
        tools,
        sidecar,
        router,
        outputLive: router.live,
        devices,
        playingIds: new Set(active),
        captureState,
        appVersion: version,
        update,
        showWizard: !settings.setupComplete,
        ready: true
      })
      // A clip grabbed by hotkey while the window was closed to the tray.
      if (captureState.pending) void takePendingClip()
    },

    setPage: (page) => set({ page }),
    setActiveFolder: (activeFolder) => set({ activeFolder }),
    setSearch: (search) => set({ search }),
    setShowWizard: (showWizard) => set({ showWizard }),
    setPendingClip: (pendingClip) => set({ pendingClip }),

    // The native side applies every consequence of a settings change (engine
    // gains, device switches, hotkeys, startup entry) and returns the result.
    updateSettings: async (patch) => {
      set({ settings: await api.settings.update(patch) })
    },

    setLibrary: (library) => set({ library }),

    refreshRouter: async () => {
      const router = await api.router.refresh()
      set({ router, outputLive: router.live, devices: await api.devices.list() })
    },

    refreshProcesses: async () => {
      set({ processes: await api.loopback.listProcesses() })
    },

    triggerPad: async (sound, hold) => {
      try {
        await api.playback.triggerPad(sound.id, hold)
        if (get().lastError) set({ lastError: null })
      } catch (err) {
        set({ lastError: err instanceof Error ? err.message : String(err) })
      }
    },

    stopAll: () => engine.stopAllClips(),

    setCaptureArmed: async (on) => {
      set({ captureState: await api.capture.arm(on) })
    },

    checkForUpdate: async () => {
      // Progress and the result arrive through the update events.
      await api.update.check().catch(() => undefined)
    },

    installUpdate: async () => {
      await api.update.install().catch(() => undefined)
    }
  }
})
