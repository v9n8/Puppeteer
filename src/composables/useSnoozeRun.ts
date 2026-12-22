// Snooze / unsnooze a session with the shared Undo toast (TU-11), for the session
// menu (SnoozeMenuItems) and the date & time dialog (SnoozePickerDialog). Both may be
// gone by the time Undo is pressed, so the undo uses only what was captured here.
import { ref } from 'vue'
import { i18n } from '@/i18n'
import { useToast } from '@/composables/useToast'
import { useUndoToast } from '@/composables/useUndoToast'
import { useSnoozedRunsStore } from '@/stores/snoozedRuns'
import { snoozeDueLabel } from '@/lib/snooze'

/** The run whose "Pick date & time…" dialog is open; one dialog for the window (App.vue). */
const pickerRunId = ref<string | null>(null)

export function useSnoozePicker() {
  return {
    pickerRunId,
    openPicker: (runId: string) => { pickerRunId.value = runId },
    closePicker: () => { pickerRunId.value = null },
  }
}

export function useSnoozeRun() {
  const snoozed = useSnoozedRunsStore()
  const { toast } = useToast()
  const { undoable } = useUndoToast()
  const t = i18n.global.t

  /** Snooze `runId` until `at`; false (with an error toast) when the backend refused. */
  async function snoozeRun(runId: string, at: Date): Promise<boolean> {
    try {
      const change = await snoozed.snooze(runId, at)
      const time = snoozeDueLabel(change.snoozed_until ?? at.toISOString())
      // Not through "Mark as unread": that would hold the mark and stamp it anew.
      undoable(t('snooze.toast.snoozed', { time }), () => snoozed.undo(change))
      return true
    } catch (e) {
      toast.error(String(e))
      return false
    }
  }

  async function unsnoozeRun(runId: string) {
    try {
      await snoozed.unsnooze(runId)
    } catch (e) {
      toast.error(String(e))
    }
  }

  return { snoozeRun, unsnoozeRun }
}
