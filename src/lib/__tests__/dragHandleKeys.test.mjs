// Drag handles that only took the pointer get a keyboard path: the board filter's group and
// flag grips move with ↑ / ↓, the notes kanban column headers with ← / →, through the same
// reorder the pointer drop runs. The new position is announced politely; the rail's status
// order (already ↑ / ↓) announces it too. Source checks on the templates, scripts and locales.
// Run: node --test src/lib/__tests__/dragHandleKeys.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
// Comments removed, so a commented-out line cannot satisfy a check.
const strip = (s) =>
  s
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')
const json = (rel) => JSON.parse(read(rel))

// The opening tag that starts at `from`; a `>` inside a quoted value does not end it.
function openTag(text, from) {
  let quoted = false
  for (let i = from; i < text.length; i++) {
    if (text[i] === '"') quoted = !quoted
    else if (text[i] === '>' && !quoted) return text.slice(from, i + 1)
  }
  return ''
}
const tagWith = (text, attr) => {
  const at = text.indexOf(attr)
  assert.ok(at >= 0, `missing ${attr}`)
  return openTag(text, text.lastIndexOf('<', at))
}
// The body of `function name(` up to the next top-level function.
const fnBody = (text, name) => {
  const at = text.indexOf(`function ${name}(`)
  assert.ok(at >= 0, `missing function ${name}`)
  const next = text.indexOf('\nfunction ', at + 1)
  return text.slice(at, next < 0 ? undefined : next)
}

const filter = strip(read('../../components/board/BoardFilterPopover.vue'))
const kanban = strip(read('../../components/notes/NoteKanban.vue'))
const rail = strip(read('../../components/notes/RailStatusOrder.vue'))

const liveRegion = /<p class="sr-only" role="status" aria-live="polite" aria-atomic="true">\{\{ moveNotice \}\}<\/p>/

test('filter group grip: focusable button with a name, arrow keys, pointer drag kept', () => {
  const tag = tagWith(filter, 'startGroupDrag(i, $event)')
  assert.ok(tag.startsWith('<span'))
  for (const attr of ['tabindex="0"', 'role="button"', ":aria-label=\"t('board.filter.reorderGroup', { name: g.name })\"", '@keydown="onGroupKey($event, i)"', '@pointerdown="startGroupDrag(i, $event)"', 'focus-visible:ring-1 focus-visible:ring-ring']) {
    assert.ok(tag.includes(attr), `group grip lacks ${attr}`)
  }
})

test('filter flag grip: focusable button with a name, arrow keys, pointer drag and click guard kept', () => {
  const tag = tagWith(filter, 'startFlagDrag(g.id, j, $event)')
  assert.ok(tag.startsWith('<span'))
  for (const attr of ['tabindex="0"', 'role="button"', ":aria-label=\"t('board.filter.reorderFlag', { name: flagLabel(f) })\"", '@keydown="onFlagKey($event, g.id, j)"', '@pointerdown="startFlagDrag(g.id, j, $event)"', '@click.prevent', 'focus-visible:ring-1 focus-visible:ring-ring']) {
    assert.ok(tag.includes(attr), `flag grip lacks ${attr}`)
  }
})

test('filter keys move one slot in the draft through the pointer path and announce it', () => {
  const group = fnBody(filter, 'onGroupKey')
  // The grips are buttons to assistive tech: Space does nothing, it must not scroll the list.
  const swallowSpace = /^\s+if \(e\.key === ' '\) \{\s*e\.preventDefault\(\)\s*return\s*\}/m
  assert.match(group, swallowSpace)
  assert.match(group, /keyboardMove\(/)
  assert.match(group, /reorderGroups\(draft\.value, moveId\(/)
  assert.match(group, /groupDrag\.isDragging\.value/)
  const flag = fnBody(filter, 'onFlagKey')
  assert.match(flag, swallowSpace)
  assert.match(flag, /keyboardMove\(/)
  assert.match(flag, /reorderFlags\(draft\.value, /)
  assert.match(flag, /flagDrag\.isDragging\.value/)
  // Only ↑ / ↓ are taken, and nothing moves (or is announced) at either end.
  assert.match(filter, /'ArrowUp' \? -1 : e\.key === 'ArrowDown' \? 1 : null/)
  assert.equal((filter.match(/if \(to === index\) return/g) ?? []).length, 2)
  assert.match(filter, /import \{ announce, clearAnnouncement \} from '@\/lib\/liveAnnounce'/)
  assert.match(fnBody(filter, 'afterKeyMove'), /announce\(moveNotice, t\('board\.filter\.moved'/)
  assert.match(fnBody(filter, 'afterKeyMove'), /nextTick\(/)
  assert.match(filter, liveRegion)
  assert.ok((filter.match(/clearAnnouncement\(moveNotice\)/g) ?? []).length >= 2, 'cleared on close and on unmount')
})

test('kanban column header: focusable, ← / → move the column through update:statusOrder', () => {
  const tag = tagWith(kanban, 'columnDrag.start(i, $event)')
  assert.ok(tag.startsWith('<h4'))
  for (const attr of ['tabindex="0"', '@keydown="onColumnKey($event, col.status)"', '@pointerdown="columnDrag.start(i, $event)"', 'focus-visible:ring-1 focus-visible:ring-ring']) {
    assert.ok(tag.includes(attr), `column header lacks ${attr}`)
  }
  const body = fnBody(kanban, 'onColumnKey')
  assert.match(body, /'ArrowLeft' \? -1 : e\.key === 'ArrowRight' \? 1 : null/)
  assert.match(body, /columnDrag\.isDragging\.value/)
  assert.match(body, /moveStatus\(/)
  // At either end the order is unchanged: nothing is emitted or announced.
  const guard = body.indexOf('if (next.join() === order.join()) return')
  assert.ok(guard >= 0, 'kanban end guard')
  assert.ok(guard < body.indexOf("emit('update:statusOrder'"), 'kanban end guard runs before the emit')
  assert.match(body, /emit\('update:statusOrder', normalizeStatusOrder\(/)
  assert.match(body, /announce\(moveNotice, t\('noteList\.kanban\.columnMoved'/)
  assert.match(body, /nextTick\(/)
  assert.match(kanban, liveRegion)
  assert.match(kanban, /onBeforeUnmount\(\(\) => clearAnnouncement\(moveNotice\)\)/)
})

test('rail status order announces the new position after ↑ / ↓', () => {
  const body = fnBody(rail, 'onKey')
  assert.match(body, /moveStatus\(/)
  // At either end nothing is written or announced.
  const guard = body.indexOf('if (next.join() === statusOrder.value.join()) return')
  assert.ok(guard >= 0, 'rail end guard')
  assert.ok(guard < body.indexOf('statusOrder.value = next'), 'rail end guard runs before the write')
  assert.match(body, /announce\(moveNotice, t\('noteList\.rail\.orderMoved'/)
  // The keyed list can re-insert the moved row and drop focus: it is put back on the row.
  assert.match(body, /nextTick\(\(\) => list\.value\?\.querySelector<HTMLElement>\(`\[data-drag-index="\$\{next\.indexOf\(key\)\}"\]`\)\?\.focus\(\)\)/)
  assert.match(rail, /import \{ nextTick, onBeforeUnmount, ref \} from 'vue'/)
  assert.match(rail, liveRegion)
  assert.match(rail, /onBeforeUnmount\(\(\) => clearAnnouncement\(moveNotice\)\)/)
})

test('locales: new strings in en and vi with the same placeholders; hints name the keys', () => {
  const holes = (s) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join()
  const pairs = [
    ['board', ['filter', 'reorderGroup'], 'name'],
    ['board', ['filter', 'reorderFlag'], 'name'],
    ['board', ['filter', 'moved'], 'name,pos,total'],
    ['noteList', ['kanban', 'columnMoved'], 'pos,status,total'],
    ['noteList', ['rail', 'orderMoved'], 'pos,status,total'],
  ]
  for (const [file, path, want] of pairs) {
    for (const lang of ['en', 'vi']) {
      const value = path.reduce((o, k) => o?.[k], json(`../../i18n/locales/${lang}/${file}.json`))
      assert.equal(typeof value, 'string', `${lang}/${file} ${path.join('.')}`)
      assert.equal(holes(value), want, `${lang}/${file} ${path.join('.')} placeholders`)
    }
  }
  for (const lang of ['en', 'vi']) {
    const board = json(`../../i18n/locales/${lang}/board.json`)
    const notes = json(`../../i18n/locales/${lang}/noteList.json`)
    assert.ok(board.filter.drag.includes('↑ ↓'), `${lang} board.filter.drag`)
    assert.ok(board.filter.dragGroup.includes('↑ ↓'), `${lang} board.filter.dragGroup`)
    assert.ok(notes.kanban.columnHint.includes('← →'), `${lang} noteList.kanban.columnHint`)
    assert.ok(notes.kanban.hint.includes('← →'), `${lang} noteList.kanban.hint`)
  }
})
