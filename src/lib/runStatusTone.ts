// One place that maps a run status to its semantic colour (DESIGN_SYSTEM.md):
// running = info (as StatusBadge and the agent strip), done = success, failed =
// destructive, cancelled = warning, fetched = tag-violet (Badge's violet "info"
// tone), anything else muted. `streaming` / `error` are the phone controller's raw
// names for running / failed. No imports, so node tests can load it.

export type RunStatusTone = 'info' | 'success' | 'destructive' | 'warning' | 'tag-violet' | 'muted-foreground'

export function runStatusTone(status: string): RunStatusTone {
  // A switch, not an object lookup, so 'constructor' / 'toString' fall to muted.
  switch (status) {
    case 'running':
    case 'streaming': return 'info'
    case 'done': return 'success'
    case 'failed':
    case 'error': return 'destructive'
    case 'cancelled': return 'warning'
    case 'fetched': return 'tag-violet'
    default: return 'muted-foreground'
  }
}

// Full class names, never `text-${tone}`: Tailwind only generates classes it finds written out.
const TEXT: Record<RunStatusTone, string> = {
  info: 'text-info',
  success: 'text-success',
  destructive: 'text-destructive',
  warning: 'text-warning',
  'tag-violet': 'text-tag-violet',
  'muted-foreground': 'text-muted-foreground',
}
const BG: Record<RunStatusTone, string> = {
  info: 'bg-info',
  success: 'bg-success',
  destructive: 'bg-destructive',
  warning: 'bg-warning',
  'tag-violet': 'bg-tag-violet',
  'muted-foreground': 'bg-muted-foreground',
}

export function runStatusTextClass(status: string): string {
  return TEXT[runStatusTone(status)]
}

export function runStatusBgClass(status: string): string {
  return BG[runStatusTone(status)]
}
