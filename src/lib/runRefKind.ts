// Which glyph a History row shows before its title: an issue or PR run keeps
// its identity; a session gets one only when it was synced in from outside the
// app (UX-174). Structural input so the node tests need no Vue or store import.

export type RunRefKind = 'issue' | 'pr' | 'mirrored'

export function runRefKind(run: { run_type: string; mirrored?: boolean }): RunRefKind | null {
  if (run.run_type === 'session') return run.mirrored ? 'mirrored' : null
  return run.run_type === 'analyze_issue' ? 'issue' : 'pr'
}
