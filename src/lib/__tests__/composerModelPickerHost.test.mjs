// Source guards for the main composer's toolbar around the model picker
// (components/sessions/modelPicker): what it mounts, what left with the old Run
// options popover and the account / permission / effort chips, and how the
// picker is fed. The picker's own behaviour: modelPicker*.test.mjs.
// Run: node --test src/lib/__tests__/composerModelPickerHost.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'

const SESSIONS = new URL('../../components/sessions/', import.meta.url)
const read = (name) => readFileSync(new URL(name, SESSIONS), 'utf8')
const locale = (lang, ns) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/${ns}.json`, import.meta.url), 'utf8'))

test('the toolbar: model picker, Response style chip, MCP button, then the limit / cache chips', () => {
  const vue = read('RunComposer.vue')
  const at = (tag) => vue.indexOf(tag)
  const order = ['<CapturePicker', '<ComposerModelPicker', '<RunComposerChips', '<RunComposerMcp', '<LimitResumeChip', '<CacheExpiryChip']
  for (const tag of order) assert.ok(at(tag) > 0, tag)
  for (let i = 1; i < order.length; i++) assert.ok(at(order[i - 1]) < at(order[i]), `${order[i - 1]} before ${order[i]}`)
  const picker = vue.slice(at('<ComposerModelPicker'), vue.indexOf('/>', at('<ComposerModelPicker')))
  assert.match(picker, /ref="modelPicker"/)
  assert.match(picker, /v-bind="pickerProps"/)
  assert.match(picker, /:compact="compactChips"/)
  for (const e of ['select-model', 'select-effort', 'select-account', 'select-mode', 'closed']) assert.match(picker, new RegExp(`@${e}=`), e)
  assert.match(vue, /<RunComposerMcp v-if="currentRunId" :run-id="currentRunId" :running="currentStatus === 'running'"/)
})

test('the old Run options popover, its engine switch and the folded chips are gone', () => {
  const vue = read('RunComposer.vue')
  for (const gone of ['runSettingsOpen', 'data-run-settings-slash', 'offerEngineSwitch', 'switchEngineAction', '<RunMcpSection', '<AppSelect', 'useRunSettingsPanel']) {
    assert.ok(!vue.includes(gone), gone)
  }
  const chips = read('RunComposerChips.vue')
  for (const gone of ['accountMenuRows', 'modeOptions', 'effortOptions', 'UserCircle']) assert.ok(!chips.includes(gone), gone)
  assert.match(chips, /:options="styleOptions"/)
  assert.match(chips, /<ResponseStyleModal/)
  // Narrow toolbar: the style chip keeps its icon, not a menu of its own.
  assert.match(chips, /:trigger-label="props\.compact \? '' : styleChipLabel"/)
  assert.doesNotMatch(chips, /v-if="!compact"/)
  // AppSelect appends the value to its aria-label: the label is the plain name, not "Style: X".
  assert.match(chips, /:aria-label="t\('run\.chipStyle'\)"/)
  for (const file of readdirSync(SESSIONS).filter((f) => f.endsWith('.ts'))) {
    assert.doesNotMatch(read(file), /offerEngineSwitch|otherEngine|closeRunSettingsMenu|accountMenuOpen/, file)
  }
})

test('the picker is fed the chips\' own rows and the old hints and locks', () => {
  const src = read('useComposerModelPicker.ts')
  for (const prop of ['engine', 'model', 'disabled', 'models', 'engines', 'locked', 'modelsDisabled', 'nextMessageHint',
    'selectionHint', 'efforts', 'effort', 'accounts', 'accountsDisabled', 'modes', 'mode']) {
    assert.match(src, new RegExp(`^    ${prop}: `, 'm'), prop)
  }
  assert.match(src, /modelsDisabled: currentStatus\.value === 'running' && !turnBusy\.value,/)
  assert.match(src, /nextMessageHint: turnBusy\.value,/)
  assert.match(src, /efforts: effortLevelsNow\.value\.length \? effortOptions\.value : \[\],/)
  assert.match(src, /modes: modeOptions\.value,/)
  // Both engines' accounts, the session's own exactly as the old account chip built them.
  assert.match(src, /accountMenuRows\(accountChoices\.value, defaultAccountOf\(choice\.engine\), selectedAccountId\.value, accountExpired\)/)
  assert.match(src, /if \(!choice\.locked\) rows\[other\] = otherAccountRows\(other\)/)
  assert.match(src, /return accountMenuRows\(choices, defaultAccountOf\(kind\), picked \?\? '', accountExpired\)/)
  assert.match(src, /onModelSelect\(pickValue\(pick\.engine, pick\.model\)\)/)
  assert.match(src, /void handleAccountChange\(pick\)/)
  assert.match(src, /void switchRunAccount\(run\.id, engine, pick\)/)
  assert.match(src, /watchRunSettingsSlash\(runSettingsSlash, \{ picker: modelPicker,/)
  assert.match(src, /watch\(currentRunId, \(\) => modelPicker\.value\?\.close\(\)\)/)
  assert.match(read('useRunComposer.ts'), /handleAccountChange, switchRunAccount,/)
})

test('the MCP button opens the session\'s MCP servers in a teleported popover', () => {
  const vue = read('RunComposerMcp.vue')
  assert.match(vue, /<Plug class="h-3\.5 w-3\.5" \/>/)
  assert.match(vue, /:aria-label="t\('run\.mcpButton'\)"/)
  assert.match(vue, /aria-haspopup="dialog"/)
  const teleport = vue.indexOf('<Teleport to="body">')
  const marker = vue.indexOf('data-run-settings-panel')
  assert.ok(teleport > 0 && marker > teleport)
  assert.match(vue.slice(marker, vue.indexOf('>', marker)), /role="dialog"/)
  assert.match(vue, /<RunMcpSection :run-id="runId" :running="running" \/>/)
  // Closes on an outside press, on Esc (focus back on the button) and on another session.
  assert.match(vue, /clickLeavesRunSettings\(e\.target, root\.value\)/)
  assert.match(vue, /moveFocusOut\(panel\.value, \(\) => root\.value\?\.querySelector\('button'\)\)/)
  assert.match(vue, /watch\(\(\) => props\.runId,/)
})

test('i18n: the MCP button is named, the Run options strings are gone, in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const run = locale(lang, 'run')
    assert.equal(typeof run.mcpButton, 'string', lang)
    for (const key of ['runSettingsTitle', 'runSettingsMenu', 'modelSetting', 'modelTitle', 'switchEngineAction', 'runOptions', 'chipEffortEngine']) {
      assert.equal(run[key], undefined, `${lang} run.${key}`)
    }
    assert.equal(run.accountMenu.chipTitle, undefined, lang)
    assert.doesNotMatch(run.slashRunSettingsTip, /Run options|Tùy chọn run/, lang)
    // The quota notice sends the user to the picker's Account menu, not the old chip.
    for (const key of ['alternative', 'alternativeNoFigure']) {
      assert.doesNotMatch(run.quotaNotice[key], /account chip|chip tài khoản|button row|hàng nút/, `${lang} ${key}`)
      assert.match(run.quotaNotice[key], /model picker|bộ chọn Model/, `${lang} ${key}`)
      assert.match(run.quotaNotice[key], /\{account\}/, `${lang} ${key}`)
    }
    assert.doesNotMatch(locale(lang, 'controller').composer.slashEffort, /Run options|Tùy chọn run/, lang)
    assert.doesNotMatch(locale(lang, 'settings').model.description, /Run options|Tùy chọn run/, lang)
  }
})

test('useRunComposer.ts, over its size cap, grows by 256 bytes at most', () => {
  // 50 900 bytes before the picker moved in, plus the growth gate's slack.
  assert.ok(statSync(new URL('useRunComposer.ts', SESSIONS)).size <= 50900 + 256)
})

test('the MCP button is a bordered square with the chip corners, like the toolbar chips beside it', () => {
  const vue = read('RunComposerMcp.vue')
  const button = vue.slice(vue.indexOf('<Button'), vue.indexOf('</Button>'))
  assert.match(button, /variant="outline"/)
  assert.match(button, /size="icon"/)
  // The primitive's base radius is the chip's: no size of its own, no restyle here.
  const ui = (f) => readFileSync(new URL(`../../components/ui/${f}`, import.meta.url), 'utf8')
  assert.match(ui('Button.vue'), /'inline-flex [^']*\brounded-sm\b/)
  assert.match(ui('DESIGN_SYSTEM.md'), /\| Composer MCP button \(icon only\) \| `icon`[^|]*\| `outline` \|/)
})
