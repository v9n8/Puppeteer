// The toast for a backend feature refusal: a short "{name} is turned off." and
// the ids its "Turn on in Features" button opens. The long text with the
// Settings path (featureErrorMessage) stays for inline errors, which have no
// button. Kept free of Vue / Tauri / `@/` imports so it runs under `node --test`.
import { featureDisabledIds, featureLabelKey, isFeatureUnavailable, type FeatureTree } from './featureGate.ts'

type Translate = (key: string, params?: Record<string, unknown>) => string

/**
 * Toast text for a refusal ("{name} is turned off.") and the ids the button opens;
 * null for any other error. A feature locked off for this release (in `tree`)
 * says so and opens nothing: no switch there can turn it on.
 */
export function featureDisabledToast(
  err: unknown,
  t: Translate,
  tree: FeatureTree = [],
): { message: string; featureIds: string[] } | null {
  const ids = featureDisabledIds(err)
  if (!ids) return null
  const name = ids.map((id) => t(featureLabelKey(id))).join(', ')
  if (ids.some((id) => isFeatureUnavailable(tree, id))) return { message: t('features.error.unavailable', { name }), featureIds: [] }
  return { message: t('errors.featureDisabled', { name }), featureIds: ids }
}
