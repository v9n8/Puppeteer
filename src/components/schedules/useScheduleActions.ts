// The Schedules list's row actions: switch on / off and "Test run now", and a proposal
// card's "Switch this on" and "Discard proposal". Each keeps the ids in flight so the
// row shows a spinner and a second press waits. Failures go to a toast, not to the
// page-load banner.
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { invoke } from '@/lib/tauri'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useTrashToast } from '@/composables/useTrashToast'
import { useProjectsStore } from '@/stores/projects'
import {
  CMD_APPROVE_SCHEDULE,
  CMD_RUN_SCHEDULE_NOW,
  CMD_SET_SCHEDULE_ENABLED,
  canRunNow,
  runNowToast,
  trashSchedule,
  type RunNowOutcome,
  type Schedule,
} from '@/lib/schedules'
import { canToggle, queryValue, withSchedulesQuery } from '@/lib/scheduleView'
import { approvedToast, dismissProposal } from '@/lib/scheduleProposal'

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

/**
 * A proposal card's actions, used by the list itself (the view stays a shell). No reload here:
 * `approve_schedule` and `delete_schedule` emit `schedules:changed`, which reloads the view.
 */
export function useProposalActions() {
  const { t } = useI18n()
  const route = useRoute()
  const router = useRouter()
  const { toast } = useToast()
  const { toastError } = useFeatureErrorToast()
  const { movedToTrash } = useTrashToast()
  /** Proposal ids whose "Switch this on" is waiting for the backend. */
  const approving = ref(new Set<string>())

  async function approve(s: Schedule) {
    if (approving.value.has(s.id)) return
    approving.value = new Set(approving.value).add(s.id)
    try {
      const on = await invoke<Schedule>(CMD_APPROVE_SCHEDULE, { id: s.id })
      toast.success(t('schedules.proposal.approved', approvedToast(on)))
    } catch (e) {
      toastError(e)
    } finally {
      const next = new Set(approving.value)
      next.delete(s.id)
      approving.value = next
    }
  }

  /** Moves the proposal to the Trash as it is (never on: no confirm, Undo kept); false when it stayed. */
  async function dismiss(s: Schedule): Promise<boolean> {
    try {
      const done = await dismissProposal(
        {
          openId: queryValue(route.query, 'id'),
          // Through the route: the view's guard asks about unsaved edits (`confirmDiscard`), and the
          // drawer closes as for its own Delete instead of saying the open schedule was deleted.
          leaveDrawer: async () => !(await router.replace({ query: withSchedulesQuery(route.query, { id: undefined }) })),
          trash: () => trashSchedule({ invoke, movedToTrash }, s),
        },
        s,
      )
      return done
    } catch (e) {
      toastError(e)
      return false
    }
  }

  return { approving, approve, dismiss }
}
