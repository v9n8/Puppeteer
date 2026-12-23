// Error toasts for commands a feature switch can refuse. A refusal
// (`feature_disabled: …`) gets a short "{name} is turned off." and a
// "Turn on in Features" button; every other error shows the caller's text,
// exactly as before. Call in setup: useOpenFeatures reads the Settings screen's
// injected opener there, while the toast itself renders in ToastHost.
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

  /** Error toast for `err`; `fallback` (default errorText) is the text for any error that is not a refusal. */
  function toastError(err: unknown, opts: { fallback?: string; duration?: number } = {}): void {
    const hit = featureDisabledToast(err, t)
    if (!hit) {
      toast.error(opts.fallback ?? errorText(err, t), opts.duration)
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
