// Checkboxes and spinners come from ui/Checkbox.vue and ui/Spinner.vue, not
// drawn again in each file (CA-27).
// Run: node --test src/lib/__tests__/uiPrimitives.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'

const SRC = new URL('../../', import.meta.url).pathname
const read = (file) => readFileSync(SRC + file, 'utf8')

function* vueFiles(dir) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name)
    if (statSync(p).isDirectory()) yield* vueFiles(p)
    else if (p.endsWith('.vue')) yield p
  }
}

test('no bare <Loader2> outside ui/Spinner.vue', () => {
  const found = []
  for (const path of vueFiles(SRC)) {
    const file = relative(SRC, path)
    if (file !== 'components/ui/Spinner.vue' && read(file).includes('<Loader2')) found.push(file)
  }
  assert.deepEqual(found, [])
})

// The files that drew their own box + bold tick. (ColorSwatchGrid's tick marks the
// picked colour dot; it is not a checkbox.)
for (const file of [
  'components/items/ItemSidebar.vue',
  'components/sessions/SessionLinksMenu.vue',
  'components/CapturePicker.vue',
  'components/PermissionPrompt.vue',
  'controller/components/ControllerPermissionPrompt.vue',
  'components/processes/QuitProcessesDialog.vue',
  'components/prInbox/PrInboxFiltersPopover.vue',
  'components/focus/FocusTodoRow.vue',
  'components/board/BoardFilterPopover.vue',
]) {
  test(`${file} uses <Checkbox> instead of its own box and tick`, () => {
    const src = read(file)
    assert.match(src, /<Checkbox\b/)
    assert.doesNotMatch(src, /icon-tick/)
  })
}

test('Checkbox is a real checkbox, exported with Spinner from ui/index.ts', () => {
  const box = read('components/ui/Checkbox.vue')
  assert.match(box, /role="checkbox"/)
  assert.match(box, /:aria-checked="modelValue"/)
  assert.match(box, /:disabled="disabled"/)
  assert.match(box, /focus-visible:ring-2/)
  assert.match(box, /'update:modelValue'/)
  const index = read('components/ui/index.ts')
  assert.match(index, /export \{ default as Checkbox \} from '\.\/Checkbox\.vue'/)
  assert.match(index, /export \{ default as Spinner \} from '\.\/Spinner\.vue'/)
})
