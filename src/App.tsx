import { useEffect } from 'react'
import { AnimatePresence, motion } from 'framer-motion'
import { useApp } from '@/state/store'
import Sidebar from '@/components/Sidebar'
import StatusBar from '@/components/StatusBar'
import SoundboardPage from '@/components/SoundboardPage'
import DiscoverPage from '@/components/DiscoverPage'
import CapturePage from '@/components/CapturePage'
import VoicesPage from '@/components/VoicesPage'
import MicPage from '@/components/MicPage'
import SettingsPage from '@/components/SettingsPage'
import SetupWizard from '@/components/SetupWizard'
import TrimModal from '@/components/TrimModal'
import ErrorBoundary from '@/components/ErrorBoundary'

export default function App(): JSX.Element {
  const { ready, page, settings, init, showWizard, pendingClip, setPendingClip } = useApp()

  useEffect(() => {
    void init()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(() => {
    document.documentElement.dataset.theme = settings.theme
    document.documentElement.style.setProperty('--accent', settings.accent)
  }, [settings.theme, settings.accent])

  if (!ready) {
    return (
      <div className="flex h-full items-center justify-center text-ink-faint text-sm">
        Starting audio engine…
      </div>
    )
  }

  return (
    <div className="flex h-full flex-col">
      <div className="flex min-h-0 flex-1">
        <Sidebar />
        <main className="relative min-w-0 flex-1 overflow-y-auto">
          {/* No AnimatePresence mode="wait" here: interrupting an exit
              animation with another page switch can leave it rendering NO
              child at all (blank main area). A keyed motion.div still plays
              the enter animation on every switch with nothing to get stuck. */}
          <ErrorBoundary key={page}>
            <motion.div
              key={page}
              initial={{ opacity: 0, y: 6 }}
              animate={{ opacity: 1, y: 0 }}
              transition={{ type: 'spring', stiffness: 380, damping: 32, mass: 0.7 }}
              className="h-full"
            >
              {page === 'soundboard' && <SoundboardPage />}
              {page === 'discover' && <DiscoverPage />}
              {page === 'capture' && <CapturePage />}
              {page === 'voices' && <VoicesPage />}
              {page === 'mic' && <MicPage />}
              {page === 'settings' && <SettingsPage />}
            </motion.div>
          </ErrorBoundary>
        </main>
      </div>
      <StatusBar />
      <AnimatePresence>{showWizard && <SetupWizard />}</AnimatePresence>
      {/* Rendered at app level so a hotkey-grabbed clip pops up from any page. */}
      <AnimatePresence>
        {pendingClip && <TrimModal clip={pendingClip} onClose={() => setPendingClip(null)} />}
      </AnimatePresence>
    </div>
  )
}
