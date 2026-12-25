// The selection toolbar's pure rules (components/SelectionToolbar.vue,
// composables/useSelectionSurface.ts): which declared surface owns a selection,
// which buttons it gets, what Copy MD copies, where the bar sits. Kept free of
// Vue / Tauri / `@/` imports so it can be unit-tested with `node --test`.
import { isFeatureOn, type FeatureTree } from './featureGate.ts'
import { rawMarkdownForSelection } from './selectionMarkdown.ts'

export type SelectionAction = 'quote' | 'quoteMain' | 'askSide' | 'translate' | 'copyMd' | 'saveNote'

/** Button order on the bar. */
export const SELECTION_ACTIONS: readonly SelectionAction[] = [
  'quote',
  'quoteMain',
  'askSide',
  'translate',
  'copyMd',
  'saveNote',
]

/**
 * Features each button needs, all of them on. Saving a note is useless without
 * the notes feature, even though the registry only marks it as a dependency
 * (the prop itself stays on, degraded).
 */
export const ACTION_FEATURES: Readonly<Record<SelectionAction, readonly string[]>> = {
  quote: ['text_tools.selection.quote'],
  // The side chat's second Quote, into the main session: Quote's switch.
  quoteMain: ['text_tools.selection.quote'],
  // A quote of the selection into a (side) chat: Quote's switch. The side chat
  // has no prop of its own; whether it can take the selection is ActionContext.canAskSide.
  askSide: ['text_tools.selection.quote'],
  translate: ['text_tools.selection.translate'],
  copyMd: ['text_tools.selection.copy_md'],
  saveNote: ['text_tools.selection.save_note', 'productivity.notes'],
}

/**
 * What a surface offers; a missing entry is off. "Ask on the side" is not
 * offered by a surface but by the side chat of the log it belongs to (canAskSideOn).
 */
export type SelectionAllow = Partial<Record<Exclude<SelectionAction, 'askSide'>, boolean>>

// Label of the Notes window, which can show the secret notes vault
// (lib/secretNotesWindow.ts). Off in every scope.
const EXCLUDED_LABELS: readonly string[] = ['secret-notes']

/**
 * Windows that never get the bar: the Secret vault, whose text must not be sent
 * to a model (Translate) or copied out by a shortcut.
 */
export function isSelectionExcludedWindow(search: string, label: string | null): boolean {
  if (new URLSearchParams(search).get('secretNotesWindow') === '1') return true
  return label !== null && EXCLUDED_LABELS.includes(label)
}

export interface ActionContext {
  /** This window is excluded (`isSelectionExcludedWindow`). */
  excludedWindow: boolean
  /** The surface has somewhere to send a quote right now. */
  hasQuoteTarget: boolean
  /** The surface has a "Quote to main session" target (only the side chat's log). */
  hasQuoteMainTarget: boolean
  /** A side chat can take a question about the selection now (canAskSideOn). */
  canAskSide: boolean
}

/** Buttons to show, in bar order. Empty = no bar. */
export function selectionActions(
  tree: FeatureTree,
  allow: SelectionAllow,
  ctx: ActionContext,
): SelectionAction[] {
  if (ctx.excludedWindow) return []
  const hasTarget = (action: SelectionAction) =>
    action === 'quote' ? ctx.hasQuoteTarget : action === 'quoteMain' ? ctx.hasQuoteMainTarget : true
  return SELECTION_ACTIONS.filter(
    (action) =>
      (action === 'askSide' ? ctx.canAskSide : allow[action] === true && hasTarget(action)) &&
      ACTION_FEATURES[action].every((id) => isFeatureOn(tree, id)),
  )
}

/** The two Quote buttons: Quote, and the side chat's "Quote to main session". */
export type QuoteAction = Extract<SelectionAction, 'quote' | 'quoteMain'>

/** Where a surface's Quote button sends the selection; null while the surface does not offer it. */
export function quoteTargetFor<T>(
  surface: { allow: SelectionAllow; quoteTarget?: () => T | null; quoteMainTarget?: () => T | null } | null | undefined,
  action: QuoteAction,
): T | null {
  if (!surface?.allow[action]) return null
  return (action === 'quote' ? surface.quoteTarget : surface.quoteMainTarget)?.() ?? null
}

/** The side chat of a window, as the bar sees it (composables/useSelectionSurface `SelectionAskSide`). */
export interface AskSideOwner<S> {
  /** The log it takes selections from: the main session's. */
  surface: S
  available: () => boolean
}

/**
 * How "Ask on the side" ended: a tab was `made`; no tab, and the side chat
 * already said why (`reported`: its list failed); `skipped`: another session
 * came on screen meanwhile, nothing failed; `failed`: no tab, nobody said so.
 */
export type AskSideResult = 'made' | 'reported' | 'skipped' | 'failed'

/** Whether the bar toasts "could not open a side chat": only for a failure nobody reported. */
export function askSideFailedToast(result: AskSideResult): boolean {
  return result === 'failed'
}

/**
 * "Ask on the side" as the Quote popover's target (SE-49): the popover takes the
 * note first, and only its Save asks the side chat for the tab, note included.
 * Cancel never calls `append`, so no tab is made.
 */
export function askSideQuoteTarget<A>(
  owner: { ask: (text: string, anchor: A | null, note?: string) => Promise<AskSideResult> },
  label: string,
  onFailed: () => void,
): { label: string; append: (text: string, anchor?: A | null, note?: string) => void } {
  return {
    label,
    append: (text, anchor, note) => {
      owner.ask(text, anchor ?? null, note).then(
        (result) => {
          if (askSideFailedToast(result)) onFailed()
        },
        (e) => {
          console.warn('ask on the side failed', e)
          onFailed()
        },
      )
    },
  }
}

/**
 * Whether a selection on `surface` gets "Ask on the side" (SE-14): only in the
 * log of the session the side chat sits beside, while it can fork that session.
 * Its own panel, the message fullscreen view and every other surface are
 * surfaces of their own; a window without a side chat (pop-outs, the vault) has
 * no owner.
 */
export function canAskSideOn<S>(owner: AskSideOwner<S> | null, surface: S): boolean {
  return !!owner && owner.surface === surface && owner.available()
}

/**
 * Whether the bar may reach the translation model for a surface — warm it
 * (`prewarm_translate`) or send it text (`translate_text`): only while that
 * surface's Translate button would show. Translate sends the text to a model,
 * so the vault and a switched-off `selection.translate` never get there.
 */
export function canTranslate(tree: FeatureTree, allow: SelectionAllow, excludedWindow: boolean): boolean {
  return selectionActions(tree, allow, { excludedWindow, hasQuoteTarget: false, hasQuoteMainTarget: false, canAskSide: false }).includes('translate')
}

/**
 * The surface owning a selection: one of whose elements holds its anchor or
 * focus. When surfaces nest, the innermost wins.
 */
export function pickSurface<S>(
  surfaces: readonly S[],
  elsOf: (surface: S) => readonly (Node | null | undefined)[],
  anchor: Node | null,
  focus: Node | null,
): S | null {
  const hits: { surface: S; el: Node }[] = []
  for (const surface of surfaces) {
    const el = elsOf(surface).find(
      (e): e is Node => !!e && ((!!anchor && e.contains(anchor)) || (!!focus && e.contains(focus))),
    )
    if (el) hits.push({ surface, el })
  }
  const inner = hits.find((h) => !hits.some((o) => o.el !== h.el && h.el.contains(o.el)))
  return inner?.surface ?? null
}

/**
 * What Copy MD puts on the clipboard: the raw markdown behind `selected` in the
 * surface's sources, or the selected text itself when no source holds it.
 */
export function copyMdText(sources: readonly string[], selected: string): string {
  return rawMarkdownForSelection(sources, selected) ?? selected
}

/**
 * A run transcript's Copy MD sources: the text its messages render from (user
 * prompts, assistant text, a result's own text), in transcript order. A prompt
 * left out would have its selection matched to a reply quoting it.
 */
export function transcriptMarkdownSources(
  entries: readonly { kind: string; text?: string }[],
): string[] {
  return entries.flatMap((e) =>
    (e.kind === 'user' || e.kind === 'text' || e.kind === 'result') && e.text ? [e.text] : [],
  )
}

/**
 * Whether scrolling `target` moves a surface's text (so the bar, anchored to a
 * viewport rect, is stale): the document, an ancestor of the surface, or a
 * scroller inside it.
 */
export function scrollMovesSurface(
  target: Node | null,
  els: readonly (Node | null | undefined)[],
  doc: Node,
): boolean {
  if (!target || target === doc) return true
  return els.some((el) => !!el && (target.contains(el) || el.contains(target)))
}

export interface Box {
  width: number
  height: number
}

const GAP = 6
const MARGIN = 8

/**
 * Top-left of the bar for a selection rect: under it, left-aligned; above it
 * when there is no room below; always kept inside the viewport.
 */
export function toolbarPosition(
  rect: { left: number; top: number; bottom: number },
  bar: Box,
  viewport: Box,
): { x: number; y: number } {
  let y = rect.bottom + GAP
  if (y + bar.height > viewport.height - MARGIN) y = rect.top - GAP - bar.height
  const x = Math.max(MARGIN, Math.min(rect.left, viewport.width - bar.width - MARGIN))
  y = Math.max(MARGIN, Math.min(y, viewport.height - bar.height - MARGIN))
  return { x, y }
}

/**
 * Top-left of the bar opened by a right-click at `point`: at the pointer, like
 * a context menu; to its left / above it when there is no room right / below;
 * always kept inside the viewport.
 */
export function pointToolbarPosition(
  point: { x: number; y: number },
  bar: Box,
  viewport: Box,
): { x: number; y: number } {
  let x = point.x
  if (x + bar.width > viewport.width - MARGIN) x = point.x - bar.width
  let y = point.y
  if (y + bar.height > viewport.height - MARGIN) y = point.y - bar.height
  x = Math.max(MARGIN, Math.min(x, viewport.width - bar.width - MARGIN))
  y = Math.max(MARGIN, Math.min(y, viewport.height - bar.height - MARGIN))
  return { x, y }
}
