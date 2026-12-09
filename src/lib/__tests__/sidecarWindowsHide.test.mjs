// Source scan: every console program the MCP sidecar starts (git, ssh, lsof)
// and the Codex sidecar starts (codex) is started with `windowsHide: true`, so
// Windows opens no console window for it.
// Run: node --test src/lib/__tests__/sidecarWindowsHide.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'

const CALL = /\b(spawn|spawnSync|execFile|execFileSync)\(/g

function sources(dir, subdirs = []) {
  const root = new URL(`../../../${dir}/`, import.meta.url)
  const top = readdirSync(root).filter((n) => n.endsWith('.mjs') && !n.startsWith('test-'))
  const sub = subdirs.flatMap((d) => readdirSync(new URL(`${d}/`, root)).filter((n) => n.endsWith('.mjs')).map((n) => `${d}/${n}`))
  return [...top, ...sub].map((name) => [name, readFileSync(new URL(name, root), 'utf8')])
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

// The scanned calls lacking `windowsHide: true`, as `file:line`, and how many were seen.
function scan(files) {
  let calls = 0
  const missing = []
  for (const [name, src] of files) {
    for (const m of src.matchAll(CALL)) {
      const line = src.slice(src.lastIndexOf('\n', m.index) + 1, src.indexOf('\n', m.index))
      if (/^\s*(import|\/\/|\*)/.test(line)) continue
      calls++
      if (!/windowsHide:\s*true/.test(callText(src, m.index))) {
        missing.push(`${name}:${src.slice(0, m.index).split('\n').length}`)
      }
    }
  }
  return { calls, missing }
}

test('sidecar-mcp starts console programs with windowsHide', () => {
  const { calls, missing } = scan(sources('sidecar-mcp', ['lib']))
  assert.ok(calls >= 5, `the scan saw only ${calls} calls`)
  assert.deepEqual(missing, [])
})

test('sidecar-codex starts codex with windowsHide', () => {
  const { calls, missing } = scan(sources('sidecar-codex'))
  assert.ok(calls >= 2, `the scan saw only ${calls} calls`)
  assert.deepEqual(missing, [])
})
