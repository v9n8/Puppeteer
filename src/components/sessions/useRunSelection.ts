// History's multi-select (CA-25): ⌘/Ctrl-click and Shift-click pick rows, the
// MultiSelectBar archives, flags, marks read / unread or trashes them in one go through the runs
// store's single-run commands, one after the other. Part of useRunHistoryList:
// the rules live in lib/runSelection.
import { computed, onScopeDispose, ref, watch, type ComputedRef, type WatchSource } from 'vue'
import { i18n } from '@/i18n'
import { useRunsStore, type RunRecord } from '@/stores/runs'
import { useUnreadRunsStore } from '@/stores/unreadRuns'
import { useToast } from '@/composables/useToast'
import { useConfirm } from '@/composables/useConfirm'
import { IS_MAC } from '@/lib/appMenu'
import { escUnlessIme } from '@/lib/imeKey'
import { hasOpenModal } from '@/lib/modalStack'
import {
  EMPTY_SELECTION, clickIntent, escClearsSelection, keepListed, planBulk, popupOpen, selectRange, toggleRun,
  type BulkAction, type BulkPlan, type EscOrigin, type RunSelection,
} from '@/lib/runSelection'

/** The History rail's root carries this attribute: an Esc from inside it always counts. */
export const RUN_HISTORY_ATTR = 'data-run-history'

interface Options {
  /** The History rows in list order, every page. */
  rows: ComputedRef<RunRecord[]>
  /** A change of these (search, filters, project) empties the selection. */
  resetOn: WatchSource[]
  /** The run or a worker of it is active (archive and Trash leave it out). */
  isRunning: (run: RunRecord) => boolean
  /** A plain click outside a selection: open the row. */
  open: (runId: string) => void
  /** Tidy up after a run went to the Trash (tabs, the open view). */
  onTrashed: (runId: string) => void
}

export function useRunSelection(opts: Options) {
  const runs = useRunsStore()
  const unreadRuns = useUnreadRunsStore()
  const { toast } = useToast()
  const { confirm } = useConfirm()
  const t = i18n.global.t

  const selection = ref<RunSelection>(EMPTY_SELECTION)
  const bulkBusy = ref(false)
  const orderedIds = computed(() => opts.rows.value.map((r) => r.id))
  const selectedRuns = computed(() => opts.rows.value.filter((r) => selection.value.ids.has(r.id)))
  const selectedCount = computed(() => selection.value.ids.size)

  function clearSelection() {
    selection.value = EMPTY_SELECTION
  }
  function isSelected(runId: string): boolean {
    return selection.value.ids.has(runId)
  }

  // Rows that left the list (archived, trashed, filtered) leave the selection.
  watch(orderedIds, (ids) => { selection.value = keepListed(selection.value, ids) })
  watch(opts.resetOn, clearSelection)

  /** A History row's click: pick it (with ⌘/Ctrl or Shift, or while picking), else open it. */
  function onRowClick(ev: MouseEvent, runId: string) {
    const intent = clickIntent(ev, IS_MAC)
    if (intent === 'range') {
      selection.value = selectRange(selection.value, runId, orderedIds.value)
    } else if (intent === 'toggle' || selectedCount.value > 0) {
      selection.value = toggleRun(selection.value, runId)
    } else {
      opts.open(runId)
    }
  }

  // Esc empties the selection wherever the focus is: in the macOS webview a clicked
  // row button does not take the focus, so a listener on the rail would miss an Esc
  // pressed right after picking rows with the mouse. On the window, only while rows
  // are picked. Whether a dialog or menu owned that Esc is noted in the capture phase,
  // before their own listeners close them.
  let escTaken = false
  function noteEscOwner(ev: KeyboardEvent) {
    if (ev.key === 'Escape') escTaken = hasOpenModal() || popupOpen(document)
  }
  function escOrigin(target: EventTarget | null): EscOrigin {
    if (!(target instanceof HTMLElement)) return 'other'
    if (target.closest(`[${RUN_HISTORY_ATTR}]`)) return 'rail'
    return target.isContentEditable || target.closest('input, textarea, select, [role="menu"], [role="dialog"]') ? 'field' : 'other'
  }
  function onWindowKeydown(ev: KeyboardEvent) {
    if (escClearsSelection(ev, selectedCount.value, escTaken, escOrigin(ev.target))) escUnlessIme(ev, clearSelection)
  }
  function listenEsc(on: boolean) {
    if (on) {
      window.addEventListener('keydown', noteEscOwner, true)
      window.addEventListener('keydown', onWindowKeydown)
    } else {
      window.removeEventListener('keydown', noteEscOwner, true)
      window.removeEventListener('keydown', onWindowKeydown)
    }
  }
  watch(() => selectedCount.value > 0, listenEsc)
  onScopeDispose(() => listenEsc(false))

  /** Run `work` on each target in turn; returns the ids it went through for. */
  async function each<T extends { id: string }>(targets: T[], work: (run: T) => Promise<void>): Promise<{ done: string[]; failed: number }> {
    const done: string[] = []
    let failed = 0
    for (const run of targets) {
      try {
        await work(run)
        done.push(run.id)
      } catch (e) {
        failed += 1
        console.warn('[history] bulk action failed', run.id, e)
      }
    }
    return { done, failed }
  }

  /** "Archived 3 · skipped 1 running · 1 failed": one toast for the whole batch. */
  function summary(key: string, n: number, plan: BulkPlan<RunRecord>, failed: number): string {
    const parts = [t(key, { n })]
    if (plan.running) parts.push(t('run.bulk.skippedRunning', { n: plan.running }))
    if (plan.protected) parts.push(t('run.bulk.skippedProtected', { n: plan.protected }))
    if (failed) parts.push(t('run.bulk.failed', { n: failed }))
    return parts.join(' · ')
  }

  async function runBulk(action: BulkAction, work: (plan: BulkPlan<RunRecord>) => Promise<void>) {
    if (bulkBusy.value) return
    const plan = planBulk(selectedRuns.value, action, opts.isRunning)
    bulkBusy.value = true
    try {
      await work(plan)
    } finally {
      bulkBusy.value = false
    }
  }

  /** Archive the selected rows (in the Archived view: bring them back), with Undo. */
  function bulkArchive(archive: boolean) {
    return runBulk(archive ? 'archive' : 'unarchive', async (plan) => {
      const { done, failed } = await each(plan.targets, (run) => runs.setRunArchived(run.id, archive).then(() => {}))
      clearSelection()
      const message = summary(archive ? 'run.bulk.archivedN' : 'run.bulk.unarchivedN', done.length, plan, failed)
      if (!archive || done.length === 0) {
        toast.info(message)
        return
      }
      toast.success(message, 6000, {
        label: t('run.archive.undo'),
        // By id, not through the list on screen: the user may have switched Project since.
        run: () => {
          void each(done.map((id) => ({ id })), (run) => runs.setRunArchived(run.id, false).then(() => {})).then(({ failed }) => {
            if (failed) toast.error(t('run.bulk.undoFailed', { n: failed }))
          })
        },
      })
    })
  }

  /** Give every selected row the flag (null: none). */
  function bulkFlag(flagId: string | null) {
    return runBulk('flag', async (plan) => {
      const { done, failed } = await each(plan.targets, (run) => runs.setRunFlag(run.id, flagId))
      clearSelection()
      toast.info(summary('run.bulk.flaggedN', done.length, plan, failed))
    })
  }

  /** Mark every selected row read or unread (UX-107). */
  function bulkUnread(unread: boolean) {
    return runBulk('unread', async (plan) => {
      const { done, failed } = await each(plan.targets, (run) => unreadRuns.setUnread(run.id, unread))
      clearSelection()
      toast.info(summary(unread ? 'run.unread.bulkUnreadN' : 'run.unread.bulkReadN', done.length, plan, failed))
    })
  }

  /** Move the selected rows to the Trash, after asking; running and protected ones stay. */
  async function bulkTrash() {
    const plan = planBulk(selectedRuns.value, 'trash', opts.isRunning)
    if (plan.targets.length === 0) {
      toast.info(summary('run.bulk.trashedN', 0, plan, 0))
      return
    }
    const ok = await confirm({
      title: t('run.bulk.trashTitle', { n: plan.targets.length }),
      message: t('run.bulk.trashMessage'),
      confirmLabel: t('common.delete'),
    })
    if (!ok) return
    await runBulk('trash', async () => {
      const { done, failed } = await each(plan.targets, (run) => runs.deleteRun(run.id))
      for (const id of done) opts.onTrashed(id)
      clearSelection()
      toast.info(summary('run.bulk.trashedN', done.length, plan, failed))
    })
  }

  return {
    selectedCount, selectedRuns, bulkBusy, isSelected, clearSelection, onRowClick,
    bulkArchive, bulkFlag, bulkUnread, bulkTrash,
  }
}
