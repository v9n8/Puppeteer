// The PR inbox search box reserves room at its end for the key hint chip shown
// while the field is empty. On Windows / Linux the hint reads "Ctrl+F", which is
// wider than "⌘F"; the reserved room must fit the wider one or the placeholder
// runs under the chip.
// Run: node --test src/lib/__tests__/prInboxSearchHint.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const SRC = new URL('../../', import.meta.url).pathname
const bar = readFileSync(SRC + 'components/prInbox/PrInboxSearchBar.vue', 'utf8')
const kbd = readFileSync(SRC + 'components/ui/Kbd.vue', 'utf8')

// Advance width of each label in the bundled Inter at 12px / 500 (the Kbd text
// style), measured with CoreText from src/assets/fonts/Inter.woff2.
const LABEL_PX = { '⌘F': 18.95, 'Ctrl+F': 35.81 }
const MIN_GAP_PX = 4

const tw = (n) => Number(n) * 4

test('PrInboxSearchBar: the input end padding clears the widest key hint chip', () => {
  const labels = bar.match(/const keyLabel = IS_MAC \? '([^']+)' : '([^']+)'/)?.slice(1)
  assert.deepEqual(labels, ['⌘F', 'Ctrl+F'])

  const input = bar.match(/<Input\b[^>]*>/)?.[0] ?? ''
  const pad = tw(input.match(/\sclass="[^"]*\bpr-(\d+)\b/)?.[1])
  const kbdTag = bar.match(/<Kbd\b[^>]*>/)?.[0] ?? ''
  const right = tw(kbdTag.match(/\bright-(\d+(?:\.\d+)?)\b/)?.[1])
  assert.ok(pad > 0 && right > 0, `${input}\n${kbdTag}`)

  const chipPad = Number(kbd.match(/\bpx-\[(\d+)px\]/)?.[1])
  // LABEL_PX holds only for this font, size and weight.
  const kbdClass = kbd.match(/<kbd\b[^>]*\sclass="([^"]*)"/)?.[1].split(/\s+/) ?? []
  const fixed = ['border', 'font-sans', 'text-[12px]', 'font-medium']
  assert.ok(fixed.every((c) => kbdClass.includes(c)) && chipPad > 0, 'Kbd chrome changed: re-check this arithmetic')
  const chrome = 2 * chipPad + 2 // padding + 1px border on both sides

  for (const label of labels) {
    // The input's own 1px border sits outside its padding.
    const room = pad + 1
    const chipEdge = right + LABEL_PX[label] + chrome
    assert.ok(room - chipEdge >= MIN_GAP_PX, `${label}: text ends ${room}px from the end, chip reaches ${chipEdge.toFixed(2)}px`)
  }
})
