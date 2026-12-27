// Source test: file-tree error toasts show the translated backend error (FU-45).
// Run: node --test src/lib/__tests__/fileTreeErrorToast.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

for (const name of ['FileTree.vue', 'FileTreeNode.vue']) {
  const src = readFileSync(new URL(`../../components/${name}`, import.meta.url), 'utf8')

  test(`${name}: no raw String(e) error toast`, () => {
    assert.doesNotMatch(src, /toast\.error\(String\(/)
  })

  test(`${name}: error toasts go through backendErrorText(e, t)`, () => {
    assert.match(src, /import \{ backendErrorText \} from '@\/lib\/backendError'/)
    // Every error toast must be the wrapped form (a `.message` or `String()` variant would slip past a lone match).
    const all = src.match(/toast\.error\(/g)?.length ?? 0
    const wrapped = src.match(/toast\.error\(backendErrorText\((e|err), t\)\)/g)?.length ?? 0
    assert.ok(all > 0)
    assert.equal(wrapped, all)
  })
}
