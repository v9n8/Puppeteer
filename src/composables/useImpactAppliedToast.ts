// The toast after an operation that did not come from this UI (phone, MCP,
// import) changed dependent records (src-tauri/src/impact `notify_applied`):
// "Changed N items: <op>" with View, which lists them read-only in the impact
// dialog. Main window only (App.vue), so it shows once however many windows are open.
import { onBeforeUnmount } from 'vue'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useToast } from '@/composables/useToast'
import { useImpactConfirm } from '@/composables/useImpactConfirm'
import { IMPACT_APPLIED_EVENT, parseAppliedPayload } from '@/lib/impactPlan'

/** Returns the start: call it once the main window is mounted. */
export function useImpactAppliedToast(): () => Promise<void> {
  const { t, te } = useI18n()
  const { toast } = useToast()
  const { showAppliedImpact } = useImpactConfirm()
  let unlisten: UnlistenFn | null = null

  function onApplied(raw: unknown) {
    const payload = parseAppliedPayload(raw)
    if (!payload || payload.count === 0) return
    // Operations name themselves under impact.op.<op>. Without a label the toast
    // names the target, and the dialog title is the target alone (not "Work: Work").
    const opKey = `impact.op.${payload.op}`
    const opLabel = te(opKey) ? t(opKey) : ''
    toast.info(t('impact.applied', { n: payload.count, op: opLabel || payload.target_label }, payload.count), 6000, {
      label: t('impact.view'),
      run: () => showAppliedImpact(payload, opLabel),
    })
  }

  onBeforeUnmount(() => unlisten?.())

  return async () => {
    try {
      unlisten = await listen(IMPACT_APPLIED_EVENT, (event) => onApplied(event.payload))
    } catch (e) {
      // Outside the Tauri shell (browser dev) there is no backend to hear.
      console.debug('impact:applied listener unavailable', e)
    }
  }
}
