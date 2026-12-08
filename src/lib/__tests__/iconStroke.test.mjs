// Icon stroke comes from the `.lucide` rules in assets/main.css, by icon size,
// not from a stroke-width on each use (CA-26).
// Run: node --test src/lib/__tests__/iconStroke.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'

const SRC = new URL('../../', import.meta.url).pathname

/** The only places allowed to set a stroke width, with how many times. */
const EXCEPTIONS = {
  // Hand-written SVG strings and paths, not lucide icons.
  'components/QuoteNotePopover.vue': 1,
  'lib/copyCode.ts': 2,
  'lib/mermaidExpand.ts': 1,
  'lib/mermaidZoom.ts': 4,
  // A lucide Dot whose stroke draws the dot itself; an inline style is the one
  // form the `.lucide` rules do not override.
  'controller/components/SessionPlanUsageBar.vue': 1,
}

function* sourceFiles(dir) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name)
    if (statSync(p).isDirectory()) {
      if (name !== '__tests__') yield* sourceFiles(p)
    } else if (p.endsWith('.vue') || p.endsWith('.ts')) yield p
  }
}

test('no stroke width is set outside the named exceptions', () => {
  const found = {}
  for (const path of sourceFiles(SRC)) {
    const n = readFileSync(path, 'utf8').match(/stroke-width|strokeWidth/g)?.length ?? 0
    if (n) found[relative(SRC, path)] = n
  }
  assert.deepEqual(found, EXCEPTIONS)
})

/** selector -> [stroke width, rule index] for each `… { stroke-width: N }` rule. */
function strokeRules(css) {
  const out = new Map()
  let i = 0
  for (const m of css.matchAll(/([^{}]+)\{\s*stroke-width:\s*([\d.]+);?\s*\}/g)) {
    i++
    const selectors = m[1].replace(/\/\*[\s\S]*?\*\//g, '').split(',')
    for (const s of selectors) out.set(s.trim(), [Number(m[2]), i])
  }
  return out
}

test('main.css sets the stroke by icon size, and the bold tick last', () => {
  const rules = strokeRules(readFileSync(SRC + 'assets/main.css', 'utf8'))
  const width = (s) => rules.get(s)?.[0]
  assert.equal(width('.lucide'), 1.75)
  assert.equal(width('.lucide.h-2\\.5'), 2)
  assert.equal(width('.lucide.h-3'), 2)
  for (const s of ['.lucide.h-6', '.lucide.h-8', '.lucide.h-10', '.lucide.h-12']) assert.equal(width(s), 1.5, s)
  assert.equal(width('.lucide.icon-tick'), 3)
  // Same specificity as the size rules, so it must come after them to win.
  const tickAt = rules.get('.lucide.icon-tick')[1]
  for (const [s, [, at]] of rules) if (s !== '.lucide.icon-tick') assert.ok(at < tickAt, `${s} after .icon-tick`)
})
