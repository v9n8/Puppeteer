// A pane whose root is `flex-1 flex-col` sits inside a flex column. Flex items
// default to `min-height: auto`, so without `min-h-0` the pane grows with its
// content, its inner overflow-y-auto box never gets a bounded height, and the
// list cannot scroll (Settings > MCP "Global connections", CA-48).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'

const SRC = new URL('../../', import.meta.url).pathname

function* vueFiles(dir) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name)
    if (statSync(p).isDirectory()) yield* vueFiles(p)
    else if (p.endsWith('.vue')) yield p
  }
}

/** Line of the offending root tag, or null when the file is fine. */
function unboundedPaneLine(source) {
  const start = source.indexOf('<template>')
  if (start < 0) return null
  const rest = source.slice(start + '<template>'.length)
  const root = rest.match(/<([a-zA-Z][\w-]*)\b([^>]*)>/)
  if (!root) return null
  const cls = (root[2].match(/\bclass="([^"]*)"/) || [])[1] || ''
  const isGrowingColumn = /\bflex-1\b/.test(cls) && /\bflex-col\b/.test(cls)
  if (!isGrowingColumn || /\bmin-h-0\b/.test(cls)) return null
  if (!/\boverflow-(y-)?auto\b/.test(rest)) return null
  return source.slice(0, start + '<template>'.length + root.index).split('\n').length
}

test('a flex-1 flex-col root with a scroller has min-h-0', () => {
  const offenders = []
  for (const file of vueFiles(SRC)) {
    const line = unboundedPaneLine(readFileSync(file, 'utf8'))
    if (line !== null) offenders.push(`${relative(SRC, file)}:${line}`)
  }
  assert.deepEqual(offenders, [])
})

test('the check flags a missing min-h-0 and accepts a bounded pane', () => {
  const body = '<div class="min-h-0 flex-1 overflow-y-auto">x</div></section>\n</template>'
  assert.equal(unboundedPaneLine(`<template>\n  <section class="flex min-w-0 flex-1 flex-col">${body}`), 2)
  assert.equal(unboundedPaneLine(`<template>\n  <section class="flex min-h-0 flex-1 flex-col">${body}`), null)
  // No scroller inside: nothing to bound.
  assert.equal(unboundedPaneLine('<template>\n  <section class="flex flex-1 flex-col"></section>\n</template>'), null)
  // A row (no flex-col) stretches its children already.
  assert.equal(unboundedPaneLine(`<template>\n  <section class="flex flex-1">${body}`), null)
})
