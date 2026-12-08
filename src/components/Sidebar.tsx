import { motion } from 'framer-motion'
import { useApp, Page } from '@/state/store'
import Logo from './Logo'

const items: { id: Page; label: string; icon: JSX.Element }[] = [
  {
    id: 'soundboard',
    label: 'Soundboard',
    icon: (
      <svg viewBox="0 0 16 16" className="h-4 w-4" fill="currentColor">
        <rect x="1" y="1" width="6" height="6" rx="1.5" />
        <rect x="9" y="1" width="6" height="6" rx="1.5" opacity="0.55" />
        <rect x="1" y="9" width="6" height="6" rx="1.5" opacity="0.55" />
        <rect x="9" y="9" width="6" height="6" rx="1.5" />
      </svg>
    )
  },
  {
    id: 'discover',
    label: 'Discover',
    icon: (
      <svg viewBox="0 0 16 16" className="h-4 w-4" fill="none" stroke="currentColor" strokeWidth="1.5">
        <circle cx="8" cy="8" r="6.2" />
        <path d="M10.5 5.5 9 9l-3.5 1.5L7 7z" fill="currentColor" stroke="none" />
      </svg>
    )
  },
  {
    id: 'capture',
    label: 'Capture',
    icon: (
      <svg viewBox="0 0 16 16" className="h-4 w-4" fill="currentColor">
        <circle cx="8" cy="8" r="6.2" fill="none" stroke="currentColor" strokeWidth="1.5" />
        <circle cx="8" cy="8" r="3" />
      </svg>
    )
  },
  {
    id: 'voices',
    label: 'Voices',
    icon: (
      <svg viewBox="0 0 16 16" className="h-4 w-4" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
        <path d="M2 6.5v3M5 4v8M8 1.5v13M11 4v8M14 6.5v3" />
      </svg>
    )
  },
  {
    id: 'mic',
    label: 'Mic',
    icon: (
      <svg viewBox="0 0 16 16" className="h-4 w-4" fill="currentColor">
        <rect x="6" y="1" width="4" height="8" rx="2" />
        <path d="M3.5 7.5a4.5 4.5 0 0 0 9 0h-1.3a3.2 3.2 0 0 1-6.4 0z" />
        <rect x="7.3" y="12" width="1.4" height="3" />
      </svg>
    )
  },
  {
    id: 'settings',
    label: 'Settings',
    icon: (
      <svg viewBox="0 0 16 16" className="h-4 w-4" fill="none" stroke="currentColor" strokeWidth="1.5">
        <circle cx="8" cy="8" r="2.4" />
        <path d="M8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2M3.4 3.4l1.4 1.4M11.2 11.2l1.4 1.4M12.6 3.4l-1.4 1.4M4.8 11.2l-1.4 1.4" />
      </svg>
    )
  }
]

export default function Sidebar(): JSX.Element {
  const { page, setPage } = useApp()
  return (
    <nav className="flex w-52 shrink-0 flex-col border-r border-line bg-raised">
      <div className="flex items-center gap-2.5 px-5 pb-5 pt-6">
        <Logo size={30} />
        <div>
          <div className="text-[15px] font-semibold tracking-tight">PatchBay</div>
          <div className="mt-0.5 text-[11px] text-ink-faint">virtual microphone</div>
        </div>
      </div>
      <div className="flex flex-col gap-0.5 px-2.5">
        {items.map((item) => {
          const active = page === item.id
          return (
            <button
              key={item.id}
              onClick={() => setPage(item.id)}
              className={`relative flex items-center gap-2.5 rounded-md px-3 py-2 text-[13px] transition-colors ${
                active ? 'text-ink' : 'text-ink-dim hover:text-ink'
              }`}
            >
              {active && (
                <motion.div
                  layoutId="nav-active"
                  className="absolute inset-0 rounded-md bg-overlay"
                  transition={{ type: 'spring', stiffness: 500, damping: 38 }}
                />
              )}
              <span className={`relative ${active ? 'text-accent' : ''}`}>{item.icon}</span>
              <span className="relative">{item.label}</span>
            </button>
          )
        })}
      </div>
    </nav>
  )
}
