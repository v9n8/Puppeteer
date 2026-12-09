// Source scan: every console program the MCP sidecar starts (git, ssh, lsof)
// is started with `windowsHide: true`, so Windows opens no console window for it.
// Run: node --test src/lib/__tests__/sidecarWindowsHide.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'

const root = new URL('../../../sidecar-mcp/', import.meta.url)
const CALL = /\b(spawn|spawnSync|execFile|execFileSync)\(/g

function sources() {
  const top = readdirSync(root).filter((n) => n.endsWith('.mjs') && !n.startsWith('test-'))
  const lib = readdirSync(new URL('lib/', root)).filter((n) => n.endsWith('.mjs')).map((n) => `lib/${n}`)
  return [...top, ...lib].map((name) => [name, readFileSync(new URL(name, root), 'utf8')])
}

// The text of the call from its name to the matching closing paren.
function callText(src, start) {
  let depth = 0
  for (let i = src.indexOf('(', start); i < src.length; i++) {
    if (src[i] === '(') depth++
    else if (src[i] === ')' && --depth === 0) return src.slice(start, i + 1)
  }
  return src.slice(start)
}

test('sidecar-mcp starts console programs with windowsHide', () => {
  let calls = 0
  const missing = []
  for (const [name, src] of sources()) {
    for (const m of src.matchAll(CALL)) {
      const line = src.slice(src.lastIndexOf('\n', m.index) + 1, src.indexOf('\n', m.index))
      if (/^\s*(import|\/\/|\*)/.test(line)) continue
      calls++
      if (!/windowsHide:\s*true/.test(callText(src, m.index))) {
        missing.push(`${name}:${src.slice(0, m.index).split('\n').length}`)
      }
    }
  }
  assert.ok(calls >= 5, `the scan saw only ${calls} calls`)
  assert.deepEqual(missing, [])
})
