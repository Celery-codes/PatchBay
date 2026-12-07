import { useEffect, useRef } from 'react'
import { engine } from '@/audio/engine'

/** Live mic spectrum, drawn on canvas at display refresh rate. */
export default function Spectrum({ height = 96 }: { height?: number }): JSX.Element {
  const canvasRef = useRef<HTMLCanvasElement>(null)

  useEffect(() => {
    const canvas = canvasRef.current!
    const ctx = canvas.getContext('2d')!
    // The native engine sends the 64 bar heights ready-made.
    const bars = 64
    const data = new Uint8Array(bars)
    const release = engine.retainSpectrum()
    let raf = 0

    const draw = (): void => {
      const dpr = window.devicePixelRatio || 1
      const w = canvas.clientWidth
      const h = canvas.clientHeight
      if (canvas.width !== w * dpr) {
        canvas.width = w * dpr
        canvas.height = h * dpr
      }
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
      ctx.clearRect(0, 0, w, h)
      engine.getMicSpectrum(data)

      const accent = getComputedStyle(document.documentElement).getPropertyValue('--accent').trim()
      const bw = w / bars
      for (let i = 0; i < bars; i++) {
        const v = data[i] / 255
        const bh = Math.max(1.5, v * h)
        ctx.globalAlpha = 0.25 + v * 0.75
        ctx.fillStyle = accent
        ctx.beginPath()
        ctx.roundRect(i * bw + 1, h - bh, bw - 2, bh, 1.5)
        ctx.fill()
      }
      ctx.globalAlpha = 1
      raf = requestAnimationFrame(draw)
    }
    raf = requestAnimationFrame(draw)
    return () => {
      cancelAnimationFrame(raf)
      release()
    }
  }, [])

  return <canvas ref={canvasRef} style={{ height }} className="w-full" />
}
