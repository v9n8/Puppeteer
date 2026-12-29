// AH-05: a Slack thread can be renamed from the keyboard. The title <h1> stays
// click-to-rename, and a real pencil <Button> (Tab + Enter/Space) emits the same
// `startRename`, hidden while the rename box is open.
// Static checks: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/slackThreadRenameA11y.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')

const src = read('components/slack/SlackThreadHeader.vue')
const tpl = src.slice(src.indexOf('<template>'))
const START = `@click="emit('startRename')"`
const buttons = tpl.match(/<Button\b(?:[^>"']|"[^"]*"|'[^']*')*>/g) ?? []
const renameButtons = buttons.filter((tag) => tag.includes(START))

test('the header has exactly one Button that starts a rename, with a translated name', () => {
  assert.equal(renameButtons.length, 1, 'one rename Button')
  const [tag] = renameButtons
  assert.match(tag, /:aria-label="t\('slackThread\.header\.rename'\)"/, 'aria-label')
  assert.match(tag, /:title="t\('slackThread\.header\.rename'\)"/, 'tooltip')
  assert.match(src, /import \{[^}]*\bPencil\b[^}]*\} from 'lucide-vue-next'/, 'Pencil icon imported')
})

test('the rename Button sits in the branch shown while not renaming', () => {
  const input = tpl.indexOf('<InlineRenameInput')
  const elseBranch = tpl.indexOf('<template v-else>', input)
  const end = tpl.indexOf('</template>', elseBranch)
  const at = tpl.indexOf(renameButtons[0])
  assert.ok(input > 0 && elseBranch > input, 'v-else follows the rename input')
  assert.ok(at > elseBranch && at < end, 'Button is inside the v-else block')
})

test('clicking the title still starts a rename', () => {
  const h1 = tpl.match(/<h1\b[^>]*>/)?.[0] ?? ''
  assert.ok(h1.includes(START), '<h1> keeps @click startRename')
})

test('header.rename exists in en and vi', () => {
  const en = JSON.parse(read('i18n/locales/en/slackThread.json'))
  const vi = JSON.parse(read('i18n/locales/vi/slackThread.json'))
  assert.equal(en.header.rename, 'Rename thread')
  assert.equal(typeof vi.header.rename, 'string')
  assert.ok(vi.header.rename.length > 0, 'vi is non-empty')
})
