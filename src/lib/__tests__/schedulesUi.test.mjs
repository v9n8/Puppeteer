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
  }
  assert.doesNotMatch(read(`${DIR}SchedulePermissionSection.vue`), /<AppSelect\b/)
  // Account, model and effort are selects, each labelled by its FormField.
  const runWith = read(`${DIR}ScheduleRunWithSection.vue`)
  assert.equal(tags(runWith, 'AppSelect').length, 1, 'one select, repeated per pin')
  assert.ok(runWith.indexOf('<FormField') >= 0 && runWith.indexOf('<FormField') < runWith.indexOf('<AppSelect'), 'inside a FormField')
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
  assert.match(drawer, /defineExpose\(\{ confirmDiscard, refocus: focusOnOpen \}\)/)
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
  assert.match(text, /checkedEngine\(props\.form, props\.defaultEngine, props\.issues\)/)
  assert.match(text, /:checked="checked === e"/)
  assert.match(text, /emit\('patch', patchForEngine\(props\.form, e\)\)/, 'a pick also sends account and model back to following')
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

test('the list reloads after a config health scan, so the issue chips follow a sign-in or a model change', () => {
  const view = read(VIEW)
  assert.match(view, /import \{ CONFIG_HEALTH_CHANGED_EVENT \} from '@\/lib\/configHealth'/)
  assert.match(view, /listen\(CONFIG_HEALTH_CHANGED_EVENT, \(\) => void load\(\)\)/)
  assert.match(view, /unlisten\.forEach\(\(un\) => un\(\)\)/, 'unlistened on unmount with the others')
})

test('the row shows the first pin finding with "Update" to "Runs with", and the blocked line with a link to that Session', () => {
  const row = read(`${DIR}ScheduleRow.vue`)
  assert.match(row, /issueView\(list\[0\]\)/)
  assert.match(row, /t\('schedules\.issues\.more', \{ n: issue\.more \}\)/)
  assert.match(row, /@click="emit\('open', 'runWith'\)"/)
  const blocked = row.slice(row.indexOf('v-if="schedule.blocked_by_run_id"'))
  assert.ok(blocked.length > 0 && blocked.indexOf("t('schedules.issues.blocked')") >= 0)
  const button = tags(blocked, 'button')[0] ?? ''
  assert.match(button, /:title="t\('schedules\.issues\.openBlocking'\)"/, button)
  assert.match(button, /:aria-label="t\('schedules\.issues\.openBlocking'\)"/, button)
  assert.match(blocked, /openRun\(schedule\.blocked_by_run_id\)/)
})

test('the drawer takes the findings from the list copy, drops those of a changed field, and counts them in a status banner', () => {
  const drawer = read(`${DIR}ScheduleDrawer.vue`)
  assert.match(drawer, /visibleIssues\(props\.schedule\.issues, form\.value, baseline\.value\)/)
  assert.match(drawer, /<div role="status">\s*<Banner v-if="issueCount"/)
  assert.match(drawer, /t\('schedules\.issues\.banner', \{ n: issueCount \}, issueCount\)/)
  assert.match(drawer, /:issues="issues"/)
  const section = read(`${DIR}ScheduleRunWithSection.vue`)
  assert.match(section, /:aria-describedby="pin\.found \? noteId\(pin\.field\) : undefined"/, 'the sentence describes its select')
  assert.match(section, /<RouterLink v-if="item\.relogin" to="\/settings\/engines"/, 'sign-in again: the existing Settings page')
  assert.match(section, /v-else-if="pin\.stillUsable"/)
})

test('"Update" on the row of the open schedule scrolls to its section again', () => {
  const view = read(VIEW)
  const openRow = view.match(/async function openRow\([^)]*\) \{[\s\S]*?\n\}/)?.[0] ?? ''
  assert.match(openRow, /if \(id === opened\.value\.open && !creating\.value\) return drawer\.value\?\.refocus\(\)/, openRow)
  assert.match(view, /withSaved\(schedules\.value, s\)/, 'a save keeps the list-only fields until the reload')
  assert.match(view, /@update:model-value="setQuery\(tabQuery\(\$event\)\)"/)
})

test('a change of the shown engine with none picked resets the pins, as a radio pick does', () => {
  const drawer = read(`${DIR}ScheduleDrawer.vue`)
  assert.match(drawer, /watch\(shownEngine, \(next\) => \{/)
  assert.match(drawer, /const p = pinsForEngine\(form\.value, next\)/)
  assert.match(drawer, /if \(form\.value\.engine\) return/)
  // Reset and save set the engine the pins are for, so an opened schedule keeps its pins.
  assert.equal((drawer.match(/\n  pinsEngine = shownEngine\.value/g) ?? []).length, 2)
})

test('runs-with: a gone model is cleared after an account or Project change, the engine gets "Still usable", sentences name models', () => {
  const section = read(`${DIR}ScheduleRunWithSection.vue`)
  assert.match(section, /dropGoneModel\(props\.form, props\.saved,/)
  assert.match(read(`${DIR}ScheduleDrawer.vue`), /:saved="baseline"/)
  assert.match(section, /fieldStillUsable\(props\.issues, 'engine', props\.form\.engine\)/)
  assert.match(section, /<p v-else-if="engineStillUsable"/)
  assert.match(section, /withModelLabels\(text\.params, modelLabel\)/)
  assert.doesNotMatch(section, /t\(item\.field\.key, item\.field\.params\)/)
  assert.match(section, /accountPinMissing\(props\.form\.account_id, accounts, accountStore\.value\.loaded\)/)
})

test('"When it runs": three real radios, the missed-slot select, and a Save that waits for an unreadable picker', () => {
  const text = read(`${DIR}ScheduleWhenSection.vue`)
  assert.match(text, /<fieldset\b/)
  assert.match(text, /<legend class="sr-only">\{\{ t\('schedules\.section\.when'\) \}\}<\/legend>/)
  // One radio per editor kind (no "every day" row: all seven days save as daily), all in one group.
  assert.match(text, /v-for="k in WHEN_KINDS"/)
  const radios = text.match(/<input\b[^>]*type="radio"[^>]*>/g) ?? []
  assert.equal(radios.length, 1, 'rendered once per kind')
  assert.match(radios[0], /:name="idBase"/)
  assert.match(radios[0], /:checked="form\.kind === k"/)
  assert.match(text, /@change="emit\('patch', \{ kind: k \}\)"/, 'switching kind marks nothing touched')
  // Times: "+ add time" stops at the limit; each × is named after its time.
  assert.match(text, /:disabled="form\.times\.length >= MAX_TIMES"/)
  assert.match(text, /:aria-label="t\('schedules\.when\.removeTime', \{ time: row\.time \}\)"/)
  // Time rows keep a stable id, carried by the row so a handler keeps the id it was rendered
  // with: removing one moves no other row's typed text or invalid state (runtime check:
  // scheduleWhenRuntime.test.mjs).
  assert.match(text, /const rows = computed\(\(\) => props\.form\.times\.map\(\(time, i\) => \(\{ id: rowIds\.value\[i\], time \}\)\)\)/)
  assert.match(text, /v-for="\(row, i\) in rows" :key="row\.id"/)
  assert.match(text, /pickerInvalid\(`time-\$\{row\.id\}`, \$event\)/)
  assert.doesNotMatch(text, /rowIds\[i\]/, 'no id read at call time')
  assert.doesNotMatch(text, /:key="i"/)
  assert.match(text, /rowIds\.value = \[\.\.\.rowIds\.value, nextRowId\+\+\]\s*edit\(\{ times: addTime/)
  assert.match(text, /rowIds\.value = rowIds\.value\.filter\(\(_, j\) => j !== i\)\s*edit\(\{ times: removeTime/)
  // A weekday chip's name starts with its visible text (WCAG 2.5.3): "T2 (Thứ 2)".
  assert.match(text, /:label="dayChipName\(d\)"/)
  for (const lang of ['en', 'vi']) {
    assert.equal(JSON.parse(raw(`i18n/locales/${lang}/schedules.json`)).when.dayChip, '{short} ({long})', lang)
  }
  assert.match(text, /<AppSelect :model-value="form\.catch_up" :options="catchUpOptions"/)
  // Every picker reports unreadable text; the drawer keeps Save off meanwhile.
  assert.equal((text.match(/<(TimePicker|DatePicker)\b/g) ?? []).length, (text.match(/@invalid-change="pickerInvalid\(/g) ?? []).length)
  assert.match(text, /emit\('picker-invalid', bad\)/)
  const drawer = read(`${DIR}ScheduleDrawer.vue`)
  assert.match(drawer, /@picker-invalid="pickerInvalid = \$event"/)
  assert.match(drawer, /const canSave = computed\(\(\) => !pickerInvalid\.value && canSubmit\(/)
  assert.match(text, /<p aria-live="polite" class="text-2xs text-muted-foreground">\{\{ preview \?\? '' \}\}<\/p>/)
})

test('the preview asks the backend for what Save would send, debounced, and drops stale answers', () => {
  const text = read(`${DIR}useSchedulePreview.ts`)
  assert.match(text, /whenError\(form\(\)\) \? null : JSON\.stringify\(timingFromForm\(form\(\)\)\)/, 'only a timing that would save')
  assert.match(text, /useTimeoutFn\(\(\) => void load\(\), PREVIEW_DEBOUNCE_MS/)
  assert.match(text, /invoke<string\[\]>\(CMD_PREVIEW_SCHEDULE, \{ timing: JSON\.parse\(timing\) as Timing, count: 2 \}\)/)
  assert.match(text, /if \(calls\.isCurrent\(mine\)\) slots\.value = next/)
  // Every timing change invalidates the call before it, not only a change to an invalid timing.
  assert.match(text, /\(timing\) => \{\s*(\/\/[^\n]*\s*)?calls\.invalidate\(\)\s*if \(timing\) return timer\.start\(\)/)
  assert.match(text, /console\.warn\(/, 'a failed call is logged, the line hides')
  assert.match(text, /onScopeDispose\(calls\.invalidate\)/)
  for (const lang of ['en', 'vi']) {
    const msgs = JSON.parse(raw(`i18n/locales/${lang}/schedules.json`))
    for (const k of ['next', 'nextThen', 'none']) assert.ok(msgs.when.preview[k]?.trim(), `${lang} when.preview.${k}`)
    assert.match(msgs.when.preview.nextThen, /\{first\}.*\{second\}/)
    for (const p of ['label', 'within_2h', 'always', 'skip']) assert.ok(msgs.when.catchUp[p]?.trim(), `${lang} when.catchUp.${p}`)
    for (const k of ['interval', 'weekly', 'once']) assert.ok(msgs.kind[k]?.trim(), `${lang} kind.${k}`)
    assert.ok(msgs.formError.anchor?.trim(), `${lang} formError.anchor`)
  }
})
