// Pins the keyboard wiring of FileTree.vue (source text): tree keys stay inert while a
// modal is open, and a keyboard-opened menu hands focus back through focusIfLost.
// focusReturn.test.mjs proves the helpers; this keeps them wired in.
// Run: node --test src/lib/__tests__/fileTreeWiring.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const src = readFileSync(fileURLToPath(new URL('../../components/FileTree.vue', import.meta.url)), 'utf8')

// Body of `function <name>(…) {` up to the closing brace at line start.
function body(name) {
  const m = src.match(new RegExp(`\\nfunction ${name}\\([^\\n]*\\{\\n([\\s\\S]*?)\\n\\}\\n`))
  assert.ok(m, `${name} found`)
  return m[1]
}
const code = (s) => s.split('\n').map((l) => l.trim()).filter((l) => l && !l.startsWith('//'))

test('fileTree wiring: isModalOpen and focusIfLost come from lib/focusReturn', () => {
  assert.match(src, /import \{ focusIfLost, isModalOpen \} from '@\/lib\/focusReturn'/)
})

test('fileTree wiring: onRowKeydown returns while a modal is open, before any key is handled', () => {
  assert.equal(code(body('onRowKeydown'))[0], 'if (isModalOpen()) return')
})

test('fileTree wiring: closeMenu returns focus to the row only through focusIfLost', () => {
  const lines = code(body('closeMenu'))
  assert.ok(lines.includes('if (path) focusIfLost(() => rowEl(path))'), lines.join('\n'))
})
