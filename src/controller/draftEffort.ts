/**
 * The Effort select of a new session on the Controller. Only a draft has one: a
 * started run keeps its own level (the Controller cannot see it, and a pick held
 * for a later turn could override one changed on the desktop). Levels follow the
 * desktop chip (effortLevelsFor): Claude from the model table, Codex from the
 * session's source catalog, all four when it does not say. Pure, so `node --test`
 * covers it.
 */
import { claudeEffortLevels, effortLevelsFor, type EffortLevel } from '../lib/engineOptions.ts'
import { sourceOf, type PickerCatalog, type PickerSelection } from './sessionPicker.ts'

/** The levels the draft's shown engine + model take; [] = no select (a started run,
 *  nothing resolved yet, or a model without effort). */
export function draftEffortLevels(runId: string | null, shown: PickerSelection | null, catalog: PickerCatalog): EffortLevel[] {
  if (runId || !shown) return []
  if (shown.engine === 'claude') return claudeEffortLevels(shown.model)
  return effortLevelsFor('codex', shown.model, { codex: sourceOf('codex', shown.accountId, catalog)?.models ?? [] })
}

/**
 * What the first turn sends: the pick when the shown model takes it, else nothing
 * (the Host's default). The desktop's `effortForLaunch` rule; not imported, as
 * composerChips.ts would pull desktop-only i18n keys into the Controller bundle.
 */
export function draftEffortToSend(pick: string, levels: readonly EffortLevel[]): string | undefined {
  return pick && levels.includes(pick as EffortLevel) ? pick : undefined
}

export interface DraftEffortChoices {
  /** '' = Default. */
  shown: string
  options: { value: string; label: string }[]
  /** "Effort: High": AppSelect's aria-label replaces the trigger's text, so it names the value too. */
  ariaLabel: string
}

/** The select: Default ('' = sent as nothing), then the levels. A pick the model does
 *  not take shows Default. null = no select. */
export function draftEffortChoices(t: (key: string) => string, pick: string, levels: readonly EffortLevel[]): DraftEffortChoices | null {
  if (!levels.length) return null
  const options = [
    { value: '', label: t('controller.composer.modelDefault') },
    ...levels.map((l) => ({ value: l, label: t(`settings.ai.effort.${l}`) })),
  ]
  const shown = draftEffortToSend(pick, levels) ?? ''
  const label = options.find((o) => o.value === shown)?.label ?? ''
  return { shown, options, ariaLabel: `${t('settings.ai.defaultEffort')}: ${label}` }
}
