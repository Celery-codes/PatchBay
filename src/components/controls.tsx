// Small shared form controls, kept deliberately quiet visually.

import { ReactNode } from 'react'
import { motion } from 'framer-motion'

export function Toggle({
  checked,
  onChange,
  disabled
}: {
  checked: boolean
  onChange: (v: boolean) => void
  disabled?: boolean
}): JSX.Element {
  return (
    <button
      role="switch"
      aria-checked={checked}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative h-5 w-9 shrink-0 rounded-full transition-colors ${
        checked ? 'bg-accent' : 'bg-line-strong'
      } ${disabled ? 'opacity-40' : ''}`}
    >
      <motion.span
        layout
        transition={{ type: 'spring', stiffness: 600, damping: 34 }}
        className="absolute top-0.5 h-4 w-4 rounded-full bg-white shadow"
        style={{ left: checked ? 'calc(100% - 18px)' : '2px' }}
      />
    </button>
  )
}

export function Slider({
  value,
  onChange,
  min = 0,
  max = 1,
  step = 0.01,
  className = ''
}: {
  value: number
  onChange: (v: number) => void
  min?: number
  max?: number
  step?: number
  className?: string
}): JSX.Element {
  return (
    <input
      type="range"
      min={min}
      max={max}
      step={step}
      value={value}
      onChange={(e) => onChange(parseFloat(e.target.value))}
      className={`w-full ${className}`}
    />
  )
}

export function Field({ label, children, hint }: { label: string; children: ReactNode; hint?: string }): JSX.Element {
  return (
    <label className="block">
      <div className="mb-1.5 text-xs font-medium text-ink-dim">{label}</div>
      {children}
      {hint && <div className="mt-1 text-[11px] text-ink-faint">{hint}</div>}
    </label>
  )
}

export function Select({
  value,
  onChange,
  options
}: {
  value: string
  onChange: (v: string) => void
  options: { value: string; label: string }[]
}): JSX.Element {
  return (
    <select
      value={value}
      onChange={(e) => onChange(e.target.value)}
      className="w-full rounded-md border border-line bg-overlay px-2.5 py-1.5 text-[13px] text-ink outline-none focus:border-accent"
    >
      {options.map((o) => (
        <option key={o.value} value={o.value}>
          {o.label}
        </option>
      ))}
    </select>
  )
}

export function Button({
  children,
  onClick,
  variant = 'default',
  disabled,
  className = ''
}: {
  children: ReactNode
  onClick?: () => void
  variant?: 'default' | 'primary' | 'danger' | 'ghost'
  disabled?: boolean
  className?: string
}): JSX.Element {
  const styles = {
    default: 'border border-line bg-overlay text-ink hover:border-line-strong',
    primary: 'bg-accent text-white hover:opacity-90',
    danger: 'border border-line bg-overlay text-danger hover:border-danger/50',
    ghost: 'text-ink-dim hover:text-ink'
  }[variant]
  return (
    <motion.button
      whileTap={{ scale: 0.97 }}
      transition={{ type: 'spring', stiffness: 600, damping: 30 }}
      onClick={onClick}
      disabled={disabled}
      className={`rounded-md px-3 py-1.5 text-[13px] font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-40 ${styles} ${className}`}
    >
      {children}
    </motion.button>
  )
}

/** Captures a key combo as "Control+Shift+K". Keys are named by physical
    position (W3C `code`), which is what the native global-hotkey parser reads —
    so Shift+1 is "Shift+1", never "Shift+!". */
export function HotkeyInput({
  value,
  onChange
}: {
  value: string | null
  onChange: (v: string | null) => void
}): JSX.Element {
  return (
    <div className="flex gap-1.5">
      <input
        readOnly
        value={value ?? ''}
        placeholder="Click, then press keys"
        onKeyDown={(e) => {
          e.preventDefault()
          if (e.key === 'Escape') return onChange(null)
          const mods: string[] = []
          if (e.ctrlKey) mods.push('Control')
          if (e.altKey) mods.push('Alt')
          if (e.shiftKey) mods.push('Shift')
          if (e.metaKey) mods.push('Super')
          if (['Control', 'Alt', 'Shift', 'Meta'].includes(e.key) || !e.code) return
          const key = e.code.replace(/^Key(?=[A-Z]$)/, '').replace(/^Digit(?=\d$)/, '')
          onChange([...mods, key].join('+'))
        }}
        className="w-full rounded-md border border-line bg-overlay px-2.5 py-1.5 text-[13px] outline-none focus:border-accent"
      />
      {value && (
        <Button variant="ghost" onClick={() => onChange(null)}>
          ✕
        </Button>
      )}
    </div>
  )
}
