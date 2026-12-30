// Each control has one clear name for screen readers.
// - A <label> wrapping a named Checkbox (`:label="X"`) and the visible text X hides that text
//   (aria-hidden), as QuitProcessesDialog does, so browse mode does not read X twice; the box keeps
//   `:label`, which is its name and tooltip (a wrapping label alone may not name it in WebKit).
// - The Slack thread and note rename fields have their own name, not the placeholder's "Title…".
//   DetailHeader's rename field (DetailHeader.vue) is not covered: no caller sets `renamable` yet.
// Static source checks: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/controlNameOnce.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

const srcDir = fileURLToPath(new URL('../../', import.meta.url))

function vueFiles(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const p = join(dir, e.name)
    if (e.isDirectory()) return e.name === '__tests__' ? [] : vueFiles(p)
    return e.name.endsWith('.vue') ? [p] : []
  })
}

// Template only, comments removed, so a commented-out line cannot satisfy a check.
function template(path) {
  const text = readFileSync(path, 'utf8')
  return text.slice(text.indexOf('<template>')).replace(/<!--[\s\S]*?-->/g, '')
}

// Opening tags (not self-closing, not closing); a `>` inside quotes does not end a tag.
const OPEN_TAG = /<([A-Za-z][\w-]*)\b(?:[^>"']|"[^"]*"|'[^']*')*>/g

/** Where `{{ name }}` sits as visible text not inside an aria-hidden element, in one <label> block. */
function repeatedNames(block, name) {
  const found = []
  const mustache = `{{ ${name} }}`
  for (let at = block.indexOf(mustache); at !== -1; at = block.indexOf(mustache, at + 1)) {
    const before = block.slice(0, at)
    let parent = null
    for (const m of before.matchAll(OPEN_TAG)) if (!m[0].endsWith('/>')) parent = m
    const closedSince = parent && before.slice(parent.index + parent[0].length).includes('</')
    if (!parent || closedSince || !/\baria-hidden="true"/.test(parent[0])) found.push(at)
  }
  return found
}

function checkboxLabelOffenders() {
  const offenders = []
  for (const file of vueFiles(srcDir)) {
    const tpl = template(file)
    for (const label of tpl.matchAll(/<label\b[\s\S]*?<\/label>/g)) {
      const box = label[0].match(/<Checkbox\b(?:[^>"']|"[^"]*"|'[^']*')*\/>/)
      const name = box?.[0].match(/\s:label="([^"]+)"/)?.[1]
      if (!name) continue
      if (repeatedNames(label[0].replace(box[0], ''), name).length) {
        offenders.push(`${relative(srcDir, file)}: ${name}`)
      }
    }
  }
  return offenders
}

test('a label around a named Checkbox hides its repeated text from screen readers', () => {
  assert.deepEqual(checkboxLabelOffenders(), [])
})

test('the checker catches bare and wrapped repeated text, and passes the hidden form', () => {
  assert.equal(repeatedNames('<label><span>{{ t(\'a\') }}</span></label>', "t('a')").length, 1)
  assert.equal(repeatedNames('<label>\n  {{ t(\'a\') }}\n</label>', "t('a')").length, 1)
  assert.equal(repeatedNames('<label><span aria-hidden="true" />{{ t(\'a\') }}</label>', "t('a')").length, 1)
  assert.equal(repeatedNames('<label><span class="x" aria-hidden="true">{{ t(\'a\') }}</span></label>', "t('a')").length, 0)
})

test('the Slack thread and note rename fields pass their own aria-label', () => {
  const live = {
    'components/slack/SlackThreadHeader.vue': "t('slackThread.header.rename')",
    'components/items/ItemBody.vue': "t('item.rename')",
  }
  for (const [rel, name] of Object.entries(live)) {
    const tag = template(join(srcDir, rel)).match(/<InlineRenameInput\b(?:[^>"']|"[^"]*"|'[^']*')*>/)?.[0] ?? ''
    assert.ok(tag.includes(`:aria-label="${name}"`), rel)
  }
})

test('item.rename exists in en and vi', () => {
  const read = (lang) => JSON.parse(readFileSync(join(srcDir, `i18n/locales/${lang}/item.json`), 'utf8'))
  assert.equal(read('en').rename, 'Rename note')
  assert.ok(read('vi').rename?.length > 0)
})
