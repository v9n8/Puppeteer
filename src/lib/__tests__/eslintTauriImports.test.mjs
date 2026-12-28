// Tests for the no-restricted-imports rule on '@tauri-apps/api/core' in eslint.config.mjs,
// and for the no-restricted-syntax rule on `invoke(...)` calls in .vue files.
// Run: node --test src/lib/__tests__/eslintTauriImports.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { ESLint } from 'eslint'
import { VUE_INVOKE_BASELINE } from '../../../eslint.config.mjs'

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

async function invokeCallMessages(code, file) {
  const [result] = await eslint.lintText(code, { filePath: resolve(root, file) })
  return result.messages.filter((m) => m.ruleId === 'no-restricted-syntax').map((m) => m.message)
}

const invokeCall = vue("import { invoke } from '@/lib/tauri'\nvoid invoke('x')")

test('eslintTauriImports: a .vue file outside the baseline calling invoke is an error', async () => {
  const messages = await invokeCallMessages(invokeCall, 'src/components/TauriProbe.vue')
  assert.equal(messages.length, 1, messages.join('\n'))
  assert.ok(messages[0].includes('store'), messages[0])
})

test('eslintTauriImports: a store calling invoke is allowed', async () => {
  const code = "import { invoke } from '@/lib/tauri'\nexport const probe = () => invoke('x')\n"
  assert.deepEqual(await invokeCallMessages(code, 'src/stores/tauriProbe.ts'), [])
})

// The baseline only shrinks: a listed file that no longer calls invoke must leave the list.
// Each file is linted under a path outside the baseline, so the rule itself decides.
test('eslintTauriImports: every baselined .vue file exists and still calls invoke', async () => {
  assert.ok(VUE_INVOKE_BASELINE.length > 0)
  for (const file of VUE_INVOKE_BASELINE) {
    assert.ok(existsSync(resolve(root, file)), `${file} is gone: remove it from VUE_INVOKE_BASELINE`)
    const code = readFileSync(resolve(root, file), 'utf8')
    const messages = await invokeCallMessages(code, 'src/components/TauriProbe.vue')
    assert.ok(messages.length > 0, `${file} no longer calls invoke: remove it from VUE_INVOKE_BASELINE`)
  }
})
