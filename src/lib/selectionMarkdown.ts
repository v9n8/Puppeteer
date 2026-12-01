// Selection → RAW markdown: map the plain text a user highlighted on a RENDERED markdown
// surface (a transcript message, a previewed .md) back onto the markdown SOURCE it was
// rendered from, so "Copy MD" puts the author's original syntax on the clipboard (fences,
// tables, `$…$` math, links) instead of the flattened text the browser would copy.
//
// Why match the source instead of serializing the DOM back to markdown: the source is
// already in state (a message's block text, the previewed file's text), so slicing it
// returns the EXACT bytes the model/author wrote. A re-serializer could only ever produce
// an equivalent rewrite, and would have to special-case Shiki's per-token spans and
// mermaid's SVG — neither of which carries its source text.
//
// Kept free of imports so it can be unit-tested with `node --test`.
//
// Matching runs on a "skeleton" of each string: letters + digits only. Every
// markdown marker (`**`, `` ` ``, `#`, `-`, `|`, `[](…)`) is punctuation, so it drops out of
// BOTH sides — which is what makes a plain-text needle findable inside marked-up source,
// and what lets a selection span several blocks (the `\n\n## ` between them is invisible to
// the skeleton). Text the renderer does NOT show still lives in the source skeleton though
// (chiefly a link's URL and an image's src), so a selection crossing one is no longer
// contiguous there — hence the second, gap-tolerant pass. Case is matched exactly across
// every source first, and only then ignored: a reply often repeats the prompt (or another
// reply) in a different case, and the first source matching loosely is not always the one
// the selection came from.

const WORD = /[\p{L}\p{N}]/u

// Skeleton chars + the source index each of them came from (so a skeleton range maps back
// to a raw slice).
type Skeleton = { chars: string; at: number[] }

function skeletonize(s: string, fold: boolean): Skeleton {
  let chars = ''
  const at: number[] = []
  for (let i = 0; i < s.length; i++) {
    const c = s[i] as string
    if (!WORD.test(c)) continue
    chars += fold ? c.toLowerCase() : c
    at.push(i)
  }
  return { chars, at }
}

// Gap-tolerant pass tuning. ANCHOR = how many leading needle chars must sit contiguously in
// the source to consider a start position (short enough that a link right after the first
// word doesn't break every candidate, long enough not to anchor on noise). MAX_GAP caps a
// single skipped run — a link URL / image src is well under this; a bigger jump means we
// drifted into unrelated source.
const ANCHOR = 4
const MAX_GAP = 160

// Locate `needle` in `hay` allowing the haystack to skip characters the renderer never
// showed. Greedy (no backtracking) per anchor position, but every anchor occurrence is
// tried, so a wrong first guess doesn't lose the match. Returns a skeleton range, or null.
function findWithGaps(hay: string, needle: string): [number, number] | null {
  const anchor = needle.slice(0, Math.min(ANCHOR, needle.length))
  const budget = Math.max(200, needle.length)
  for (let from = hay.indexOf(anchor); from >= 0; from = hay.indexOf(anchor, from + 1)) {
    let h = from + anchor.length
    let n = anchor.length
    let skipped = 0
    while (n < needle.length) {
      const next = hay.indexOf(needle[n] as string, h)
      if (next < 0) break
      const gap = next - h
      if (gap > MAX_GAP || skipped + gap > budget) break
      skipped += gap
      h = next + 1
      n++
    }
    if (n === needle.length) return [from, h]
  }
  return null
}

// `$` is in the run because inline math (`$E = mc^2$`) is delimited the same way — and the
// symmetry requirement below keeps it from eating a lone currency `$` out of prose.
const MARKER_RUN = /[*_~`$]+$/

// Grow the raw slice out to markdown boundaries so what lands on the clipboard is still
// valid markdown:
//   0. Re-attach the punctuation the selection itself started or ended on (`.`, `)`, the
//      quotes and brackets of `"key": [`) — the skeleton dropped it, so the range starts at
//      the first letter and stops at the last one. Only what the source holds right there.
//   1. Inline emphasis/code is delimited by a marker run on BOTH sides (`**x**`, `` `x` ``).
//      Absorb a leading run only when the same run trails the slice — otherwise a selection
//      that merely starts after the underscore in `snake_case` would gain a stray `_`.
//   2. A selection starting at the beginning of a line's CONTENT pulls in that line's block
//      marker (`- `, `1. `, `## `, `> `, `- [x] `), so a copied bullet pastes as a bullet
//      instead of a paragraph. Only marker characters may sit in between — real prose before
//      the match means the selection genuinely starts mid-line.
const BLOCK_PREFIX = /^[ \t>#*+\-0-9.[\]x]*$/i

// The non-word text a selection starts and ends on, longest first: as selected (spaces
// included), then only the punctuation touching the words — the rendered spacing can differ
// from the source's.
type EdgeRuns = { lead: string[]; tail: string[] }

function edgeRuns(selected: string): EdgeRuns {
  const s = selected.trim()
  const lead = /^[^\p{L}\p{N}]+/u.exec(s)?.[0] ?? ''
  const tail = /[^\p{L}\p{N}]+$/u.exec(s)?.[0] ?? ''
  return {
    lead: [lead, /[^\p{L}\p{N}\s]*$/u.exec(lead)?.[0] ?? ''].filter(Boolean),
    tail: [tail, /^[^\p{L}\p{N}\s]*/u.exec(tail)?.[0] ?? ''].filter(Boolean),
  }
}

function expandToMarkdownBounds(
  raw: string,
  start: number,
  end: number,
  edges: EdgeRuns,
): [number, number] {
  let s = start
  let e = end
  const tail = edges.tail.find((r) => raw.startsWith(r, e))
  if (tail) e += tail.length
  const lead = edges.lead.find((r) => raw.endsWith(r, s))
  if (lead) s -= lead.length
  const left = MARKER_RUN.exec(raw.slice(Math.max(0, s - 3), s))?.[0] ?? ''
  if (left && raw.startsWith(left, e)) {
    s -= left.length
    e += left.length
  }
  const lineStart = raw.lastIndexOf('\n', s - 1) + 1
  if (lineStart < s && BLOCK_PREFIX.test(raw.slice(lineStart, s))) s = lineStart
  return [s, e]
}

// A code fence line (```` ``` ````, `~~~`, possibly indented inside a list item).
const FENCE = /^[ \t]*(`{3,}|~{3,})/

// The opening line of the fence still open at the end of `text`, or null. A fence closes on
// a bare run of its own char, at least as long.
function openFenceAfter(text: string): string | null {
  let open: { line: string; run: string } | null = null
  for (const line of text.split('\n')) {
    const m = FENCE.exec(line)
    if (!m) continue
    const run = m[1] as string
    if (!open) open = { line, run }
    else if (run[0] === open.run[0] && run.length >= open.run.length && !line.slice(m[0].length).trim()) open = null
  }
  return open?.line ?? null
}

// A slice cutting across a code fence would paste unbalanced: ending inside one leaves it
// open (everything pasted after it turns into code), starting inside one leaves a stray
// closing fence (which opens a new one). Re-add the missing half. A slice entirely inside a
// fence has no fence line and stays the bare code lines.
function balanceFences(src: string, start: number, slice: string): string {
  let out = slice
  const outer = openFenceAfter(src.slice(0, src.lastIndexOf('\n', start - 1) + 1))
  if (outer !== null && out.split('\n').some((l) => FENCE.test(l))) out = `${outer}\n${out}`
  const open = openFenceAfter(out)
  if (open !== null) out += `\n${(FENCE.exec(open) as RegExpExecArray)[0]}`
  return out
}

// Drop blank lines around the slice but KEEP leading indentation on its first line — a
// nested list item's indent is what makes it nest again when pasted.
const trimEdges = (s: string) => s.replace(/^[ \t]*\n+/, '').replace(/\s+$/, '')

/**
 * Raw markdown behind a rendered selection, or null when it can't be located (caller then
 * falls back to the selected plain text).
 *
 * `sources` are the candidate markdown sources the selection could have come from, tried in
 * order — a transcript message hands its text blocks, the preview modal its file text.
 */
export function rawMarkdownForSelection(
  sources: readonly string[],
  selected: string,
): string | null {
  // Punctuation the selection started / ended on, to re-attach after the match (see step 0).
  const edges = edgeRuns(selected)
  // A one-character selection carries no signal to align on (and copying its source syntax
  // would be meaningless) — let the caller copy it verbatim.
  if (skeletonize(selected, false).chars.length < 2) return null
  for (const fold of [false, true]) {
    const needle = skeletonize(selected, fold).chars
    for (const src of sources) {
      if (!src) continue
      const hay = skeletonize(src, fold)
      if (!hay.chars) continue
      // Whole source selected (select-all inside one block) → hand it back as-is.
      if (hay.chars === needle) return trimEdges(src)
      const at = hay.chars.indexOf(needle)
      const range: [number, number] | null =
        at >= 0 ? [at, at + needle.length] : findWithGaps(hay.chars, needle)
      if (!range) continue
      const rawStart = hay.at[range[0]] as number
      const rawEnd = (hay.at[range[1] - 1] as number) + 1
      const [s, e] = expandToMarkdownBounds(src, rawStart, rawEnd, edges)
      return balanceFences(src, s, trimEdges(src.slice(s, e)))
    }
  }
  return null
}
