// Run: node --test src/lib/__tests__/popoverBorder.test.mjs
// DESIGN_SYSTEM.md: floating layers (menu, popover, tooltip) take `border-popover-border`.
// `border-border` is the light divider; on a bg-popover layer over a white card it
// leaves a ~1.4:1 edge in the light theme, so this guard keeps the pair from coming back.
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { join, relative } from 'node:path'

const SRC = fileURLToPath(new URL('../../', import.meta.url))

function sourceFiles(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((ent) => {
    const path = join(dir, ent.name)
    if (ent.isDirectory()) return ent.name === '__tests__' ? [] : sourceFiles(path)
    return /\.(vue|ts)$/.test(ent.name) ? [path] : []
  })
}

// Static class="…" values (may span lines) and string literals ('…', "…" on one line, `…`).
const STRINGS = /class="([^"]*)"|'([^'\n]*)'|"([^"\n]*)"|`([^`]*)`/g

// A class token without its variants (`dark:`, `hover:`), so `border-border-x` never counts.
const base = (tok) => tok.slice(tok.lastIndexOf(':') + 1)
const isPopoverBg = (tok) => /^bg-popover(\/\d+)?$/.test(base(tok))
const isDividerBorder = (tok) => /^border-border(\/\d+)?$/.test(base(tok))

function findPopoverDividerBorders(src) {
  const hits = []
  for (const m of src.matchAll(STRINGS)) {
    const value = m[1] ?? m[2] ?? m[3] ?? m[4]
    // Quotes, brackets and commas also split, so the literals inside a `:class`
    // ternary / array / object binding are scanned as class tokens.
    const tokens = value.split(/[\s'"`,[\]{}()]+/)
    if (tokens.some(isPopoverBg) && tokens.some(isDividerBorder)) {
      hits.push(src.slice(0, m.index).split('\n').length)
    }
  }
  return hits
}

test('the guard catches bg-popover with border-border or border-border/<n>, and nothing else', () => {
  assert.deepEqual(findPopoverDividerBorders('<div class="bg-popover border border-border">'), [1])
  assert.deepEqual(findPopoverDividerBorders("\nconst c = 'rounded border-border/60 bg-popover'"), [2])
  assert.deepEqual(findPopoverDividerBorders('<div\n  class="rounded\n  border border-border\n  bg-popover"'), [2])
  assert.deepEqual(findPopoverDividerBorders(`<div :class="open ? 'bg-popover border border-border' : ''">`), [1])
  assert.deepEqual(findPopoverDividerBorders(`<div :class="{ 'bg-popover border border-border': open }">`), [1])
  assert.deepEqual(findPopoverDividerBorders('<div class="bg-popover border dark:border-border">'), [1])
  assert.deepEqual(findPopoverDividerBorders('<div class="bg-popover border border-popover-border">'), [])
  assert.deepEqual(findPopoverDividerBorders('<div class="bg-popover border-b border-border-strong">'), [])
  assert.deepEqual(findPopoverDividerBorders('<div class="bg-card border border-border">'), [])
})

test('no floating layer in src pairs bg-popover with the divider border', () => {
  const offenders = []
  for (const file of sourceFiles(SRC)) {
    for (const line of findPopoverDividerBorders(readFileSync(file, 'utf8'))) {
      offenders.push(`${relative(SRC, file)}:${line}`)
    }
  }
  assert.deepEqual(offenders, [], 'use border-popover-border on bg-popover layers')
})
