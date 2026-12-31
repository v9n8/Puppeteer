// Screen-reader polish: a conductor worker row is named "<title>, <status>" (the status was only
// the icon's tooltip), the timeline drag handle is hidden from assistive tech (its keyboard path is
// the toggle button), the Rewind error is announced, and the empty Schedules title does not tell
// people with no project to "create" one. Source checks on the templates, scripts and locale files.
// Run: node --test src/lib/__tests__/a11yPolishE09.test.mjs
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

const panel = strip(read('../../components/conductor/ConductorWorkerPanel.vue'))
const rewind = strip(read('../../components/sessions/RewindDialog.vue'))
const schedules = strip(read('../../components/schedules/ScheduleList.vue'))

test('AC-001: the conductor worker row button is named by title and status', () => {
  const tag = tagWith(panel, 'workerTooltip(w)')
  assert.ok(tag.startsWith('<button'), 'the tooltip sits on the row button')
  assert.ok(tag.includes(':aria-label="workerRowLabel(w)"'), tag)
  const fn = (panel.match(/function workerRowLabel\([^)]*\)[^{]*\{([\s\S]*?)\n\}/) ?? [])[1] ?? ''
  assert.ok(fn.includes('workerTitle(w)') && fn.includes('statusTitle(w)'), fn)
  assert.ok(fn.includes("t('conductor.workerRow', params)"), fn)
  assert.ok(fn.includes("t('conductor.workerRowPending', params)"), fn)
})

test('AC-001: the timeline drag handle is hidden from assistive tech, still draggable', () => {
  const tag = tagWith(panel, '@pointerdown="onDragStart"')
  assert.ok(tag.includes('aria-hidden="true"'), tag)
  assert.ok(tag.includes(`:title="t('conductor.resizeTimeline')"`), tag)
  assert.ok(!/\brole=|aria-label|aria-orientation/.test(tag), tag)
  assert.ok(!panel.includes('role="separator"'))
})

test('AC-002: the Rewind error is announced', () => {
  // Banner `live` renders role="alert" for the destructive tone.
  const tag = tagWith(rewind, '<Banner v-if="error"')
  assert.ok(tag.includes('tone="destructive"') && / live[ >]/.test(tag), tag)
})

test('AC-003: the empty Schedules title fits the no-project case; new keys exist in en and vi', () => {
  const tag = tagWith(schedules, '<EmptyState')
  assert.ok(tag.includes(`:title="t(noProjects ? 'schedules.emptyNoProject' : 'schedules.empty')"`), tag)
  for (const lang of ['en', 'vi']) {
    const s = json(`../../i18n/locales/${lang}/schedules.json`)
    assert.ok(typeof s.emptyNoProject === 'string' && s.emptyNoProject.length > 0, lang)
    assert.ok(!/create|tạo/i.test(s.emptyNoProject), `${lang}: ${s.emptyNoProject}`)
    const c = json(`../../i18n/locales/${lang}/conductor.json`)
    for (const key of ['workerRow', 'workerRowPending']) {
      assert.ok(c[key]?.includes('{title}') && c[key].includes('{status}'), `${lang} ${key}`)
    }
  }
})
