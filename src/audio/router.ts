// How the mix becomes a "microphone" other apps can select: it is rendered
// into VB-CABLE's playback endpoint ("CABLE Input"), and apps read it from
// the matching recording endpoint ("CABLE Output"). Detection and routing
// happen natively; these helpers only filter device lists for the pickers.

import type { AudioDevice } from '@shared/types'

export type { RouterStatus } from '@shared/types'

/** Any playback endpoint of a VB-Audio cable (CABLE Input, CABLE In 16ch,
    CABLE-A/B Input) — never offered as a monitor output. */
export function isCableRender(d: AudioDevice): boolean {
  const label = d.label.toLowerCase()
  return (
    d.kind === 'audiooutput' &&
    (label.includes('cable input') || (label.includes('vb-audio') && label.includes('cable')))
  )
}

/** The endpoint the mix may be rendered into. */
export function isCableEndpoint(d: AudioDevice): boolean {
  return d.kind === 'audiooutput' && /cable input/i.test(d.label)
}

/** The cable's own recording side — choosing it as "your mic" would loop. */
export function isCableCapture(d: AudioDevice): boolean {
  return d.kind === 'audioinput' && /cable output/i.test(d.label)
}
