// Tests for the accessibility block of eslint.config.mjs (eslint-plugin-vuejs-accessibility).
// Run: node --test src/lib/__tests__/eslintA11y.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { ESLint } from 'eslint'
import a11y from 'eslint-plugin-vuejs-accessibility'

const root = resolve(fileURLToPath(new URL('.', import.meta.url)), '../../..')
const eslint = new ESLint({ cwd: root })

// Rules with no hit in the codebase when the plugin was enabled: kept clean as errors.
const ERROR_RULES = [
  'alt-text', 'anchor-has-content', 'aria-props', 'aria-role', 'aria-unsupported-elements',
  'heading-has-content', 'iframe-has-title', 'no-access-key', 'no-distracting-elements',
  'no-redundant-roles', 'no-role-presentation-on-focusable', 'role-has-required-aria-props',
  'tabindex-no-positive',
]

async function a11yMessages(template) {
  const [result] = await eslint.lintText(`<template>${template}</template>\n`, {
    filePath: resolve(root, 'src/components/A11yProbe.vue'),
  })
  return result.messages.filter((m) => m.ruleId?.startsWith('vuejs-accessibility/'))
}

test('eslintA11y: img without alt is an error', async () => {
  const messages = await a11yMessages('<img src="x">')
  const altText = messages.find((m) => m.ruleId === 'vuejs-accessibility/alt-text')
  assert.ok(altText, 'alt-text is reported')
  assert.equal(altText.severity, 2)
})

test('eslintA11y: config sets a level for every plugin rule', async () => {
  const config = await eslint.calculateConfigForFile(resolve(root, 'src/App.vue'))
  const level = (rule) => {
    const entry = config.rules[`vuejs-accessibility/${rule}`]
    return Array.isArray(entry) ? entry[0] : entry
  }
  for (const rule of Object.keys(a11y.rules)) {
    assert.notEqual(level(rule), undefined, `${rule} has an explicit level`)
  }
  assert.equal(level('no-onchange'), 0)
  for (const rule of ERROR_RULES) assert.equal(level(rule), 2, rule)
})

test('eslintA11y: tree row markup passes', async () => {
  const messages = await a11yMessages(`
    <div role="tree" aria-label="Files" tabindex="-1">
      <div role="treeitem" aria-level="1" aria-selected="false" tabindex="0" @click="open" @keydown="onKey">a.ts</div>
    </div>`)
  assert.deepEqual(messages.map((m) => `${m.ruleId}:${m.line}`), [])
})

test('eslintA11y: a label wrapping its field passes, a detached label warns', async () => {
  const lhf = async (template) => (await a11yMessages(template))
    .filter((m) => m.ruleId === 'vuejs-accessibility/label-has-for').length
  assert.equal(await lhf('<label><span>Name</span><input v-model="a"></label>'), 0, 'wrapped native input')
  assert.equal(await lhf('<label><span>Name</span><Input v-model="a" /></label>'), 0, 'wrapped Input')
  assert.equal(await lhf('<label>Name</label><input v-model="a">'), 1, 'detached label')
})

test('eslintA11y: a control inside FormField is labelled by it, a bare one warns', async () => {
  const config = await eslint.calculateConfigForFile(resolve(root, 'src/App.vue'))
  const entry = config.rules['vuejs-accessibility/form-control-has-label']
  assert.equal(Array.isArray(entry) ? entry[0] : entry, 1, 'stays a warning')
  const fchl = async (template) => (await a11yMessages(template))
    .filter((m) => m.ruleId === 'vuejs-accessibility/form-control-has-label').length
  assert.equal(await fchl('<FormField label="Name"><Textarea v-model="a" /></FormField>'), 0, 'inside FormField')
  assert.equal(await fchl('<div><Textarea v-model="a" /></div>'), 1, 'no label at all')
})
