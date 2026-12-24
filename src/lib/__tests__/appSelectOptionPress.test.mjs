// AppSelect picks an option on a plain primary press only: a right, middle or
// Ctrl press (a secondary click on macOS: button 0 + ctrlKey) keeps focus in
// the select but picks nothing. Static check: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/appSelectOptionPress.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

// Comments removed, so a commented-out line cannot satisfy a check.
const src = readFileSync(new URL('../../components/AppSelect.vue', import.meta.url), 'utf8')
  .replace(/<!--[\s\S]*?-->/g, '')
  .replace(/\/\*[\s\S]*?\*\//g, '')
  .replace(/^\s*\/\/.*$/gm, '')

// The opening tag that starts at `from`; a `>` inside a quoted value does not end it.
function openTag(text, from) {
  let quoted = false
  for (let i = from; i < text.length; i++) {
    if (text[i] === '"') quoted = !quoted
    else if (text[i] === '>' && !quoted) return text.slice(from, i + 1)
  }
  return ''
}

test('an option is picked on a plain primary press, focus kept on any press', () => {
  const options = [...src.matchAll(/role="option"/g)].map((m) => openTag(src, src.lastIndexOf('<li', m.index)))
  assert.equal(options.length, 1)
  assert.ok(options[0].includes('@mousedown.prevent.left.exact="select(option.value)"'), options[0])
  assert.doesNotMatch(src, /@mousedown\.prevent(\.left)?="/)
})
