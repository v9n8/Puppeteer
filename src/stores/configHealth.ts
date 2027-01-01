import { defineStore } from 'pinia'
import { listen } from '@tauri-apps/api/event'
import { ref } from 'vue'
import { invoke } from '@/lib/tauri'
import { i18n } from '@/i18n'
import { backendErrorText } from '@/lib/backendError'
import { useToast } from '@/composables/useToast'
import { useImpactConfirm } from '@/composables/useImpactConfirm'
import type { ImpactPlan } from '@/lib/impactPlan'
import {
  CONFIG_HEALTH_CHANGED_EVENT,
  dropPrunedSnoozes,
  emptyPopup,
  fixIssue,
  isIssueResolved,
  mergePopup,
  POPUP_SNOOZE_MS,
  prunePopup,
  releaseSnoozed,
  takeOwnSnoozed,
  takePending,
  type FixResult,
  type HealthChanged,
  type HealthIssue,
  type HealthReport,
} from '@/lib/configHealth'

/** The backend's config health scan (src-tauri/src/config_health), shared by
 * the /health page, the sidebar badge, the project card and the detection popup.
 * Main window only (App.vue starts it). */
export const useConfigHealthStore = defineStore('configHealth', () => {
  const issues = ref<HealthIssue[]>([])
  // RFC 3339 of the scan shown; null before the first (the card adds no row).
  const scannedAt = ref<string | null>(null)
  const scanning = ref(false)
  const popup = ref(emptyPopup())
  // Each id's newest Later (`takeOwnSnoozed`); dropped when the id leaves `shown`.
  let snoozeCount = 0
  const latestSnooze = new Map<string, number>()
  // Issues whose fix / dismiss is running (buttons off).
  const busy = ref<Set<string>>(new Set())

  function apply(report: HealthReport) {
    issues.value = report.issues
    scannedAt.value = report.scanned_at
    popup.value = prunePopup(popup.value, report.issues)
    dropPrunedSnoozes(latestSnooze, popup.value.shown)
  }

  let inFlight = 0
  async function runScan(manual: boolean): Promise<HealthReport> {
    inFlight += 1
    scanning.value = true
    try {
      const report = await invoke<HealthReport>('config_health_scan', { manual })
      apply(report)
      return report
    } finally {
      inFlight -= 1
      scanning.value = inFlight > 0
    }
  }

  /** Rescan button: shows the result; a manual scan never opens the popup. */
  async function scan() {
    try {
      await runScan(true)
    } catch (e) {
      const { t } = i18n.global
      useToast().toast.error(t('configHealth.toast.scanFailed'), undefined, undefined, backendErrorText(e, t))
    }
  }

  // Every scan emits the event, so a refresh is a manual scan: an automatic one
  // here would emit `manual: false` again and loop. One in flight, one queued.
  let refreshing: Promise<void> | null = null
  let queued = false
  function refresh() {
    if (refreshing) {
      queued = true
      return
    }
    refreshing = (async () => {
      do {
        queued = false
        try {
          await runScan(true)
        } catch (e) {
          console.warn('[configHealth] refresh failed', e)
        }
      } while (queued)
    })().finally(() => { refreshing = null })
  }

  function onChanged(payload: HealthChanged) {
    // Only this UI starts manual scans, and it already holds their report.
    if (payload.manual) return
    popup.value = mergePopup(popup.value, payload)
    refresh()
  }

  let started: Promise<void> | null = null
  /** Once per window: listen first, then read the current state with one
   * automatic scan, since the startup scan may have emitted before the UI listened. */
  function start(): Promise<void> {
    started ??= (async () => {
      try {
        await listen<HealthChanged>(CONFIG_HEALTH_CHANGED_EVENT, (ev) => onChanged(ev.payload))
      } catch (e) {
        console.debug('config_health:changed listener unavailable', e)
      }
      try {
        const report = await runScan(false)
        popup.value = mergePopup(popup.value, { manual: false, new_issue_ids: report.new_issue_ids })
      } catch (e) {
        console.warn('[configHealth] startup scan failed', e)
      }
    })()
    return started
  }

  /** Resolve / Ignore (and the /health page itself): the popup's ids are seen, once. */
  function markPopupSeen() {
    const { next, ids } = takePending(popup.value)
    popup.value = next
    if (ids.length === 0) return
    invoke('config_health_mark_seen', { ids }).catch((e) => {
      // The session shows them again only if they go away and come back (`shown`); the next start may.
      console.warn('[configHealth] mark_seen failed for', ids.length, 'issues', e)
    })
  }

  /** Later (also Esc, X, backdrop): not seen, so the backend keeps reporting the
   * ids; the session lets them back into the popup after the snooze, and a restart
   * shows them again. */
  function snoozePopup() {
    const { next, ids } = takePending(popup.value)
    popup.value = next
    if (ids.length === 0) return
    const token = ++snoozeCount
    for (const id of ids) latestSnooze.set(id, token)
    setTimeout(() => {
      popup.value = releaseSnoozed(popup.value, takeOwnSnoozed(latestSnooze, ids, token))
    }, POPUP_SNOOZE_MS)
  }

  function setBusy(id: string, on: boolean) {
    const next = new Set(busy.value)
    if (on) next.add(id)
    else next.delete(id)
    busy.value = next
  }

  async function fix(issue: HealthIssue) {
    if (!issue.fix || busy.value.has(issue.id)) return
    const { t } = i18n.global
    const { toast } = useToast()
    setBusy(issue.id, true)
    try {
      const outcome = await fixIssue(issue, {
        preview: (issueId) => invoke<ImpactPlan>('preview_config_health_fix', { issueId }),
        fix: (issueId, fingerprint) => invoke<FixResult>('config_health_fix', { issueId, expectedFingerprint: fingerprint }),
        confirmImpact: useImpactConfirm().confirmImpact,
        opLabel: t(issue.fix.label_key),
      })
      if (outcome.status === 'applied') {
        apply(outcome.result.report)
        toast.success(t('configHealth.toast.fixed'))
      } else if (outcome.status === 'resolved') {
        toast.info(t('configHealth.toast.resolved'))
        refresh()
      } else if (outcome.status === 'failed' && !outcome.shown) {
        toast.error(t('configHealth.toast.fixFailed'), undefined, undefined, backendErrorText(outcome.error, t))
      }
    } finally {
      setBusy(issue.id, false)
    }
  }

  async function dismiss(issue: HealthIssue) {
    if (busy.value.has(issue.id)) return
    const { t } = i18n.global
    const { toast } = useToast()
    setBusy(issue.id, true)
    try {
      await invoke('config_health_dismiss', { issueId: issue.id })
      issues.value = issues.value.filter((i) => i.id !== issue.id)
      toast.success(t('configHealth.toast.dismissed'))
    } catch (e) {
      if (isIssueResolved(e)) toast.info(t('configHealth.toast.resolved'))
      else toast.error(t('configHealth.toast.dismissFailed'), undefined, undefined, backendErrorText(e, t))
    } finally {
      setBusy(issue.id, false)
    }
    // No refresh here: the dismiss command rescans and emits, and onChanged refreshes.
  }

  return { issues, scannedAt, scanning, popup, busy, start, scan, refresh, fix, dismiss, markPopupSeen, snoozePopup }
})
