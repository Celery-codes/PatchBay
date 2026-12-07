/// <reference types="vite/client" />

import type { PatchBayApi } from './api'

declare global {
  interface Window {
    patchbay: PatchBayApi
  }
}
