// The ⌘K palette's rows are a named listbox driven from the search input (focus
// never leaves it), like the composers' lists (lib/composerListbox): the input
// points screen readers at the highlighted row, a primary-button press runs a row
// without taking focus, and only a real mouse move takes the highlight from the
// keyboard row.
// Also the image-compare picker's search box has a name. Source checks: the
// palette needs the router, three stores and Tauri, which `node --test` cannot mount.
// Run: node --test src/lib/__tests__/commandPaletteListbox.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, statSync } from 'node:fs'

const PALETTE = new URL('../../components/CommandPalette.vue', import.meta.url)
const read = (u) => readFileSync(u, 'utf8')
// Comments removed, so a commented-out line cannot satisfy a check.
const code = (text) => text
  .replace(/<!--[\s\S]*?-->/g, '')
  .replace(/\/\*[\s\S]*?\*\//g, '')
  .replace(/^\s*\/\/.*$/gm, '')
const palette = code(read(PALETTE))
const template = palette.slice(palette.indexOf('<template>'))
const json = (lang) => JSON.parse(read(new URL(`../../i18n/locales/${lang}/palette.json`, import.meta.url)))

// The opening tag that starts at `from`; a `>` inside a quoted value (`(el) => …`) does not end it.
function openTag(text, from) {
  let quote = ''
  for (let i = from; i < text.length; i++) {
    const ch = text[i]
    if (quote) {
      if (ch === quote) quote = ''
    } else if (ch === '"') {
      quote = ch
    } else if (ch === '>') {
      return text.slice(from, i + 1)
    }
  }
  return ''
}
// The tag `<name` that holds `marker`.
const tagWith = (text, name, marker) => {
  const at = text.indexOf(marker)
  assert.ok(at >= 0, `${marker} is present`)
  return openTag(text, text.lastIndexOf(`<${name}`, at))
}
const hasAll = (tag, attrs, what) => {
  for (const attr of attrs) assert.ok(tag.includes(attr), `${what} has ${attr}`)
}
// The body of `hook(() => { … })`, up to its closing line.
const hookBody = (hook) => {
  const at = palette.indexOf(`${hook}(() => {`)
  assert.ok(at >= 0, `${hook} block`)
  return palette.slice(at, palette.indexOf('\n})', at))
}

test('script: one listbox id and the composers\' pointer tracker, recorded on every window move', () => {
  assert.match(palette, /^import \{[^}]*\buseId\b[^}]*\} from 'vue'$/m)
  assert.match(palette, /^import \{ listboxOptionId, pointerTracker, type PointerPoint \} from '@\/lib\/composerListbox'$/m)
  assert.match(palette, /^const listId = useId\(\)$/m)
  assert.match(palette, /^const pointer = pointerTracker\(\)$/m)
  assert.match(palette, /^const pointerAt = \(e: MouseEvent\): PointerPoint => \(\{ x: e\.clientX, y: e\.clientY \}\)$/m)
  assert.match(palette, /^function pointerMovedOn\(e: MouseEvent\): boolean \{\s*return pointer\.moved\(pointerAt\(e\)\)\s*\}$/m)
  assert.match(palette, /^function recordPointer\(e: MouseEvent\) \{\s*pointer\.record\(pointerAt\(e\)\)\s*\}$/m)
  assert.match(palette, /^function hoverRow\(e: MouseEvent, i: number\) \{\s*if \(pointerMovedOn\(e\)\) active\.value = i\s*\}$/m)
  // Whole lines inside the hooks: bubble phase, so a row compares before the window records.
  assert.match(hookBody('onMounted'), /^\s*window\.addEventListener\('mousemove', recordPointer, \{ passive: true \}\)$/m)
  assert.match(hookBody('onBeforeUnmount'), /^\s*window\.removeEventListener\('mousemove', recordPointer\)$/m)
  // The helper is reused, not copied.
  assert.doesNotMatch(palette, /lastPointer|function pointerMoved\(/)
})

test('the rows sit in one named listbox, outside it the "nothing matches" message', () => {
  assert.equal((template.match(/role="listbox"/g) ?? []).length, 1)
  const listAt = template.indexOf('role="listbox"')
  const list = tagWith(template, 'div', 'role="listbox"')
  hasAll(list, ['v-if="rows.length"', ':id="listId"', ':aria-label="t(\'palette.listLabel\')"'], 'listbox')

  const emptyAt = template.indexOf('<p v-if="!rows.length"')
  assert.ok(emptyAt >= 0, 'empty message')
  const emptyEnd = template.indexOf('</p>', emptyAt)
  assert.ok(template.indexOf("t('palette.noResults')") < emptyEnd && emptyEnd < listAt, 'the empty message closes before the listbox')

  // Both sections are groups inside the listbox, each named by its heading; each regular section has its own id.
  const sections = [...template.matchAll(/<section\b/g)].map((m) => m.index)
  assert.equal(sections.length, 2)
  hasAll(openTag(template, sections[0]), [
    'v-for="(section, si) in sections"', ':aria-labelledby="`${listId}-grp${si}`"',
  ], 'regular section')
  for (const at of sections) {
    assert.ok(at > listAt, 'section inside the listbox')
    const section = openTag(template, at)
    assert.ok(section.includes('role="group"'), `${section} is a group`)
    const labelledby = section.match(/:aria-labelledby="(`[^"]+`)"/)
    assert.ok(labelledby, `${section} is named`)
    const heading = openTag(template, template.indexOf('<DropdownLabel', at))
    assert.ok(heading.includes(`:id="${labelledby[1]}"`), `${heading} carries ${labelledby[1]}`)
  }
  assert.notEqual(...sections.map((at) => openTag(template, at).match(/:aria-labelledby="([^"]+)"/)[1]))
  // The listbox closes right after the last group, inside the scroll container.
  assert.match(template, /<\/section>\s*<\/div>\s*<\/div>\s*<p class="border-t/)
})

test('each row is an option with its own id, named by its label, detail and badge, run on a plain primary press', () => {
  const row = tagWith(template, 'div', '@mousedown.prevent.left.exact="run(item)"')
  hasAll(row, [
    ':id="listboxOptionId(listId, rowIndex(item))"', 'role="option"', 'tabindex="-1"',
    ':aria-selected="active === rowIndex(item)"', ':aria-labelledby="rowNameIds(item)"',
    '@mousemove="hoverRow($event, rowIndex(item))"',
  ], 'row')
  // The name: the text span (label + detail) and the badge (Off / Archived); not the shortcut or pin / hide.
  assert.match(palette, /^function rowNameIds\(item: PaletteCommand\): string \{\s*const i = rowIndex\(item\)\s*return item\.badge \? `\$\{listId\}-lbl\$\{i\} \$\{listId\}-badge\$\{i\}` : `\$\{listId\}-lbl\$\{i\}`\s*\}$/m)
  const text = tagWith(template, 'span', '{{ item.label }}')
  hasAll(text, [':id="`${listId}-lbl${rowIndex(item)}`"', 'min-w-0 flex-1 truncate'], 'row text')
  assert.match(template, /\{\{ item\.label \}\}\s*<span v-if="item\.detail"[^>]*>\{\{ item\.detail \}\}<\/span>\s*<\/span>/)
  const badge = tagWith(template, 'span', '{{ item.badge }}')
  hasAll(badge, ['v-if="item.badge"', ':id="`${listId}-badge${rowIndex(item)}`"'], 'badge')

  const search = tagWith(template, 'div', '@mousedown.prevent.left.exact="run(searchRow!)"')
  hasAll(search, [
    ':id="listboxOptionId(listId, rowIndex(searchRow))"', 'role="option"', 'tabindex="-1"',
    ':aria-selected="active === rowIndex(searchRow)"', ':aria-labelledby="`${listId}-lbl${rowIndex(searchRow)}`"',
    '@mousemove="hoverRow($event, rowIndex(searchRow!))"',
  ], 'search row')
  hasAll(tagWith(template, 'span', '{{ searchRow.label }}'), [':id="`${listId}-lbl${rowIndex(searchRow)}`"'], 'search row text')

  assert.equal((template.match(/role="option"/g) ?? []).length, 2)
  assert.doesNotMatch(template, /@mouseenter/)
  assert.doesNotMatch(template, /@click="run\(/)
  // A right, middle or Ctrl press (macOS secondary click) keeps focus in the input but runs nothing.
  assert.doesNotMatch(template, /@mousedown\.prevent(\.left)?="/)
})

test('pin and hide: a press does not reach the row; Tab stops only on the active row\'s buttons', () => {
  const buttons = [...template.matchAll(/<button\b/g)].map((m) => openTag(template, m.index))
  assert.equal(buttons.length, 2)
  const [pin, hide] = buttons
  for (const [tag, what] of [[pin, 'pin'], [hide, 'hide']]) {
    hasAll(tag, ['@mousedown.stop', ':tabindex="active === rowIndex(item) ? undefined : -1"'], what)
    assert.doesNotMatch(tag, /@click\.stop/, what)
  }
  assert.ok(pin.includes('@click="saveConfig(togglePinned(palette.config, item.id))"'), 'pin toggles')
  assert.ok(hide.includes('@click="saveConfig(hideItem(palette.config, item.id))"'), 'hide hides')
})

test('the input is a combobox pointing at the listbox and its highlighted row', () => {
  const input = tagWith(template, 'input', 'ref="inputEl"')
  hasAll(input, [
    'role="combobox"', ':aria-expanded="rows.length > 0"', 'aria-haspopup="listbox"', 'aria-autocomplete="list"',
    ':aria-controls="rows.length ? listId : undefined"', ':aria-activedescendant="activeDescendant"',
    ':aria-label="t(\'palette.placeholder\')"', '@keydown="onInputKeydown"',
  ], 'input')
  assert.match(palette, /^const activeDescendant = computed\(\(\) =>\s*rows\.value\.length && active\.value >= 0 && active\.value < rows\.value\.length\s*\? listboxOptionId\(listId, active\.value\)\s*: undefined,\s*\)$/m)
})

test('the keyboard path is unchanged: wrap, Enter, IME guard, scroll into view, focus back to the input', () => {
  for (const line of [
    'if (e.isComposing || e.keyCode === 229) return',
    'active.value = (active.value + 1) % n',
    'active.value = (active.value - 1 + n) % n',
    'run(rows.value[active.value])',
    "rowEls.value[i]?.scrollIntoView({ block: 'nearest' })",
    'inputEl.value?.focus()',
  ]) assert.ok(palette.includes(line), line)
})

test('the image-compare picker\'s search box is named by its placeholder text', () => {
  const host = code(read(new URL('../../components/ImageCompareHost.vue', import.meta.url)))
  const input = tagWith(host, 'input', 'v-model="query"')
  hasAll(input, [
    ':aria-label="t(\'files.compare.searchPlaceholder\')"', ':placeholder="t(\'files.compare.searchPlaceholder\')"',
  ], 'picker search')
  assert.match(host, /v-for="img in filteredImages"/)
  assert.match(host, /@click="store\.selectSecond\(img\)"/)
})

test('i18n: the listbox name exists in en and vi, the key sets stay equal', () => {
  const keys = (o, p = '') => Object.entries(o).flatMap(([k, v]) => (v && typeof v === 'object' ? keys(v, `${p}${k}.`) : [`${p}${k}`]))
  const en = json('en')
  const vi = json('vi')
  for (const [lang, msgs] of [['en', en], ['vi', vi]]) {
    assert.equal(typeof msgs.listLabel, 'string', lang)
    assert.ok(msgs.listLabel.trim(), lang)
  }
  assert.deepEqual(keys(en).sort(), keys(vi).sort())
})

test('the palette stays a small file', () => {
  assert.ok(statSync(PALETTE).size < 32 * 1024)
})
