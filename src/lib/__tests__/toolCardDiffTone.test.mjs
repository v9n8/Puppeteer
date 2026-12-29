// Static checks of the flat tool cards (one `.tool-card` class in main.css) and
// of the shared diff tones (`src/lib/diffTone.ts`). The repo has no
// component-mount tests, so the sources are read.
// Run: node --test src/lib/__tests__/toolCardDiffTone.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const STREAM_LOG = '../../components/StreamLog.vue'
// The log's tool cards: Bash and Edit, then every other tool.
const BASH_EDIT = '../../components/sessions/StreamBashEditCard.vue'
const TOOL_ENTRY = '../../components/sessions/StreamToolEntry.vue'

test('tool cards use the shared flat .tool-card class', () => {
  const cards = [BASH_EDIT, TOOL_ENTRY].map(read)
  const task = read('../../components/sessions/TaskToolCard.vue')
  for (const src of [read(STREAM_LOG), ...cards, task]) {
    assert.doesNotMatch(src, /bg-card\/80/)
    assert.doesNotMatch(src, /shadow-black\/20/)
  }
  assert.equal(cards.join('\n').match(/class="tool-card"/g)?.length, 9)
  assert.match(task, /class="tool-card min-w-0"/)
})

test('main.css: .tool-card is a solid card surface with a 3px bar and no shadow', () => {
  const block = read('../../assets/main.css').match(/\.tool-card\s*\{[^}]*\}/)?.[0]
  assert.ok(block, '.tool-card block missing')
  assert.match(block, /border-left-width: 3px/)
  assert.match(block, /background-color: hsl\(var\(--card\)\)/)
  assert.doesNotMatch(block, /box-shadow/)
})

test('the COMMAND label on the dark command strip is white/60', () => {
  const log = read(BASH_EDIT)
  assert.match(log, /uppercase tracking-wider text-white\/60/)
  assert.doesNotMatch(log, /uppercase tracking-wider text-white\/40/)
})

test('diffTone pins the add / delete classes (light text shades darkened, dark parts unchanged)', async () => {
  const tone = await import('../diffTone.ts')
  assert.deepEqual({ ...tone }, {
    DIFF_ADD_ROW: 'bg-emerald-500/10 dark:bg-emerald-500/8',
    DIFF_DEL_ROW: 'bg-red-500/10 dark:bg-red-500/8',
    DIFF_ADD_TEXT: 'text-emerald-800 dark:text-emerald-100/90',
    DIFF_DEL_TEXT: 'text-red-700 dark:text-red-200/90',
    DIFF_ADD_STAT: 'text-emerald-800 dark:text-emerald-400/80',
    DIFF_DEL_STAT: 'text-red-700 dark:text-red-400/80',
    DIFF_ADD_BLOCK: 'bg-emerald-500/10 dark:bg-emerald-500/5',
    DIFF_DEL_BLOCK: 'bg-red-500/10 dark:bg-red-500/5',
    DIFF_ADD_GUTTER: 'bg-emerald-500/15 text-emerald-800 dark:bg-emerald-500/10 dark:text-emerald-400/70',
    DIFF_DEL_GUTTER: 'bg-red-500/15 text-red-800 dark:bg-red-500/10 dark:text-red-400/70',
    DIFF_ADD_LINE: 'bg-emerald-500/10 text-emerald-800 dark:bg-emerald-500/5 dark:text-emerald-200/90',
    DIFF_DEL_LINE: 'bg-red-500/10 text-red-700 dark:bg-red-500/5 dark:text-red-200/90',
  })
})

test('diff views take their add / delete colours from diffTone', () => {
  const files = [
    '../../components/DiffView.vue',
    '../../components/sessions/PatchView.vue',
    '../../components/conductor/WorkerDiffDialog.vue',
    '../../components/sessions/GitDiffPane.vue',
    '../../components/sessions/ChangedFilesTab.vue',
    '../../components/permission/PermissionRequestBody.vue',
  ]
  for (const rel of files) {
    const src = read(rel)
    assert.doesNotMatch(src, /(bg|text)-(emerald|red)-\d/, rel)
    assert.match(src, /from '@\/lib\/diffTone'/, rel)
  }
  // The log keeps non-diff emerald (terminal command, Sparkles icon): only its edit stats move.
  for (const rel of [STREAM_LOG, BASH_EDIT, TOOL_ENTRY]) {
    assert.doesNotMatch(read(rel), /text-emerald-600 dark:text-emerald-400\/80/, rel)
    assert.doesNotMatch(read(rel), /text-red-600 dark:text-red-400\/80/, rel)
  }
  assert.match(read(BASH_EDIT), /from '@\/lib\/diffTone'/)
})
