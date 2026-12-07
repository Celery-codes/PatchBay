import { useEffect, useRef } from 'react'
import { engine } from '@/audio/engine'

/** Smooth VU bar driven by rAF, mapped roughly to dBFS for useful resolution. */
export function levelToPct(rms: number): number {
  if (rms <= 0.00001) return 0
  const db = 20 * Math.log10(rms)
  return Math.max(0, Math.min(1, (db + 60) / 60)) * 100
}

export default function Meter({
  source,
  className = ''
}: {
  source: 'mic' | 'master' | 'shared'
  className?: string
}): JSX.Element {
  const fillRef = useRef<HTMLDivElement>(null)
  const peakRef = useRef<HTMLDivElement>(null)
  const peakHold = useRef(0)

  useEffect(() => {
    let raf = 0
    let displayed = 0
    const tick = (): void => {
      const levels = engine.getLevels()
      const target = levelToPct(levels[source])
      // Fast attack, slow decay — classic VU ballistics.
      displayed = target > displayed ? target : displayed * 0.92
      peakHold.current = Math.max(target, peakHold.current * 0.985)
      if (fillRef.current) {
        fillRef.current.style.width = `${displayed}%`
        fillRef.current.style.background =
          displayed > 92 ? 'var(--danger)' : displayed > 78 ? 'var(--warn)' : 'var(--accent)'
      }
      if (peakRef.current) peakRef.current.style.left = `calc(${peakHold.current}% - 1px)`
      raf = requestAnimationFrame(tick)
    }
    raf = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(raf)
  }, [source])

  return (
    <div className={`relative h-1.5 overflow-hidden rounded-full bg-line ${className}`}>
      <div ref={fillRef} className="h-full rounded-full" style={{ width: 0 }} />
      <div ref={peakRef} className="absolute top-0 h-full w-0.5 bg-ink-dim" style={{ left: 0 }} />
    </div>
  )
}
