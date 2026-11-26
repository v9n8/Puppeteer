// Live partial messages for lib/streamEvents. Kept free of Vue / DOM / `@/`
// imports so it can be unit-tested with `node --test`.
import type { StreamEntry } from './streamEvents'

// ── Partial messages (`includePartialMessages`) ──────────────────────────────
// Live runs receive `stream_event`s wrapping the Anthropic streaming events.
// A text/thinking `content_block_start` opens a `streaming` entry, its deltas
// grow it, and the complete `assistant` message that follows replaces it in
// place (see `partialSlot`). Deltas are never persisted, so a saved log parses
// exactly as before. Only the main thread streams: subagent blocks interleave
// with it and keep arriving whole.

type PartialKind = 'text' | 'thinking'

export function applyPartialEvent(entries: StreamEntry[], e: Record<string, unknown>): void {
  if (e.parent_tool_use_id != null) return
  const ev = e.event as Record<string, unknown> | undefined
  if (!ev) return
  if (ev.type === 'content_block_start') {
    const cb = ev.content_block as Record<string, unknown> | undefined
    if (cb?.type === 'text') entries.push({ kind: 'text', text: String(cb.text ?? ''), streaming: true })
    else if (cb?.type === 'thinking') entries.push({ kind: 'thinking', text: String(cb.thinking ?? ''), streaming: true })
    else return
    openBlocks.set(entries, [...(openBlocks.get(entries) ?? []), entries.length - 1])
    return
  }
  if (ev.type !== 'content_block_delta') return
  const d = ev.delta as Record<string, unknown> | undefined
  const [kind, chunk]: [PartialKind, unknown] | [null, null] =
    d?.type === 'text_delta' ? ['text', d.text]
      : d?.type === 'thinking_delta' ? ['thinking', d.thinking]
        : [null, null]
  if (!kind || typeof chunk !== 'string' || !chunk) return
  // Deltas belong to the block opened last. If there is none (the view
  // attached mid-block), drop them: the complete message still arrives.
  const open = streamingIndices(entries)
  const i = open[open.length - 1]
  const target = i === undefined ? undefined : entries[i]
  if (target?.kind !== kind) return
  // New object, not a mutation: StreamLog's v-memo keys on entry identity.
  entries[i] = { ...target, text: target.text + chunk }
}

/** How far back streaming entries are looked for when none is remembered
 *  (the view attached mid-block): a turn's open blocks sit near the tail. */
const PARTIAL_LOOKBACK = 50

// Per entries array: the indices of the blocks opened by `content_block_start`,
// and the main thread's latest message with its text blocks so far. A
// background subagent can push any number of entries between two blocks of a
// main-thread message, so a fixed look-back loses them. Keyed by the array, not
// the state: the live store wraps the same array in a new state object on every
// event, and paging swaps in a new array, which starts with nothing remembered.
const openBlocks = new WeakMap<StreamEntry[], number[]>()
const mainMessage = new WeakMap<StreamEntry[], { mid: string; textBlocks: number }>()

const isStreaming = (en: StreamEntry | undefined): boolean =>
  (en?.kind === 'text' || en?.kind === 'thinking') && !!en.streaming

/**
 * Indices (ascending) of the entries still being streamed: the remembered ones
 * that still are (a replaced or settled block drops out), plus any near the tail.
 */
function streamingIndices(entries: StreamEntry[]): number[] {
  const found = new Set((openBlocks.get(entries) ?? []).filter((i) => isStreaming(entries[i])))
  for (let i = entries.length - 1; i >= Math.max(0, entries.length - PARTIAL_LOOKBACK); i--) {
    if (isStreaming(entries[i])) found.add(i)
  }
  const out = [...found].sort((a, b) => a - b)
  openBlocks.set(entries, out)
  return out
}

/**
 * Index of the streaming entry a complete `kind` block should replace: the
 * earliest open one of that kind (a message's blocks stream in order, then
 * arrive whole in the same order). -1 when the block wasn't streamed.
 */
export function partialSlot(entries: StreamEntry[], kind: PartialKind): number {
  return streamingIndices(entries).find(i => entries[i].kind === kind) ?? -1
}

/** How many text blocks of message `mid` are already in (a message's blocks sit together). */
export function priorTextBlocks(entries: StreamEntry[], mid: string): number {
  const main = mainMessage.get(entries)
  if (main?.mid === mid) return main.textBlocks
  let n = 0
  for (let i = entries.length - 1; i >= Math.max(0, entries.length - PARTIAL_LOOKBACK); i--) {
    const en = entries[i]
    if (en.kind === 'text' && en.mid === mid) n++
  }
  return n
}

/** Note that main-thread message `mid` now has `textBlocks` text blocks in `entries` (read by `priorTextBlocks`). */
export function countMainTextBlocks(entries: StreamEntry[], mid: string, textBlocks: number): void {
  mainMessage.set(entries, { mid, textBlocks })
}

/** Settle entries left open by a turn that ended without its complete block. */
export function settlePartials(entries: StreamEntry[]): void {
  for (const i of streamingIndices(entries)) {
    const en = entries[i] as { kind: PartialKind; text: string }
    entries[i] = { kind: en.kind, text: en.text }
  }
  openBlocks.delete(entries)
}
