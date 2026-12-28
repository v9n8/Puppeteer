// Comment on diff lines (TU-02): the Changed files diffs become a selection
// surface, so the toolbar's Quote works on selected lines, and a line's gutter
// button opens the same Quote popover. Both send one file quote (side, line
// range, excerpt with +/-/space markers, lib/diffAnchor) to this Session's
// composer through the route a file window's quote takes (lib/quoteAppend).
import type { Ref } from 'vue'
import { useToast } from '@/composables/useToast'
import { selectionQuoteNote, useSelectionSurface, type QuoteTarget, type SelectionSurface } from '@/composables/useSelectionSurface'
import { diffLineText, diffQuote, type DiffLineKind, type DiffLineRef, type DiffQuote } from '@/lib/diffAnchor'
import { sendQuote } from '@/lib/quoteAppend'
import { backendErrorText } from '@/lib/backendError'
import { useRunSession } from './useRunSession'

const KINDS: readonly string[] = ['add', 'del', 'ctx']
// Spaces apart the orders of the separate diff blocks of one file (one per Edit).
const BLOCK_SPAN = 1_000_000

export function useDiffComments(opts: { el: Ref<HTMLElement | null>; realLines: boolean }): {
  /** Gutter "Comment" on a line: the current selection if it includes this line, else this line alone. */
  commentOnLine: (lineEl: HTMLElement) => void
} {
  const { toast } = useToast()
  const { t, currentRun, runLabel } = useRunSession()

  const num = (v: string | undefined) => (v ? Number(v) : null)

  function lineRef(lineEl: HTMLElement): DiffLineRef | null {
    const kind = lineEl.dataset.lineKind
    const block = lineEl.closest<HTMLElement>('[data-diff-path]')
    if (!kind || !KINDS.includes(kind) || !block) return null
    const blocks = opts.el.value ? [...opts.el.value.querySelectorAll('[data-diff-path]')] : []
    const textEl = lineEl.querySelector<HTMLElement>('[data-line-text]')
    return {
      path: block.dataset.diffPath ?? '',
      kind: kind as DiffLineKind,
      oldNo: num(lineEl.dataset.lineOld),
      newNo: num(lineEl.dataset.lineNew),
      order: Math.max(0, blocks.indexOf(block)) * BLOCK_SPAN + Number(lineEl.dataset.lineOrder ?? 0),
      text: diffLineText(textEl?.dataset.lineText, textEl?.textContent ?? ''),
    }
  }

  /** The diff lines the live selection touches, in DOM order. */
  function selectedLines(): HTMLElement[] {
    const sel = window.getSelection()
    const root = opts.el.value
    if (!sel || sel.isCollapsed || !sel.rangeCount || !root) return []
    const range = sel.getRangeAt(0)
    return [...root.querySelectorAll<HTMLElement>('[data-line-kind]')].filter((l) => range.intersectsNode(l))
  }

  const refs = (els: HTMLElement[]) => els.map(lineRef).filter((r): r is DiffLineRef => r !== null)

  // The resolved excerpt is sent, not the text the toolbar saw: that one has no markers.
  function target(q: DiffQuote): QuoteTarget | null {
    const run = currentRun.value
    if (!run) return null
    const source = { path: q.path, ...(q.lines ? { lines: q.lines } : {}), ...(q.side ? { side: q.side } : {}) }
    return {
      label: runLabel(run),
      append: (_text, _anchor, note) => {
        sendQuote(run.id, q.excerpt, source, note, true).catch((e) => toast.error(t('errors.session.quoteFailed'), undefined, undefined, backendErrorText(e, t)))
      },
    }
  }

  const surface: SelectionSurface = {
    el: opts.el,
    allow: { quote: true },
    // Asked when the bar shows, while the selection still exists.
    quoteTarget: () => {
      const q = diffQuote(refs(selectedLines()), opts.realLines)
      return q ? target(q) : null
    },
  }
  useSelectionSurface(surface)

  function commentOnLine(lineEl: HTMLElement) {
    const selected = selectedLines()
    const q = diffQuote(refs(selected.includes(lineEl) ? selected : [lineEl]), opts.realLines)
    const to = q && target(q)
    if (!q || !to) return
    const r = (lineEl.querySelector('button') ?? lineEl).getBoundingClientRect()
    selectionQuoteNote.value = { surface, target: to, text: q.excerpt, anchor: null, at: { left: r.left, top: r.top, bottom: r.bottom } }
  }

  return { commentOnLine }
}
