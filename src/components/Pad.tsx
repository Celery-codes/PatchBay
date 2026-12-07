import { CSSProperties, useRef } from 'react'
import { motion, useAnimationControls, type MotionStyle } from 'framer-motion'
import type { Sound } from '@shared/types'
import { useApp } from '@/state/store'
import { engine } from '@/audio/engine'

const sizeClass = { sm: 'h-20', md: 'h-28', lg: 'h-36' }

export default function Pad({
  sound,
  onEdit
}: {
  sound: Sound
  onEdit: (s: Sound) => void
}): JSX.Element {
  const { settings, playingIds, triggerPad } = useApp()
  const playing = playingIds.has(sound.id)
  const controls = useAnimationControls()
  const holdActive = useRef(false)

  const ripple = (): void => {
    void controls.start({
      scale: [1, 0.96, 1],
      transition: { type: 'spring', stiffness: 600, damping: 22 }
    })
  }

  const accent = sound.color ?? 'var(--accent)'

  // A chosen color tints the whole card (not just the status dot), mixed with
  // the surface color so text stays readable in both themes.
  const cardStyle: CSSProperties = {}
  if (sound.color) {
    cardStyle.background = `color-mix(in srgb, ${sound.color} 22%, var(--bg-raised))`
    cardStyle.borderColor = `color-mix(in srgb, ${sound.color} 50%, var(--border))`
  }
  if (playing) cardStyle.boxShadow = `inset 0 0 0 1.5px ${accent}`

  return (
    <motion.button
      animate={controls}
      onContextMenu={(e) => {
        e.preventDefault()
        onEdit(sound)
      }}
      onPointerDown={(e) => {
        if (e.button !== 0) return
        ripple()
        if (sound.mode === 'hold') {
          holdActive.current = true
          void triggerPad(sound, 'down')
        }
      }}
      onPointerUp={() => {
        if (sound.mode === 'hold' && holdActive.current) {
          holdActive.current = false
          void triggerPad(sound, 'up')
        }
      }}
      onPointerLeave={() => {
        if (sound.mode === 'hold' && holdActive.current) {
          holdActive.current = false
          void triggerPad(sound, 'up')
        }
      }}
      onClick={() => {
        if (sound.mode !== 'hold') void triggerPad(sound)
      }}
      className={`group relative flex ${sizeClass[settings.padSize]} flex-col justify-between overflow-hidden rounded-lg border bg-raised p-3 text-left transition-colors ${
        sound.color
          ? ''
          : playing
            ? 'border-transparent'
            : 'border-line hover:border-line-strong'
      }`}
      style={Object.keys(cardStyle).length ? (cardStyle as MotionStyle) : undefined}
    >
      <div className="flex items-start justify-between gap-2">
        <span
          className="mt-0.5 h-2 w-2 shrink-0 rounded-full"
          style={{ background: accent, opacity: playing ? 1 : 0.45 }}
        />
        {sound.hotkey && (
          <span className="rounded border border-line bg-overlay px-1.5 py-0.5 text-[10px] text-ink-faint">
            {sound.hotkey.replaceAll('Control', 'Ctrl')}
          </span>
        )}
      </div>
      <div className="flex items-end justify-between gap-2">
        <div className="min-w-0">
          <div className="truncate text-[13px] font-medium leading-tight">
            {sound.icon && <span className="mr-1.5">{sound.icon}</span>}
            {sound.name}
          </div>
          <div className="mt-0.5 flex items-center gap-1.5 text-[10px] uppercase tracking-wide text-ink-faint">
            <span>{sound.mode === 'oneshot' ? 'one-shot' : sound.mode}</span>
            {playing && (
              <motion.span
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                className="font-semibold"
                style={{ color: accent }}
              >
                playing
              </motion.span>
            )}
          </div>
        </div>
        {/* Pad root is already a <button>, so the play control is a span. */}
        <span
          role="button"
          aria-label={playing ? 'Stop' : 'Play'}
          onPointerDown={(e) => e.stopPropagation()}
          onPointerUp={(e) => e.stopPropagation()}
          onClick={(e) => {
            e.stopPropagation()
            ripple()
            // The button is play/stop, unlike the pad surface (which retriggers).
            if (playing) engine.stopClip(sound.id)
            else void triggerPad(sound)
          }}
          className="flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-full border border-line bg-overlay text-ink-dim transition-colors hover:text-ink hover:border-line-strong"
          style={playing ? { color: accent, borderColor: accent } : undefined}
        >
          {playing ? (
            <svg viewBox="0 0 12 12" className="h-3 w-3" fill="currentColor">
              <rect x="2" y="2" width="8" height="8" rx="1" />
            </svg>
          ) : (
            <svg viewBox="0 0 12 12" className="h-3 w-3" fill="currentColor">
              <path d="M3.2 1.8a.7.7 0 0 1 1.06-.6l6.2 3.7a.7.7 0 0 1 0 1.2l-6.2 3.7a.7.7 0 0 1-1.06-.6z" />
            </svg>
          )}
        </span>
      </div>
      {playing && (
        <motion.div
          layoutId={`pulse-${sound.id}`}
          className="pointer-events-none absolute inset-x-0 bottom-0 h-0.5"
          style={{ background: accent }}
          initial={{ scaleX: 0 }}
          animate={{ scaleX: 1 }}
          transition={{ type: 'spring', stiffness: 200, damping: 30 }}
        />
      )}
    </motion.button>
  )
}
