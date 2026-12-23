// Every text the app draws must follow the fonts picked in Settings › General.
// Only `body` gets var(--font-ui); a canvas (Chart.js), a CodeMirror theme or a
// Tailwind font utility does not inherit it, so a hard-coded family there quietly
// ignores the setting. Static check over src/.
// Run: node --test src/lib/__tests__/fontUsage.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

const SRC = fileURLToPath(new URL('../../', import.meta.url))
const read = (rel) => readFileSync(join(SRC, rel), 'utf8')
const css = read('assets/main.css').replace(/\/\*[\s\S]*?\*\//g, '')

// A hard-coded family: class, Tailwind arbitrary family, CSS declaration (bare or quoted key),
// JS style literal, Chart.js `family`, canvas font, CSS shorthand.
const PATTERNS = [
  /\bfont-serif\b/g,
  /\bfont-\[['"]?(?!var\()[A-Za-z]/g,
  /font-family['"]?\s*:(?!\s*['"`]?(?:var\(|inherit\b))\s*[^;}\n]+/g,
  /fontFamily\s*:\s*['"`](?!\s*(?:var\(|inherit\b))[^'"`\n]*/g,
  /\bfamily\s*[:=]\s*['"`](?!\s*(?:var\(|inherit\b))[^'"`\n]*/g,
  /\.font\s*=\s*[^\n;]*/g,
  /(?<![-\w])font\s*:\s*['"`]?[^'"`;{}\n]*\d(?:px|rem|em|pt)\b[^;'"`\n]*/g,
]

const ALLOW = new Set([
  // The one place that names the font stacks Settings offers.
  'lib/appFonts.ts',
  // Each tile previews its own family on purpose.
  'components/settings/FontFamilyPicker.vue',
  // Windows taskbar badge drawn for the OS, not app text.
  'lib/overlayBadgeIcon.ts',
  // Fatal banner of the standalone Controller web client, which has no Settings font.
  'controller/main.ts',
])

function walk(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    if (e.isDirectory()) return e.name === '__tests__' || e.name === 'node_modules' ? [] : walk(join(dir, e.name))
    return /\.(vue|ts|css)$/.test(e.name) ? [join(dir, e.name)] : []
  })
}

test('font-sans maps to the UI font in @theme inline', () => {
  const block = css.match(/@theme inline\s*\{([^}]*)\}/)
  assert.ok(block, '@theme inline block not found in main.css')
  assert.match(block[1], /--font-sans:\s*var\(--font-ui\)\s*;/)
})

test('font-mono keeps the code font', () => {
  const plain = css.match(/@theme\s*\{([^}]*)\}/)
  assert.ok(plain, '@theme block not found in main.css')
  assert.match(plain[1], /--font-mono:\s*"JetBrains Mono"/)
  assert.doesNotMatch(css, /--font-mono:\s*var\(--font-ui\)/)
})

test('Stats charts take the UI font from the page', () => {
  assert.match(read('views/StatsView.vue'), /ChartJS\.defaults\.font\.family = getComputedStyle\(document\.body\)\.fontFamily/)
})

test('no hard-coded font family under src/', () => {
  const files = walk(SRC).map((f) => relative(SRC, f).split('\\').join('/'))
  assert.ok(files.includes('components/StreamLog.vue'), 'walk did not reach src/components')
  const hits = []
  for (const rel of files) {
    if (ALLOW.has(rel)) continue
    // @font-face has to name the font it declares.
    const text = read(rel).replace(/@font-face\s*\{[^}]*\}/g, '')
    for (const re of PATTERNS) for (const m of text.matchAll(re)) hits.push(`${rel}: ${m[0].trim()}`)
  }
  assert.deepEqual(hits, [], 'use var(--font-ui) / var(--font-mono) instead')
})
