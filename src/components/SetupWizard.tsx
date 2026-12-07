import { useEffect, useState } from 'react'
import { AnimatePresence, motion } from 'framer-motion'
import { useApp } from '@/state/store'
import { isCableEndpoint } from '@/audio/router'
import { useDevices } from './MicPage'
import Meter from './Meter'
import { Button, Field, Select } from './controls'

const APP_GUIDES: { app: string; steps: string }[] = [
  {
    app: 'Discord',
    steps:
      'User Settings → Voice & Video → Input Device → “CABLE Output (VB-Audio Virtual Cable)”. ' +
      'Then set Noise Suppression to None and turn off automatic input sensitivity (slider all the ' +
      'way left) — both are on by default and silently eat short soundboard sounds.'
  },
  {
    app: 'Zoom',
    steps: 'Settings → Audio → Microphone → “CABLE Output (VB-Audio Virtual Cable)”.'
  },
  {
    app: 'OBS',
    steps: 'Settings → Audio → Mic/Auxiliary Audio → “CABLE Output”, or add an Audio Input Capture source.'
  },
  {
    app: 'Games / other apps',
    steps:
      'Pick “CABLE Output” in the in-game voice settings, or set it as the Default communications device in Windows Sound settings.'
  }
]

export default function SetupWizard(): JSX.Element {
  const { router, refreshRouter, settings, updateSettings, setShowWizard } = useApp()
  const devices = useDevices()
  const [step, setStep] = useState(0)
  const [copied, setCopied] = useState(false)

  // Re-detect the cable every few seconds while the wizard is open, so the
  // moment the driver install finishes the UI flips to "installed".
  useEffect(() => {
    const t = setInterval(() => void refreshRouter(), 3000)
    return () => clearInterval(t)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const finish = async (): Promise<void> => {
    await updateSettings({ setupComplete: true })
    setShowWizard(false)
  }

  const copyInstruction = async (): Promise<void> => {
    await navigator.clipboard.writeText(
      `Set your Microphone to "${router?.micLabel ?? 'CABLE Output (VB-Audio Virtual Cable)'}" in your app's audio settings.`
    )
    setCopied(true)
    setTimeout(() => setCopied(false), 1500)
  }

  const steps = [
    // 0 — driver
    <div key="driver">
      <h2 className="text-base font-semibold">Install the virtual cable</h2>
      <p className="mt-1.5 text-[13px] leading-relaxed text-ink-dim">
        PatchBay sends its mix into <b>VB-CABLE</b>, a free virtual audio driver. Once installed,
        every app on your PC sees a new microphone called{' '}
        <b>CABLE Output (VB-Audio Virtual Cable)</b>.
      </p>
      <div className="mt-4 flex items-center justify-between rounded-lg border border-line bg-overlay px-4 py-3">
        <div className="flex items-center gap-2.5">
          <span className={`h-2.5 w-2.5 rounded-full ${router?.installed ? 'bg-ok' : 'bg-warn'}`} />
          <span className="text-[13px]">
            {router?.installed ? 'VB-CABLE detected — you’re set.' : 'VB-CABLE not detected yet.'}
          </span>
        </div>
        {!router?.installed && (
          <Button variant="primary" onClick={() => void window.patchbay.vbcable.install()}>
            Install VB-CABLE
          </Button>
        )}
      </div>
      {!router?.installed && (
        <p className="mt-3 text-[11px] leading-relaxed text-ink-faint">
          The installer needs admin rights (one time). If the download page opened instead, run
          VBCABLE_Setup_x64.exe from the zip, then reboot if Windows asks. This screen updates
          automatically once the cable appears.
        </p>
      )}
    </div>,

    // 1 — devices
    <div key="devices">
      <h2 className="text-base font-semibold">Pick your devices</h2>
      <p className="mt-1.5 text-[13px] text-ink-dim">
        Your real microphone goes in; the mix comes out into CABLE Input.
      </p>
      <div className="mt-4 space-y-3.5">
        <Field label="Your microphone">
          <Select
            value={settings.inputDeviceId ?? ''}
            onChange={(v) => void updateSettings({ inputDeviceId: v || null })}
            options={[
              { value: '', label: 'System default' },
              ...devices.inputs.map((d) => ({ value: d.deviceId, label: d.label || 'Microphone' }))
            ]}
          />
        </Field>
        <Field
          label="Mix output (auto-selected)"
          hint="This should be CABLE Input — it’s how audio reaches the virtual mic."
        >
          <Select
            value={settings.outputDeviceId ?? ''}
            onChange={(v) => void updateSettings({ outputDeviceId: v || null })}
            options={[
              { value: '', label: 'Not set' },
              // Cable endpoints only — see MicPage; a real output here means
              // the user hears their own mic.
              ...devices.outputs
                .filter(isCableEndpoint)
                .map((d) => ({ value: d.deviceId, label: d.label || 'Output' }))
            ]}
          />
        </Field>
        <div>
          <div className="mb-1.5 text-xs font-medium text-ink-dim">
            Say something — this is what the call hears:
          </div>
          <Meter source="master" />
        </div>
      </div>
    </div>,

    // 2 — select in apps
    <div key="apps">
      <h2 className="text-base font-semibold">Select PatchBay in your apps</h2>
      <div className="mt-3 flex items-center justify-between rounded-lg border border-accent/40 bg-accent/10 px-4 py-3">
        <div className="text-[13px]">
          Set your Microphone to <b>“{router?.micLabel ?? 'CABLE Output (VB-Audio Virtual Cable)'}”</b>
        </div>
        <Button onClick={() => void copyInstruction()}>{copied ? 'Copied' : 'Copy'}</Button>
      </div>
      <div className="mt-3 space-y-2">
        {APP_GUIDES.map((g) => (
          <div key={g.app} className="rounded-lg border border-line bg-overlay px-4 py-2.5">
            <div className="text-[13px] font-medium">{g.app}</div>
            <div className="mt-0.5 text-[12px] leading-relaxed text-ink-dim">{g.steps}</div>
          </div>
        ))}
      </div>
    </div>
  ]

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60"
    >
      <motion.div
        initial={{ scale: 0.97, y: 10 }}
        animate={{ scale: 1, y: 0 }}
        exit={{ scale: 0.97, opacity: 0 }}
        transition={{ type: 'spring', stiffness: 380, damping: 32 }}
        className="w-[600px] rounded-xl border border-line bg-raised p-6 shadow-2xl"
      >
        <div className="mb-5 flex items-center gap-1.5">
          {steps.map((_, i) => (
            <div
              key={i}
              className={`h-1 flex-1 rounded-full ${i <= step ? 'bg-accent' : 'bg-line'}`}
            />
          ))}
        </div>
        <AnimatePresence mode="wait">
          <motion.div
            key={step}
            initial={{ opacity: 0, x: 12 }}
            animate={{ opacity: 1, x: 0 }}
            exit={{ opacity: 0, x: -12 }}
            transition={{ type: 'spring', stiffness: 400, damping: 34 }}
            className="min-h-[300px]"
          >
            {steps[step]}
          </motion.div>
        </AnimatePresence>
        <div className="mt-6 flex justify-between">
          <Button variant="ghost" onClick={() => void finish()}>
            Skip setup
          </Button>
          <div className="flex gap-2">
            {step > 0 && <Button onClick={() => setStep(step - 1)}>Back</Button>}
            {step < steps.length - 1 ? (
              <Button variant="primary" onClick={() => setStep(step + 1)}>
                Continue
              </Button>
            ) : (
              <Button variant="primary" onClick={() => void finish()}>
                Done
              </Button>
            )}
          </div>
        </div>
      </motion.div>
    </motion.div>
  )
}
