// A command on a server with Production protection: red `production` risk first,
// naming the server, never "Always", and never read as a broker prompt.
// Run: node --test src/lib/__tests__/permissionImpactProduction.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { VPS_RUN_TOOL, classifyPermissionRisk, permissionImpact } from '../permissionImpact.ts'
import { canRememberPermission, standingPermissionDecision } from '../permissionMemory.ts'
import { isBrokerRequest } from '../brokerCommand.ts'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const S1 = { id: 's1', label: 'Prod SG' }
const SERVERS = [
  { id: 's1', label: 'Prod SG', host: '1.2.3.4', port: 22, username: 'root', protected: true },
  { id: 's2', label: 'Staging', host: 'st.example.com', port: 22, username: 'deploy', protected: false },
]
// As the sidecar's hook sends it and the pending store gives it back on a resync.
const hookBash = (command, target = S1) => ({ tool_name: 'Bash', tool_input: { command }, once_only: true, engine: 'claude', protected_server: target })
const vpsRun = (server_id, extra = {}) => ({ tool_name: VPS_RUN_TOOL, tool_input: { server_id, command: 'ls' }, ...extra })

test('a hook request on a protected server: production first, with its label', () => {
  const req = hookBash('ssh prod-sg uptime')
  const impact = permissionImpact(req)
  assert.equal(impact.risks[0], 'production')
  assert.deepEqual(impact.production, { label: 'Prod SG' })
  assert.deepEqual(classifyPermissionRisk(req), ['production', ...classifyPermissionRisk({ ...req, protected_server: null })])
})

test('vps_run on a server the store knows as protected, with or without the marker', () => {
  const fromStore = permissionImpact(vpsRun('s1'), SERVERS)
  assert.deepEqual([fromStore.risks[0], fromStore.production], ['production', { label: 'Prod SG' }])
  const fromMarker = permissionImpact(vpsRun('s1', { protected_server: S1 }), [])
  assert.deepEqual(fromMarker.production, { label: 'Prod SG' }, 'the marker names it when the list is empty')
  assert.equal(fromMarker.risks.filter((r) => r === 'production').length, 1, 'once, not twice')
  const unknown = permissionImpact(hookBash('ssh x', { id: null, label: null }))
  assert.deepEqual([unknown.risks[0], unknown.production], ['production', { label: '' }])
  const both = permissionImpact(vpsRun('s1', { protected_server: { id: null, label: null } }), SERVERS)
  assert.deepEqual(both.production, { label: 'Prod SG' }, 'an unnamed marker takes the store label')
})

test('other requests are unchanged', () => {
  for (const req of [vpsRun('s2'), vpsRun('missing'), { tool_name: 'Bash', tool_input: { command: 'ssh web' } }]) {
    const impact = permissionImpact(req, SERVERS)
    assert.equal(impact.production, undefined, JSON.stringify(req))
    assert.ok(!impact.risks.includes('production'))
    assert.ok(!classifyPermissionRisk(req).includes('production'))
  }
})

test('never remembered, never auto-allowed, still auto-denied, never a broker prompt', () => {
  for (const req of [hookBash('ssh prod-sg'), vpsRun('s1', { once_only: true, engine: 'claude', protected_server: S1 })]) {
    assert.equal(canRememberPermission(req), false)
    assert.equal(standingPermissionDecision(req, ['Bash', VPS_RUN_TOOL], []), null)
    assert.equal(standingPermissionDecision(req, [], [req.tool_name]), 'deny')
    assert.equal(isBrokerRequest(req), false, 'the engine keeps it a sidecar prompt')
  }
})

test('the dialog shows a solid red badge with an icon and the server name', () => {
  const badges = read('../../components/permission/PermissionRiskBadges.vue')
  assert.match(badges, /production: 'border-destructive bg-destructive text-destructive-foreground'/)
  assert.match(badges, /production: ShieldAlert/)
  assert.match(badges, /servers\.protection\.riskLabelOn/)
  assert.match(read('../../components/permission/PermissionToolRow.vue'), /:production="impact\.production\?\.label \?\? null"/)
})

test('every protection string exists in en and vi, with no literal @', () => {
  const en = JSON.parse(read('../../i18n/locales/en/servers.json')).protection
  const vi = JSON.parse(read('../../i18n/locales/vi/servers.json')).protection
  assert.deepEqual(Object.keys(vi).sort(), Object.keys(en).sort())
  for (const key of ['title', 'toggle', 'hint', 'codex', 'limit', 'running', 'badge', 'riskLabel', 'riskLabelOn']) {
    assert.ok(en[key] && vi[key], key)
    assert.ok(!en[key].includes('@') && !vi[key].includes('@'), key)
  }
  assert.equal(vi.toggle, 'Production — luôn hỏi trước khi chạy lệnh')
  // The matcher looks at command names; there is no list of dangerous commands.
  assert.match(en.limit, /^Shell commands are caught only when they name this server's alias or host directly/)
  assert.match(vi.limit, /^Lệnh shell chỉ bị bắt khi ghi thẳng alias hoặc host của máy chủ này/)
  assert.ok(!/dangerous/i.test(en.limit) && !vi.limit.includes('nguy hiểm'))
  for (const hint of [en.hint, vi.hint]) {
    for (const word of ['ssh', 'scp', 'sftp', 'rsync', 'mosh', 'autossh', 'sshpass', 'ssh-copy-id']) assert.match(hint, new RegExp(`\\b${word}\\b`), word)
  }
  assert.match(en.hint, /Don't ask refuses/)
  assert.match(vi.hint, /Không hỏi thì từ chối/)
})
