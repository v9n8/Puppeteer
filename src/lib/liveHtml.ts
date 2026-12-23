// `v-live-html`: a `v-html` for markdown that is still streaming.
//
// `v-html` rebuilds the whole host on every reveal frame, so a drawn mermaid
// diagram or a closed code block above the growing text gets new nodes many
// times a second: its copy button, zoom toolbar and zoom state, and the find
// highlights are dropped before the user can use them. This directive keeps
// every leading top-level block whose HTML did not change and swaps only the
// rest, so finished blocks keep their nodes and their decorations.
//
// Blocks are compared on the HTML they were inserted from, never on the live
// DOM: decorators change it after insert (copy-code wraps a `pre`, file links
// replace text nodes, mermaid writes its SVG).

import type { Directive } from 'vue'

/** Top-level nodes of one render and their sources (same length, index-aligned). */
export interface Blocks {
  nodes: Node[]
  sources: string[]
}

/** Number of leading entries equal in both lists. */
export function keptPrefix(prev: readonly string[], next: readonly string[]): number {
  const max = Math.min(prev.length, next.length)
  let k = 0
  while (k < max && prev[k] === next[k]) k++
  return k
}

/** The ancestor of `node` (or `node`) whose parent is `host`; null when `node` is not under `host`. */
export function topOf<N extends { parentNode: N | null }>(node: N | null, host: N): N | null {
  for (let n = node; n; n = n.parentNode) {
    if (n.parentNode === host) return n
  }
  return null
}

/** Swap the stored blocks after the kept prefix for the new ones; returns the nodes now standing for the blocks. */
export function patchBlocks(host: HTMLElement, prev: Blocks, next: Blocks): Node[] {
  const k = keptPrefix(prev.sources, next.sources)
  const tops = prev.nodes.map((n) => topOf<Node>(n, host))
  // A decorator replaced a stored node (file links swap a bare path's text
  // node): the kept prefix can no longer be trusted, so rebuild like v-html.
  if (tops.includes(null)) {
    host.replaceChildren(...next.nodes)
    return next.nodes
  }
  // A Set: one wrapper is removed once, with the block it wraps.
  for (const top of new Set(tops.slice(k))) {
    if (top) host.removeChild(top)
  }
  host.append(...next.nodes.slice(k))
  return [...prev.nodes.slice(0, k), ...next.nodes.slice(k)]
}

interface HostState {
  html: string
  nodes: Node[]
  // Filled on the first update that changes the string: answers that never
  // change after mount (a finished session) pay one parse, as with v-html.
  sources?: string[]
}

const hosts = new WeakMap<HTMLElement, HostState>()

// A template parses inert: no image fetch or handler runs before insert.
function parse(html: string): Node[] {
  const tpl = document.createElement('template')
  tpl.innerHTML = html
  return Array.from(tpl.content.childNodes)
}

// The type prefix keeps a text node `<p>` (escaped) apart from an element `<p>`.
function sourceOf(n: Node): string {
  const body = n.nodeType === Node.ELEMENT_NODE ? (n as Element).outerHTML : (n.nodeValue ?? '')
  return `${n.nodeType}:${body}`
}

/**
 * Fills on `beforeMount` and settles on `beforeUpdate`, so every decorator's
 * `mounted` / `updated` on the same host sees the final DOM.
 */
export const vLiveHtml: Directive<HTMLElement, string> = {
  beforeMount: (host, { value }) => {
    const html = value ?? ''
    const nodes = parse(html)
    host.replaceChildren(...nodes)
    hosts.set(host, { html, nodes })
  },
  beforeUpdate: (host, { value, oldValue }) => {
    if (value === oldValue) return
    const html = value ?? ''
    const nodes = parse(html)
    const next = { nodes, sources: nodes.map(sourceOf) }
    const prev = hosts.get(host)
    if (!prev) {
      host.replaceChildren(...nodes)
      hosts.set(host, { html, ...next })
      return
    }
    // Same string, same parse: these line up with the stored nodes.
    const sources = prev.sources ?? parse(prev.html).map(sourceOf)
    hosts.set(host, { html, nodes: patchBlocks(host, { nodes: prev.nodes, sources }, next), sources: next.sources })
  },
}
