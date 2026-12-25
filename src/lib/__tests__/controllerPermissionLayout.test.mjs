// The phone Inbox card must not put "Always allow" right under "Allow": a
// finger that slides one row down while scrolling would create a standing
// rule with no undo. Like the session layout, Deny | Allow sit in their own
// row, Always allow gets a separate row and Deny always hides behind ⋯.
// Run: node --test src/lib/__tests__/controllerPermissionLayout.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..', '..')
const SOURCE = readFileSync(join(ROOT, 'src', 'controller', 'components', 'ControllerPermissionPrompt.vue'), 'utf8')

function inboxBlock() {
  const start = SOURCE.indexOf('v-else-if="inbox"')
  const end = SOURCE.indexOf('<!-- Session:', start)
  assert.ok(start >= 0 && end > start, 'inbox block not found')
  return SOURCE.slice(start, end)
}

// The `<div class="grid grid-cols-2 …">` element (balanced on `<div`) that holds `needle`.
function gridHolding(block, needle) {
  const re = /<div class="grid grid-cols-2[^"]*"[^>]*>/g
  for (const m of block.matchAll(re)) {
    let depth = 0
    const tags = /<div\b|<\/div>/g
    tags.lastIndex = m.index
    for (let t = tags.exec(block); t; t = tags.exec(block)) {
      depth += t[0] === '</div>' ? -1 : 1
      if (depth === 0) {
        const grid = block.slice(m.index, t.index)
        if (grid.includes(needle)) return grid
        break
      }
    }
  }
  return null
}

test('inbox: Allow and Always allow are not in the same grid', () => {
  const block = inboxBlock()
  assert.ok(block.includes("'allow_always'"), 'inbox still offers Always allow')
  const grid = gridHolding(block, "'allow_once'")
  assert.ok(grid, 'Deny | Allow sit in a grid-cols-2 row')
  assert.ok(!grid.includes("'allow_always'"), 'Always allow is in the Deny | Allow grid')
  assert.ok(!grid.includes("'deny_always'"), 'Deny always is in the Deny | Allow grid')
})

test('inbox: Deny always is only inside the ⋯ menu', () => {
  const block = inboxBlock()
  assert.match(block, /<DropdownMenu\b/)
  assert.match(block, /:aria-label="t\('permission\.controller\.moreActions'\)"/)
  const outside = block.replace(/<DropdownItem\b[\s\S]*?<\/DropdownItem>/g, '')
  assert.ok(block.includes("'deny_always'"), 'inbox still offers Deny always')
  assert.ok(!outside.includes("'deny_always'"), 'Deny always outside a DropdownItem')
})

test('inbox: Always row and ⋯ only when the Host accepts Always', () => {
  const block = inboxBlock()
  const gated = block.match(/<div v-if="canRemember"[\s\S]*$/)
  assert.ok(gated, 'no canRemember row')
  assert.ok(gated[0].indexOf('<DropdownMenu') >= 0 && gated[0].includes("'allow_always'"))
  const before = block.slice(0, block.length - gated[0].length)
  assert.ok(!before.includes('_always'), 'an Always decision sits outside the canRemember row')
})

test('every decision is still emitted', () => {
  for (const d of ['deny_once', 'allow_once', 'allow_always', 'deny_always']) {
    assert.ok(SOURCE.includes(`emit('decide', '${d}')`), d)
  }
  assert.ok(!SOURCE.includes("permission.controller.allowAlways'"), 'dead key permission.controller.allowAlways')
})
