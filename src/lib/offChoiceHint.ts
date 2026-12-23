// The tail of an "Add …" menu (channels, connections): which types are missing
// because their switch is off, so the menu can name them and point at the
// switch. Kept free of Vue / Tauri / `@/` imports so it can be unit-tested with
// `node --test` (like featureGate).
import { featureLabelKey, isFeatureOn, type FeatureTree } from './featureGate.ts'

/** What the helper reads of a channel or connection type. */
export interface OffChoiceType {
  feature?: string
  labelKey: string
}

function knowsFeature(tree: FeatureTree, id: string): boolean {
  return tree.some((m) => m.module === id || m.props.some((p) => p.id === id))
}

/**
 * The switches of the types that are off, and the i18n key naming each, in the
 * order of `types`, each switch once. A switch shared by several types is named
 * by its own label (one "Telegram" for the import and the bot); a single type
 * keeps its short type name (the Google switch label is a whole sentence).
 * An empty tree (not loaded, or the read failed) and ids the tree does not know
 * give nothing: isFeatureOn calls both "off", which would claim a type is off
 * with no switch to turn on.
 */
export function offChoices(
  types: readonly OffChoiceType[],
  tree: FeatureTree,
): { features: string[]; labelKeys: string[] } {
  const features: string[] = []
  const labelKeys: string[] = []
  for (const type of types) {
    const f = type.feature
    if (!f || features.includes(f) || !knowsFeature(tree, f) || isFeatureOn(tree, f)) continue
    const shared = types.filter((x) => x.feature === f).length > 1
    features.push(f)
    labelKeys.push(shared ? featureLabelKey(f) : type.labelKey)
  }
  return { features, labelKeys }
}
