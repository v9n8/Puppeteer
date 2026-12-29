// Contrast of the light-theme diff text colours (lib/diffTone.ts) and the lunar highlight
// (CalendarMonthGrid.vue) on the backgrounds they really sit on: 4.5:1 (WCAG AA).
// Run: node --test src/lib/__tests__/diffToneContrast.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { contrastRatio } from '../calendar.ts'
import * as tone from '../diffTone.ts'

// Tailwind v4 palette is oklch; these are its sRGB values (hand-converted from the strings
// the guard test below pins, so a Tailwind bump cannot silently change what we assert on).
const OKLCH = {
  'emerald-500': 'oklch(69.6% 0.17 162.48)',
  'emerald-600': 'oklch(59.6% 0.145 163.225)',
  'emerald-700': 'oklch(50.8% 0.118 165.612)',
  'emerald-800': 'oklch(43.2% 0.095 166.913)',
  'red-500': 'oklch(63.7% 0.237 25.331)',
  'red-600': 'oklch(57.7% 0.245 27.325)',
  'red-700': 'oklch(50.5% 0.213 27.518)',
  'red-800': 'oklch(44.4% 0.177 26.899)',
}
const HEX = {
  'emerald-500': '#00bc7d',
  'emerald-600': '#009966',
  'emerald-700': '#007a55',
  'emerald-800': '#006045',
  'red-500': '#fb2c36',
  'red-600': '#e7000b',
  'red-700': '#c10007',
  'red-800': '#9f0712',
}
// Light theme tokens (src/assets/main.css): white card, --background, --accent.
const WHITE = '#ffffff'
const PAGE = '#f3f3f6'
const ACCENT = '#e2e2e8'

const hex2 = (n) => Math.round(n).toString(16).padStart(2, '0')
/** `fg` at `alpha` painted over `bg`, as `#rrggbb`. */
function over(fg, alpha, bg) {
  const ch = (h, i) => parseInt(h.slice(i, i + 2), 16)
  return '#' + [1, 3, 5].map((i) => hex2(ch(fg, i) * alpha + ch(bg, i) * (1 - alpha))).join('')
}
/** The colour token of the light theme: first `text-(emerald|red)-NNN` without a `dark:` prefix. */
function lightText(cls) {
  const m = cls.split(/\s+/).filter((c) => !c.startsWith('dark:')).join(' ').match(/(?:^| )text-((?:emerald|red)-\d+)(?: |$)/)
  assert.ok(m, `no light text colour in "${cls}"`)
  return m[1]
}
const family = (shade) => shade.split('-')[0]

test('the hex table still matches the Tailwind palette', () => {
  const theme = readFileSync(new URL('../../../node_modules/tailwindcss/theme.css', import.meta.url), 'utf8')
  for (const [name, oklch] of Object.entries(OKLCH)) {
    assert.ok(theme.includes(`--color-${name}: ${oklch};`), `${name} changed: re-convert HEX`)
  }
})

// Text sitting on a row / block painted with the 500 shade at 10 % over white or the page.
const rowBackgrounds = (fam) => [
  WHITE, PAGE, ACCENT,
  over(HEX[`${fam}-500`], 0.1, WHITE),
  over(HEX[`${fam}-500`], 0.1, PAGE),
]
// The permission gutter paints 15 % on top of the 10 % block.
const gutterBackgrounds = (fam) => [WHITE, PAGE].map((base) =>
  over(HEX[`${fam}-500`], 0.15, over(HEX[`${fam}-500`], 0.1, base)))

const CASES = [
  ['DIFF_ADD_STAT', rowBackgrounds],
  ['DIFF_DEL_STAT', rowBackgrounds],
  ['DIFF_ADD_TEXT', rowBackgrounds],
  ['DIFF_DEL_TEXT', rowBackgrounds],
  ['DIFF_ADD_LINE', rowBackgrounds],
  ['DIFF_DEL_LINE', rowBackgrounds],
  ['DIFF_ADD_GUTTER', gutterBackgrounds],
  ['DIFF_DEL_GUTTER', gutterBackgrounds],
]

for (const [name, backgrounds] of CASES) {
  test(`${name} light text reaches 4.5:1 on every background it sits on`, () => {
    const shade = lightText(tone[name])
    const fg = HEX[shade]
    assert.ok(fg, `${shade} missing from HEX`)
    for (const bg of backgrounds(family(shade))) {
      const ratio = contrastRatio(fg, bg)
      assert.ok(ratio >= 4.5, `${name} (${shade}) on ${bg}: ${ratio.toFixed(2)}`)
    }
  })
}

test('lunar mùng 1 / rằm uses the destructive token, not red-500', () => {
  const src = readFileSync(new URL('../../components/calendar/CalendarMonthGrid.vue', import.meta.url), 'utf8')
  assert.doesNotMatch(src, /text-red-500/)
  assert.match(src, /lunarInfo\(d\)\.highlight\s*\?\s*'font-bold text-destructive'/)
})
