// What a project's Claude settings grant (runs::project_trust, `MustAsk.details`), shaped
// for the confirm dialog: one group per file, one section per key. The backend already
// redacted and capped every text and sends env names only. Imports only a type, so
// node --test loads it directly.
import type { ConfirmDetailGroup } from '@/composables/useConfirm'

export interface TrustItem {
  text: string
  /** A rule or folder that grants a whole tool or the whole disk. */
  broad: boolean
}

export interface KeyDetail {
  file: string
  key: string
  items: TrustItem[]
  /** Items cut by the backend's cap. */
  more: number
}

export interface TrustLabels {
  broad: string
  more: (n: number) => string
  envNote: string
}

/** Grouped by file in first-seen order, keys in the backend's order. */
export function toConfirmDetails(details: KeyDetail[] | undefined, labels: TrustLabels): ConfirmDetailGroup[] {
  const groups = new Map<string, ConfirmDetailGroup>()
  for (const detail of details ?? []) {
    let group = groups.get(detail.file)
    if (!group) {
      group = { title: detail.file, sections: [] }
      groups.set(detail.file, group)
    }
    group.sections.push({
      label: detail.key,
      // A key with no item (env that is not an object) still names itself, as before.
      ...(detail.key === 'env' ? { hint: labels.envNote } : {}),
      items: detail.items.map((item) => (item.broad ? { text: item.text, warn: labels.broad } : { text: item.text })),
      ...(detail.more > 0 ? { more: labels.more(detail.more) } : {}),
    })
  }
  return [...groups.values()]
}
