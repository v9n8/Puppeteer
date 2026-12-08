// A wide markdown table must scroll sideways instead of being squeezed to the
// pane width. `.markdown-output` allows breaks anywhere (`overflow-wrap: anywhere`),
// which shrinks every column's minimum width to one character, so cells have to
// opt back out. Static check on the shared stylesheet.
// Run: node --test src/lib/__tests__/markdownTableCss.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const css = readFileSync(new URL('../../assets/main.css', import.meta.url), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')

// Declarations of every rule whose selector list contains `selector` exactly.
function declarationsOf(selector) {
  const out = {}
  for (const chunk of css.split('}')) {
    const [sel, body] = chunk.split('{')
    if (body === undefined) continue
    if (!sel.split(',').some((s) => s.trim() === selector)) continue
    for (const decl of body.split(';')) {
      const i = decl.indexOf(':')
      if (i > 0) out[decl.slice(0, i).trim()] = decl.slice(i + 1).trim()
    }
  }
  return out
}

test('table cells break only at spaces', () => {
  for (const sel of ['.markdown-output td', '.markdown-output th']) {
    const d = declarationsOf(sel)
    assert.equal(d['overflow-wrap'], 'normal', sel)
    assert.equal(d['word-break'], 'normal', sel)
  }
})

test('a header cell never wraps', () => {
  assert.equal(declarationsOf('.markdown-output th')['white-space'], 'nowrap')
})

test('the table keeps its own horizontal scroll', () => {
  const d = declarationsOf('.markdown-output table')
  assert.equal(d.display, 'block')
  assert.equal(d['overflow-x'], 'auto')
  assert.equal(d['max-width'], '100%')
})

test('inline code does not bring back mid-word breaks', () => {
  const d = declarationsOf('.markdown-output code')
  assert.equal(d['overflow-wrap'], undefined)
  assert.equal(d['word-break'], undefined)
})
