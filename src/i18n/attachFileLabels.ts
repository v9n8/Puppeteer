import type { Composer } from 'vue-i18n'
import { i18n } from './core'

const KEY = 'run.attachFileLabel'

/**
 * The attached files label (`run.attachFileLabel`) in every loaded language: a
 * sent prompt carries the label of the language it was sent in, so a reader of
 * its files block (a side chat's title, SE-59) knows each. Reads the shared
 * instance, so it also serves code outside a component's setup.
 */
export function attachFileLabels(): string[] {
  // Seen as `useI18n()` types it: the instance's own message typing makes
  // `te(key, locale)` too deep for vue-tsc (TS2589).
  const g = i18n.global as unknown as Composer
  return g.availableLocales.filter((l) => g.te(KEY, l)).map((l) => g.t(KEY, {}, { locale: l }))
}
