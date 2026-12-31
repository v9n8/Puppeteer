// Settings search: pure index + ranking behind the "Search settings" box
// (components/settings/SettingsSearch.vue). Kept free of Vue / Tauri / `@/`
// imports (settingsSections.ts only brings its icons) so `node --test` can run it. The rows come from settingsSearchRows.ts;
// each section is found by its own name on top of them, and each Features switch from the tree.
import { foldText } from './commandPalette.ts'
import {
  featureLabelKey, featureRows, filterByFeature, isFeatureOn, isFeatureUnavailable, isModuleAvailable, type FeatureTree,
} from './featureGate.ts'
import { featureRowId, switchesToFlip } from './featureHint.ts'
import type { SearchRow } from './settingsSearchRows.ts'
import { groupLabelKey, type SettingsGroupId, type SettingsSectionId } from './settingsSections.ts'

/** Most results the dropdown lists. */
export const MAX_SEARCH_RESULTS = 20

/** i18n key of a tab's name, for the "Group › Section › Tab" path of a result. */
export const TAB_LABEL_KEY: Partial<Record<SettingsSectionId, Record<string, string>>> = {
  shortcuts: { palette: 'settings.shortcuts.tabs.palette', keymap: 'settings.shortcuts.tabs.keymap' },
  limits: {
    context: 'settings.sessions.contextTitle',
    quota: 'settings.sessions.quotaTitle',
    unattended: 'settings.sessions.unattendedTitle',
    notify: 'settings.sessions.notifyTitle',
  },
  routing: { config: 'routing.tabs.config', report: 'routing.tabs.report', history: 'routing.tabs.history' },
}

interface SectionLike {
  id: SettingsSectionId
  group: SettingsGroupId
  labelKey: string
  feature?: string
}

type Translate = (key: string) => string

export interface SearchEntry {
  /** Row id (`search-id`), or `section:<id>` for a section's own name. */
  id: string
  section: SettingsSectionId
  group: SettingsGroupId
  sectionLabelKey: string
  tab?: string
  feature?: string
  /** True for a section's own name (no row to scroll to). */
  isSection: boolean
  label: string
  /** Folded label, current language then English. */
  labelFolded: string
  /** Folded synonyms + section name: matched after the label. */
  extraFolded: string
  /** Settings › Features switch this entry is (module `integrations` or prop `integrations.google`). */
  switchId?: string
  /** i18n key of the switch's module, the last part of its path. */
  moduleLabelKey?: string
}

/**
 * Entries for every section (by name), every declared row and, right after the
 * rows of Features, every module and visible switch of `tree`. A row of a module
 * the tree does not offer (locked off, or the tree not loaded) is left out, as
 * its screen does not show it; so is a section whose own switch is locked off.
 */
export function settingsSearchIndex(
  sections: readonly SectionLike[],
  rows: Record<string, SearchRow[]>,
  t: Translate,
  tEn: Translate,
  tree: FeatureTree = [],
): SearchEntry[] {
  const out: SearchEntry[] = []
  for (const s of sections) {
    // A section behind a locked switch: nothing turns it on, so it would lead nowhere.
    if (s.feature && isFeatureUnavailable(tree, s.feature)) continue
    const sectionName = t(s.labelKey)
    const base = { section: s.id, group: s.group, sectionLabelKey: s.labelKey, feature: s.feature }
    out.push({
      ...base,
      id: `section:${s.id}`,
      isSection: true,
      label: sectionName,
      labelFolded: foldText(`${sectionName} ${tEn(s.labelKey)}`),
      extraFolded: '',
    })
    for (const r of rows[s.id] ?? []) {
      if (r.module && !isModuleAvailable(tree, r.module)) continue
      const label = t(r.labelKey)
      out.push({
        ...base,
        id: r.id,
        tab: r.tab,
        isSection: false,
        label,
        labelFolded: foldText(`${label} ${tEn(r.labelKey)}`),
        extraFolded: foldText(`${r.keywordsKey ? `${t(r.keywordsKey)} ${tEn(r.keywordsKey)}` : ''} ${sectionName} ${tEn(s.labelKey)}`),
      })
    }
    if (s.id === 'features') out.push(...switchEntries(base, tree, t, tEn))
  }
  return out
}

/**
 * One entry per module and per visible prop. The extra text is the module name
 * only: leaving out "Features" keeps a search for the section's name as it was.
 */
function switchEntries(
  base: Pick<SearchEntry, 'section' | 'group' | 'sectionLabelKey'>,
  tree: FeatureTree,
  t: Translate,
  tEn: Translate,
): SearchEntry[] {
  const out: SearchEntry[] = []
  for (const m of featureRows(tree)) {
    const moduleLabelKey = featureLabelKey(m.module)
    const moduleFolded = foldText(`${t(moduleLabelKey)} ${tEn(moduleLabelKey)}`)
    for (const id of [m.module, ...m.props.map((p) => p.id)]) {
      const key = featureLabelKey(id)
      const label = t(key)
      out.push({
        ...base,
        id: featureRowId(id),
        feature: id,
        switchId: id,
        moduleLabelKey,
        isSection: false,
        label,
        labelFolded: foldText(`${label} ${tEn(key)}`),
        extraFolded: id === m.module ? '' : moduleFolded,
      })
    }
  }
  return out
}

/**
 * Entries matching every word of `query` (case and accents ignored). Entries
 * whose feature is off stay (see isEntryOff); only while the tree is not loaded
 * — every gated id then reads as off — are they left out. A word in the row's
 * name ranks first, then in its keywords or section name; a section's own name
 * before rows of equal rank. At most MAX_SEARCH_RESULTS.
 */
export function searchSettings(index: readonly SearchEntry[], query: string, tree: FeatureTree): SearchEntry[] {
  const words = foldText(query).split(/\s+/).filter(Boolean)
  if (!words.length) return []
  const visible = tree.length ? index : filterByFeature([...index], tree)
  const scored: { entry: SearchEntry; rank: number; at: number }[] = []
  visible.forEach((entry, at) => {
    if (words.every((w) => entry.labelFolded.includes(w))) scored.push({ entry, rank: entry.isSection ? 0 : 1, at })
    else if (words.every((w) => entry.labelFolded.includes(w) || entry.extraFolded.includes(w))) scored.push({ entry, rank: 2, at })
  })
  scored.sort((a, b) => a.rank - b.rank || a.at - b.at)
  return scored.slice(0, MAX_SEARCH_RESULTS).map((s) => s.entry)
}

/** "Group › Section" (+ " › Tab") of a result, in the app language. */
export function resultPath(entry: SearchEntry, t: Translate): string {
  const parts = [t(groupLabelKey(entry.group)), t(entry.sectionLabelKey)]
  const tabKey = entry.tab ? TAB_LABEL_KEY[entry.section]?.[entry.tab] : undefined
  if (tabKey) parts.push(t(tabKey))
  if (entry.moduleLabelKey) parts.push(t(entry.moduleLabelKey))
  return parts.join(' › ')
}

/** True when the entry's feature (section, row or switch) is off in a loaded tree. */
export function isEntryOff(entry: SearchEntry, tree: FeatureTree): boolean {
  return tree.length > 0 && entry.feature !== undefined && !isFeatureOn(tree, entry.feature)
}

export type SearchTarget = { kind: 'place' } | { kind: 'features'; ids: string[] }

/**
 * Where picking a result goes: its own place, or Settings › Features on the
 * switches to turn on. An entry that is off never opens its own section, which
 * is hidden. A switch opens itself, after its module when the module is off
 * (the switch cannot be flipped until then).
 */
export function searchTarget(entry: SearchEntry, tree: FeatureTree): SearchTarget {
  if (entry.switchId) {
    const ids = switchesToFlip(tree, [entry.switchId])
    return { kind: 'features', ids: ids.includes(entry.switchId) ? ids : [...ids, entry.switchId] }
  }
  if (entry.feature !== undefined && isEntryOff(entry, tree)) {
    return { kind: 'features', ids: switchesToFlip(tree, [entry.feature]) }
  }
  return { kind: 'place' }
}
