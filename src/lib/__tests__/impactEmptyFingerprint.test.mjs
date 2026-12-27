// An empty impact plan still has a fingerprint, and the plain write after it must send
// it: without one the backend skips the check, so a link made by another window, the
// phone or MCP while the user decides would be moved / cleared unseen. Source checks:
// each delete goes through lib/accountDelete (tested in accountDelete.test.mjs) and no
// longer writes by id alone.
// Run: node --test src/lib/__tests__/impactEmptyFingerprint.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(`../../${p}`, import.meta.url), 'utf8')

// File → its old write without a fingerprint.
const DELETES = {
  'components/settings/GithubAccountsSettings.vue': 'ghStore.remove(id)',
  'components/settings/GitlabAccountsSettings.vue': 'glStore.remove(id)',
  'components/settings/AwsAccountsSettings.vue': 'awsStore.remove(id)',
  'components/AzureAccountsSettings.vue': 'store.remove(id)',
  'components/settings/McpSettings.vue': 'store.deleteServer(server.id)',
  'views/ServersView.vue': 'store.deleteServer(server.id)',
  'components/settings/ResponseStylesSettings.vue': 'store.remove(style.id)',
}

for (const [file, plainWrite] of Object.entries(DELETES)) {
  test(`${file}: deletes through deleteWithImpact, never by id alone`, () => {
    const src = read(file)
    assert.match(src, /\bdeleteWithImpact\(/)
    assert.ok(!src.includes(plainWrite), `still calls ${plainWrite}`)
  })
}

test('lib/accountDelete.ts applies an empty plan with its fingerprint', () => {
  const src = read('lib/accountDelete.ts')
  assert.doesNotMatch(src, /apply\(null\)/)
  assert.match(src, /apply\(\w+\.fingerprint\)/)
})

test('lib/configHealth.ts fixes after an empty plan with its fingerprint', () => {
  const src = read('lib/configHealth.ts')
  assert.doesNotMatch(src, /case 'empty': return fixDirect\(issue\.id, deps\)/)
  assert.match(src, /fixDirect\(issue\.id, deps, \w+\.fingerprint\)/)
})
