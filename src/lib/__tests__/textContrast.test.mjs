// Secondary text in every .vue file and every class string of the .ts modules
// under src/ (desktop and phone Controller) must reach WCAG 4.5:1 in the light
// and dark themes. Opacity variants of the text tokens fall below that on the
// light background / muted surfaces from text-foreground/60 and
// text-muted-foreground/80 down, so text uses text-muted-foreground (tested
// in themeContrast.test.mjs). The semantic colours (info, warning, success,
// destructive) fall below it from /80 on the light background (/90 still
// passes, 4.9:1 or more); /90 is forbidden too so one rule covers every
// case: their text carries no opacity at all. Icons need only 3:1 and may
// stay faint; classes behind a state variant (hover:, placeholder:,
// data-[disabled]:, …) style another state, while dark: and breakpoint
// variants style the same one.
// The guard is a source test, not an ESLint rule, because node --test runs in
// CI and pnpm lint does not.
// An `opacity-*` utility on a text tag is not checked: its text colour comes
// from a parent tag, which a per-tag scan cannot see. The few steady-state
// text spans dimmed that way are tracked and fixed one by one instead.
// Run: node --test src/lib/__tests__/textContrast.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { dirname, join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..', '..')
const SRC = join(ROOT, 'src')

const MAX_OPACITY = { foreground: 60, 'muted-foreground': 80, info: 99, warning: 99, success: 99, destructive: 99 }
// Optional variant chain (`hover:`, `data-[state=open]:`, `@[26rem]/footer:`,
// `group-hover/item:`, …), then the class. The match must not start inside
// another class name.
const FAINT_TEXT =
  /(?<![\w:/[\]@-])((?:@?(?:[\w-]+(?:\[[^\]\s]*\])?|\[[^\]\s]*\])(?:\/[\w-]+)?:)*)text-(foreground|muted-foreground|info|warning|success|destructive)\/(\d+)/g
// Variants that style another state of the element; dark:, sm:, first: … do not.
const STATE_VARIANT =
  /^(?:hover|focus|focus-visible|focus-within|active|visited|disabled|enabled|checked|placeholder|read-only|invalid|open|(?:group|peer)-[\w-]+|(?:data|aria)-.+)$/
// A comment or a string literal, so apostrophes inside comments stay out of strings.
const TS_TOKEN = /\/\*[\s\S]*?\*\/|\/\/[^\n]*|'(?:\\.|[^'\\\n])*'|"(?:\\.|[^"\\\n])*"|`(?:\\.|[^`\\])*`/g

/** Faint text classes in `text`, as [index, class] pairs. */
function faintClasses(text) {
  const out = []
  for (const cls of text.matchAll(FAINT_TEXT)) {
    if (Number(cls[3]) > MAX_OPACITY[cls[2]]) continue
    // A `/name` only picks the group or container; the variant is what is left.
    const variants = cls[1].split(':').slice(0, -1).map((v) => v.replace(/\/[\w-]+$/, ''))
    if (variants.some((v) => STATE_VARIANT.test(v))) continue
    out.push([cls.index, cls[0]])
  }
  return out
}

/** Returns `line: string …` for every faint text class in a .ts module's string literals. */
function findFaintTextInTs(source) {
  const hits = []
  for (const tok of source.matchAll(TS_TOKEN)) {
    if (tok[0].startsWith('/')) continue
    for (const [at, cls] of faintClasses(tok[0])) {
      hits.push(`${source.slice(0, tok.index + at).split('\n').length}: string ${cls}`)
    }
  }
  return hits
}

// An opening tag; quoted attribute values may hold `>`.
const OPEN_TAG = /<([A-Za-z][\w.-]*)((?:[^>"']|"[^"]*"|'[^']*')*)>/g

function lucideNames(source) {
  const names = new Set()
  for (const m of source.matchAll(/import\s*\{([^}]*)\}\s*from\s*['"]lucide-vue-next['"]/g)) {
    for (const part of m[1].split(',')) {
      const name = part.trim().split(/\s+as\s+/).pop()
      if (name) names.add(name)
    }
  }
  return names
}

/** Returns `line: <tag> text-…/N` for every text tag below the 4.5:1 threshold. */
function findFaintText(source) {
  const icons = lucideNames(source)
  const start = source.indexOf('<template')
  const end = source.lastIndexOf('</template>')
  if (start < 0 || end < 0) return []
  // Blank comments out but keep their newlines so line numbers stay right.
  const template = source
    .slice(0, end)
    .replace(/<!--[\s\S]*?-->/g, (c) => c.replace(/[^\n]/g, ' '))
  const hits = []
  OPEN_TAG.lastIndex = start
  for (let tag; (tag = OPEN_TAG.exec(template)); ) {
    const name = tag[1]
    if (name === 'svg' || icons.has(name)) continue
    for (const [index, cls] of faintClasses(tag[2])) {
      const at = tag.index + tag[1].length + 1 + index
      const line = template.slice(0, at).split('\n').length
      hits.push(`${line}: <${name}> ${cls}`)
    }
  }
  return hits
}

// Every file under `dir` whose name passes `keep`; test folders are skipped.
function sourceFiles(dir, keep) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    if (e.isDirectory()) return e.name === '__tests__' ? [] : sourceFiles(join(dir, e.name), keep)
    return keep(e.name) ? [join(dir, e.name)] : []
  })
}

const isTsModule = (name) => name.endsWith('.ts') && !/\.(d|test|spec)\.ts$/.test(name)

test('the scan flags faint text and spares icons and variants', () => {
  const sample = [
    '<script setup lang="ts">',
    "import { ChevronRight } from 'lucide-vue-next'",
    '</script>',
    '<template>',
    '  <span class="text-foreground/45">x</span>',
    '  <ChevronRight class="text-foreground/30" />',
    '  <svg class="text-foreground/30" />',
    '  <input class="placeholder:text-foreground/40 hover:text-muted-foreground/50" />',
    '  <p class="text-foreground/70 text-muted-foreground/90">ok</p>',
    `  <button :class="on ? 'x' : 'text-muted-foreground/80'" @click="a > b">y</button>`,
    '  <td class="data-[disabled]:text-muted-foreground/30 dark:text-foreground/40 md:text-muted-foreground/50">z</td>',
    '  <em class="group-hover/item:text-foreground/40 @[26rem]/footer:text-foreground/40">w</em>',
    '  <span class="text-success/80">v</span>',
    '  <ChevronRight class="text-warning/80" />',
    '  <a class="text-info/90 hover:text-info/90 text-destructive-foreground/80">u</a>',
    '  <b class="text-success">full</b>',
    '</template>',
  ].join('\n')
  assert.deepEqual(findFaintText(sample), [
    '5: <span> text-foreground/45',
    '10: <button> text-muted-foreground/80',
    '11: <td> dark:text-foreground/40',
    '11: <td> md:text-muted-foreground/50',
    '12: <em> @[26rem]/footer:text-foreground/40',
    '13: <span> text-success/80',
    '15: <a> text-info/90',
  ])
})

test('the .ts scan reads string literals only and spares state variants', () => {
  const sample = [
    "// A row's faint text-foreground/30 in a comment",
    "export const sub = 'mt-1 text-muted-foreground/70'",
    '/* text-foreground/20 */ export const ok = "text-foreground/70 hover:text-foreground/40"',
    'export const day = (on: boolean) => `${on ? \'text-foreground\' : \'text-foreground/45\'} px-1`',
    "export const sun = 'text-destructive/70'",
  ].join('\n')
  assert.deepEqual(findFaintTextInTs(sample), [
    '2: string text-muted-foreground/70',
    '4: string text-foreground/45',
    '5: string text-destructive/70',
  ])
})

test('app text reaches 4.5:1 (no faint foreground, muted or semantic-colour text)', () => {
  const files = sourceFiles(SRC, (name) => name.endsWith('.vue'))
  assert.ok(files.some((f) => f.includes(join('src', 'controller'))), 'no controller .vue files found')
  assert.ok(files.some((f) => f.includes(join('src', 'components'))), 'no desktop .vue files found')
  const tsFiles = sourceFiles(SRC, isTsModule)
  assert.ok(tsFiles.length > 0, 'no .ts modules found')
  const hits = [
    ...files.flatMap((file) =>
      findFaintText(readFileSync(file, 'utf8')).map((h) => `${relative(ROOT, file)}:${h}`),
    ),
    ...tsFiles.flatMap((file) =>
      findFaintTextInTs(readFileSync(file, 'utf8')).map((h) => `${relative(ROOT, file)}:${h}`),
    ),
  ]
  assert.deepEqual(hits, [], `use text-muted-foreground for secondary text and full-strength info / warning / success / destructive:\n${hits.join('\n')}`)
})
