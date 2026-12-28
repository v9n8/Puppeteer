// Source test: file-tree error toasts say what failed in the UI language, with the
// backend error (translated when it has a code) as the detail line (FU-45).
// Run: node --test src/lib/__tests__/fileTreeErrorToast.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

for (const name of ['FileTree.vue', 'FileTreeNode.vue']) {
  const src = readFileSync(new URL(`../../components/${name}`, import.meta.url), 'utf8')

  test(`${name}: no raw String(e) error toast`, () => {
    assert.doesNotMatch(src, /toast\.error\(String\(/)
  })

  test(`${name}: error toasts carry a translated summary`, () => {
    // Every error toast must be the summary form (a bare error toast would slip past a lone match).
    const all = (src.match(/toast\.error\(/g)?.length ?? 0) + (src.match(/toastError\(/g)?.length ?? 0)
    const wrapped = src.match(/toastError\((e|err), \{ summary: t\('errors\.files\.\w+'\) \}\)/g)?.length ?? 0
    assert.ok(all > 0)
    assert.equal(wrapped, all)
  })
}
