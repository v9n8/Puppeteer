// Runtime tests for Button's title wrapper. A disabled Button has no pointer events,
// so the browser never hovers it and its `title` never shows. A Button that binds
// `disabled` and has a `title` renders inside a span that carries the same title.
// The real SFC is mounted on the element tree of ./dialogFocusRuntime/harness.mjs.
//
// Run: node --test src/lib/__tests__/buttonDisabledTitle.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { T, byAttr, fire, h, mount, nextTick, ref, startRuntime, stopRuntime } from './dialogFocusRuntime/harness.mjs'
import { splitClass } from '../../../eslint-rules/restyle-core.mjs'

let C
before(async () => {
  C = await startRuntime({ Button: 'src/components/ui/Button.vue' })
}, T)
after(stopRuntime)

/** Mounts `<div data-t="host"><Button v-bind="props">x</Button></div>`; returns the host's only child. */
async function render(props, hostProps = {}) {
  const m = await mount(() => h('div', { 'data-t': 'host', ...hostProps }, [h(C.Button, props, { default: () => 'x' })]))
  const host = byAttr('data-t', 'host')
  return { m, host, root: host.children.find((n) => n.nodeType === 1) }
}

test('a disabled Button with a title sits in a span with the same title; the button keeps its own', T, async () => {
  const { m, root } = await render({ disabled: true, title: 'Add a project first', 'aria-label': 'New', id: 'new-btn', 'data-x': '1' })
  try {
    assert.equal(root.tagName, 'SPAN')
    assert.equal(root.attrs.title, 'Add a project first')
    // No extra name or role: a title on a plain span only shows on hover.
    for (const a of ['role', 'aria-label', 'aria-describedby', 'tabindex', 'id', 'data-x']) assert.equal(root.attrs[a], undefined, a)
    const btn = root.children.find((n) => n.nodeType === 1)
    assert.equal(btn.tagName, 'BUTTON')
    assert.ok(btn.disabled)
    assert.equal(btn.attrs.title, 'Add a project first', 'screen readers read it as the description')
    assert.equal(btn.attrs['aria-label'], 'New')
    assert.equal(btn.attrs.id, 'new-btn')
    assert.equal(btn.attrs['data-x'], '1')
    assert.ok(splitClass(btn.attrs.class).includes('ui-btn'))
  } finally {
    m.unmount()
  }
})

test('the wrapper is there while enabled too, so toggling disabled never swaps the button', T, async () => {
  const off = ref(false)
  const m = await mount(() => h('div', { 'data-t': 'host' }, [h(C.Button, { disabled: off.value, title: 'Run now' }, { default: () => 'x' })]))
  try {
    const host = byAttr('data-t', 'host')
    const wrap = host.children.find((n) => n.nodeType === 1)
    assert.equal(wrap.tagName, 'SPAN')
    const btn = wrap.children.find((n) => n.nodeType === 1)
    off.value = true
    await nextTick()
    assert.equal(host.children.find((n) => n.nodeType === 1), wrap, 'same wrapper')
    assert.equal(wrap.children.find((n) => n.nodeType === 1), btn, 'same button element: focus and transitions are kept')
    assert.ok(btn.disabled)
  } finally {
    m.unmount()
  }
})

test('a disabled binding that starts undefined still gets the wrapper, and turning true keeps it', T, async () => {
  // `:disabled="busy[id]"` before busy[id] is set: Vue resolves the undefined value to the
  // default `false`, but the call site binds it, so the shape must not flip later.
  const busy = ref({})
  const m = await mount(() => h('div', { 'data-t': 'host' }, [h(C.Button, { disabled: busy.value.a, title: 'Delete' }, { default: () => 'x' })]))
  try {
    const host = byAttr('data-t', 'host')
    const wrap = host.children.find((n) => n.nodeType === 1)
    assert.equal(wrap.tagName, 'SPAN')
    const btn = wrap.children.find((n) => n.nodeType === 1)
    assert.ok(!btn.disabled)
    busy.value = { a: true }
    await nextTick()
    assert.equal(host.children.find((n) => n.nodeType === 1), wrap, 'same wrapper')
    assert.equal(wrap.children.find((n) => n.nodeType === 1), btn, 'same button element')
    assert.ok(btn.disabled)
  } finally {
    m.unmount()
  }
})

test('a title that is undefined for now keeps the wrapper, without a title attribute', T, async () => {
  const { m, root } = await render({ disabled: false, title: undefined })
  try {
    assert.equal(root.tagName, 'SPAN')
    assert.equal(root.attrs.title, undefined)
  } finally {
    m.unmount()
  }
})

test('no wrapper when the Button never binds disabled, or has no title', T, async () => {
  for (const props of [{ title: 'Rename' }, { disabled: true }, { disabled: false }, {}]) {
    const { m, root } = await render(props)
    try {
      assert.equal(root.tagName, 'BUTTON', JSON.stringify(props))
    } finally {
      m.unmount()
    }
  }
})

test('placement classes go on the wrapper; the look stays on the button', T, async () => {
  const { m, root } = await render({
    disabled: true,
    title: 't',
    class: 'ml-auto shrink-0 w-full min-w-0 max-w-[60%] sm:mt-2 self-start md:max-w-(length:--chip) bg-primary/15 text-primary',
  })
  try {
    const wrap = splitClass(root.attrs.class)
    for (const c of ['ml-auto', 'shrink-0', 'w-full', 'min-w-0', 'max-w-[60%]', 'sm:mt-2', 'self-start', 'md:max-w-(length:--chip)']) {
      assert.ok(wrap.includes(c), `wrapper has ${c}`)
    }
    for (const c of ['bg-primary/15', 'text-primary']) assert.ok(!wrap.includes(c), `wrapper has no ${c}`)
    const btn = splitClass(root.children.find((n) => n.nodeType === 1).attrs.class)
    for (const c of ['ml-auto', 'shrink-0', 'w-full', 'max-w-[60%]', 'sm:mt-2', 'self-start', 'md:max-w-(length:--chip)']) {
      assert.ok(!btn.includes(c), `button has no ${c}`)
    }
    for (const c of ['bg-primary/15', 'text-primary', 'min-w-0']) assert.ok(btn.includes(c), `button has ${c}`)
  } finally {
    m.unmount()
  }
})

test('a click on a disabled wrapped Button does nothing; an enabled one still clicks and bubbles', T, async () => {
  let hostClicks = 0
  let clicks = 0
  const off = ref(true)
  const m = await mount(() =>
    h('div', { 'data-t': 'host', onClick: () => hostClicks++ }, [
      h(C.Button, { disabled: off.value, title: 't', onClick: () => clicks++ }, { default: () => 'x' }),
    ]),
  )
  try {
    const wrap = byAttr('data-t', 'host').children.find((n) => n.nodeType === 1)
    // The disabled button has no pointer events: the click lands on the wrapper.
    await fire(wrap, 'click')
    assert.equal(hostClicks, 0, 'a disabled trigger does not open a DropdownMenu or a row')
    off.value = false
    await nextTick()
    await fire(wrap.children.find((n) => n.nodeType === 1), 'click')
    assert.equal(clicks, 1)
    assert.equal(hostClicks, 1)
  } finally {
    m.unmount()
  }
})
