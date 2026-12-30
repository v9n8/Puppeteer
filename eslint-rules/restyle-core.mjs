// Shared logic of the no-primitive-restyle rule and its baseline script. No
// ESLint import here: the script reuses it with the parser alone.
import { readdirSync, readFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

export const repoRoot = new URL('../', import.meta.url)

// text-left / text-wrap and friends only align or wrap: layout. Shared with
// no-raw-form-chrome's label check (form-chrome-core.mjs).
export const TEXT_VISUAL = /^text-(?!(left|center|right|justify|start|end|wrap|nowrap|balance|pretty|ellipsis|clip)$)/

// Formal = visual classes. Layout classes (margin, width, flex, gap, ...) and
// anything unknown are not listed on purpose: a deny-list avoids false hits on
// cursor-*, z-*, transition and custom classes. Anchored on `-` or the exact
// word, so `hidden` or `pointer-events-none` cannot collide.
const FORMAL = [
  /^bg-/,
  TEXT_VISUAL,
  /^border(-|$)/,
  /^rounded(-|$)/,
  /^shadow(-|$)/,
  /^ring(-|$)/,
  /^p[xytblrse]?-/,
  /^h-/,
  /^min-h-/,
  /^font-/,
]

// Why: these primitives leave part of their look to the host on purpose, so these
// classes there are their API, not a restyle: Skeleton has no size or shape of its own
// (height, rounding); Textarea has no fixed height (how tall it opens, like `rows`);
// DropdownLabel has no padding (the host menu sets it, see DropdownLabel.vue).
const SIZING_API = {
  Skeleton: [/^h-/, /^min-h-/, /^rounded(-|$)/],
  Textarea: [/^min-h-/],
  DropdownLabel: [/^p[xytblrse]?-/],
}

/** Class string -> tokens (any whitespace, so CRLF checkouts behave alike). */
export function splitClass(value) {
  return value.split(/\s+/).filter(Boolean)
}

/** Last segment after the variants (`md:hover:p-2` -> `p-2`); `:` inside `[...]` or `(...)` is not a variant. */
export function utilityOf(token) {
  let depth = 0
  let start = 0
  for (let i = 0; i < token.length; i++) {
    const ch = token[i]
    if (ch === '[' || ch === '(') depth++
    else if (ch === ']' || ch === ')') depth = Math.max(0, depth - 1)
    else if (ch === ':' && depth === 0) start = i + 1
  }
  return token.slice(start).replace(/^!|!$/g, '').replace(/^-/, '')
}

export function isFormalToken(token) {
  const utility = utilityOf(token)
  return FORMAL.some((re) => re.test(utility))
}

/**
 * Primitive component names: the ui barrel (it re-exports AppSelect from
 * outside ui/) plus every ui/*.vue, which covers DatePicker / DateRangePicker
 * that the barrel leaves out on purpose.
 */
export function loadPrimitives(root = repoRoot) {
  const uiDir = fileURLToPath(new URL('src/components/ui/', root))
  const names = new Set()
  const barrel = readFileSync(path.join(uiDir, 'index.ts'), 'utf8')
  for (const m of barrel.matchAll(/export\s*\{\s*default as (\w+)\s*\}/g)) names.add(m[1])
  for (const entry of readdirSync(uiDir)) {
    if (entry.endsWith('.vue')) names.add(entry.slice(0, -'.vue'.length))
  }
  return names
}

/**
 * Whether a template tag names a primitive. `rawName` keeps the source casing:
 * `<Button>` is the component, `<button>` the native element, `<app-select>`
 * the kebab form of AppSelect.
 */
export function isPrimitiveTag(rawName, primitives) {
  return primitives.has(primitiveName(rawName))
}

/** `app-select` -> `AppSelect`; a name without `-` keeps its casing. */
function primitiveName(rawName) {
  if (!rawName.includes('-')) return rawName
  return rawName
    .split('-')
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join('')
}

function isSizingApi(rawName, token) {
  const api = SIZING_API[primitiveName(rawName)]
  return api !== undefined && api.some((re) => re.test(utilityOf(token)))
}

/** Repo-relative, `/`-separated path of a file; `platform` is for tests. */
export function repoRelative(filename, root, platform = process.platform) {
  const p = platform === 'win32' ? path.win32 : path.posix
  return p.relative(root, filename).replaceAll('\\', '/')
}

/** Files the rule applies to: src .vue files, except the primitives themselves. */
export function isCheckedFile(rel) {
  return rel.startsWith('src/') && rel.endsWith('.vue') && !rel.startsWith('src/components/ui/')
}

/** Formal tokens in the static `class` attributes of a primitive tag; `:class` is not inspected. */
export function restylesOf(element, primitives) {
  if (!isPrimitiveTag(element.rawName, primitives)) return []
  const hits = []
  for (const attr of element.startTag.attributes) {
    if (attr.directive || attr.key.name !== 'class' || !attr.value) continue
    for (const token of splitClass(attr.value.value)) {
      if (isFormalToken(token) && !isSizingApi(element.rawName, token)) {
        hits.push({ tag: element.rawName, token, line: attr.loc.start.line, attr })
      }
    }
  }
  return hits
}
