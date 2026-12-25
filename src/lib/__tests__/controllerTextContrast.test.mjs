// Secondary text in the phone Controller must reach WCAG 4.5:1 in the light
// and dark themes. Opacity variants of the text tokens fall below that on the
// light background / muted surfaces from text-foreground/60 and
// text-muted-foreground/80 down, so text uses text-muted-foreground (tested
// in themeContrast.test.mjs). Icons need only 3:1 and may stay faint; classes
// behind a variant (hover:, placeholder:, …) style another state.
// Run: node --test src/lib/__tests__/controllerTextContrast.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { dirname, join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..', '..')
const CONTROLLER = join(ROOT, 'src', 'controller')

const MAX_OPACITY = { foreground: 60, 'muted-foreground': 80 }
// The class must not follow a variant colon or another class-name character.
const FAINT_TEXT = /(?<![\w:/-])text-(foreground|muted-foreground)\/(\d+)/g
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
    for (const cls of tag[2].matchAll(FAINT_TEXT)) {
      if (Number(cls[2]) > MAX_OPACITY[cls[1]]) continue
      const at = tag.index + tag[1].length + 1 + cls.index
      const line = template.slice(0, at).split('\n').length
      hits.push(`${line}: <${name}> ${cls[0]}`)
    }
  }
  return hits
}

function vueFiles(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? vueFiles(join(dir, e.name)) : e.name.endsWith('.vue') ? [join(dir, e.name)] : [],
  )
}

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
    '</template>',
  ].join('\n')
  assert.deepEqual(findFaintText(sample), [
    '5: <span> text-foreground/45',
    '10: <button> text-muted-foreground/80',
  ])
})

test('controller text reaches 4.5:1 (no faint text-foreground / text-muted-foreground)', () => {
  const files = vueFiles(CONTROLLER)
  assert.ok(files.length > 0, 'no controller .vue files found')
  const hits = files.flatMap((file) =>
    findFaintText(readFileSync(file, 'utf8')).map((h) => `${relative(ROOT, file)}:${h}`),
  )
  assert.deepEqual(hits, [], `use text-muted-foreground for secondary text:\n${hits.join('\n')}`)
})
