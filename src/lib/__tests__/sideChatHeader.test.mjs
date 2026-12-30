// Source tests for the side chat header: the active tab's title and a ⋯ menu of its actions.
// Run: node --test src/lib/__tests__/sideChatHeader.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const tabs = read('../../components/sessions/SideChatTabs.vue')
const panel = read('../../components/sessions/SideChatPanel.vue')

function menuOf(src) {
  const start = src.indexOf('<DropdownMenu')
  const end = src.indexOf('</DropdownMenu>')
  assert.ok(start >= 0 && end > start, 'the header has a dropdown menu')
  return src.slice(start, end)
}

test('the header row is the title and a ⋯ menu; no text button beside the title', () => {
  assert.match(tabs, /<DropdownMenu v-if="trashStep === 'confirm'"/)
  const menu = menuOf(tabs)
  assert.match(menu, /<template #trigger>[\s\S]*?:aria-label="t\('run\.sideChat\.actions'\)"[\s\S]*?<MoreHorizontal/)
  assert.match(menu, /t\('run\.sideChat\.addToSession'\)/)
  assert.doesNotMatch(tabs.slice(tabs.indexOf('<div v-if="tab"')), /size="xs"/)
})

test('the menu: Add to session, Open as new session, a separator, then a destructive close-and-archive', () => {
  const menu = menuOf(tabs)
  const at = (s) => {
    const i = menu.indexOf(s)
    assert.ok(i >= 0, `menu has ${s}`)
    return i
  }
  assert.ok(at('@click="addToSession"') < at('@click="keep"'))
  assert.ok(at('@click="keep"') < at('<DropdownSeparator'))
  assert.ok(at('<DropdownSeparator') < at('@click="onTrash(tab)"'))
  assert.match(menu, /:disabled="!canAddToSession"/)
  assert.match(menu, /:disabled="!side" :title="t\('run\.sideChat\.keepTip'\)" @click="keep"/)
  assert.match(menu, /<DropdownItem variant="destructive" @click="onTrash\(tab\)">\s*<Trash2[^>]*\/>\{\{ t\('run\.sideChat\.trash'\) \}\}/)
})

test('close and archive still asks; a tab with no side chat keeps its direct X', () => {
  assert.match(tabs, /sideChatTrashStep\(at\) === 'drop' \|\| await confirm\(/)
  const after = tabs.slice(tabs.indexOf('</DropdownMenu>'))
  assert.match(after, /v-else-if="trashStep === 'drop'"[\s\S]*?t\('run\.sideChat\.closeTab'\)[\s\S]*?@click="onTrash\(tab\)"[\s\S]*?<X /)
})

test('no "Context from" line above the log; the lost-context warning stays', () => {
  assert.doesNotMatch(panel, /contextFrom|sideChatContextLine|contextText/)
  assert.match(panel, /<p v-if="contextLost" role="status" class="[^"]*text-warning[^"]*">\s*<AlertTriangle[^>]*\/>\{\{ t\('run\.sideChat\.noConversation'\) \}\}/)
  assert.doesNotMatch(read('../sideChat.ts'), /sideChatContextLine/)
})

test('strings: the menu label in en and vi; the context-line strings are gone', () => {
  for (const lang of ['en', 'vi']) {
    const side = JSON.parse(read(`../../i18n/locales/${lang}/run.json`)).sideChat
    assert.ok(typeof side.actions === 'string' && side.actions.trim(), `${lang} has sideChat.actions`)
    assert.equal(side.contextFrom, undefined)
    assert.equal(side.contextFromUntitled, undefined)
  }
})
