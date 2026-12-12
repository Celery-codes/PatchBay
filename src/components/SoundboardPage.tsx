import { useEffect, useRef, useState } from 'react'
import { AnimatePresence, motion } from 'framer-motion'
import type { Sound } from '@shared/types'
import { useApp } from '@/state/store'
import Pad from './Pad'
import PadEditor from './PadEditor'
import ShareSounds from './ShareSounds'
import { Button } from './controls'

export default function SoundboardPage(): JSX.Element {
  const {
    library,
    setLibrary,
    activeFolder,
    setActiveFolder,
    search,
    setSearch,
    stopAll,
    tools,
    settings,
    updateSettings
  } = useApp()
  const [editing, setEditing] = useState<Sound | null>(null)
  const [dragOver, setDragOver] = useState(false)
  const [url, setUrl] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [addingFolder, setAddingFolder] = useState(false)
  const [folderName, setFolderName] = useState('')
  const [notice, setNotice] = useState<string | null>(null)
  const [sharing, setSharing] = useState(false)

  const targetFolder = activeFolder === 'All' ? library.folders[0] : activeFolder

  const visible = library.sounds.filter(
    (s) =>
      (activeFolder === 'All' || s.folder === activeFolder) &&
      (!search || s.name.toLowerCase().includes(search.toLowerCase()))
  )

  /** Audio files and sound packs a friend shared, picked or dropped. */
  const importPaths = async (paths: string[]): Promise<void> => {
    if (paths.length === 0) return
    setBusy(true)
    setError(null)
    setNotice(null)
    try {
      const result = await window.patchbay.library.importFiles(paths, targetFolder)
      setLibrary(result.library)
      setNotice(result.notice)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  const importPicked = async (): Promise<void> =>
    importPaths(await window.patchbay.dialog.pickAudio())

  // Files dragged in from Explorer arrive as a native event carrying real
  // paths. The ref keeps the handler pointed at the current target folder.
  const dropHandler = useRef(importPaths)
  dropHandler.current = importPaths
  useEffect(
    () =>
      window.patchbay.onFileDrop((e) => {
        setDragOver(e.type === 'enter')
        if (e.type === 'drop') void dropHandler.current(e.paths)
      }),
    []
  )

  const importFromUrl = async (): Promise<void> => {
    if (!url.trim()) return
    setBusy(true)
    setError(null)
    try {
      setLibrary(await window.patchbay.library.importUrl(url.trim(), targetFolder))
      setUrl('')
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  const importVoicemod = async (): Promise<void> => {
    setBusy(true)
    setNotice(null)
    setError(null)
    try {
      const scan = await window.patchbay.library.scanVoicemod()
      if (scan.found === 0) {
        setNotice('No new Voicemod sounds found on this PC.')
        return
      }
      const { library: lib, imported } = await window.patchbay.library.importVoicemod()
      setLibrary(lib)
      setActiveFolder('Voicemod')
      setNotice(
        `Imported ${imported} sound${imported === 1 ? '' : 's'} from Voicemod. ` +
          'Voicemod keeps names in the cloud, so unnamed clips are labeled by date — rename them as you go.'
      )
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  const commitFolder = async (): Promise<void> => {
    const name = folderName.trim()
    setAddingFolder(false)
    setFolderName('')
    if (name) setLibrary(await window.patchbay.library.addFolder(name))
  }

  return (
    <div className="flex h-full flex-col p-6">
      <div className="mb-4 flex items-center justify-between gap-3">
        <h1 className="text-base font-semibold tracking-tight">Soundboard</h1>
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => void updateSettings({ soundboardToMic: !settings.soundboardToMic })}
            title={
              settings.soundboardToMic
                ? 'Sounds play into your mic so the call hears them. Click to preview to yourself only.'
                : 'Preview only — sounds play to you, not into the call. Click to send them through your mic.'
            }
            className={`flex items-center gap-1.5 rounded-md border px-2.5 py-1.5 text-[12px] font-medium transition-colors ${
              settings.soundboardToMic
                ? 'border-accent/50 bg-accent/10 text-ink'
                : 'border-line bg-overlay text-ink-dim'
            }`}
          >
            <span
              className={`h-1.5 w-1.5 rounded-full ${
                settings.soundboardToMic ? 'bg-accent' : 'bg-ink-faint'
              }`}
            />
            {settings.soundboardToMic ? 'Through mic' : 'Preview only'}
          </button>
          <input
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="Search sounds"
            className="w-48 rounded-md border border-line bg-raised px-2.5 py-1.5 text-[13px] outline-none placeholder:text-ink-faint focus:border-accent"
          />
          <Button onClick={() => void importPicked()} disabled={busy}>
            Import
          </Button>
          <Button variant="ghost" onClick={() => void importVoicemod()} disabled={busy}>
            From Voicemod
          </Button>
          <div className="relative">
            <Button
              variant="ghost"
              onClick={() => setSharing((v) => !v)}
              disabled={visible.length === 0}
            >
              Share
            </Button>
            {sharing && visible.length > 0 && (
              <>
                <div className="fixed inset-0 z-10" onClick={() => setSharing(false)} />
                <div className="absolute right-0 top-full z-20 mt-1.5 w-[300px] rounded-lg border border-line bg-raised p-3 shadow-2xl">
                  <div className="mb-2 text-xs font-medium">
                    {visible.length === 1
                      ? `Share “${visible[0].name}”`
                      : `Share ${visible.length} sounds${
                          activeFolder === 'All' ? '' : ` from “${activeFolder}”`
                        }`}
                  </div>
                  <ShareSounds
                    ids={visible.map((s) => s.id)}
                    name={
                      visible.length === 1
                        ? visible[0].name
                        : activeFolder === 'All'
                          ? 'My sounds'
                          : activeFolder
                    }
                    keepFolders={visible.length > 1}
                  />
                </div>
              </>
            )}
          </div>
          <Button variant="ghost" onClick={stopAll}>
            Stop all
          </Button>
        </div>
      </div>

      <div className="mb-4 flex items-center gap-1.5 overflow-x-auto">
        {['All', ...library.folders].map((f) => (
          <button
            key={f}
            onClick={() => setActiveFolder(f)}
            className={`rounded-full px-3 py-1 text-xs font-medium transition-colors ${
              activeFolder === f
                ? 'bg-accent text-white'
                : 'bg-raised text-ink-dim hover:text-ink border border-line'
            }`}
          >
            {f}
          </button>
        ))}
        {addingFolder ? (
          <input
            autoFocus
            value={folderName}
            onChange={(e) => setFolderName(e.target.value)}
            onBlur={() => void commitFolder()}
            onKeyDown={(e) => {
              if (e.key === 'Enter') void commitFolder()
              if (e.key === 'Escape') {
                setAddingFolder(false)
                setFolderName('')
              }
            }}
            placeholder="Folder name"
            className="w-28 rounded-full border border-line bg-raised px-3 py-1 text-xs outline-none focus:border-accent"
          />
        ) : (
          <button
            onClick={() => setAddingFolder(true)}
            className="rounded-full border border-dashed border-line-strong px-2.5 py-1 text-xs text-ink-faint hover:text-ink"
          >
            +
          </button>
        )}
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto pr-1">
        {visible.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center gap-2 text-center">
            <div className="text-sm text-ink-dim">No sounds here yet</div>
            <div className="text-xs text-ink-faint">
              Drag audio files or a friend’s sound pack anywhere on this page, or use Import.
            </div>
          </div>
        ) : (
          <div className="grid grid-cols-[repeat(auto-fill,minmax(150px,1fr))] gap-2.5">
            {visible.map((sound) => (
              <Pad key={sound.id} sound={sound} onEdit={setEditing} />
            ))}
          </div>
        )}
      </div>

      <div className="mt-4 border-t border-line pt-3">
        <div className="flex gap-2">
          <input
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder={
              tools?.ytdlp
                ? 'Paste a link to audio you have rights to import'
                : 'URL import is downloading its tools — one moment…'
            }
            disabled={!tools?.ytdlp || busy}
            className="flex-1 rounded-md border border-line bg-raised px-2.5 py-1.5 text-[13px] outline-none placeholder:text-ink-faint focus:border-accent disabled:opacity-50"
            onKeyDown={(e) => e.key === 'Enter' && void importFromUrl()}
          />
          <Button onClick={() => void importFromUrl()} disabled={!tools?.ytdlp || busy || !url.trim()}>
            {busy ? 'Working…' : 'Fetch'}
          </Button>
        </div>
        {error && <div className="mt-1.5 text-[11px] text-danger">{error}</div>}
        {notice && <div className="mt-1.5 text-[11px] text-ink-dim">{notice}</div>}
        <div className="mt-1.5 text-[11px] text-ink-faint">
          You are responsible for having the rights to any audio you import.
        </div>
      </div>

      <AnimatePresence>
        {dragOver && (
          <motion.div
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            className="pointer-events-none fixed inset-0 z-30 flex items-center justify-center bg-black/40"
          >
            <div className="rounded-xl border-2 border-dashed border-accent bg-raised px-8 py-6 text-sm font-medium">
              Drop to import into “{targetFolder}”
            </div>
          </motion.div>
        )}
        {editing && <PadEditor sound={editing} onClose={() => setEditing(null)} />}
      </AnimatePresence>
    </div>
  )
}
