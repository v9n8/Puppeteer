// Every text size must follow Settings › General (app font size). The type steps
// (text-2xs … text-4xl) are multiplied by --text-scale in main.css; an arbitrary
// `text-[13px]` is a fixed size that quietly ignores the setting. Static check over src/.
// Run: node --test src/lib/__tests__/fixedTextSize.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

const SRC = fileURLToPath(new URL('../../', import.meta.url))

const FIXED_SIZE = /text-\[\d+(?:\.\d+)?px\]/g

const ALLOW = new Set([
  // The one documented exception: key caps stay 12px (DESIGN_SYSTEM.md, Kbd).
  'components/ui/Kbd.vue',
])

function walk(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    if (e.isDirectory()) return e.name === '__tests__' || e.name === 'node_modules' ? [] : walk(join(dir, e.name))
    return /\.(vue|ts|css)$/.test(e.name) ? [join(dir, e.name)] : []
  })
}

test('no fixed px text size outside the allow list', () => {
  const offenders = []
  for (const file of walk(SRC)) {
    const rel = relative(SRC, file).split('\\').join('/')
    if (ALLOW.has(rel)) continue
    readFileSync(file, 'utf8').split('\n').forEach((line, i) => {
      for (const m of line.matchAll(FIXED_SIZE)) offenders.push(`${rel}:${i + 1} ${m[0]}`)
    })
  }
  assert.deepEqual(offenders, [], 'use a type step (text-2xs / text-xs / text-sm / text-md …) instead')
})
