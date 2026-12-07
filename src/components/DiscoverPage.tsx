import { useEffect, useRef, useState } from 'react'
import type { CommunitySound } from '@shared/types'
import { useApp } from '@/state/store'
import { engine } from '@/audio/engine'
import { Button, Slider } from './controls'

/** Browse and import sounds from the Voicemod Tuna community catalog. */
export default function DiscoverPage(): JSX.Element {
  const { library, setLibrary, settings, updateSettings, playingIds } = useApp()
  const [query, setQuery] = useState('')
  const [items, setItems] = useState<CommunitySound[]>([])
  const [total, setTotal] = useState(0)
  const [page, setPage] = useState(1)
  const [lastPage, setLastPage] = useState(1)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [addingId, setAddingId] = useState<string | null>(null)
  // The query the current result set belongs to (search box may have changed since).
  const loadedQuery = useRef('')

  const inLibrary = new Set(
    library.sounds.map((s) => s.originPath).filter((p): p is string => !!p)
  )

  const load = async (search: string, pageNum: number, append: boolean): Promise<void> => {
    setLoading(true)
    setError(null)
    try {
      const result = await window.patchbay.community.search(search, pageNum)
      loadedQuery.current = search
      setItems((prev) => (append ? [...prev, ...result.items] : result.items))
      setTotal(result.total)
      setPage(result.page)
      setLastPage(result.lastPage)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    void load('', 1, false)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const previewKey = (id: string): string => `tuna:${id}`
  // Playing state comes from the global engine set (store), so the play/stop
  // icon stays correct across page navigation instead of resetting on unmount.
  const isPreviewing = (id: string): boolean => playingIds.has(previewKey(id))

  const preview = async (sound: CommunitySound): Promise<void> => {
    if (isPreviewing(sound.id)) {
      engine.stopClip(previewKey(sound.id))
      return
    }
    try {
      // The engine downloads, caches and plays it (one preview at a time) on
      // the shared clip bus, so the "Through mic / Preview only" toggle decides
      // whether the call hears it — same as the soundboard.
      await window.patchbay.community.preview(sound.id, sound.mp3Url)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    }
  }

  const add = async (sound: CommunitySound): Promise<void> => {
    setAddingId(sound.id)
    setError(null)
    try {
      setLibrary(await window.patchbay.community.add(sound.title, sound.mp3Url, 'Community'))
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setAddingId(null)
    }
  }

  return (
    <div className="flex h-full flex-col p-6">
      <div className="mb-4 flex items-center justify-between gap-3">
        <div>
          <h1 className="text-base font-semibold tracking-tight">Discover</h1>
          <div className="mt-0.5 text-[11px] text-ink-faint">
            Community sounds from Voicemod Tuna
            {total > 0 && ` — ${total.toLocaleString()}${total >= 10000 ? '+' : ''} results`}
          </div>
        </div>
        <div className="flex items-center gap-3">
          <button
            type="button"
            onClick={() => void updateSettings({ soundboardToMic: !settings.soundboardToMic })}
            title={
              settings.soundboardToMic
                ? 'Previews play into your mic so the call hears them. Click to preview to yourself only.'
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
          <div
            className="flex items-center gap-2"
            title="Preview volume — only affects sounds you audition here, not your saved pads"
          >
            <svg viewBox="0 0 16 16" className="h-3.5 w-3.5 shrink-0 text-ink-faint" fill="currentColor">
              <path d="M8 2.5 4.8 5H2.5v6h2.3L8 13.5zM11 5.5a3.5 3.5 0 0 1 0 5M12.8 3.5a6 6 0 0 1 0 9" stroke="currentColor" strokeWidth="1.2" fill="none" />
            </svg>
            <Slider
              value={settings.previewVolume}
              max={1.5}
              className="w-24"
              onChange={(v) => void updateSettings({ previewVolume: v })}
            />
            <span className="w-8 text-right text-[11px] tabular-nums text-ink-faint">
              {Math.round(settings.previewVolume * 100)}%
            </span>
          </div>
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => e.key === 'Enter' && void load(query, 1, false)}
            placeholder="Search community sounds"
            className="w-64 rounded-md border border-line bg-raised px-2.5 py-1.5 text-[13px] outline-none placeholder:text-ink-faint focus:border-accent"
          />
          <Button onClick={() => void load(query, 1, false)} disabled={loading}>
            Search
          </Button>
        </div>
      </div>

      {error && <div className="mb-3 text-[11px] text-danger">{error}</div>}

      <div className="min-h-0 flex-1 overflow-y-auto pr-1">
        {items.length === 0 && !loading ? (
          <div className="flex h-full items-center justify-center text-sm text-ink-dim">
            {error ? 'Could not reach the community catalog.' : 'No sounds found.'}
          </div>
        ) : (
          <div className="grid grid-cols-[repeat(auto-fill,minmax(230px,1fr))] gap-2.5">
            {items.map((sound) => {
              const added = inLibrary.has(sound.mp3Url)
              const previewing = isPreviewing(sound.id)
              return (
                <div
                  key={sound.id}
                  className="flex items-center gap-2.5 rounded-lg border border-line bg-raised p-2.5"
                >
                  <button
                    onClick={() => void preview(sound)}
                    aria-label={previewing ? 'Stop preview' : 'Preview'}
                    className={`flex h-9 w-9 shrink-0 items-center justify-center rounded-full border transition-colors ${
                      previewing
                        ? 'border-accent text-accent'
                        : 'border-line bg-overlay text-ink-dim hover:border-line-strong hover:text-ink'
                    }`}
                  >
                    {previewing ? (
                      <svg viewBox="0 0 12 12" className="h-3 w-3" fill="currentColor">
                        <rect x="2" y="2" width="8" height="8" rx="1" />
                      </svg>
                    ) : (
                      <svg viewBox="0 0 12 12" className="h-3 w-3" fill="currentColor">
                        <path d="M3.2 1.8a.7.7 0 0 1 1.06-.6l6.2 3.7a.7.7 0 0 1 0 1.2l-6.2 3.7a.7.7 0 0 1-1.06-.6z" />
                      </svg>
                    )}
                  </button>
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-[13px] font-medium leading-tight" title={sound.title}>
                      {sound.title}
                      {sound.explicit && (
                        <span className="ml-1.5 rounded border border-line px-1 text-[9px] uppercase text-ink-faint">
                          18+
                        </span>
                      )}
                    </div>
                    <div className="mt-0.5 truncate text-[10px] text-ink-faint">
                      by {sound.author} · {sound.downloads.toLocaleString()} downloads
                    </div>
                  </div>
                  <Button
                    variant={added ? 'ghost' : 'default'}
                    disabled={added || addingId === sound.id}
                    onClick={() => void add(sound)}
                    className="shrink-0 !px-2"
                  >
                    {added ? '✓' : addingId === sound.id ? '…' : '+ Add'}
                  </Button>
                </div>
              )
            })}
          </div>
        )}
        {items.length > 0 && page < lastPage && (
          <div className="flex justify-center py-4">
            <Button onClick={() => void load(loadedQuery.current, page + 1, true)} disabled={loading}>
              {loading ? 'Loading…' : 'Load more'}
            </Button>
          </div>
        )}
      </div>

      <div className="mt-3 border-t border-line pt-2 text-[11px] text-ink-faint">
        Sounds are community uploads on Voicemod Tuna. Added sounds land in the “Community” folder
        on your soundboard.
      </div>
    </div>
  )
}
