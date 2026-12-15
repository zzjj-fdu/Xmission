import { invoke, isTauri } from '@tauri-apps/api/core'

type Fault = 'runtime' | 'unhandled_rejection'

export function installOriginalDiagnostics() {
  if (!isTauri()) return
  const last = new Map<Fault, number>()
  function report(fault: Fault) {
    const now = performance.now()
    if (now - (last.get(fault) ?? -1000) < 1000) return
    last.set(fault, now)
    void invoke('original_diagnostics_frontend_fault', { fault }).catch(() => {})
  }
  // Error contents, stack traces and source URLs stay outside the recorder.
  window.addEventListener('error', () => report('runtime'))
  window.addEventListener('unhandledrejection', () => report('unhandled_rejection'))
}
