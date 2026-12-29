// Error toasts for commands a feature switch can refuse. A refusal
// (`feature_disabled: …`) gets a short "{name} is turned off." and a
// "Turn on in Features" button (none for a feature locked off for this release,
// which no switch turns on); every other error shows the caller's text,
// exactly as before, or a translated `summary` with the error as the detail
// line (its translated reason when it has one, e.g. `database_busy`, else
// raw). Call in setup: useOpenFeatures reads the Settings screen's injected
// opener there, while the toast itself renders in ToastHost.
import { useI18n } from 'vue-i18n'
import { useOpenFeatures } from '@/composables/useOpenFeatures'
import { useToast } from '@/composables/useToast'
import { errorText } from '@/lib/featureGate'
import { featureDisabledToast } from '@/lib/featureErrorToast'
import { switchesToFlip } from '@/lib/featureHint'
import { useFeaturesStore } from '@/stores/features'

export function useFeatureErrorToast() {
  const { t } = useI18n()
  const { toast } = useToast()
  const store = useFeaturesStore()
  const openFeatures = useOpenFeatures()

  /**
   * Error toast for `err`. For any error that is not a refusal: `summary` (the translated
   * "what failed" line) shows with errorText(err) under it; else `fallback` (default errorText).
   */
  function toastError(err: unknown, opts: { fallback?: string; summary?: string; duration?: number } = {}): void {
    const hit = featureDisabledToast(err, t, store.tree)
    if (!hit) {
      if (opts.summary) toast.error(opts.summary, opts.duration, undefined, errorText(err, t))
      else toast.error(opts.fallback ?? errorText(err, t), opts.duration)
      return
    }
    // Locked off for this release: nothing in Features can turn it on.
    if (!hit.featureIds.length) {
      toast.error(hit.message, opts.duration)
      return
    }
    toast.error(hit.message, opts.duration, {
      label: t('features.hint.turnOn'),
      run: () => {
        // Read at click: the tree may have changed since the toast appeared.
        const flip = store.loaded ? switchesToFlip(store.tree, hit.featureIds) : []
        // The backend said "off"; if this window's tree is stale and says on, still open what refused.
        openFeatures(flip.length ? flip : hit.featureIds)
      },
    })
  }

  return { toastError }
}
