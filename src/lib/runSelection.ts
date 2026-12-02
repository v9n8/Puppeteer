// Picking several History rows at once (CA-25): ⌘/Ctrl-click toggles a row,
// Shift-click adds the range from the anchor row, in the order the list shows
// (every page, not only the one on screen). Pure, so the rules are tested apart
// from the rail.
import { isImeKey } from './imeKey.ts'

export interface RunSelection {
  ids: ReadonlySet<string>
  /** The row a Shift-click range starts from: the last row toggled. */
  anchor: string | null
}

export const EMPTY_SELECTION: RunSelection = { ids: new Set(), anchor: null }

/** What a click with these keys does to the selection; null: a plain click (opens the row). */
export function clickIntent(
  ev: { metaKey: boolean; ctrlKey: boolean; shiftKey: boolean },
  isMac: boolean,
): 'toggle' | 'range' | null {
  if (ev.shiftKey) return 'range'
  if (isMac ? ev.metaKey : ev.ctrlKey) return 'toggle'
  return null
}

/** Add `id`, or take it out; it becomes the anchor either way. */
export function toggleRun(sel: RunSelection, id: string): RunSelection {
  const ids = new Set(sel.ids)
  if (ids.has(id)) ids.delete(id)
  else ids.add(id)
  return { ids, anchor: id }
}

/**
 * Add every row from the anchor to `id` (either direction) in `orderedIds`.
 * Without an anchor, or one no longer listed, only `id` is added and anchors.
 */
export function selectRange(sel: RunSelection, id: string, orderedIds: readonly string[]): RunSelection {
  const to = orderedIds.indexOf(id)
  if (to < 0) return sel
  const from = sel.anchor === null ? -1 : orderedIds.indexOf(sel.anchor)
  if (from < 0) return { ids: new Set([...sel.ids, id]), anchor: id }
  const [lo, hi] = from <= to ? [from, to] : [to, from]
  return { ids: new Set([...sel.ids, ...orderedIds.slice(lo, hi + 1)]), anchor: sel.anchor }
}

/** Drop the ids no longer listed (a row archived, trashed or filtered away). */
export function keepListed(sel: RunSelection, orderedIds: readonly string[]): RunSelection {
  const listed = new Set(orderedIds)
  const ids = new Set([...sel.ids].filter((id) => listed.has(id)))
  if (ids.size === sel.ids.size) return sel
  return { ids, anchor: sel.anchor !== null && listed.has(sel.anchor) ? sel.anchor : null }
}

interface BulkRun {
  id: string
  protected?: boolean
}

export type BulkAction = 'archive' | 'unarchive' | 'flag' | 'unread' | 'trash'

export interface BulkPlan<T> {
  /** The runs the action goes to, in the given order. */
  targets: T[]
  /** Left out because they (or a worker of theirs) run. */
  running: number
  /** Left out of a Trash because they are protected (the "Clear all" rule). */
  protected: number
}

/**
 * Which selected runs `action` touches. Archive and Trash leave running sessions
 * out (both are refused on them); a Trash also leaves protected ones out. A flag
 * goes to every one: a running session can carry a flag.
 */
export function planBulk<T extends BulkRun>(
  selected: readonly T[],
  action: BulkAction,
  isRunning: (run: T) => boolean,
): BulkPlan<T> {
  const plan: BulkPlan<T> = { targets: [], running: 0, protected: 0 }
  for (const run of selected) {
    if ((action === 'archive' || action === 'trash') && isRunning(run)) plan.running += 1
    else if (action === 'trash' && run.protected) plan.protected += 1
    else plan.targets.push(run)
  }
  return plan
}

/**
 * Where an Esc keydown started: inside the History rail, in a text field, menu or
 * dialog elsewhere (that Esc is theirs), or anywhere else (the body included: in
 * the macOS webview a clicked row button does not take the focus).
 */
export type EscOrigin = 'rail' | 'field' | 'other'

/**
 * Whether an Esc keydown empties History's selection: rows are picked, nobody
 * took the key first (`taken`: a dialog or menu was on screen when it was pressed, or
 * a handler prevented it), not the Esc that cancels IME text, not a field's own.
 */
export function escClearsSelection(
  e: Pick<KeyboardEvent, 'key' | 'defaultPrevented' | 'isComposing' | 'keyCode'>,
  picked: number,
  taken: boolean,
  origin: EscOrigin,
): boolean {
  return e.key === 'Escape' && !isImeKey(e) && picked > 0 && !taken && !e.defaultPrevented && origin !== 'field'
}

const ESC_POPUPS = '[role="menu"], [role="dialog"], [role="listbox"]'

/**
 * Whether a menu, dialog or listbox is on screen under `root`. Only a shown one
 * counts: a pane kept mounted with v-show (the Changed files tab's listbox) has
 * no layout box while hidden, and must not swallow History's Esc.
 */
export function popupOpen(root: Pick<ParentNode, 'querySelectorAll'>): boolean {
  return Array.from(root.querySelectorAll(ESC_POPUPS)).some((el) => el.getClientRects().length > 0)
}
