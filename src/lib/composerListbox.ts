// The composer's `/` palette and `@` / `#` list are listboxes driven from the
// textarea (focus never leaves it), so the textarea names the open list and its
// highlighted row for screen readers. Pure, so the cases are tested by
// `node --test` (composerListbox.test.mjs).

/**
 * The `id` of row `index` of the listbox `listId`. The `opt` keeps it apart
 * from `useId()` ids: `v-<k>-<n>` under an async boundary would equal `v-<k>-<index>`.
 */
export function listboxOptionId(listId: string, index: number): string {
  return `${listId}-opt${index}`
}

export interface ComposerList {
  id: string
  /** The list is on screen (for the mention list: with rows, not the `#` notice). */
  open: boolean
  count: number
  index: number
}

export interface ComposerListAria {
  controls: string | undefined
  activeDescendant: string | undefined
}

/**
 * The textarea's `aria-controls` / `aria-activedescendant`: the slash list
 * first, as the keyboard handler (useComposerKeys). `undefined` makes Vue drop
 * the attribute when no list with rows is open.
 */
export function composerListAria(slash: ComposerList, mention: ComposerList): ComposerListAria {
  const list = slash.open && slash.count ? slash : mention.open && mention.count ? mention : null
  if (!list) return { controls: undefined, activeDescendant: undefined }
  const inRange = list.index >= 0 && list.index < list.count
  return { controls: list.id, activeDescendant: inRange ? listboxOptionId(list.id, list.index) : undefined }
}

export interface PointerPoint {
  x: number
  y: number
}

/**
 * False for a mousemove at the last seen point: the engines send one when the
 * list scrolls under a still pointer, and it must not take the highlight from
 * the keyboard row. The first move seen has nothing to compare with, so it counts.
 */
export function pointerMoved(prev: PointerPoint | null, next: PointerPoint): boolean {
  return !prev || prev.x !== next.x || prev.y !== next.y
}

export interface PointerTracker {
  /** Store a move seen anywhere (the pointer may rest off the rows). */
  record(p: PointerPoint): void
  /** A move over a row: whether it is a real move (pointerMoved), then store it. */
  moved(p: PointerPoint): boolean
}

/** One per composer: the last pointer point its rows compare against. */
export function pointerTracker(): PointerTracker {
  let last: PointerPoint | null = null
  return {
    record(p) {
      last = p
    },
    moved(p) {
      const moved = pointerMoved(last, p)
      last = p
      return moved
    },
  }
}
