import { useApp } from '@/state/store'
import Meter from './Meter'

/** Always-visible proof that the virtual mic is live and carrying audio. */
export default function StatusBar(): JSX.Element {
  const { router, outputLive, settings, sidecar, depsProgress, lastError, update, setPage } =
    useApp()
  const live = !!router?.installed && outputLive

  return (
    <footer className="flex h-9 shrink-0 items-center gap-3 border-t border-line bg-raised px-4">
      <div className="flex items-center gap-1.5">
        <span
          className={`h-2 w-2 rounded-full ${live ? 'bg-ok' : 'bg-danger'}`}
          style={live ? { boxShadow: '0 0 6px var(--ok)' } : undefined}
        />
        <span className="text-[11px] font-medium text-ink-dim">
          {live
            ? `Virtual mic live — pick “${router?.micLabel}” in your apps`
            : router?.installed
              ? 'Virtual mic idle — output not attached'
              : 'VB-CABLE not installed'}
        </span>
      </div>
      <div className="w-40">
        <Meter source="master" />
      </div>
      <div className="ml-auto flex items-center gap-3 text-[11px] text-ink-faint">
        {lastError && <span className="max-w-[320px] truncate text-danger">{lastError}</span>}
        {update && (
          <button
            type="button"
            onClick={() => setPage('settings')}
            className="rounded-full border border-accent/50 bg-accent/10 px-2 py-0.5 font-medium text-ink transition-colors hover:bg-accent/20"
          >
            Update {update.version} available
          </button>
        )}
        {depsProgress && depsProgress.phase !== 'error' && (
          <span className="text-accent">
            setting up {depsProgress.tool}
            {depsProgress.phase === 'downloading' && depsProgress.percent != null
              ? ` ${Math.round(depsProgress.percent * 100)}%`
              : '…'}
          </span>
        )}
        {depsProgress?.phase === 'error' && (
          <span className="text-danger">couldn’t download {depsProgress.tool}</span>
        )}
        {settings.share.enabled && sidecar?.running && <span>sharing audio</span>}
        <span>48 kHz</span>
      </div>
    </footer>
  )
}
