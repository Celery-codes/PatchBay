// Types shared between the UI and the native (Rust) side. Field names match
// the JSON the Rust structs in src-tauri/src/types.rs serialise to.

export type PlaybackMode = 'oneshot' | 'loop' | 'hold'

export interface Sound {
  id: string
  name: string
  /** File name inside the userData/sounds directory. */
  file: string
  folder: string
  color: string | null
  icon: string | null
  hotkey: string | null
  volume: number
  mode: PlaybackMode
  durationSec: number | null
  /** Non-destructive crop, seconds into the file. Null/absent = play from 0. */
  trimStartSec?: number | null
  /** Non-destructive crop end, seconds into the file. Null/absent = play to EOF. */
  trimEndSec?: number | null
  source: 'import' | 'url' | 'capture'
  /** Absolute path the sound was imported from (used to dedupe re-imports). */
  originPath?: string | null
  createdAt: number
}

export interface Library {
  folders: string[]
  sounds: Sound[]
}

export type ShareMode = 'system' | 'process'
export type CaptureSource = 'shared' | 'mic'

export interface AppSettings {
  theme: 'dark' | 'light'
  accent: string
  padSize: 'sm' | 'md' | 'lg'

  inputDeviceId: string | null
  /** Playback device the mixed stream is rendered into (CABLE Input). */
  outputDeviceId: string | null
  /** Real output device used for self-monitoring, never the virtual cable. */
  monitorDeviceId: string | null

  micGain: number
  clipGain: number
  sharedGain: number
  masterGain: number

  gateEnabled: boolean
  gateThresholdDb: number
  /** RNNoise neural noise suppression on the mic path only — soundboard and
      shared audio are never processed by it. */
  noiseSuppression: boolean
  monitorEnabled: boolean

  /** Voice changer, applied to the mic only. */
  voice: {
    enabled: boolean
    /** Id of the selected voice, from `api.voices.list()`. */
    voiceId: string
  }

  /** Pitch correction for the mic, over whatever voice is on (or none). */
  autotune: AutotuneSettings

  /** When false, soundboard/Discover clips are previewed locally only and are
      NOT sent through the virtual mic — your call hears just your raw voice. */
  soundboardToMic: boolean
  /** Playback volume for Discover previews (does not affect saved pads). */
  previewVolume: number

  share: {
    enabled: boolean
    mode: ShareMode
    pid: number | null
    processName: string | null
  }

  capture: {
    source: CaptureSource
    rollingSeconds: number
    clipSeconds: number
  }

  hotkeys: {
    clipThat: string | null
    recordToggle: string | null
    /** Turns the voice changer on and off. */
    voiceToggle: string | null
    /** Turns autotune on and off. */
    autotuneToggle: string | null
  }

  routerKind: 'vbcable' | 'custom'
  setupComplete: boolean

  /** Register PatchBay as a Windows startup app (boots hidden in the tray). */
  launchOnStartup: boolean
  /** Closing the window hides to the tray instead of quitting, keeping the
      virtual mic and global hotkeys alive; quit from the tray menu. */
  closeToTray: boolean
  /** Look for a new version on startup and offer it in the app. */
  autoCheckUpdates: boolean
}

/** The scales autotune offers. `steps` are semitones above the key; without
    them every note is allowed, or ('custom') the ones picked by hand.
    Mirrors `Scale` in src-tauri/src/audio/autotune.rs. */
export const AUTOTUNE_SCALES = [
  { id: 'chromatic', label: 'All notes (works with any song)', steps: null },
  { id: 'major', label: 'Major (happy)', steps: [0, 2, 4, 5, 7, 9, 11] },
  { id: 'minor', label: 'Minor (sad)', steps: [0, 2, 3, 5, 7, 8, 10] },
  { id: 'majorPentatonic', label: 'Major pentatonic', steps: [0, 2, 4, 7, 9] },
  { id: 'minorPentatonic', label: 'Minor pentatonic', steps: [0, 3, 5, 7, 10] },
  { id: 'blues', label: 'Blues', steps: [0, 3, 5, 6, 7, 10] },
  { id: 'harmonicMinor', label: 'Harmonic minor', steps: [0, 2, 3, 5, 7, 8, 11] },
  { id: 'dorian', label: 'Dorian', steps: [0, 2, 3, 5, 7, 9, 10] },
  { id: 'mixolydian', label: 'Mixolydian', steps: [0, 2, 4, 5, 7, 9, 10] },
  { id: 'majorChord', label: 'Major chord (big jumps)', steps: [0, 4, 7] },
  { id: 'minorChord', label: 'Minor chord (big jumps)', steps: [0, 3, 7] },
  { id: 'custom', label: 'My own notes', steps: null }
] as const

/** Mirrors `Autotune` in src-tauri/src/audio/autotune.rs, which also enforces
    the ranges. Levels are 0..1. */
export interface AutotuneSettings {
  enabled: boolean
  /** Root of the scale: 0 = C … 11 = B. */
  key: number
  scale: (typeof AUTOTUNE_SCALES)[number]['id']
  /** Bit n = note n (0 = C) is allowed; used by the 'custom' scale. */
  customNotes: number
  /** Time taken to reach the note; 0 = instantly. */
  speedMs: number
  amount: number
  /** How much of the singer's own wobble survives. */
  humanize: number
  vibratoCents: number
  vibratoHz: number
  /** -1, 0 or 1. */
  octave: number
  /** Semitones: apparent size of the speaker. */
  throat: number
  harmonyThird: number
  harmonyFifth: number
  harmonyUp: number
  harmonyDown: number
  warmth: number
  shineDb: number
  doubleMix: number
  echoMix: number
  echoMs: number
  echoFeedback: number
  reverbMix: number
  reverbSize: number
  gainDb: number
}

export const DEFAULT_AUTOTUNE: AutotuneSettings = {
  enabled: false,
  key: 0,
  scale: 'chromatic',
  customNotes: 0xfff,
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
  shineDb: 3,
  doubleMix: 0,
  echoMix: 0,
  echoMs: 300,
  echoFeedback: 0.3,
  reverbMix: 0.1,
  reverbSize: 0.5,
  gainDb: 0
}

/** The effect settings that make up a voice. Mirrors `VoiceParams` in
    src-tauri/src/audio/voice.rs, which also enforces the ranges. */
export interface VoiceParams {
  /** Semitones. */
  pitch: number
  /** Semitones: apparent size of the speaker, independent of pitch. */
  formant: number
  layerPitch: number
  layerMix: number
  robotMix: number
  robotHz: number
  whisperMix: number
  ringHz: number
  ringMix: number
  drive: number
  lowDb: number
  highDb: number
  /** 0 = that edge of the band-limit is off. */
  bandLowHz: number
  bandHighHz: number
  /** Low-quality crush: sample rate and bit depth. 0 = off. */
  crushHz: number
  crushBits: number
  tremoloHz: number
  tremoloDepth: number
  chorusMix: number
  chorusRateHz: number
  chorusDepthMs: number
  echoMs: number
  echoFeedback: number
  echoMix: number
  reverbSize: number
  reverbMix: number
  gainDb: number
}

/** A voice that changes nothing; the starting point for a new voice. */
export const NEUTRAL_VOICE: VoiceParams = {
  pitch: 0,
  formant: 0,
  layerPitch: -12,
  layerMix: 0,
  robotMix: 0,
  robotHz: 110,
  whisperMix: 0,
  ringHz: 60,
  ringMix: 0,
  drive: 0,
  lowDb: 0,
  highDb: 0,
  bandLowHz: 0,
  bandHighHz: 0,
  crushHz: 0,
  crushBits: 0,
  tremoloHz: 5,
  tremoloDepth: 0,
  chorusMix: 0,
  chorusRateHz: 1,
  chorusDepthMs: 3,
  echoMs: 250,
  echoFeedback: 0.3,
  echoMix: 0,
  reverbSize: 0.5,
  reverbMix: 0,
  gainDb: 0
}

/** One voice the voice changer offers. */
export interface VoicePreset {
  id: string
  name: string
  description: string
  /** Delay this voice adds to the mic; 0 for voices that only filter. */
  delayMs: number
  params: VoiceParams
  /** Built-in voices cannot be edited or deleted, only copied. */
  builtin: boolean
  hotkey: string | null
}

export type DeepPartial<T> = {
  [K in keyof T]?: T[K] extends object | null ? DeepPartial<T[K]> : T[K]
}

/** An audio endpoint as Windows reports it (ids are WASAPI endpoint ids). */
export interface AudioDevice {
  deviceId: string
  label: string
  kind: 'audioinput' | 'audiooutput'
}

export interface RouterStatus {
  installed: boolean
  /** Playback endpoint the mix is rendered into (CABLE Input). */
  outputDeviceId: string | null
  outputLabel: string | null
  /** What users must pick as their microphone in Discord/Zoom/OBS. */
  micLabel: string
  /** The mix is actually being rendered into the cable right now. */
  live: boolean
}

/** Pushed ~30 times a second while the window is open. RMS levels, 0..1. */
export interface MeterFrame {
  mic: number
  master: number
  shared: number
  capture: number
  /** While autotune hears singing: the sung MIDI note (with a fraction) and
      the note it is pulled to. */
  tuning: { sung: number; note: number } | null
  /** 64 bar heights (0-255); present only while a spectrum is on screen. */
  spectrum?: number[]
}

export interface CaptureState {
  armed: boolean
  recording: boolean
  /** Epoch ms the manual recording started. */
  recordStartedAt: number | null
  /** A clip is waiting for the trim dialog. */
  pending: boolean
}

export interface UpdateInfo {
  version: string
  currentVersion: string
  notes: string | null
}

export interface UpdateProgress {
  phase: 'checking' | 'none' | 'downloading' | 'installing' | 'error'
  percent: number | null
  error: string | null
}

export interface ProcessInfo {
  pid: number
  name: string
}

/** State of system / per-app audio capture. (Named for the helper process
    older versions used; capture is built in now, so `available` is always true.) */
export interface SidecarStatus {
  running: boolean
  available: boolean
  mode: ShareMode | null
  pid: number | null
  error: string | null
}

export interface ToolStatus {
  ffmpeg: string | null
  ffprobe: string | null
  ytdlp: string | null
  deno: string | null
}

/** Progress of the automatic tool download that runs on first launch. */
export interface DepsProgress {
  /** Which tool is being worked on, or 'all' for the final summary event. */
  tool: 'ffmpeg' | 'yt-dlp' | 'deno' | 'all'
  phase: 'downloading' | 'installing' | 'done' | 'error'
  /** 0..1 while downloading, null when unknown. */
  percent: number | null
  error: string | null
}

export interface VoicemodScanResult {
  /** Sounds found in Voicemod's data folders that are not yet in the library. */
  found: number
}

/** One sound from the Voicemod Tuna community catalog. */
export interface CommunitySound {
  id: string
  title: string
  author: string
  category: string
  tags: string[]
  /** Direct CDN URL of the audio file (also used as originPath for dedupe). */
  mp3Url: string
  thumbnailUrl: string | null
  durationMs: number | null
  downloads: number
  likes: number
  explicit: boolean
}

export interface CommunityPage {
  total: number
  page: number
  lastPage: number
  items: CommunitySound[]
}

export const DEFAULT_SETTINGS: AppSettings = {
  theme: 'dark',
  accent: '#5b8def',
  padSize: 'md',
  inputDeviceId: null,
  outputDeviceId: null,
  monitorDeviceId: null,
  micGain: 1,
  clipGain: 0.9,
  sharedGain: 0.5,
  masterGain: 1,
  gateEnabled: true,
  gateThresholdDb: -50,
  noiseSuppression: true,
  monitorEnabled: false,
  voice: { enabled: false, voiceId: 'deep' },
  autotune: DEFAULT_AUTOTUNE,
  soundboardToMic: true,
  previewVolume: 1,
  share: { enabled: false, mode: 'system', pid: null, processName: null },
  capture: { source: 'shared', rollingSeconds: 30, clipSeconds: 10 },
  hotkeys: {
    clipThat: 'Control+Shift+C',
    recordToggle: 'Control+Shift+R',
    voiceToggle: null,
    autotuneToggle: null
  },
  routerKind: 'vbcable',
  setupComplete: false,
  launchOnStartup: false,
  closeToTray: true,
  autoCheckUpdates: true
}
