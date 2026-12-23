// History rows as drag sources for the composer (SE-17): a plain primary press
// that travels past the threshold drags the row, or the whole selection when
// the row is in it. Modifier presses stay selection gestures (lib/runSelection).
import type { ComputedRef } from 'vue'
import type { RunRecord } from '@/stores/runs'
import { dragClickGuard, dragIds } from '@/lib/sessionContextDrop'
import { startSessionDrag } from '@/lib/sessionContextDrag'

export function useSessionRowDrag(opts: {
  selectedRuns: ComputedRef<RunRecord[]>
  label: (run: RunRecord) => string
  onRowClick: (ev: MouseEvent, runId: string) => void
}) {
  // The click that follows a real drag (dropped, or cancelled with Esc) must not open or pick the row.
  const guard = dragClickGuard(window)

  function onRowPointerDown(e: PointerEvent, run: RunRecord) {
    if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) {
      guard.press()
      return
    }
    const ids = dragIds(run.id, opts.selectedRuns.value.map((r) => r.id))
    const first = ids[0] === run.id ? run : opts.selectedRuns.value.find((r) => r.id === ids[0]) ?? run
    guard.press(startSessionDrag(e, { ids, title: opts.label(first) }).dragged)
  }

  function onRowClick(e: MouseEvent, runId: string) {
    // A keyboard click (detail 0) never follows a drag.
    if (guard.take() && e.detail > 0) return
    opts.onRowClick(e, runId)
  }

  return { onRowPointerDown, onRowClick }
}
