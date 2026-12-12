// The UI's only door to the native side. Everything stateful — settings, the
// library, the audio engine, hotkeys — lives in the Rust process; this module
// wraps its commands and events with types.

import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import type {
  AppSettings,
  AudioDevice,
  CaptureState,
  CommunityPage,
  DeepPartial,
  DepsProgress,
  Library,
  MeterFrame,
  ProcessInfo,
  RouterStatus,
  SidecarStatus,
  Sound,
  ToolStatus,
  UpdateInfo,
  UpdateProgress,
  VoiceParams,
  VoicePreset,
  VoicemodScanResult
} from '@shared/types'

type Unsubscribe = () => void

/** Subscribe to a native event. The returned function is safe to call before
    the subscription has finished registering. */
function on<T>(event: string, cb: (payload: T) => void): Unsubscribe {
  let cancelled = false
  let unlisten: Unsubscribe | null = null
  void listen<T>(event, (e) => cb(e.payload)).then((fn) => {
    if (cancelled) fn()
    else unlisten = fn
  })
  return () => {
    cancelled = true
    unlisten?.()
  }
}

/** Commands reject with a plain string; give callers a real Error. */
async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args)
  } catch (err) {
    throw err instanceof Error ? err : new Error(String(err))
  }
}

export const api = {
  settings: {
    get: (): Promise<AppSettings> => call('settings_get'),
    update: (patch: DeepPartial<AppSettings>): Promise<AppSettings> =>
      call('settings_update', { patch }),
    onChanged: (cb: (settings: AppSettings) => void): Unsubscribe => on('settings:changed', cb)
  },
  library: {
    get: (): Promise<Library> => call('library_get'),
    /** Audio files and `.pbsounds` packs. `notice` is worth showing if set. */
    importFiles: (
      paths: string[],
      folder: string
    ): Promise<{ library: Library; notice: string | null }> =>
      call('library_import_files', { paths, folder }),
    /** Pack sounds into one `.pbsounds` file for a friend: copied to the
        clipboard ready to paste into a chat, or saved with a dialog (null if
        that was cancelled). `keepFolders` recreates their folders on import. */
    share: (
      ids: string[],
      name: string,
      keepFolders: boolean,
      to: 'clipboard' | 'file'
    ): Promise<{ sounds: number; bytes: number; fileName: string } | null> =>
      call('library_share', { ids, name, keepFolders, to }),
    importUrl: (url: string, folder: string): Promise<Library> =>
      call('library_import_url', { url, folder }),
    addCapture: async (
      wav: ArrayBuffer,
      name: string,
      folder: string,
      durationSec: number
    ): Promise<Library> => {
      try {
        // Sent as a raw body, not JSON: a clip can be several megabytes.
        return await invoke<Library>('library_add_capture', new Uint8Array(wav), {
          headers: {
            'x-name': encodeURIComponent(name),
            'x-folder': encodeURIComponent(folder),
            'x-duration': String(durationSec)
          }
        })
      } catch (err) {
        throw err instanceof Error ? err : new Error(String(err))
      }
    },
    updateSound: (patch: Partial<Sound> & { id: string }): Promise<Library> =>
      call('library_update_sound', { patch }),
    removeSound: (id: string): Promise<Library> => call('library_remove_sound', { id }),
    addFolder: (name: string): Promise<Library> => call('library_add_folder', { name }),
    removeFolder: (name: string): Promise<Library> => call('library_remove_folder', { name }),
    scanVoicemod: (): Promise<VoicemodScanResult> => call('library_scan_voicemod'),
    importVoicemod: (): Promise<{ library: Library; imported: number }> =>
      call('library_import_voicemod'),
    onChanged: (cb: (lib: Library) => void): Unsubscribe => on('library:changed', cb)
  },
  dialog: {
    pickAudio: (): Promise<string[]> => call('dialog_pick_audio')
  },
  /** Files dragged from Explorer onto the window. */
  onFileDrop: (cb: (e: { type: 'enter' | 'leave' | 'drop'; paths: string[] }) => void): Unsubscribe => {
    let cancelled = false
    let unlisten: Unsubscribe | null = null
    void getCurrentWebview()
      .onDragDropEvent((e) => {
        const p = e.payload
        if (p.type === 'over') return
        cb({ type: p.type, paths: p.type === 'leave' ? [] : p.paths })
      })
      .then((fn) => {
        if (cancelled) fn()
        else unlisten = fn
      })
    return () => {
      cancelled = true
      unlisten?.()
    }
  },
  community: {
    search: (search: string, page: number): Promise<CommunityPage> =>
      call('community_search', { search, page }),
    /** Toggle the preview of a catalog sound; resolves to whether it is playing. */
    preview: (id: string, url: string): Promise<boolean> => call('community_preview', { id, url }),
    add: (name: string, url: string, folder: string): Promise<Library> =>
      call('community_add', { name, url, folder })
  },
  devices: {
    list: (): Promise<AudioDevice[]> => call('devices_list'),
    onChanged: (cb: () => void): Unsubscribe => on('devices:changed', cb)
  },
  router: {
    status: (): Promise<RouterStatus> => call('router_status'),
    refresh: (): Promise<RouterStatus> => call('router_refresh'),
    onChanged: (cb: (status: RouterStatus) => void): Unsubscribe => on('router:changed', cb)
  },
  loopback: {
    status: (): Promise<SidecarStatus> => call('loopback_status'),
    listProcesses: (): Promise<ProcessInfo[]> => call('loopback_list_processes'),
    onStatus: (cb: (status: SidecarStatus) => void): Unsubscribe => on('loopback:status', cb)
  },
  vbcable: {
    install: (): Promise<'installer' | 'browser'> => call('vbcable_install')
  },
  tools: {
    status: (): Promise<ToolStatus> => call('tools_status'),
    installDeps: (): Promise<ToolStatus> => call('tools_install_deps'),
    onDepsProgress: (cb: (p: DepsProgress) => void): Unsubscribe => on('deps:progress', cb)
  },
  playback: {
    triggerPad: (id: string, hold?: 'down' | 'up'): Promise<void> =>
      call('pad_trigger', { id, hold: hold ?? null }),
    stop: (key: string): Promise<void> => call('clip_stop', { key }),
    stopAll: (): Promise<void> => call('clips_stop_all'),
    active: (): Promise<string[]> => call('clips_active'),
    onChanged: (cb: (keys: string[]) => void): Unsubscribe => on('clips:changed', cb),
    waveform: (id: string, buckets: number): Promise<{ peaks: number[]; durationSec: number }> =>
      call('sound_waveform', { id, buckets }),
    previewSegment: (
      id: string,
      startSec: number,
      endSec: number,
      volume: number,
      throughMic: boolean
    ): Promise<{ startSec: number; endSec: number }> =>
      call('preview_segment', { id, startSec, endSec, volume, throughMic }),
    monitorOverride: (on: boolean): Promise<void> => call('monitor_override', { on }),
    spectrum: (on: boolean): Promise<void> => call('spectrum_enable', { on }),
    onMeters: (cb: (frame: MeterFrame) => void): Unsubscribe => on('meters', cb)
  },
  voices: {
    list: (): Promise<VoicePreset[]> => call('voices_list'),
    /** Create a custom voice (id null) or update one. */
    save: (
      id: string | null,
      name: string,
      params: VoiceParams
    ): Promise<{ id: string; voices: VoicePreset[] }> => call('voice_save', { id, name, params }),
    remove: (id: string): Promise<VoicePreset[]> => call('voice_delete', { id }),
    setHotkey: (id: string, hotkey: string | null): Promise<VoicePreset[]> =>
      call('voice_set_hotkey', { id, hotkey }),
    /** Audition unsaved settings on the live mic; null ends the audition. */
    preview: (params: VoiceParams | null): Promise<void> => call('voice_preview', { params }),
    exportCode: (id: string): Promise<string> => call('voice_export_code', { id }),
    /** Resolves to false if the save dialog was cancelled. */
    exportFile: (id: string): Promise<boolean> => call('voice_export_file', { id }),
    importCode: (text: string): Promise<{ id: string; voices: VoicePreset[] }> =>
      call('voice_import_code', { text }),
    /** Resolves to null if the file dialog was cancelled. */
    importFile: (): Promise<{ id: string; voices: VoicePreset[] } | null> =>
      call('voice_import_file'),
    onChanged: (cb: (voices: VoicePreset[]) => void): Unsubscribe => on('voices:changed', cb)
  },
  capture: {
    state: (): Promise<CaptureState> => call('capture_state'),
    arm: (on: boolean): Promise<CaptureState> => call('capture_arm', { on }),
    clipThat: (): Promise<void> => call('capture_clip_that'),
    toggleRecord: (): Promise<void> => call('capture_toggle_record'),
    /** Raw little-endian f32 interleaved stereo at 48 kHz; empty when none. */
    takePending: (): Promise<ArrayBuffer> => call('capture_take_pending'),
    onState: (cb: () => void): Unsubscribe => on('capture:state', cb),
    onPending: (cb: () => void): Unsubscribe => on('capture:pending', cb)
  },
  app: {
    /** One-line problems worth showing (e.g. a hotkey another program owns). */
    onNotice: (cb: (message: string) => void): Unsubscribe => on('app:notice', cb),
    version: (): Promise<string> => call('app_version'),
    quit: (): Promise<void> => call('app_quit')
  },
  update: {
    info: (): Promise<UpdateInfo | null> => call('update_info'),
    check: (): Promise<UpdateInfo | null> => call('update_check'),
    install: (): Promise<void> => call('update_install'),
    onAvailable: (cb: (info: UpdateInfo) => void): Unsubscribe => on('update:available', cb),
    onProgress: (cb: (p: UpdateProgress) => void): Unsubscribe => on('update:progress', cb)
  }
}

export type PatchBayApi = typeof api
