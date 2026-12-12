import { useEffect, useState } from 'react'
import { api } from '@/api'
import { Button } from './controls'

/** Uploads above this need a paid plan in most chat apps (Discord: 10 MB). */
const CHAT_LIMIT_BYTES = 10 * 1024 * 1024

const size = (bytes: number): string =>
  bytes >= 1024 * 1024
    ? `${(bytes / 1024 / 1024).toFixed(1)} MB`
    : `${Math.max(1, Math.round(bytes / 1024))} KB`

type Result =
  | { kind: 'done'; to: 'clipboard' | 'file'; sounds: number; bytes: number; fileName: string }
  | { kind: 'error'; message: string }

/** Two ways to hand sounds to a friend as one `.pbsounds` file: copied, ready
    to paste into a chat, or saved to disk. */
export default function ShareSounds({
  ids,
  name,
  keepFolders
}: {
  ids: string[]
  /** What the file (and the pack) is called. */
  name: string
  /** Recreate the sounds' folders on the friend's side. */
  keepFolders: boolean
}): JSX.Element {
  const [busy, setBusy] = useState<'clipboard' | 'file' | null>(null)
  const [result, setResult] = useState<Result | null>(null)

  // Feedback belongs to one selection of sounds.
  const key = ids.join(',')
  useEffect(() => setResult(null), [key])

  const share = async (to: 'clipboard' | 'file'): Promise<void> => {
    setBusy(to)
    setResult(null)
    try {
      const shared = await api.library.share(ids, name, keepFolders, to)
      if (shared) setResult({ kind: 'done', to, ...shared })
    } catch (err) {
      setResult({ kind: 'error', message: err instanceof Error ? err.message : String(err) })
    } finally {
      setBusy(null)
    }
  }

  return (
    <div>
      <div className="flex gap-2">
        <Button onClick={() => void share('clipboard')} disabled={busy !== null}>
          {busy === 'clipboard' ? 'Packing…' : 'Copy to paste in a chat'}
        </Button>
        <Button variant="ghost" onClick={() => void share('file')} disabled={busy !== null}>
          {busy === 'file' ? 'Saving…' : 'Save file…'}
        </Button>
      </div>
      {result?.kind === 'error' && (
        <div className="mt-1.5 text-[11px] text-danger">{result.message}</div>
      )}
      {result?.kind === 'done' && (
        <div className="mt-1.5 text-[11px] text-ink-dim">
          {result.to === 'clipboard'
            ? `Copied ${result.fileName} (${size(result.bytes)}). Paste it into a chat with Ctrl+V. `
            : `Saved ${result.fileName} (${size(result.bytes)}). Send it to a friend. `}
          They drag the file onto their PatchBay soundboard.
          {result.bytes > CHAT_LIMIT_BYTES && (
            <span className="text-ink-faint">
              {' '}
              It is over 10 MB, which Discord won’t upload without Nitro: share fewer sounds at a
              time.
            </span>
          )}
        </div>
      )}
    </div>
  )
}
