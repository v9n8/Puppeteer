// "Turn on in Features": an entry hidden because its feature is off points at
// the switch that brings it back, and the link lands on that switch in
// Settings › Features. Kept free of Vue / Tauri / `@/` imports so the helpers
// can be unit-tested with `node --test` (like featureGate).
import { HIDDEN_PROPS, featureLabelKey, isFeatureOn, type FeatureTree } from './featureGate.ts'
import { settingsCrumbKeys } from './settingsSections.ts'

type Translate = (key: string, params?: Record<string, unknown>) => string

/**
 * The switch the user must turn on for each id that is off — the module when
 * the module itself is off, since its props cannot be flipped until it is on.
 * `a|b` counts as off only when every side is. In registry order, each switch
 * once; on, unknown and hidden ids give nothing (no row to point at), and a
 * locked prop is always on.
 */
export function switchesToFlip(tree: FeatureTree, ids: readonly string[]): string[] {
  const wanted = new Set<string>()
  for (const id of ids) {
    if (isFeatureOn(tree, id)) continue
    for (const part of id.split('|')) {
      for (const m of tree) {
        if (m.module === part) wanted.add(m.module)
        const p = m.props.find((x) => x.id === part)
        if (!p) continue
        if (!m.enabled) wanted.add(m.module)
        else if (!p.effective && !HIDDEN_PROPS.has(p.id)) wanted.add(p.id)
      }
    }
  }
  const out: string[] = []
  for (const m of tree) {
    if (wanted.has(m.module)) out.push(m.module)
    for (const p of m.props) if (wanted.has(p.id)) out.push(p.id)
  }
  return out
}

/**
 * Where the switches of `ids` are, for the button's tooltip: "Settings › General
 * › Features" (the same keys as the Settings header, so the two never drift) and,
 * per module in the order of `ids`, the module's name and the names of its
 * switches (none when the module itself is the switch).
 */
export function featureHintPath(
  ids: readonly string[],
  t: Translate,
): { base: string; groups: { module: string; switches: string[] }[] } {
  const byModule = new Map<string, string[]>()
  for (const id of ids) {
    // Module ids have no dot, so a prop's module is the text before its first one.
    const module = id.split('.')[0]
    const switches = byModule.get(module) ?? []
    if (id !== module) switches.push(t(featureLabelKey(id)))
    byModule.set(module, switches)
  }
  return {
    base: settingsCrumbKeys('features').map((k) => t(k)).join(' › '),
    groups: [...byModule].map(([module, switches]) => ({ module: t(featureLabelKey(module)), switches })),
  }
}

/** `data-settings-id` of a module or prop row in Settings › Features. */
export function featureRowId(id: string): string {
  return `feature:${id}`
}

/**
 * What a `?feature=` link opens: the groups to expand (a prop row exists only
 * while its group is open) and the rows to light, in registry order. A module
 * id lights its header row, which is always shown, so its group stays as it is.
 * Unknown and hidden ids are dropped; `a|b` parts are read one by one.
 */
export function featuresToReveal(tree: FeatureTree, ids: readonly string[]): { expand: string[]; rows: string[] } {
  const asked = new Set(ids.flatMap((id) => id.split('|')))
  const expand: string[] = []
  const rows: string[] = []
  for (const m of tree) {
    if (asked.has(m.module)) rows.push(featureRowId(m.module))
    for (const p of m.props) {
      if (!asked.has(p.id) || HIDDEN_PROPS.has(p.id)) continue
      if (!expand.includes(m.module)) expand.push(m.module)
      rows.push(featureRowId(p.id))
    }
  }
  return { expand, rows }
}
