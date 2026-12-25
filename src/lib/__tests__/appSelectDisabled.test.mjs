// AppSelect options can be disabled one by one (the routing table dims the
// Minimum values above the Default): shown dimmed, never highlighted or picked
// by click, Enter / Space, arrow keys or the first highlight on open. And the
// trigger can be marked invalid (a cell still to choose). Static check: the
// repo has no component-mount tests.
// Run: node --test src/lib/__tests__/appSelectDisabled.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

// Comments removed, so a commented-out line cannot satisfy a check.
const src = readFileSync(new URL('../../components/AppSelect.vue', import.meta.url), 'utf8')
  .replace(/<!--[\s\S]*?-->/g, '')
  .replace(/\/\*[\s\S]*?\*\//g, '')
  .replace(/^\s*\/\/.*$/gm, '')
const split = src.indexOf('\n<template>')
const script = src.slice(0, split)
const template = src.slice(split)
const bodyOf = (re) => (script.match(re) ?? [])[1] ?? ''

// The opening tag that starts at `from`; a `>` inside a quoted value does not end it.
function openTag(text, from) {
  let quoted = false
  for (let i = from; i < text.length; i++) {
    if (text[i] === '"') quoted = !quoted
    else if (text[i] === '>' && !quoted) return text.slice(from, i + 1)
  }
  return ''
}
const tagOf = (attr) => openTag(template, template.lastIndexOf('<', template.indexOf(attr)))

test('an option may be disabled', () => {
  assert.match(bodyOf(/interface Option \{([\s\S]*?)\n\}/), /^\s*disabled\?: boolean$/m)
})

test('a disabled option is not selectable, not the first highlight and not picked', () => {
  const selectable = bodyOf(/function isSelectable\([^)]*\)[^{]*\{([\s\S]*?)\n\}/)
  assert.ok(selectable.includes('.header') && selectable.includes('.disabled'), selectable)
  const open = bodyOf(/function open\(\) \{([\s\S]*?)\n\}/)
  assert.equal(open.match(/isSelectable\(/g)?.length, 2, open)
  assert.ok(!open.includes('!o.header'), open)
  const select = bodyOf(/function select\([^)]*\) \{([\s\S]*?)\n\}/)
  assert.match(select.trim().split('\n')[0], /\.disabled\) return$/)
  const hover = bodyOf(/function hoverRow\([^)]*\) \{([\s\S]*?)\n\}/)
  assert.equal(hover.trim().split('\n')[0], 'if (!isSelectable(i)) return')
})

test('a disabled option is dimmed and says so', () => {
  const tag = tagOf('role="option"')
  assert.ok(tag.includes(':aria-disabled="option.disabled || undefined"'), tag)
  assert.ok(tag.includes('cursor-not-allowed opacity-50'), tag)
})

test('the trigger can be marked invalid', () => {
  assert.match(script, /^\s*invalid\?: boolean$/m)
  const tag = tagOf('role="combobox"')
  assert.ok(tag.includes(':aria-invalid="invalid || undefined"'), tag)
  assert.ok(tag.includes('border-destructive'), tag)
})
