// Runtime tests of the large-text view (fileViewer/renderers/LargeTextRenderer.vue)
// on the real FileViewer.vue: rows in view only, Tail, cut lines, find, stale
// replies. Encoding picker and disk watch: fileViewerLargeEncodingRuntime.test.mjs.
// Fixture: ./fileViewerRuntime/largeFixture.mjs.
//
// Run: node --test src/lib/__tests__/fileViewerLargeRuntime.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { setupViewerVite, dispatch, textOf, settle, hasClass, L, PROJECT } from './fileViewerRuntime/harness.mjs'
import {
  MIB, TL, bigFile, largeMount, rowTexts, rowH, bodyEl, lastRowLine, tailButton, tailOn, indexCalls, scrollToLine, tick, withTimers,
} from './fileViewerRuntime/largeFixture.mjs'

setupViewerVite()

// Booleans, not the node: a failing assert.equal on an element would print its whole tree (and Vue's) and run out of memory.
test('a large file has no Edit button', TL, async () => {
  const m = await largeMount('data/noedit.txt', bigFile({ count: 3, size: 3 * MIB }))
  assert.equal(m.button(L.editFile) === null, true, 'no Edit button')
  m.unmount()
})

test('a 300 MB file opens in large text: info strip, rows in view only, read-only, no reload', TL, async () => {
  const file = bigFile()
  const m = await largeMount('data/big.txt', file)
  await m.until(() => m.rows().length > 0, 'rows shown')
  assert.match(m.text(), /3,000,000 lines · 300 MB · read-only/)
  assert.equal(rowTexts(m)[0], '1line 1')
  // Reads only the lines in view (± overscan), never the whole file.
  const reads = m.calls('file_read_lines')
  assert.ok(reads.length >= 1)
  assert.equal(reads[0].args.from, 0)
  assert.ok(reads.every((c) => c.args.count <= 200), JSON.stringify(reads.map((c) => c.args.count)))
  assert.ok(m.rows().length <= 200)
  assert.deepEqual(m.calls('file_index_lines')[0].args, { projectPath: PROJECT, filePath: 'data/big.txt', encoding: null })
  // Read-only: no Edit, no reload button; Tail off for a .txt.
  assert.equal(m.button(L.editFile) === null, true, 'no Edit button')
  assert.equal(m.button(L.reloadFromDisk) === null, true, 'no reload button')
  assert.equal(tailOn(m), false)
  // The encoding in use is on the toolbar.
  assert.equal(textOf(m.button(L.encoding)), 'UTF-8')
  m.unmount()
})

test('a file past 1 GiB still shows the too-large screen', TL, async () => {
  const m = await largeMount('huge.log', bigFile({ size: 2 ** 30 + 1 }))
  assert.match(m.text(), new RegExp(L.tooLarge))
  assert.equal(m.calls('file_index_lines').length, 0)
  m.unmount()
})

test('a cut line shows … with the hint', TL, async () => {
  const file = bigFile({ count: 3, at: (i) => (i === 1 ? { text: 'x'.repeat(50), cut: true } : { text: `ok ${i}`, cut: false }) })
  const m = await largeMount('cut.txt', file)
  await m.until(() => m.rows().length === 3, 'three rows')
  const hint = m.one((n) => n.attrs?.title === L.lineCut)
  assert.ok(hint, 'cut marker with the hint')
  assert.equal(textOf(hint), '…')
  assert.ok(m.rows()[1].children[1].children.some((c) => c === hint))
  assert.equal(m.all((n) => n.attrs?.title === L.lineCut).length, 1)
  m.unmount()
})

test('Tail is on for app.log and follows new lines', TL, async () => {
  await withTimers(async () => {
    const file = bigFile({ count: 500, size: 3 * MIB })
    const m = await largeMount('logs/app.log', file)
    await m.until(() => m.rows().length > 0, 'rows shown')
    assert.equal(tailOn(m), true)
    assert.equal(lastRowLine(m), 500, 'opens at the end')
    file.count = 520
    file.size += 1000
    file.mtime = 2
    await tick(m)
    await m.until(() => lastRowLine(m) === 520, 'new lines shown at the end')
    assert.equal(rowTexts(m).at(-1), '520line 520')
    // Nothing new: the index is asked, no lines are read again.
    const reads = m.calls('file_read_lines').length
    await tick(m)
    assert.equal(m.calls('file_read_lines').length, reads)
    // Tail off: no more polling.
    await m.click(tailButton(m))
    const polls = indexCalls(m).length
    await tick(m, 3)
    assert.equal(indexCalls(m).length, polls)
    m.unmount()
  })
})

test('Tail does not pull the view down after scrolling up', TL, async () => {
  await withTimers(async () => {
    const file = bigFile({ count: 500, size: 3 * MIB })
    const m = await largeMount('logs/up.log', file)
    await m.until(() => lastRowLine(m) === 500, 'at the end')
    const el = bodyEl(m)
    Object.assign(el, { scrollTop: 0, clientHeight: 400, scrollHeight: 100_000 })
    dispatch(el, 'scroll')
    await m.until(() => m.rows()[0]?.attrs['data-line'] === 1, 'scrolled to the top')
    file.count = 600
    file.size += 5000
    file.mtime = 2
    await tick(m)
    assert.equal(el.scrollTop, 0, 'not pulled down')
    assert.equal(m.rows()[0].attrs['data-line'], 1)
    assert.ok(lastRowLine(m) < 500)
    assert.match(m.text(), /600 lines/)
    m.unmount()
  })
})

test('a truncated file is re-read, no ghost lines', TL, async () => {
  await withTimers(async () => {
    const file = bigFile({ count: 300, size: 3 * MIB })
    const m = await largeMount('logs/cut.log', file)
    await m.until(() => lastRowLine(m) === 300, 'at the end')
    Object.assign(file, { count: 2, size: 3 * MIB - 100, mtime: 2, built: 2, at: (i) => ({ text: `fresh ${i}`, cut: false }) })
    await tick(m)
    await m.until(() => m.rows().length === 2, 'two rows')
    assert.deepEqual(rowTexts(m), ['1fresh 0', '2fresh 1'])
    m.unmount()
  })
})

test('a read error during Tail keeps the text and retries', TL, async () => {
  await withTimers(async () => {
    const file = bigFile({ count: 50, size: 3 * MIB })
    const m = await largeMount('logs/locked.log', file)
    await m.until(() => m.rows().length === 50, 'rows shown')
    file.fail = 'File is in use by another program'
    await tick(m)
    assert.match(m.text(), new RegExp(`${L.tailError}: File is in use by another program`))
    assert.equal(m.rows().length, 50, 'text kept')
    assert.equal(tailOn(m), true, 'Tail stays on')
    file.fail = null
    file.count = 51
    file.size += 10
    file.mtime = 2
    await tick(m)
    assert.ok(!m.text().includes(L.tailError), 'error gone on the next tick')
    await m.until(() => m.rows().length === 51, 'new line after the retry')
    m.unmount()
  })
})

test('switching files stops the old Tail; closing the viewer stops polling', TL, async () => {
  await withTimers(async () => {
    const a = bigFile({ count: 10, size: 3 * MIB })
    const b = bigFile({ count: 20, size: 4 * MIB })
    const m = await largeMount('a.log', a, { 'b.log': b })
    await m.until(() => m.rows().length === 10, 'a shown')
    await tick(m)
    assert.ok(indexCalls(m, 'a.log').length >= 2, 'a is polled')
    await m.open({ path: 'b.log' })
    await m.until(() => m.rows().length === 20, 'b shown')
    const before = indexCalls(m, 'a.log').length
    await tick(m, 3)
    assert.equal(indexCalls(m, 'a.log').length, before, 'a no longer polled')
    assert.ok(indexCalls(m, 'b.log').length >= 1)
    m.unmount()
    const total = indexCalls(m).length
    await tick(m, 2)
    assert.equal(indexCalls(m).length, total, 'no poll after unmount')
  })
})

test('find in a large file: backend search, jump to the match, capped notice', TL, async () => {
  const file = bigFile({ count: 100_000, at: (i) => ({ text: i === 70_000 ? '日本 ERROR here' : `line ${i + 1}`, cut: false }) })
  file.matches = { matches: Array.from({ length: 1000 }, () => ({ line: 70_000, column: 3 })), capped: true }
  file.matches.matches[1] = { line: 5, column: 0 }
  const m = await largeMount('find.txt', file)
  await m.until(() => m.rows().length > 0, 'rows shown')
  await m.click(m.button(L.searchInFile))
  const input = m.byTag('input')[0]
  await m.type(input, 'ERROR')
  await new Promise((r) => setTimeout(r, 350))
  await settle(8)
  const calls = m.calls('file_search')
  assert.equal(calls.length, 1)
  assert.deepEqual(calls[0].args, { projectPath: PROJECT, filePath: 'find.txt', encoding: null, needle: 'ERROR', caseSensitive: false })
  await m.until(() => m.rows().some((r) => r.attrs['data-line'] === 70_001), 'jumped to the match')
  const mark = m.one((n) => n.tagName === 'MARK')
  assert.equal(textOf(mark), 'ERROR')
  assert.match(m.text(), /1\/1000/)
  assert.match(m.text(), /Showing the first 1000 matches/)
  // Next match: line 6.
  dispatch(input, 'keydown', { key: 'Enter', shiftKey: false, isComposing: false, keyCode: 13 })
  await settle(6)
  await m.until(() => m.rows().some((r) => r.attrs['data-line'] === 6), 'stepped to the next match')
  m.unmount()
})

test('a search reply that arrives after a newer query is dropped', TL, async () => {
  const file = bigFile({ count: 100 })
  file.matches = (a) => ({ matches: [{ line: a.needle === 'old' ? 80 : 3, column: 0 }], capped: false })
  const m = await largeMount('find2.txt', file)
  await m.until(() => m.rows().length > 0, 'rows shown')
  await m.click(m.button(L.searchInFile))
  const input = m.byTag('input')[0]
  file.holdNext = true
  await m.type(input, 'old')
  await new Promise((r) => setTimeout(r, 350))
  await settle(4)
  await m.type(input, 'new')
  await new Promise((r) => setTimeout(r, 350))
  await settle(8)
  file.release()
  await settle(8)
  assert.deepEqual(m.calls('file_search').map((c) => c.args.needle), ['old', 'new'])
  const marked = m.rows().find((r) => r.children[1]?.children.some((c) => c.tagName === 'MARK'))
  assert.equal(marked?.attrs['data-line'], 4, 'the match of the newer query stays current')
  m.unmount()
})

test('a path:123 link opens a .log (Tail on) at line 123, not at the end', TL, async () => {
  await withTimers(async () => {
    const file = bigFile({ count: 100_000, size: 3 * MIB })
    const m = await largeMount('logs/link.log', file, {}, { line: 123 })
    await m.until(() => m.rows().length > 0, 'rows shown')
    await settle(8)
    assert.equal(tailOn(m), true)
    assert.ok(m.rows().some((r) => r.attrs['data-line'] === 123), 'line 123 is on screen')
    assert.ok(lastRowLine(m) < 1000, 'not at the end of the file')
    await tick(m)
    assert.ok(m.rows().some((r) => r.attrs['data-line'] === 123), 'a tick does not pull away')
    m.unmount()
  })
})

test('Tail switched off after a failed first open stops polling', TL, async () => {
  await withTimers(async () => {
    const file = bigFile({ count: 50, size: 3 * MIB })
    file.fail = 'File is in use by another program'
    const m = await largeMount('logs/lockedopen.log', file)
    await settle(8)
    assert.equal(tailOn(m), true)
    // The failed open is retried by the ticks while Tail is on.
    const first = indexCalls(m).length
    await tick(m)
    assert.ok(indexCalls(m).length > first, 'retried')
    await m.click(tailButton(m))
    assert.equal(tailOn(m), false)
    const polls = indexCalls(m).length
    await tick(m, 3)
    assert.equal(indexCalls(m).length, polls, 'no polling with Tail off')
    m.unmount()
  })
})

test('the unterminated last line grows: same line count, new text shown', TL, async () => {
  await withTimers(async () => {
    let tailText = 'partial'
    const file = bigFile({ count: 40, size: 3 * MIB, at: (i) => ({ text: i === 39 ? tailText : `l${i}`, cut: false }) })
    const m = await largeMount('logs/part.log', file)
    await m.until(() => lastRowLine(m) === 40, 'at the end')
    assert.equal(rowTexts(m).at(-1), '40partial')
    tailText = 'partial and more'
    file.size += 9
    file.mtime = 2
    await tick(m)
    await m.until(() => rowTexts(m).at(-1) === '40partial and more', 'last line re-read')
    m.unmount()
  })
})

test('a find jump under Tail is not pulled back to the end by the next tick', TL, async () => {
  await withTimers(async () => {
    const file = bigFile({ count: 5000, size: 3 * MIB })
    file.matches = { matches: [{ line: 100, column: 0 }], capped: false }
    const m = await largeMount('logs/findtail.log', file)
    await m.until(() => lastRowLine(m) === 5000, 'at the end')
    await m.click(m.button(L.searchInFile))
    await m.type(m.byTag('input')[0], 'line')
    await new Promise((r) => setTimeout(r, 350))
    await settle(8)
    await m.until(() => m.rows().some((r) => r.attrs['data-line'] === 101), 'jumped to the match')
    Object.assign(file, { count: 5010, size: file.size + 100, mtime: 2 })
    await tick(m)
    assert.ok(m.rows().some((r) => r.attrs['data-line'] === 101), 'still at the match')
    assert.ok(lastRowLine(m) < 5000, 'not pulled to the end')
    m.unmount()
  })
})

test('turning Tail on scrolls to the end', TL, async () => {
  await withTimers(async () => {
    const m = await largeMount('data/on.txt', bigFile({ count: 5000, size: 3 * MIB }))
    await m.until(() => m.rows().length > 0, 'rows shown')
    assert.equal(m.rows()[0].attrs['data-line'], 1)
    await m.click(tailButton(m))
    await m.until(() => lastRowLine(m) === 5000, 'at the end')
    m.unmount()
  })
})

test('the rows fill the real view height', TL, async () => {
  const m = await largeMount('data/tall.txt', bigFile({ count: 5000, size: 3 * MIB }))
  await m.until(() => m.rows().length > 0, 'rows shown')
  const h = rowH(m)
  const el = bodyEl(m)
  Object.assign(el, { scrollTop: 0, clientHeight: 400 * h, scrollHeight: 5000 * h })
  dispatch(el, 'scroll')
  await m.until(() => m.rows().length >= 400, 'a 400-row view shows 400 rows')
  m.unmount()
})

test('a slow index reply does not start a second overlapping tick', TL, async () => {
  await withTimers(async () => {
    const file = bigFile({ count: 20, size: 3 * MIB })
    const m = await largeMount('logs/slow.log', file)
    await m.until(() => m.rows().length === 20, 'rows shown')
    file.holdIndex = true
    const before = indexCalls(m).length
    await tick(m, 3)
    assert.equal(indexCalls(m).length, before + 1, 'one tick in flight at a time')
    file.release()
    await settle(6)
    m.unmount()
  })
})

test('the first index of a .log is not asked again while it is still on its way', TL, async () => {
  await withTimers(async () => {
    const file = bigFile({ count: 20, size: 300 * MIB })
    file.holdIndex = true
    const m = await largeMount('logs/slowopen.log', file)
    await settle(8)
    assert.equal(indexCalls(m).length, 1)
    await tick(m, 3)
    assert.equal(indexCalls(m).length, 1, 'no tick while the open index is in flight')
    file.release()
    await m.until(() => m.rows().length === 20, 'rows shown once the index is back')
    await tick(m)
    assert.equal(indexCalls(m).length, 2, 'Tail polls after the open')
    m.unmount()
  })
})

test('a page read sent before the file was cut does not bring old lines back', TL, async () => {
  await withTimers(async () => {
    const file = bigFile({ count: 3000, size: 3 * MIB })
    const m = await largeMount('logs/race.log', file)
    await m.until(() => lastRowLine(m) === 3000, 'at the end')
    file.holdNext = true
    scrollToLine(m, dispatch, 1500)
    await m.until(() => !!file.release, 'read held')
    const release = file.release
    Object.assign(file, { count: 2000, size: 3 * MIB - 100, mtime: 2, built: 2, at: (i) => ({ text: `fresh ${i}`, cut: false }) })
    await tick(m)
    release()
    await settle(8)
    await tick(m)
    await m.until(() => m.rows().length > 0 && rowTexts(m).every((t) => t.includes('fresh')), 'only fresh lines')
    m.unmount()
  })
})

test('the info strip and the Tail button are left out of the page find', TL, async () => {
  const m = await largeMount('data/skip.txt', bigFile({ count: 5, size: 3 * MIB }))
  await m.until(() => m.rows().length === 5, 'rows shown')
  const skipped = (n) => { for (let p = n; p; p = p.parentNode) if (hasClass(p, 'search-skip')) return true; return false }
  assert.equal(skipped(tailButton(m)), true, 'Tail button under .search-skip')
  const strip = m.one((n) => n.tagName === 'SPAN' && /5 lines/.test(textOf(n)) && n.children.length <= 1)
  assert.equal(skipped(strip), true, 'info strip under .search-skip')
  m.unmount()
})

test('a page read error with Tail off is not labelled as retrying', TL, async () => {
  const file = bigFile({ count: 5000, size: 3 * MIB })
  const m = await largeMount('data/readerr.txt', file)
  await m.until(() => m.rows().length > 0, 'rows shown')
  file.readFail = 'Permission denied'
  scrollToLine(m, dispatch, 3000)
  await m.until(() => m.text().includes('Permission denied'), 'error shown')
  assert.match(m.text(), new RegExp(`${L.readError}: Permission denied`))
  assert.equal(m.text().includes(L.tailError), false)
  m.unmount()
})

test('closing the viewer while a page read is on its way sends no more reads', TL, async () => {
  for (const second of [false, true]) {
    const file = bigFile({ count: 100_000, size: 3 * MIB })
    const m = await largeMount('data/unmount.txt', file)
    await m.until(() => m.rows().length > 0, 'rows shown')
    file.holdNext = true
    scrollToLine(m, dispatch, 50_000)
    await m.until(() => !!file.release, 'read held')
    // A second scroll queues another read behind the held one.
    if (second) { scrollToLine(m, dispatch, 80_000); await settle(6) }
    const before = m.calls('file_read_lines').length
    m.unmount()
    file.release()
    await settle(12)
    assert.equal(m.calls('file_read_lines').length - before, 0, `no read after unmount (second scroll: ${second})`)
  }
})

test('a page read error notice goes away once a later read succeeds (Tail off)', TL, async () => {
  const file = bigFile({ count: 100_000, size: 3 * MIB })
  const m = await largeMount('data/flaky.txt', file)
  await m.until(() => m.rows().length > 0, 'rows shown')
  file.readFail = 'Permission denied'
  scrollToLine(m, dispatch, 50_000)
  await m.until(() => m.text().includes(L.readError), 'notice shown')
  file.readFail = null
  scrollToLine(m, dispatch, 70_000)
  await m.until(() => !m.text().includes(L.readError), 'notice cleared by the good read')
  m.unmount()
})

test('a good page read leaves a Tail error shown (the next tick clears it)', TL, async () => {
  await withTimers(async () => {
    const file = bigFile({ count: 5000, size: 3 * MIB })
    const m = await largeMount('logs/tailerr.log', file)
    await m.until(() => lastRowLine(m) === 5000, 'at the end')
    file.fail = 'File is in use by another program'
    await tick(m)
    assert.match(m.text(), new RegExp(L.tailError))
    scrollToLine(m, dispatch, 1000)
    await m.until(() => m.rows().some((r) => r.attrs['data-line'] === 1001 && r.children.length > 1), 'rows read')
    assert.match(m.text(), new RegExp(L.tailError), 'Tail error kept')
    m.unmount()
  })
})
