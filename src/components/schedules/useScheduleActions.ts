// The Schedules list's row actions: switch on / off and "Test run now", each keeping
// the ids in flight so the row shows a spinner and a second press waits. Failures go
// to a toast, not to the page-load banner.
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { invoke } from '@/lib/tauri'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useProjectsStore } from '@/stores/projects'
import { CMD_RUN_SCHEDULE_NOW, CMD_SET_SCHEDULE_ENABLED, canRunNow, runNowToast, type RunNowOutcome, type Schedule } from '@/lib/schedules'
import { canToggle } from '@/lib/scheduleView'

export function useScheduleActions(reload: () => Promise<void>) {
  const { t } = useI18n()
  const router = useRouter()
  const projects = useProjectsStore()
  const { toast } = useToast()
  const { toastError } = useFeatureErrorToast()
  /** Ids whose switch is being written. */
  const toggling = ref(new Set<string>())
  /** Ids whose "Run now" is waiting for the backend. */
  const running = ref(new Set<string>())

  async function toggle(s: Schedule) {
    if (!canToggle(s) || toggling.value.has(s.id)) return
    toggling.value = new Set(toggling.value).add(s.id)
    try {
      await invoke(CMD_SET_SCHEDULE_ENABLED, { id: s.id, enabled: !s.enabled })
      await reload()
    } catch (e) {
      toastError(e)
    } finally {
      const next = new Set(toggling.value)
      next.delete(s.id)
      toggling.value = next
    }
  }

  async function runNow(s: Schedule) {
    if (!canRunNow(s) || running.value.has(s.id)) return
    running.value = new Set(running.value).add(s.id)
    try {
      const outcome = await invoke<RunNowOutcome>(CMD_RUN_SCHEDULE_NOW, { id: s.id })
      const { variant, key } = runNowToast(outcome)
      const project = projects.projects.find((p) => p.id === s.project_id)?.name ?? s.project_id
      const message = t(`schedules.runNow.${key}`, { name: s.name, project })
      const action = {
        label: t('schedules.openSession'),
        run: () => void router.push(`/projects/${s.project_id}/run/${outcome.run_id}`),
      }
      if (variant === 'success') toast.success(message, 6000, action)
      else toast.error(message, 6000, action)
    } catch (e) {
      toastError(e)
    } finally {
      const next = new Set(running.value)
      next.delete(s.id)
      running.value = next
      await reload()
    }
  }

  return { toggling, running, toggle, runNow }
}
