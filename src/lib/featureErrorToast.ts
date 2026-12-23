// The toast for a backend feature refusal: a short "{name} is turned off." and
// the ids its "Turn on in Features" button opens. The long text with the
// Settings path (featureErrorMessage) stays for inline errors, which have no
// button. Kept free of Vue / Tauri / `@/` imports so it runs under `node --test`.
import { featureDisabledIds, featureLabelKey } from './featureGate.ts'

type Translate = (key: string, params?: Record<string, unknown>) => string

/** Toast text for a refusal ("{name} is turned off.") and the ids the button opens; null for any other error. */
export function featureDisabledToast(err: unknown, t: Translate): { message: string; featureIds: string[] } | null {
  const ids = featureDisabledIds(err)
  if (!ids) return null
  return {
    message: t('errors.featureDisabled', { name: ids.map((id) => t(featureLabelKey(id))).join(', ') }),
    featureIds: ids,
  }
}
