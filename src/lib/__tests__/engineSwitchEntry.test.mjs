// The engine switch dialog's entry: a started Session's header button (the
// composer and the model picker have none), its visibility rule and its text.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { engineSwitchTarget, sessionPickerEngines } from '../sessionSelection.ts'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const json = (p) => JSON.parse(read(p))
const SESSIONS = new URL('../../components/sessions/', import.meta.url)

const base = {
  selection: { engine: 'claude', locked: true },
  isSession: true,
  enginesWithModels: ['claude', 'codex'],
  handoffOn: true,
  sessionWindow: false,
}

test('a started Session offers the other engine, both ways', () => {
  assert.equal(engineSwitchTarget(base), 'codex')
  assert.equal(engineSwitchTarget({ ...base, selection: { engine: 'codex', locked: true } }), 'claude')
})

test('no switch before the first send, for other run types, with the hand-off off, in a session window or without a run', () => {
  assert.equal(engineSwitchTarget({ ...base, selection: { engine: 'claude', locked: false } }), null)
  assert.equal(engineSwitchTarget({ ...base, isSession: false }), null)
  assert.equal(engineSwitchTarget({ ...base, handoffOn: false }), null)
  assert.equal(engineSwitchTarget({ ...base, sessionWindow: true }), null)
  assert.equal(engineSwitchTarget({ ...base, selection: null }), null)
})

test('no switch when the other engine has no models for this run\'s account', () => {
  assert.equal(engineSwitchTarget({ ...base, enginesWithModels: ['claude'] }), null)
  assert.equal(engineSwitchTarget({ ...base, selection: { engine: 'codex', locked: true }, enginesWithModels: ['codex'] }), null)
  // The rail's engines are scoped to the run's own account of each engine.
  const run = { id: 'r', project_id: 'p', engine: 'claude', started_at: 't', codex_account_id: 'codex-empty' }
  const accounts = { claude: 'c', codex: 'codex-default' }
  const catalog = {
    defaultModel: () => null,
    offered: (engine, _current, _project, account) => (account === 'codex-empty' ? [] : [{ value: `${engine}-m` }]),
  }
  assert.equal(engineSwitchTarget({ ...base, enginesWithModels: sessionPickerEngines(run, accounts, catalog) }), null)
  const other = { ...run, codex_account_id: null }
  assert.equal(engineSwitchTarget({ ...base, enginesWithModels: sessionPickerEngines(other, accounts, catalog) }), 'codex')
})

test('the Session header button opens the dialog for the other engine', () => {
  const src = read('../../components/sessions/RunHeader.vue')
  const template = src.slice(src.indexOf('<template>'))
  const start = template.indexOf('v-if="switchTarget"')
  assert.ok(start > 0)
  const button = template.slice(template.lastIndexOf('<Button', start), template.indexOf('</Button>', start))
  for (const attr of ['variant="ghost"', 'size="icon-sm"', ':title="switchLabel"', ':aria-label="switchLabel"',
    ':disabled="engineSwitchBusy"', '@click="openEngineSwitch"', '<ArrowRightLeft']) {
    assert.ok(button.includes(attr), attr)
  }
  assert.ok(!button.includes('<Cpu'))
  const script = src.slice(0, src.indexOf('<template>'))
  assert.match(script, /handoffOn: features\.allows\('run\.handoff'\)/)
  assert.match(script, /sessionWindow: isSessionWindow/)
  assert.match(script, /enginesWithModels: railEngines\.value/)
  assert.match(script, /isSession: currentIsSession\.value/)
  assert.match(script, /t\('run\.handoff\.switchButton', \{ engine: engineName\(switchTarget\.value\)/)
  assert.match(script, /handoffTarget\.value = switchTarget\.value/)
})

test('only the Session header opens the dialog; the composer and the picker have no entry', () => {
  const files = []
  const walk = (dir) => {
    for (const name of readdirSync(dir)) {
      const url = new URL(name, dir)
      if (statSync(url).isDirectory()) walk(new URL(`${name}/`, dir))
      else if (/\.(ts|vue)$/.test(name)) files.push([url, name, dir.href.endsWith('/modelPicker/')])
    }
  }
  walk(SESSIONS)
  const openers = files.filter(([url]) => /handoffTarget\.value\s*=(?!=)(?!\s*null\b)/.test(readFileSync(url, 'utf8')))
  assert.deepEqual(openers.map(([, name]) => name), ['RunHeader.vue'])
  for (const [url, name, inPicker] of files) {
    if (inPicker || name === 'RunComposer.vue') assert.ok(!readFileSync(url, 'utf8').includes('handoffTarget'), name)
  }
})

test('i18n: the button label and the hand-off choice text, in en and vi', () => {
  const expected = {
    en: {
      switchButton: 'Switch to {engine}…',
      newBody: 'A fresh conversation, without this Session\'s Context.',
      continueTitle: 'Continue on {engine} with this Context',
      continueBody: 'A new {to} Session that starts from this Session\'s Context. This one stops and stays in History.',
    },
    vi: {
      switchButton: 'Chuyển sang {engine}…',
      newBody: 'Hội thoại mới, không mang Context của Session này.',
      continueTitle: 'Tiếp tục trên {engine} với Context này',
      continueBody: 'Một Session {to} mới, bắt đầu từ Context của Session này. Session này dừng lại và vẫn nằm trong Lịch sử.',
    },
  }
  for (const lang of ['en', 'vi']) {
    const handoff = json(`../../i18n/locales/${lang}/run.json`).handoff
    assert.equal(handoff.switchButton, expected[lang].switchButton, lang)
    assert.equal(handoff.continueBody, expected[lang].continueBody, lang)
    assert.equal(handoff.newBody, expected[lang].newBody, lang)
    assert.equal(handoff.continueTitle, expected[lang].continueTitle, lang)
    // Both choices open a new Session, so the title must not say this one continues.
    assert.match(handoff.continueTitle, /\{engine\}/, lang)
    assert.doesNotMatch(handoff.continueTitle, /this Session|Session này|Session hiện tại/, lang)
    // The hand-off creates a new Session; the old text said the work stays in this one.
    assert.doesNotMatch(handoff.continueBody, /in this Session|trong Session này/, lang)
  }
})

test('dialog passes the engine to the continue title and no unused from', () => {
  const src = read('../../components/sessions/RunEngineSwitchDialog.vue')
  assert.match(src, /t\('run\.handoff\.continueTitle',\s*\{\s*engine:\s*targetName\s*\}\)/)
  assert.match(src, /t\('run\.handoff\.continueBody',\s*\{\s*to:\s*targetName\s*\}\)/)
  assert.doesNotMatch(src, /from:\s*fromName/)
  // fromName still feeds the intro line.
  assert.match(src, /\{\{\s*fromName\s*\}\}/)
})

test('dialog: the arrow-key handler sits on the choice buttons, not on the group div', () => {
  const src = read('../../components/sessions/RunEngineSwitchDialog.vue')
  const groupTag = src.match(/<div\b[^>]*role="group"[^>]*>/)?.[0] ?? ''
  assert.ok(groupTag, 'the choice group div')
  assert.doesNotMatch(groupTag, /@keydown/)
  // Named by the intro text, which carries the question the choices answer.
  assert.match(groupTag, /:aria-labelledby="introId"/)
  assert.match(src, /<p\s+:id="introId"/)
  assert.match(src, /closest<HTMLElement>\('\[role="group"\]'\)/)
  const buttons = src.match(/<button\b[^>]*data-handoff-choice[^>]*>/g) ?? []
  assert.equal(buttons.length, 2)
  for (const b of buttons) assert.match(b, /@keydown="onChoiceKeydown"/)
})
