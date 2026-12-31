// Source checks of the Schedules list + drawer (views/SchedulesView.vue and
// components/schedules/): layout, a11y, focus, notification target and the
// component seams later work builds on. Static: the repo has no mount tests.
// Run: node --test src/lib/__tests__/schedulesUi.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync, statSync } from 'node:fs'

const SRC = new URL('../../', import.meta.url)
const raw = (file) => readFileSync(new URL(file, SRC), 'utf8')
// Comments removed, so a commented-out attribute cannot satisfy a check.
const read = (file) =>
  raw(file)
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')

const DIR = 'components/schedules/'
const VIEW = 'views/SchedulesView.vue'
const SECTIONS = {
  ScheduleWhatSection: 'what',
  ScheduleWhenSection: 'when',
  ScheduleRunWithSection: 'runWith',
  SchedulePermissionSection: 'permission',
}
const componentFiles = () => readdirSync(new URL(DIR, SRC)).filter((f) => f.endsWith('.vue')).map((f) => DIR + f)
const tags = (text, name) => text.match(new RegExp(`<${name}\\b[^>]*>`, 'g')) ?? []

test('the drawer sits below the header and tabs, 520 px, and pushes the list from 1280 px', () => {
  const drawer = read(`${DIR}ScheduleDrawer.vue`)
  const aside = tags(drawer, 'aside')[0] ?? ''
  assert.match(aside, /absolute inset-y-0 right-0/, aside)
  assert.match(aside, /w-\[520px\] max-w-full/, aside)
  assert.match(aside, /:aria-labelledby="titleId"/, 'named by its title')
  assert.doesNotMatch(drawer, /aria-modal|<Drawer\b|<Modal\b/, 'in-page panel, not a modal')
  const view = read(VIEW)
  const tpl = view.slice(view.indexOf('<template>'))
  assert.match(tpl, /xl:pr-\[544px\]/, 'the list makes room for the drawer at xl')
  const header = tpl.indexOf('<PageHeader')
  const tablist = tpl.indexOf('<SchedulesTabs')
  assert.match(read(`${DIR}SchedulesTabs.vue`), /role="tablist"/)
  const box = tpl.indexOf('relative min-h-0 flex-1')
  assert.ok(header >= 0 && tablist > header && box > tablist, 'header, tabs, then the box the drawer lives in')
  assert.ok(tpl.indexOf('<ScheduleDrawer') > box, 'the drawer is inside that box')
})

test('a11y: switches are named, engine and mode are real radios in a fieldset, icon buttons are titled', () => {
  for (const file of [...componentFiles(), VIEW]) {
    const text = read(file)
    for (const sw of tags(text, 'ToggleSwitch')) assert.match(sw, /\s:label=/, `${file}: ${sw}`)
    const buttons = text.match(/<Button\b[^>]*size="icon-[\w-]+"[^>]*>/g) ?? []
    for (const b of buttons) {
      assert.match(b, /\s:title=/, `${file}: ${b}`)
      assert.match(b, /\s:aria-label=/, `${file}: ${b}`)
    }
  }
  for (const name of ['ScheduleRunWithSection', 'SchedulePermissionSection']) {
    const text = read(`${DIR}${name}.vue`)
    assert.match(text, /<fieldset\b/, name)
    assert.match(text, /<legend\b/, name)
    assert.match(text, /type="radio"/, name)
    assert.doesNotMatch(text, /<AppSelect\b/, name)
  }
  assert.ok(tags(read(`${DIR}ScheduleRow.vue`), 'ToggleSwitch').length === 1, 'the row has its switch')
})

test('the permission section lists the five modes with a risk label, the hint, and confirms "do everything"', () => {
  const text = read(`${DIR}SchedulePermissionSection.vue`)
  assert.match(text, /v-for="m in PERMISSION_MODES"/)
  assert.match(text, /t\(`schedules\.permission\.risk\.\$\{m\}`\)/)
  assert.match(text, /t\(`schedules\.modeHint\.\$\{form\.permission_mode\}`\)/)
  assert.match(text, /pickMode\(/)
  assert.match(text, /variant: 'destructive'/)
  assert.match(text, /:checked="form\.permission_mode === m"/, 'bound to the form, so a cancel shows the old mode')
  for (const lang of ['en', 'vi']) {
    const msgs = JSON.parse(raw(`i18n/locales/${lang}/schedules.json`))
    for (const m of ['plan', 'auto', 'default', 'acceptEdits', 'bypassPermissions']) assert.ok(msgs.permission.risk[m]?.trim(), `${lang} ${m}`)
  }
})

test('Esc closes the drawer, but not while an IME composes or a dialog is on top', () => {
  const drawer = read(`${DIR}ScheduleDrawer.vue`)
  const fn = drawer.match(/function onKeydown\([^)]*\)[^{]*\{[\s\S]*?\n\}/)?.[0] ?? ''
  for (const guard of ['isImeKey(e)', 'e.defaultPrevented', 'hasOpenModal()']) assert.ok(fn.includes(guard), guard)
  assert.match(fn, /requestClose\(\)/)
  assert.match(drawer, /defineExpose\(\{ confirmDiscard \}\)/)
})

test('unsaved changes are asked about on every way out of the drawer', () => {
  const view = read(VIEW)
  assert.match(view, /onBeforeRouteUpdate\(/)
  assert.match(view, /onBeforeRouteLeave\(/)
  assert.ok((view.match(/confirmDiscard\(\)/g) ?? []).length >= 2, 'route guards and New ask the drawer')
  const drawer = read(`${DIR}ScheduleDrawer.vue`)
  assert.match(drawer, /async function requestClose\(\)[\s\S]*?await confirmDiscard\(\)/)
  assert.match(drawer, /t\('schedules\.drawer\.discardAsk'\)/)
})

test('after a save the drawer closes; only a save that could not switch it on stays open on it', () => {
  const drawer = read(`${DIR}ScheduleDrawer.vue`)
  const handoffs = drawer.match(/emit\('saved', [^)]*, true\)/g) ?? []
  assert.deepEqual(handoffs, ["emit('saved', result.schedule, true)"], 'one hand-off, from a failed switch-on')
  assert.ok(drawer.indexOf("emit('saved', result.schedule, true)") > drawer.indexOf('handoffId = result.schedule.id'))
  assert.equal((drawer.match(/emit\('saved', \w+(\.schedule)?\)/g) ?? []).length, 3, 'the other saves: no hand-off')
  const view = read(VIEW)
  const onSaved = view.match(/function onSaved\([^)]*\) \{[\s\S]*?\n\}/)?.[0] ?? ''
  assert.match(onSaved, /if \(handoff\) void setQuery\(\{ id: s\.id \}\)/, 'only the hand-off opens the saved schedule')
  assert.equal((onSaved.match(/setQuery\(/g) ?? []).length, 1, onSaved)
})

test('a proposal can be deleted from its drawer, like a saved schedule', () => {
  const drawer = read(`${DIR}ScheduleDrawer.vue`)
  const footer = drawer.slice(drawer.indexOf('<template v-else>'))
  assert.match(footer, /<Button v-if="mode === 'review'" variant="destructive" size="sm" @click="remove">\{\{ t\('schedules\.delete'\) \}\}<\/Button>/)
  assert.match(drawer, /<Button variant="destructive" size="sm" @click="remove">/, 'edit footer keeps it')
})

test('a new schedule or a proposal waits for its engine to be known before it can be saved', () => {
  assert.match(read(`${DIR}ScheduleDrawer.vue`), /canSubmit\(mode\.value, invalidField\.value, dirty\.value, saving\.value, engineToSave\(form\.value, mode\.value, defaultEngine\.value\)\)/)
})

test('focus goes back to the row that opened the drawer, or to New', () => {
  const row = read(`${DIR}ScheduleRow.vue`)
  assert.match(row, /:id="`schedule-row-\$\{schedule\.id\}`"/)
  const view = read(VIEW)
  assert.match(view, /`schedule-row-\$\{/)
  assert.match(view, /document\.getElementById\(opener\)/)
})

test('the row shows how its last run ended, with the live prompt count when this window holds the run', () => {
  const row = read(`${DIR}ScheduleRow.vue`)
  assert.match(row, /lastRunChip\(run, \{ pendingPermissions, now: props\.now \}\)/)
  // Undefined (not 0) when the window does not hold the run, so the backend's flag decides.
  assert.match(row, /liveRuns\.sessions\.get\(run\.run_id\)\?\.permissionQueue\.length : undefined/)
  assert.match(row, /t\(`schedules\.lastRun\.\$\{chip\.key\}`, chip\.params\)/)
  // With a chip, the slot line stays only for a slot that opened no session.
  assert.match(row, /chip\.value && s\.last_status === 'started'/)
  // Without that line the run's time still shows after the chip.
  assert.match(row, /<span v-if="chip && !lastResult && schedule\.last_run_at" class="ml-1">· \{\{ formatDateTime\(schedule\.last_run_at\) \}\}<\/span>/)
})

test('a failure notification opens the schedule it is about', () => {
  const notifier = read('components/PermissionNotifier.vue')
  // The click names its schedule; the drawer opens from `?id=` (no "last notified" memory).
  assert.match(notifier, /router\.push\(schedulesRoute\(e\.payload\?\.scheduleId\)\)/)
  assert.doesNotMatch(notifier, /lastFailedScheduleId/)
})

test('sections change the form only through patch, and each has its anchor', () => {
  for (const [name, id] of Object.entries(SECTIONS)) {
    const text = read(`${DIR}${name}.vue`)
    assert.doesNotMatch(text, /props\.form\.\w+\s*=[^=]/, `${name} assigns a prop`)
    assert.doesNotMatch(text, /v-model="form\./, `${name} v-models a prop`)
    assert.match(text, /emit\('patch', /, name)
    assert.match(text, new RegExp(`id="schedule-section-${id}"`), name)
  }
  const history = read(`${DIR}ScheduleHistoryTab.vue`)
  // The tab reads its filter from the route; the view gives it the live list for the Schedule filter.
  assert.match(history, /schedules: Schedule\[\]/)
  assert.match(history, /<EmptyState\b/)
})

test('the run-with section shows the effective engine and pins a pick', () => {
  const text = read(`${DIR}ScheduleRunWithSection.vue`)
  assert.match(text, /\(form\.engine \|\| defaultEngine\) === e/)
  assert.match(text, /emit\('patch', \{ engine: e \}\)/)
  assert.doesNotMatch(text, /projectDefaultSelect|engineDefault/)
})

test('the list reloads when a schedule run ends and when the open schedule is gone the drawer closes', () => {
  const view = read(VIEW)
  assert.match(view, /listen<[^>]*>\(RUN_UNREAD_EVENT, \(e\) => \{\s*if \(endsListedRun\(e\.payload, schedules\.value\)\)/)
  assert.match(view, /t\('schedules\.drawer\.gone'\)/)
  assert.match(view, /<Banner v-if="projects\.error !== null" tone="destructive">/)
  assert.match(view, /void projects\.fetchProjects\(\)/)
  assert.doesNotMatch(view, /fetchProjects\(\)\.catch/)
})

test('the drawer shows the keep-awake hint, and the new files stay small', () => {
  assert.match(read(`${DIR}ScheduleDrawer.vue`), /t\('schedules\.keepAwake\.hint'\)/)
  assert.ok(statSync(new URL(VIEW, SRC)).size < 10_240, 'the view is a shell')
  for (const file of componentFiles()) assert.ok(statSync(new URL(file, SRC)).size < 32_768, file)
  assert.ok(statSync(new URL('lib/scheduleView.ts', SRC)).size < 32_768)
})
