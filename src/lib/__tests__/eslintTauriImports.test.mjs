// Tests for the no-restricted-imports rule on '@tauri-apps/api/core' in eslint.config.mjs.
// Run: node --test src/lib/__tests__/eslintTauriImports.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { ESLint } from 'eslint'

const root = resolve(fileURLToPath(new URL('.', import.meta.url)), '../../..')
const eslint = new ESLint({ cwd: root })

async function restrictedImportMessages(code, file) {
  const [result] = await eslint.lintText(code, { filePath: resolve(root, file) })
  return result.messages
    .filter((m) => m.ruleId === 'no-restricted-imports')
    .map((m) => m.message)
}

const vue = (script) => `<script setup lang="ts">\n${script}\nconsole.log(invoke)\n</script>\n`
const coreInvoke = "import { invoke } from '@tauri-apps/api/core'"

test('eslintTauriImports: a .vue file importing the Tauri core API is an error', async () => {
  const messages = await restrictedImportMessages(vue(coreInvoke), 'src/components/TauriProbe.vue')
  assert.equal(messages.length, 1, messages.join('\n'))
  assert.ok(messages[0].includes('@/lib/tauri'), messages[0])
})

for (const file of ['src/stores/tauriProbe.ts', 'src/lib/tauriProbe.ts']) {
  test(`eslintTauriImports: a .ts module importing the Tauri core API is an error (${file})`, async () => {
    const messages = await restrictedImportMessages(`${coreInvoke}\nexport { invoke }\n`, file)
    assert.equal(messages.length, 1, messages.join('\n'))
  })
}

test('eslintTauriImports: convertFileSrc from the Tauri core API is an error too', async () => {
  const code = "<script setup lang=\"ts\">\nimport { convertFileSrc } from '@tauri-apps/api/core'\nconsole.log(convertFileSrc)\n</script>\n"
  const messages = await restrictedImportMessages(code, 'src/components/TauriProbe.vue')
  assert.equal(messages.length, 1, messages.join('\n'))
})

test('eslintTauriImports: the wrapper itself may import the Tauri core API', async () => {
  const code = "import { convertFileSrc, invoke } from '@tauri-apps/api/core'\n\nexport { convertFileSrc, invoke }\n"
  assert.deepEqual(await restrictedImportMessages(code, 'src/lib/tauri.ts'), [])
})

test('eslintTauriImports: importing from the wrapper is allowed', async () => {
  const code = vue("import { convertFileSrc, invoke } from '@/lib/tauri'\nconsole.log(convertFileSrc)")
  assert.deepEqual(await restrictedImportMessages(code, 'src/components/TauriProbe.vue'), [])
})

test('eslintTauriImports: other Tauri API modules are not restricted', async () => {
  const code = "import { listen } from '@tauri-apps/api/event'\nexport { listen }\n"
  assert.deepEqual(await restrictedImportMessages(code, 'src/stores/tauriProbe.ts'), [])
})
