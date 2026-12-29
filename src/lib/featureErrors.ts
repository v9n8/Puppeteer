// The backend's feature refusals (`feature_disabled`, `database_busy`) in the UI language.
// Imports nothing: featureGate.ts imports backendError.ts, so backendError.ts reads these
// from here to avoid an import cycle. Kept free of Vue / Tauri / `@/` imports so it can be
// unit-tested with `node --test`.

type Translate = (key: string, params?: Record<string, unknown>) => string

/** i18n key of a module (`productivity`) or prop (`productivity.notes`) name. */
export function featureLabelKey(id: string): string {
  // Module ids have no dot; every prop id is `module.prop`.
  return id.includes('.') ? `features.prop.${id}` : `features.module.${id}`
}

/** The backend could not read a switch (`database_busy`), so the feature may well be on. */
function isFeatureSwitchBusy(err: unknown): boolean {
  return String(err).includes('database_busy:')
}

/**
 * Ids of a backend feature refusal (`feature_disabled: a[, b]`), else null.
 * Shared by the inline text and the toast so both read the same errors.
 * `database_busy` gives null: the switch could not be read, so it may be on.
 */
export function featureDisabledIds(err: unknown): string[] | null {
  if (isFeatureSwitchBusy(err)) return null
  return String(err).match(/feature_disabled: ([\w.]+(?:, [\w.]+)*)/)?.[1].split(', ') ?? null
}

/**
 * A readable message for the backend's feature refusals — `feature_disabled:
 * <id>[, <id>]` and `database_busy` (the switch could not be read, so the
 * feature may well be on) — or `null` for any other error.
 */
export function featureErrorMessage(err: unknown, t: Translate): string | null {
  if (isFeatureSwitchBusy(err)) return t('features.error.busy')
  const ids = featureDisabledIds(err)
  if (!ids) return null
  return t('features.error.disabled', { name: ids.map((id) => t(featureLabelKey(id))).join(', ') })
}
