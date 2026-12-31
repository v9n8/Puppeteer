// Runtime tests for the opt-in props and sizes of the ui/ primitives that replace a
// restyle at the call site (font-mono, a search-icon gap, a flush banner, ...).
// Each one adds its classes only when set; without it a primitive renders exactly
// as before. The real SFCs are mounted on the element tree of
// ./dialogFocusRuntime/harness.mjs and their class string is read back.
//
// Run: node --test src/lib/__tests__/primitiveVariants.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { T, byAttr, h, mount, startRuntime, stopRuntime } from './dialogFocusRuntime/harness.mjs'
import { splitClass } from '../../../eslint-rules/restyle-core.mjs'

let C
before(async () => {
  C = await startRuntime({
    Button: 'src/components/ui/Button.vue',
    Input: 'src/components/ui/Input.vue',
    Textarea: 'src/components/ui/Textarea.vue',
    Badge: 'src/components/ui/Badge.vue',
    Banner: 'src/components/ui/Banner.vue',
    Spinner: 'src/components/ui/Spinner.vue',
    DropdownItem: 'src/components/ui/DropdownItem.vue',
    Card: 'src/components/ui/Card.vue',
  })
}, T)
after(stopRuntime)

/** The class list of `name` rendered with `props`. */
async function classesOf(name, props = {}) {
  const m = await mount(() => h(C[name], { ...props, 'data-t': 'it' }, { default: () => 'x' }))
  try {
    const el = byAttr('data-t', 'it')
    assert.ok(el, `${name} rendered`)
    return splitClass(el.attrs.class ?? '')
  } finally {
    m.unmount()
  }
}

const includesAll = (list, wanted) => wanted.every((c) => list.includes(c))
const includesNone = (list, unwanted) => unwanted.every((c) => !list.includes(c))

test('Button size 2xs: 24px, tight padding, normal weight (a button inside a 28px chip)', T, async () => {
  const on = await classesOf('Button', { variant: 'ghost', size: '2xs' })
  assert.ok(includesAll(on, ['h-6', 'gap-0.5', 'rounded-md', 'px-1.5', 'text-2xs', 'font-normal']), on.join(' '))
  assert.ok(includesNone(on, ['h-7', 'h-8', 'font-medium']), on.join(' '))
})

test('Button size icon-2xs: a 24px square, muted when ghost like the other icon sizes', T, async () => {
  const on = await classesOf('Button', { variant: 'ghost', size: 'icon-2xs' })
  assert.ok(includesAll(on, ['h-6', 'w-6', 'rounded-md', 'font-normal', 'text-muted-foreground', 'hover:text-foreground']), on.join(' '))
  assert.ok(includesNone(on, ['h-7', 'w-7', 'text-foreground']), on.join(' '))
})

test('Button variant dashed: the outline look with a dashed border', T, async () => {
  const on = await classesOf('Button', { variant: 'dashed' })
  assert.ok(includesAll(on, ['border', 'border-dashed', 'border-input', 'bg-card', 'text-foreground', 'hover:bg-accent', 'ui-btn-dashed']), on.join(' '))
  assert.ok(includesNone(on, ['border-transparent']), on.join(' '))
})

for (const name of ['Input', 'Textarea', 'Badge']) {
  test(`${name} mono: a code-like value in font-mono`, T, async () => {
    assert.ok((await classesOf(name, { mono: true })).includes('font-mono'))
    assert.ok(!(await classesOf(name)).includes('font-mono'))
  })
}

test('Input leadingIcon: 32px at the start for the icon the host draws', T, async () => {
  const on = await classesOf('Input', { leadingIcon: true })
  assert.ok(on.includes('pl-8'), on.join(' '))
  assert.ok(!(await classesOf('Input')).includes('pl-8'))
})

test('Input trailingAction: 32px at the end for the clear button the host draws', T, async () => {
  const on = await classesOf('Input', { trailingAction: true })
  assert.ok(on.includes('pr-8'), on.join(' '))
  assert.ok(!(await classesOf('Input')).includes('pr-8'))
})

test('Input: a caller class still wins over the new props (merged last)', T, async () => {
  const on = await classesOf('Input', { leadingIcon: true, class: 'pl-10' })
  assert.ok(on.includes('pl-10') && !on.includes('pl-8'), on.join(' '))
})

test('Banner flush: no radius and only the bottom border', T, async () => {
  const flush = ['rounded-none', 'border-x-0', 'border-t-0']
  const on = await classesOf('Banner', { flush: true })
  assert.ok(includesAll(on, flush), on.join(' '))
  assert.ok(!on.includes('rounded-md'), on.join(' '))
  const off = await classesOf('Banner')
  assert.ok(includesAll(off, ['rounded-md', 'border']), off.join(' '))
  assert.ok(includesNone(off, flush), off.join(' '))
})

test('Spinner tone: muted / primary / info colour; none keeps currentColor', T, async () => {
  const tones = { muted: 'text-muted-foreground', primary: 'text-primary', info: 'text-info' }
  for (const [tone, cls] of Object.entries(tones)) {
    const on = await classesOf('Spinner', { tone })
    assert.ok(on.includes(cls), `${tone}: ${on.join(' ')}`)
  }
  // Lucide adds its own `lucide*` classes; the rest is exactly the spin and the size.
  const off = (await classesOf('Spinner')).filter((c) => !c.startsWith('lucide'))
  assert.deepEqual([...new Set(off)], ['animate-spin', 'h-3.5', 'w-3.5'])
})

test('DropdownItem inset: the row is indented under a group heading', T, async () => {
  const on = await classesOf('DropdownItem', { inset: true })
  assert.ok(on.includes('pl-5'), on.join(' '))
  assert.ok(on.indexOf('px-2.5') < on.indexOf('pl-5'), 'pl-5 comes after px-2.5')
  assert.ok(!(await classesOf('DropdownItem')).includes('pl-5'))
})

test('Card interactive: the border turns primary on hover', T, async () => {
  assert.ok((await classesOf('Card', { interactive: true })).includes('hover:border-primary/40'))
  assert.ok(!(await classesOf('Card')).includes('hover:border-primary/40'))
})

// A default that is not "off" would change every call site that does not pass the prop.
test('every new prop is off by default: omitted renders the same as false', T, async () => {
  const cases = [
    ['Input', { mono: false, leadingIcon: false, trailingAction: false }],
    ['Textarea', { mono: false }],
    ['Badge', { mono: false }],
    ['Banner', { flush: false }],
    ['Spinner', { tone: undefined }],
    ['DropdownItem', { inset: false }],
    ['Card', { interactive: false }],
    // Button's new sizes are not defaults: no size stays `sm`.
    ['Button', { size: 'sm' }],
  ]
  for (const [name, off] of cases) {
    assert.deepEqual(await classesOf(name, off), await classesOf(name), name)
  }
})
