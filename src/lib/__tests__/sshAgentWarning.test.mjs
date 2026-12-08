// Unit tests for lib/sshAgentWarning.ts (AU-30 server editor warning).
// Run: node --test src/lib/__tests__/sshAgentWarning.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { ENABLE_AGENT_COMMAND, showAgentWarning } from '../sshAgentWarning.ts'

const status = (state) => ({ state, reason: state === 'unavailable' ? 'the service is not running' : null })
const form = (over = {}) => ({ isKey: true, hasStoredPassphrase: false, typedPassphrase: '', ...over })

test('shown only for a key with a passphrase when the agent is unavailable', () => {
  assert.equal(showAgentWarning(status('unavailable'), form({ hasStoredPassphrase: true })), true)
  assert.equal(showAgentWarning(status('unavailable'), form({ typedPassphrase: 'x' })), true)
  assert.equal(showAgentWarning(status('unavailable'), form()), false)
  assert.equal(showAgentWarning(status('unavailable'), form({ isKey: false, hasStoredPassphrase: true })), false)
})

test('never shown off Windows, when available, or when the status is unknown', () => {
  for (const s of [status('not_applicable'), status('available'), null]) {
    assert.equal(showAgentWarning(s, form({ hasStoredPassphrase: true, typedPassphrase: 'x' })), false)
  }
})

test('the command enables and starts the OpenSSH agent service', () => {
  assert.match(ENABLE_AGENT_COMMAND, /Set-Service ssh-agent -StartupType Automatic/)
  assert.match(ENABLE_AGENT_COMMAND, /Start-Service ssh-agent/)
})

test('agentStatusWanted: asked again while it can change, never off Windows', async () => {
  const { agentStatusWanted } = await import('../sshAgentWarning.ts')
  assert.equal(agentStatusWanted(null, true), true, 'not asked yet, or the lookup failed')
  assert.equal(agentStatusWanted(status('unavailable'), true), true, 'the user may have enabled the service')
  assert.equal(agentStatusWanted(status('available'), true), true, 'the user may have stopped it')
  assert.equal(agentStatusWanted(status('not_applicable'), true), false, 'off Windows')
  assert.equal(agentStatusWanted(null, false), false, 'password auth needs no agent')
})
