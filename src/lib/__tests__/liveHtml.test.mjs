// Unit tests for lib/liveHtml.ts: the kept prefix of top-level blocks between two
// renders of a streaming answer, the host-level ancestor of a node, and the block
// swap on a fake host (no DOM in node), the directive on the runtime fixture's
// element tree, and a scan of the StreamLog wiring.
// Run: node --test src/lib/__tests__/liveHtml.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { keptPrefix, patchBlocks, topOf, vLiveHtml } from '../liveHtml.ts'
import { installGlobals } from './codexContextRuntime/dom.mjs'

test('keptPrefix: identical lists keep every entry', () => {
  assert.equal(keptPrefix(['1:<h1>a</h1>', '3:\n', '1:<p>b</p>'], ['1:<h1>a</h1>', '3:\n', '1:<p>b</p>']), 3)
})

test('keptPrefix: only the last (still growing) entry differs', () => {
  assert.equal(keptPrefix(['1:<p>a</p>', '3:\n', '1:<p>b</p>'], ['1:<p>a</p>', '3:\n', '1:<p>bc</p>']), 2)
})

test('keptPrefix: stops at the first difference even if later entries match again', () => {
  assert.equal(keptPrefix(['a', 'b', 'c', 'd'], ['a', 'B', 'c', 'd']), 1)
})

test('keptPrefix: an empty side keeps nothing', () => {
  assert.equal(keptPrefix([], ['a']), 0)
  assert.equal(keptPrefix(['a'], []), 0)
  assert.equal(keptPrefix([], []), 0)
})

test('keptPrefix: new entries appended at the end keep all previous ones', () => {
  assert.equal(keptPrefix(['a', 'b'], ['a', 'b', 'c', 'd']), 2)
})

const node = (name, parentNode = null) => ({ name, parentNode })

test('topOf: a direct child of the host is its own top', () => {
  const host = node('host')
  const p = node('p', host)
  assert.equal(topOf(p, host), p)
})

test('topOf: a node a decorator wrapped resolves to the wrapper under the host', () => {
  const host = node('host')
  const wrap = node('code-copy-wrap', host)
  const pre = node('pre', wrap)
  assert.equal(topOf(pre, host), wrap)
})

test('topOf: a node not under the host, the host itself and null give null', () => {
  const host = node('host', node('body'))
  assert.equal(topOf(node('p', node('elsewhere')), host), null)
  assert.equal(topOf(node('detached'), host), null)
  assert.equal(topOf(host, host), null)
  assert.equal(topOf(null, host), null)
})

// The four members patchBlocks touches, over a plain array of children.
function fakeHost() {
  const host = { name: 'host', parentNode: null, kids: [] }
  host.append = (...ns) => {
    for (const n of ns) {
      n.parentNode = host
      host.kids.push(n)
    }
  }
  host.removeChild = (n) => {
    const at = host.kids.indexOf(n)
    if (at < 0) throw new Error(`${n.name} is not a child`)
    host.kids.splice(at, 1)
    n.parentNode = null
    return n
  }
  host.replaceChildren = (...ns) => {
    for (const n of host.kids) n.parentNode = null
    host.kids = []
    host.append(...ns)
  }
  return host
}

function blocks(...names) {
  return { nodes: names.map((n) => node(n)), sources: names }
}

test('patchBlocks: keeps the unchanged prefix nodes and swaps only the tail', () => {
  const host = fakeHost()
  const prev = blocks('h1', 'nl', 'p-grow')
  host.append(...prev.nodes)
  const next = blocks('h1', 'nl', 'p-grown', 'nl', 'p-new')
  const out = patchBlocks(host, prev, next)
  assert.equal(host.kids[0], prev.nodes[0])
  assert.equal(host.kids[1], prev.nodes[1])
  assert.deepEqual(host.kids.map((n) => n.name), ['h1', 'nl', 'p-grown', 'nl', 'p-new'])
  assert.equal(prev.nodes[2].parentNode, null)
  assert.deepEqual(out, host.kids)
})

test('patchBlocks: removes the wrapper a decorator put around a tail block', () => {
  const host = fakeHost()
  const prev = blocks('p', 'pre-open')
  host.append(...prev.nodes)
  // Copy-code wraps the pre in place: the wrapper now stands at the host level.
  const wrap = node('code-copy-wrap')
  host.kids[1] = wrap
  wrap.parentNode = host
  prev.nodes[1].parentNode = wrap
  const next = blocks('p', 'pre-closed', 'p-after')
  patchBlocks(host, prev, next)
  assert.deepEqual(host.kids.map((n) => n.name), ['p', 'pre-closed', 'p-after'])
  assert.equal(wrap.parentNode, null)
})

test('patchBlocks: a stored node that left the host falls back to a full replace', () => {
  const host = fakeHost()
  const prev = blocks('path-text', 'p')
  host.append(...prev.nodes)
  // File links replace a top-level text node with a fragment of new nodes.
  const link = node('a')
  host.kids[0] = link
  link.parentNode = host
  prev.nodes[0].parentNode = null
  const next = blocks('path-text', 'p', 'p-new')
  const out = patchBlocks(host, prev, next)
  assert.deepEqual(host.kids, next.nodes)
  assert.deepEqual(out, next.nodes)
  assert.equal(link.parentNode, null)
})

test('patchBlocks: an equal render changes nothing', () => {
  const host = fakeHost()
  const prev = blocks('h1', 'p')
  host.append(...prev.nodes)
  const out = patchBlocks(host, prev, blocks('h1', 'p'))
  assert.deepEqual(host.kids, prev.nodes)
  assert.deepEqual(out, prev.nodes)
})

// The runtime tests mount StreamLog on this fixture: its answer host must follow
// every update, as it did with v-html.
test('vLiveHtml on the runtime fixture: an update shows the new string, an equal one keeps the nodes', () => {
  installGlobals()
  const host = document.createElement('div')
  vLiveHtml.beforeMount(host, { value: '<p>hello</p>' })
  assert.deepEqual(host.childNodes.map((n) => n.attrs.innerHTML), ['<p>hello</p>'])
  vLiveHtml.beforeUpdate(host, { value: '<p>hello world</p>', oldValue: '<p>hello</p>' })
  assert.deepEqual(host.childNodes.map((n) => n.attrs.innerHTML), ['<p>hello world</p>'])
  const shown = [...host.childNodes]
  vLiveHtml.beforeUpdate(host, { value: '<p>hello world</p>', oldValue: '<p>hello world</p>' })
  assert.equal(host.childNodes.length, shown.length)
  host.childNodes.forEach((n, i) => assert.equal(n, shown[i]))
})

test('StreamLog: only the assistant answer host uses v-live-html', () => {
  const src = readFileSync(new URL('../../components/StreamLog.vue', import.meta.url), 'utf8')
  assert.match(src, /^import \{ vLiveHtml \} from '@\/lib\/liveHtml'$/m)
  const uses = src.match(/v-live-html="[^"]*"/g) ?? []
  assert.equal(uses.length, 1)
  assert.match(uses[0], /^v-live-html="renderText\(displayText\(entry, i\),/)
})
