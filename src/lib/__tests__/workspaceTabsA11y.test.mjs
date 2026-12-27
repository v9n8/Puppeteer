// Workspace tabs must be closable from the keyboard: the close X is its own <button> beside the
// tab button (not nested inside it), Delete / Backspace on a tab closes it and leaves focus on the
// tab now in its place, and the open tab is announced as the current page. Drag-reorder measures
// and moves the wrapper, so tab + X move together. Source checks on the template (the wiring, not
// the rendered tree).
// Run: node --test src/lib/__tests__/workspaceTabsA11y.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const raw = readFileSync(new URL('../../components/WorkspaceTabs.vue', import.meta.url), 'utf8')
// Comments removed, so a commented-out line cannot satisfy a check.
const template = raw.slice(raw.indexOf('\n<template>')).replace(/<!--[\s\S]*?-->/g, '')

// The opening tag that starts at `from`; a `>` inside a quoted value does not end it.
function openTag(text, from) {
  let quoted = false
  for (let i = from; i < text.length; i++) {
    if (text[i] === '"') quoted = !quoted
    else if (text[i] === '>' && !quoted) return text.slice(from, i + 1)
  }
  return ''
}
const startOf = (attr) => template.lastIndexOf('<', template.indexOf(attr))
const tagOf = (attr) => openTag(template, startOf(attr))
const count = (text, re) => (text.match(re) ?? []).length
// Open lowercase <button> elements before `pos` (components like <Button> are not counted).
const buttonDepthAt = (pos) => {
  const before = template.slice(0, pos)
  return count(before, /<button\b/g) - count(before, /<\/button>/g)
}

test('no element fakes a button with role="button"', () => {
  assert.ok(!template.includes('role="button"'))
})

test('the tab close X is a real button that is not nested in another button', () => {
  const attr = `:aria-label="t('misc.tabs.closeTab')"`
  const tag = tagOf(attr)
  assert.ok(tag.startsWith('<button'), tag)
  assert.ok(tag.includes('type="button"'), tag)
  assert.equal(buttonDepthAt(startOf(attr)), 0)
})

test('middle-click and right-click on the close X act on its tab, as on the tab button', () => {
  const tag = tagOf(`:aria-label="t('misc.tabs.closeTab')"`)
  for (const attr of [
    '@mousedown.middle.prevent',
    '@auxclick.middle="closeTab(tab.projectId, $event)"',
    '@contextmenu.prevent="openMenu(tab.projectId, $event)"',
  ]) assert.ok(tag.includes(attr), `${attr} in ${tag}`)
})

test('the tab button marks the open tab and closes on Delete / Backspace', () => {
  const tag = tagOf('@click="onTabClick(')
  assert.ok(tag.startsWith('<button'), tag)
  assert.match(tag, /:aria-current="tab\.projectId === activeProjectId \? 'page' : undefined"/)
  assert.match(tag, /@keydown\.delete(\.prevent)?="closeTabByKey\(tab\.projectId\)"/)
})

test('closing a tab from the keyboard moves focus to the tab now in its place, not to <body>', () => {
  const body = raw.slice(raw.indexOf('async function closeTabByKey('), raw.indexOf('async function closeTabs('))
  assert.match(body, /await closeTab\(projectId\)/)
  assert.match(body, /if \(tabsStore\.has\(projectId\)\) return/)
  assert.match(body, /await nextTick\(\)/)
  assert.match(body, /\[Math\.min\(index, tabButtons\.length - 1\)\]\?\.focus\(\)/)
})

test('the drag handle is the wrapper that holds both the tab button and the X', () => {
  const tag = tagOf(':data-drag-index=')
  assert.ok(tag.startsWith('<div'), tag)
  assert.ok(tag.includes('@pointerdown="startDrag(index, $event)"'), tag)
  assert.ok(tag.includes(':style="tabStyle(index)"'), tag)
  assert.ok(tag.includes('v-for="(tab, index) in tabsStore.tabs"'), tag)
})

test('no <button> is ever nested inside another <button>', () => {
  let depth = 0
  for (const m of template.matchAll(/<button\b|<\/button>/g)) {
    depth += m[0] === '</button>' ? -1 : 1
    assert.ok(depth <= 1, `nested <button> at offset ${m.index}`)
  }
  assert.equal(depth, 0)
})
