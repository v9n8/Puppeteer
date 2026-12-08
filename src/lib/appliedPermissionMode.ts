// A live Codex session reports the permission mode now in force (an approved
// plan review switches it to Manual, a refused switch keeps the old one):
// `run:mode_applied {run_id, mode}`. It goes into the composer's mode picks
// for that run, on screen or not, so a resume uses it and a run switch does
// not push a stale pick back. Free of Vue / Tauri imports for `node --test`.

export interface ModeApplied {
  run_id: string
  mode: string
}

/** `picks` with the run's pick set to the applied mode (the same map when it already is). */
export function applyModeApplied(picks: Record<string, string>, applied: ModeApplied): Record<string, string> {
  if (!applied.run_id || !applied.mode || picks[applied.run_id] === applied.mode) return picks
  return { ...picks, [applied.run_id]: applied.mode }
}
