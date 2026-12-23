// The composer's model picker (components/sessions/modelPicker): the rows it
// shows, how it names and searches models, which engines its rail offers, the
// colour of a risky permission mode and where its popover sits. The picker only
// displays: each composer computes these rows from its own state, so the main
// composer and the Side chat share one component. Pure, so tests cover it.
import { EDGE_MARGIN, PANEL_GAP } from './runSettingsPlacement.ts'
import type { AccountMenuRow } from './accountMenu'

export type PickerEngine = 'claude' | 'codex'
/** Rail order: Claude first, then Codex. */
export const PICKER_ENGINES: readonly PickerEngine[] = ['claude', 'codex']

/** One model the list shows. `id` is the bare model ID (not the `engine:id` pick value). */
export interface PickerModelRow {
  engine: PickerEngine
  id: string
  /** The catalog's description as is; modelLabels decides whether it is a name. */
  description?: string
  /** ★: what this engine runs with no pick (markDefault). */
  isDefault?: boolean
}

/** One effort level of the current model (the composer's effort options). */
export interface PickerEffortRow {
  value: string
  /** Already translated. */
  label: string
  /** A saved level the model does not take: shown muted and as the title. */
  description?: string
  isDefault?: boolean
}

/** One permission mode (markDefault over permissionModeOptions). */
export interface PickerModeRow {
  value: string
  label: string
  /** The mode's explanation, shown under the icon bar. */
  tooltip?: string
  isDefault?: boolean
}

/** Account rows exactly as accountMenuRows builds them. */
export type PickerAccountRow = AccountMenuRow

/** Which part `open(section)` puts focus on. */
export type PickerSection = 'model' | 'effort'

export interface PickerRailTab {
  engine: PickerEngine
  /** The other engine of a Session that already ran: shown, explained, not pickable. */
  disabled: boolean
  /** The engine the run uses now (the rail's dot). */
  inUse: boolean
}

export type PermissionTone = 'danger' | 'warning' | null

export interface PickerClosed {
  reason: 'esc' | 'outside' | 'effort' | 'toggle' | 'api'
  /** How it was opened: by its button (the picker gives focus back) or by `open()` (the host does). */
  via: 'trigger' | 'api'
}

const ENGINE_PREFIX = /^(claude|codex)\s+/i
const SENTENCE_END = /[.!?:]$/

// The Claude CLI names its models ("Opus 5.5 (1M)"); a Codex catalog may send
// a sentence there instead. Short, one line, few words, no closing punctuation
// reads as a name; anything else would make a long, odd row, so the ID shows.
function readableName(description: string | undefined): string | null {
  const name = description?.trim() ?? ''
  if (!name || name.length > 32 || /\n/.test(name) || SENTENCE_END.test(name)) return null
  return name.split(/\s+/).length <= 4 ? name : null
}

/** The list's label (`full`) and the button's (`short`, no leading engine word); the ID when there is no name. */
export function modelLabels(row: { id: string; description?: string }): { full: string; short: string } {
  const name = readableName(row.description)
  if (!name) return { full: row.id, short: row.id }
  return { full: name, short: name.replace(ENGINE_PREFIX, '') || name }
}

/** Rows whose name or ID contains `query`, ignoring case and surrounding spaces; all rows when it is empty. */
export function filterPickerModels<T extends { id: string; description?: string }>(rows: readonly T[], query: string): T[] {
  const q = query.trim().toLowerCase()
  if (!q) return [...rows]
  return rows.filter((row) => modelLabels(row).full.toLowerCase().includes(q) || row.id.toLowerCase().includes(q))
}

/**
 * The rail's tabs. `engines`: the engines with a model to offer. The engine in
 * use always has its tab (its list then shows why nothing fits). A Session that
 * already ran cannot change engine, so the other tab is disabled; the Side chat
 * always runs on its Session's engine, so the other one is not shown at all.
 */
export function pickerRail(o: {
  engines: readonly PickerEngine[]
  engine: PickerEngine
  locked: boolean
  sideChat: boolean
}): PickerRailTab[] {
  const shown = PICKER_ENGINES.filter((e) => e === o.engine || (!o.sideChat && o.engines.includes(e)))
  return shown.map((e) => ({ engine: e, disabled: o.locked && e !== o.engine, inUse: e === o.engine }))
}

/** The modes worth a colour on the picker's button: bypassing permissions (danger) and plan (warning). */
export function permissionTone(mode: string): PermissionTone {
  if (mode === 'bypassPermissions') return 'danger'
  if (mode === 'plan') return 'warning'
  return null
}

/**
 * Where the teleported popover sits: above its button, left edges aligned
 * (`left`) or right edges aligned (`right`, for a button at a panel's right
 * edge), clamped to the window like the Run options panel.
 */
export function placeModelPicker(
  anchor: { left: number; right: number; top: number },
  panel: { width: number; height: number },
  viewport: { width: number; height: number },
  align: 'left' | 'right',
): { left: number; top: number } {
  const start = align === 'right' ? anchor.right - panel.width : anchor.left
  // `max` outside `min`: a popover larger than the window keeps its left / top edge visible.
  const left = Math.max(EDGE_MARGIN, Math.min(start, viewport.width - panel.width - EDGE_MARGIN))
  const above = anchor.top - PANEL_GAP - panel.height
  const top = Math.max(EDGE_MARGIN, Math.min(above, viewport.height - panel.height - EDGE_MARGIN))
  return { left, top }
}

/**
 * The button's accessible name: the text it shows first ("Opus 5.5 High"), so a
 * voice command or a screen reader uses the same words as the screen, then the
 * details its tooltip lists.
 */
export function pickerTriggerName(visible: readonly string[], details: readonly string[]): string {
  return [visible.filter(Boolean).join(' '), ...details].filter(Boolean).join(' · ')
}

/**
 * Take focus out of a popover that is closing. Its leave transition keeps it, and
 * the row just used, in the DOM a moment longer: a later focusIfLost sees no loss,
 * then the popover goes and focus falls to <body>. `target` gets focus when it
 * gives one; otherwise focus is dropped now, so the host's focusIfLost takes over.
 * Focus already lost (<body> or none) goes to `target` too: in WebKit a mouse
 * click does not focus the clicked button and blurs the search box. Focus on
 * any other element outside the popover is left alone.
 */
export function moveFocusOut(
  panel: { contains: (node: Node | null) => boolean } | null | undefined,
  target: (() => { focus: () => void } | null | undefined) | null,
  doc: { activeElement: Element | null; body: Element | null } = document,
): void {
  if (!panel) return
  const active = doc.activeElement
  const inside = !!active && panel.contains(active)
  if (!inside && active && active !== doc.body) return
  const next = target?.()
  if (next) next.focus()
  else if (inside) (active as HTMLElement).blur()
}
