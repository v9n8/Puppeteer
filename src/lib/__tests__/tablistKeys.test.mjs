// Arrow / Home / End keys of the role="tablist" rows in Stats, Running, the project detail pane,
// the engine tabs of Project › Model and Settings › Model, Settings › Shortcuts, Settings › Routing
// and the History / Archive tabs of the run screen, and the accessible name of every tablist.
// nextTabIndex is pure; onTablistKeydown runs on a fake event (no DOM); the wiring in the views
// is checked on the source (comments stripped) because node --test cannot render a .vue file.
// Run: node --test src/lib/__tests__/tablistKeys.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { nextTabIndex, onTablistKeydown } from '../tablistKeys.ts'

test('nextTabIndex wraps with the arrows and jumps with Home / End', () => {
  assert.equal(nextTabIndex(3, 0, 'ArrowLeft'), 2)
  assert.equal(nextTabIndex(3, 2, 'ArrowRight'), 0)
  assert.equal(nextTabIndex(3, 1, 'ArrowRight'), 2)
  assert.equal(nextTabIndex(3, 1, 'ArrowLeft'), 0)
  assert.equal(nextTabIndex(3, 1, 'Home'), 0)
  assert.equal(nextTabIndex(3, 1, 'End'), 2)
})

test('nextTabIndex ignores other keys and empty lists, and copes with no current tab', () => {
  assert.equal(nextTabIndex(3, 1, 'a'), null)
  assert.equal(nextTabIndex(3, 1, 'Enter'), null)
  assert.equal(nextTabIndex(0, 0, 'ArrowRight'), null)
  assert.equal(nextTabIndex(3, -1, 'ArrowRight'), 0)
  assert.equal(nextTabIndex(3, -1, 'ArrowLeft'), 2)
})

function fakeTab(disabled = false) {
  return {
    disabled,
    calls: [],
    focus() { this.calls.push('focus') },
    click() { this.calls.push('click') },
  }
}

function keydown(tabs, target, key, mods = {}, seen = []) {
  const e = {
    key,
    altKey: false,
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    ...mods,
    target,
    currentTarget: { querySelectorAll: (sel) => { seen.push(sel); return tabs } },
    prevented: false,
    preventDefault() { this.prevented = true },
  }
  onTablistKeydown(e)
  return e
}

test('onTablistKeydown focuses then clicks the next tab and stops the default', () => {
  const tabs = [fakeTab(), fakeTab(), fakeTab()]
  const e = keydown(tabs, tabs[0], 'ArrowRight')
  assert.equal(e.prevented, true)
  assert.deepEqual(tabs[1].calls, ['focus', 'click'])
  assert.deepEqual(tabs[0].calls, [])
  assert.deepEqual(tabs[2].calls, [])
})

test('onTablistKeydown reads only the direct tab children of its list, so a nested tablist stays out', () => {
  const tabs = [fakeTab(), fakeTab()]
  const seen = []
  keydown(tabs, tabs[0], 'ArrowRight', {}, seen)
  assert.deepEqual(seen, [':scope > [role="tab"]'])
})

test('onTablistKeydown skips a disabled tab', () => {
  const tabs = [fakeTab(), fakeTab(true), fakeTab()]
  keydown(tabs, tabs[0], 'ArrowRight')
  assert.deepEqual(tabs[1].calls, [])
  assert.deepEqual(tabs[2].calls, ['focus', 'click'])
})

test('onTablistKeydown leaves modified arrows and other keys alone', () => {
  const tabs = [fakeTab(), fakeTab()]
  for (const mods of [{ metaKey: true }, { ctrlKey: true }, { altKey: true }, { shiftKey: true }]) {
    assert.equal(keydown(tabs, tabs[0], 'ArrowRight', mods).prevented, false)
  }
  assert.equal(keydown(tabs, tabs[0], 'a').prevented, false)
  assert.equal(keydown(tabs, {}, 'ArrowRight').prevented, false, 'target is not a tab of the list')
  assert.deepEqual(tabs[0].calls, [])
  assert.deepEqual(tabs[1].calls, [])
})

// ---- wiring in the views ----

function load(path) {
  return readFileSync(new URL(`../../../${path}`, import.meta.url), 'utf8')
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')
}

// Every opening tag that carries `attr`; a `>` inside a quoted value does not end the tag.
function tagsWith(text, attr) {
  const out = []
  let at = text.indexOf(attr)
  while (at >= 0) {
    const start = text.lastIndexOf('<', at)
    let quote = ''
    let end = start
    for (; end < text.length; end++) {
      const c = text[end]
      if (quote) { if (c === quote) quote = '' } else if (c === '"' || c === "'") quote = c
      else if (c === '>') break
    }
    out.push(text.slice(start, end + 1))
    at = text.indexOf(attr, end)
  }
  return out
}

const views = [
  ['src/views/StatsView.vue', 1],
  ['src/views/RunningView.vue', 1],
  ['src/components/projects/ProjectDetailPane.vue', 2],
  ['src/components/projects/ProjectModels.vue', 1],
  ['src/components/settings/ModelSettings.vue', 1],
  ['src/components/settings/ShortcutsSettings.vue', 1],
  // These two keep their panels apart from the one-panel shape; each has its own test below.
  ['src/components/sessions/HistoryViewTabs.vue', 1, 'panel in RunSessionRail.vue'],
  ['src/components/settings/RoutingSettings.vue', 1, 'one v-show panel per tab'],
]

// The value of a bound attribute (`:attr="value"`) on a tag, or null.
function bound(tag, attr) {
  const m = tag.match(new RegExp(`\\s:${attr}="([^"]*)"`))
  return m ? m[1] : null
}

// The id a tag declares (`id="x"` or `:id="`x`"`), without the quoting.
function idOf(tag) {
  const m = tag.match(/\s:?id="([^"]*)"/)
  return m ? m[1].replace(/^`|`$/g, '') : null
}

for (const [path, lists, ownPanelTest] of views) {
  test(`${path}: tablist keydown, roving tabindex and import`, () => {
    const src = load(path)
    const tablists = tagsWith(src, 'role="tablist"')
    assert.equal(tablists.length, lists)
    for (const tag of tablists) assert.match(tag, /@keydown="onTablistKeydown"/)
    const tabs = tagsWith(src, 'role="tab"')
    assert.equal(tabs.length, lists)
    for (const tag of tabs) {
      const selected = bound(tag, 'aria-selected')
      assert.ok(selected, `${tag} has :aria-selected`)
      assert.equal(bound(tag, 'tabindex'), `${selected} ? 0 : -1`, 'tabindex follows aria-selected')
    }
    assert.match(src, /import \{ onTablistKeydown \} from '@\/lib\/tablistKeys'/)
  })

  if (!ownPanelTest) test(`${path}: each tab row has a tabpanel that the selected tab controls`, () => {
    const src = load(path)
    const tabs = tagsWith(src, 'role="tab"')
    const panels = tagsWith(src, 'role="tabpanel"')
    assert.equal(panels.length, lists)
    for (const tag of tagsWith(src, 'role="tablist"')) assert.doesNotMatch(tag, /role="tabpanel"/)
    const panelIds = panels.map((p) => {
      assert.ok(idOf(p), `${p} has an id`)
      assert.match(p, /:aria-labelledby="`[^"]*\$\{[^"]+\}`"/)
      return idOf(p)
    })
    for (const tag of tabs) {
      const own = idOf(tag)
      assert.ok(own, `${tag} has an id`)
      const controls = bound(tag, 'aria-controls')
      const m = controls && controls.match(/^(.+) \? (.+) : undefined$/)
      assert.ok(m, `${tag} has :aria-controls="<selected> ? <panel id> : undefined"`)
      assert.equal(m[1], bound(tag, 'aria-selected'), 'only the selected tab points at the panel')
      assert.ok(panelIds.includes(m[2].replace(/^['`]|['`]$/g, '')), `${m[2]} is a tabpanel id`)
      // the panel is labelled by the tab with the same id prefix
      const prefix = own.slice(0, own.indexOf('${'))
      assert.ok(
        panels.some((p) => bound(p, 'aria-labelledby').replace(/^`/, '').startsWith(prefix)),
        `a tabpanel is labelled by ${own}`,
      )
    }
  })
}

test('HistoryViewTabs: the rail\'s session list is the tabpanel, named only while the selected tab shows', () => {
  const tabs = load('src/components/sessions/HistoryViewTabs.vue')
  const rail = load('src/components/sessions/RunSessionRail.vue')
  assert.match(tabs, /defineProps<\{ uid: string \}>\(\)/)
  assert.match(rail, /<HistoryViewTabs :uid="uid" \/>/)
  const [tab] = tagsWith(tabs, 'role="tab"')
  assert.equal(idOf(tab), '${uid}-history-${tab.view}')
  assert.equal(bound(tab, 'aria-controls'), 'archiveView === tab.view ? `${uid}-history-panel` : undefined')
  const [list] = tagsWith(rail, 'ref="sessionListEl"')
  assert.equal(idOf(list), '${uid}-history-panel')
  assert.equal(bound(list, 'role'), "historyTabShown ? 'tabpanel' : undefined")
  assert.equal(bound(list, 'aria-labelledby'), 'historyTabShown ? `${uid}-history-${archiveView}` : undefined')
  // the same rule HistoryViewTabs uses to show a tab
  assert.match(rail, /const historyTabShown = computed\(\(\) => archiveSides\.value\[archiveView\.value\] > 0\)/)
})

test('RoutingSettings: every tab controls its own always-mounted panel, labelled by that tab', () => {
  const src = load('src/components/settings/RoutingSettings.vue')
  const [tab] = tagsWith(src, 'role="tab"')
  assert.equal(idOf(tab), '${uid}-routing-${id}')
  assert.equal(bound(tab, 'aria-controls'), 'tab === id ? `${uid}-routing-panel-${id}` : undefined')
  const panels = tagsWith(src, 'role="tabpanel"')
  assert.deepEqual(panels.map(idOf), ['config', 'report', 'history'].map((id) => `\${uid}-routing-panel-${id}`))
  for (const p of panels) {
    const id = idOf(p).replace('${uid}-routing-panel-', '')
    // v-show keeps the panel in the DOM, so the id the tab points at always exists
    assert.match(p, new RegExp(`v-show="tab === '${id}'"`))
    assert.equal(bound(p, 'aria-labelledby'), `\`\${uid}-routing-${id}\``)
  }
})

for (const path of [
  'src/components/projects/ProjectDetailPane.vue',
  'src/components/projects/ProjectModels.vue',
  'src/components/settings/ModelSettings.vue',
  'src/components/settings/ShortcutsSettings.vue',
  'src/components/sessions/RunSessionRail.vue',
  'src/components/settings/RoutingSettings.vue',
]) {
  test(`${path}: tab and panel ids carry a per-instance prefix`, () => {
    const src = load(path)
    assert.match(src, /const uid = useId\(\)/)
    for (const tag of [...tagsWith(src, 'role="tab"'), ...tagsWith(src, 'role="tabpanel"')]) {
      assert.match(idOf(tag), /^\$\{uid\}-/)
    }
  })
}

// A screen reader announces a tablist by its name; an unnamed one reads as a bare "tab group".
// The phone controller (src/controller) has its own UI and is left out.
test('every tablist outside the controller carries aria-label or aria-labelledby', () => {
  const files = readdirSync(new URL('../../', import.meta.url), { recursive: true })
    .map((f) => f.replaceAll('\\', '/'))
    .filter((f) => f.endsWith('.vue') && !f.startsWith('controller/'))
  let seen = 0
  for (const f of files) {
    for (const tag of tagsWith(load(`src/${f}`), 'role="tablist"')) {
      seen++
      assert.match(tag, /\s:?aria-(label|labelledby)="[^"]+"/, `${f}: ${tag}`)
    }
  }
  assert.ok(seen >= views.length, `found ${seen} tablists`)
})

test('ProjectDetailPane: the section row roves on the resolved section, so a null section keeps the first tab tabbable', () => {
  const src = load('src/components/projects/ProjectDetailPane.vue')
  assert.match(src, /:tabindex="section === s\.id \? 0 : -1"/)
  assert.match(src, /const section = computed\(\(\) => tabSection\(/)
  assert.match(src, /:tabindex="place\.tab === id \? 0 : -1"/)
})
