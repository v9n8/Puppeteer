/**
 * Keeps the reader's place in the live output across a layout resize.
 *
 * When the question panel opens or closes (or the split is dragged), the output
 * column changes width, text re-wraps and the total scrollHeight changes. A
 * pixel-based scrollTop then points at different content, so the reader jumps.
 * Anchoring on an *element* near the top of the viewport and restoring
 * scrollTop after the reflow keeps that element put.
 */
export type ScrollAnchor = { bottom: true } | { el: Element; offset: number }

/**
 * The block entries to anchor on. The scrollable output may wrap its content in
 * a single container (StreamLog's `.space-y-3` root, or the legacy markdown
 * div), so descend through single-child wrappers to reach the actual list.
 */
export function outputBlocks(root: Element): Element[] {
  let node: Element = root
  while (node.children.length === 1) node = node.children[0]
  return Array.from(node.children)
}

/** The bottom when pinned (no element anchor needed), else the first visible block. */
export function captureAnchor(el: Element, pinned: boolean): ScrollAnchor | null {
  if (pinned) return { bottom: true }
  const top = el.getBoundingClientRect().top
  for (const node of outputBlocks(el)) {
    const r = node.getBoundingClientRect()
    if (r.height > 0 && r.bottom >= top) return { el: node, offset: r.top - top }
  }
  return null
}

/** The scrollTop that puts the anchor back where it was; null when nothing moved. */
export function anchoredScrollTop(el: Element, a: ScrollAnchor): number | null {
  if ('bottom' in a) return el.scrollHeight
  const top = el.getBoundingClientRect().top
  const delta = (a.el.getBoundingClientRect().top - top) - a.offset
  return delta ? el.scrollTop + delta : null
}
