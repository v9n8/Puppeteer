// Tests for the no-unused-vars options in eslint.config.mjs.
// Run: node --test src/lib/__tests__/eslintUnusedVars.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { ESLint } from 'eslint'

const root = resolve(fileURLToPath(new URL('.', import.meta.url)), '../../..')
const eslint = new ESLint({ cwd: root })

async function unusedVarMessages(code, file) {
  const [result] = await eslint.lintText(code, { filePath: resolve(root, file) })
  return result.messages
    .filter((m) => m.ruleId === '@typescript-eslint/no-unused-vars')
    .map((m) => m.message)
}

// Dropping a field with a rest destructure is intentional, in .ts, .vue and .mjs alike.
for (const file of ['src/lib/UnusedProbe.ts', 'src/lib/__tests__/unusedProbe.test.mjs']) {
  test(`eslintUnusedVars: rest siblings are not reported (${file})`, async () => {
    const code = 'export const omit = (row) => { const { id, ...rest } = row; return rest }\n'
    assert.deepEqual(await unusedVarMessages(code, file), [])
  })
}

test('eslintUnusedVars: rest siblings are not reported in a .vue script', async () => {
  const code =
    '<script setup lang="ts">\nconst row = { id: 1, name: "a" }\nconst { id, ...rest } = row\nconsole.log(rest)\n</script>\n'
  assert.deepEqual(await unusedVarMessages(code, 'src/components/UnusedProbe.vue'), [])
})

test('eslintUnusedVars: other defaults still report unused variables', async () => {
  const code = 'export function f(a, b) { const unused = 1; return a }\n'
  const messages = await unusedVarMessages(code, 'src/lib/UnusedProbe.ts')
  assert.equal(messages.length, 2, messages.join('\n'))
  assert.ok(messages.some((m) => m.includes("'unused'")))
  assert.ok(messages.some((m) => m.includes("'b'")))
})
