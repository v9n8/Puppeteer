// How the sidecar starts codex (codex-launch.mjs). Pure, no codex binary, so it
// also runs on the Windows CI leg: with an entry (npm's codex.cmd resolved by
// the host) codex is run as `<this node> <entry> …args`, never the shim itself.
import assert from 'node:assert/strict'
import { codexLaunch } from './codex-launch.mjs'

const entry = 'C:\\Users\\Jane Doe\\AppData\\Roaming\\npm\\node_modules\\@openai\\codex\\bin\\codex.js'
const args = ['-c', 'features.apps=false', 'app-server']

const viaNode = codexLaunch('C:\\Users\\Jane Doe\\AppData\\Roaming\\npm\\codex.cmd', args, entry)
assert.equal(viaNode.command, process.execPath)
assert.deepEqual(viaNode.args, [entry, ...args])
assert.equal(viaNode.args.at(-1), 'app-server')

// No entry: the binary itself, as before (native codex.exe, macOS / Linux).
assert.deepEqual(codexLaunch('/usr/local/bin/codex', args, undefined), { command: '/usr/local/bin/codex', args })
assert.deepEqual(codexLaunch('/usr/local/bin/codex', args, ''), { command: '/usr/local/bin/codex', args })
assert.deepEqual(codexLaunch('', ['mcp'], ''), { command: 'codex', args: ['mcp'] })

// The default reads the env the host sets.
const saved = process.env.PUPPETEER_CODEX_ENTRY
process.env.PUPPETEER_CODEX_ENTRY = entry
assert.equal(codexLaunch('codex.cmd', ['mcp']).command, process.execPath)
delete process.env.PUPPETEER_CODEX_ENTRY
assert.equal(codexLaunch('codex.cmd', ['mcp']).command, 'codex.cmd')
if (saved !== undefined) process.env.PUPPETEER_CODEX_ENTRY = saved

console.log(JSON.stringify({ pass: true }))
