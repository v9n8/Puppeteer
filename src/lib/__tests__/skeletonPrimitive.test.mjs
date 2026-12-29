// Loading placeholders use the Skeleton primitive: its sweep matches every
// other loading block and stops under Reduce Motion (main.css), while a
// hand-written `animate-pulse` box blinks either way.
// Run: node --test src/lib/__tests__/skeletonPrimitive.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { dirname, join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..', '..')

// File -> why its `animate-pulse` block is not a loading placeholder.
const ALLOWED = {
  'src/components/slack/SlackThreadBanner.vue': 'indeterminate progress bar (bg-primary), not a placeholder',
}

// A pulsing filled box: the shape of a hand-written skeleton. Any background
// counts except a status dot's `bg-current`; pulsing text carries none. No `h-`
// condition, so a box sized by `inset-0` is caught too.
const PLACEHOLDER_FILL = /(?<![\w:-])bg-(?!current(?![\w-]))/
const PULSE = /(?<![\w:-])animate-pulse(?![\w-])/

function vueFiles(dir) {
  const out = []
  for (const name of readdirSync(dir)) {
    const path = join(dir, name)
    if (statSync(path).isDirectory()) {
      if (name !== '__tests__') out.push(...vueFiles(path))
    } else if (name.endsWith('.vue')) {
      out.push(path)
    }
  }
  return out
}

/** Static `class="…"` / `class='…'` values with their line, skipping bound `:class`. */
function staticClasses(source) {
  const out = []
  for (const m of source.matchAll(/(?<![:\w-])class=(?:"([^"]*)"|'([^']*)')/g)) {
    out.push({ value: m[1] ?? m[2], line: source.slice(0, m.index).split('\n').length })
  }
  return out
}

test('no hand-written animate-pulse placeholder outside the Skeleton primitive', () => {
  const hits = []
  for (const path of vueFiles(join(ROOT, 'src'))) {
    const rel = relative(ROOT, path).replaceAll('\\', '/')
    if (rel in ALLOWED) continue
    for (const { value, line } of staticClasses(readFileSync(path, 'utf8'))) {
      if (PULSE.test(value) && PLACEHOLDER_FILL.test(value)) hits.push(`${rel}:${line} "${value}"`)
    }
  }
  assert.deepEqual(hits, [], 'use <Skeleton class="h-… rounded…" /> instead')
})

test('the allow-list still points at a real animate-pulse block', () => {
  for (const rel of Object.keys(ALLOWED)) {
    assert.match(readFileSync(join(ROOT, rel), 'utf8'), PULSE, `${rel} no longer pulses: drop it from ALLOWED`)
  }
})

test('call-site size, rounding and position classes beat the Skeleton defaults', () => {
  // Tailwind emits .rounded-md after .rounded / -lg / -full, so a rounded-md in
  // the template would beat them; the default radius and `position: relative`
  // live in @layer components, below every utility.
  const template = readFileSync(join(ROOT, 'src/components/ui/Skeleton.vue'), 'utf8').split('<template>')[1]
  assert.ok(template, 'Skeleton.vue has no template')
  assert.doesNotMatch(template, /(?<![\w:-])rounded(-|\b)/, 'no hard-coded rounding in the template')
  const css = readFileSync(join(ROOT, 'src/assets/main.css'), 'utf8')
  const layer = css.match(/@layer components \{\n([\s\S]*?)\n\}/g)?.find((block) => block.includes('.skeleton {'))
  assert.ok(layer, '.skeleton is not inside @layer components')
  assert.match(layer, /\.skeleton \{[^}]*border-radius: var\(--radius\)/, 'default radius = rounded-md')
  assert.match(layer, /\.skeleton \{[^}]*position: relative/)
  assert.doesNotMatch(css.replace(layer, ''), /^\.skeleton \{/m, 'no unlayered .skeleton rule left')
})

test('under Reduce Motion the still skeleton block stays visible, in the same layer', () => {
  // The sweep is the only cue and stops there; the muted block alone is ~1.05:1.
  const css = readFileSync(join(ROOT, 'src/assets/main.css'), 'utf8')
  const layer = css.match(/@layer components \{\n([\s\S]*?)\n\}/g)?.find((block) => block.includes('.skeleton {'))
  assert.ok(layer, '.skeleton is not inside @layer components')
  assert.match(
    layer,
    /@media \(prefers-reduced-motion: reduce\) \{\s*\.skeleton \{\s*background: hsl\(var\(--foreground\) \/ 0\.1\);\s*\}\s*\}/,
  )
})
