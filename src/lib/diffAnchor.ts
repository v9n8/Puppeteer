// Comment on diff lines (TU-02): the selected lines of a diff turn into one
// file quote for the composer. A rendered diff line carries `diffLineAttrs`;
// the host reads them back from the DOM and `diffQuote` picks the side, the
// line range and the excerpt. Kept free of Vue / `@/` imports so it can be
// unit-tested with `node --test`.

export type DiffLineKind = 'add' | 'del' | 'ctx'

/** Attributes of one rendered diff line (row in unified view, cell in split view). */
export function diffLineAttrs(
  kind: DiffLineKind,
  oldNo: number | null | undefined,
  newNo: number | null | undefined,
  order: number,
): Record<string, string> {
  return {
    'data-line-kind': kind,
    'data-line-old': oldNo == null ? '' : String(oldNo),
    'data-line-new': newNo == null ? '' : String(newNo),
    'data-line-order': String(order),
  }
}

/**
 * Attribute of a line's text element. An empty line renders a space to keep
 * its height, so it is marked: a line that really is one space stays one.
 */
export function diffTextAttr(text: string): Record<string, string> {
  return { 'data-line-text': text ? '' : 'empty' }
}

/** A line's text read back from its element (`diffTextAttr`'s mark, its rendered text). */
export function diffLineText(mark: string | undefined, rendered: string): string {
  return mark === 'empty' ? '' : rendered
}

/** One diff line as read back from the view. `order` is its position in the file's diff. */
export interface DiffLineRef {
  path: string
  kind: DiffLineKind
  oldNo: number | null
  newNo: number | null
  order: number
  text: string
}

/** A diff selection as a quote. `side: 'old'` = only removed lines, numbered in the old file. */
export interface DiffQuote {
  path: string
  side?: 'old'
  lines?: { start: number; end: number }
  excerpt: string
}

const MARKER: Record<DiffLineKind, string> = { add: '+', del: '-', ctx: ' ' }

/**
 * One quote from the selected lines. Only the file the selection starts in
 * counts. Any added or context line puts the quote on the new side (the file
 * as it is now); only removed lines put it on the old side. Line numbers are
 * kept only when they are real file lines (`realLines`): an Edit snippet's
 * numbers are not. Null when no line is selected.
 */
export function diffQuote(lines: readonly DiffLineRef[], realLines: boolean): DiffQuote | null {
  if (!lines.length) return null
  const path = lines[0].path
  // The split view yields both cells of a context row: same `order`, kept once.
  const byOrder = new Map<number, DiffLineRef>()
  for (const l of lines) if (l.path === path && !byOrder.has(l.order)) byOrder.set(l.order, l)
  const kept = [...byOrder.values()].sort((a, b) => a.order - b.order)
  const newSide = kept.filter((l) => l.kind !== 'del')
  const numbers = newSide.length ? newSide.map((l) => l.newNo) : kept.map((l) => l.oldNo)
  // Markers are ASCII so the model reads a plain unified diff.
  const excerpt = kept.map((l) => MARKER[l.kind] + l.text.replace(/\r$/, '')).join('\n')
  const real = realLines && numbers.every((n): n is number => n != null)
  return {
    path,
    ...(newSide.length ? {} : { side: 'old' as const }),
    ...(real ? { lines: { start: Math.min(...(numbers as number[])), end: Math.max(...(numbers as number[])) } } : {}),
    excerpt,
  }
}
