// An ```html block of an agent's answer (lib/htmlFence, components/inlineHtml):
// until the user clicks Render it stays the same code block, with no iframe, no
// script, no copy of the source and no backend call, for Claude and Codex
// answers alike. The phone controller never gets the Render wrapper. The page
// itself is written by the backend (commands/inline_html.rs) and shown by the
// one sandboxed frame (htmlPreviewSandbox.test.mjs).
// Run: node --test src/lib/__tests__/htmlFence.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'
import { readFileSync, readdirSync } from 'node:fs'
import MarkdownIt from 'markdown-it'

// streamEvents.ts imports siblings without an extension (Vite style).
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { applyHtmlFence, INLINE_HTML_MAX_BYTES, isOverInlineHtmlLimit, inlineHtmlErrorKey, mountSet } = await import('../htmlFence.ts')
const { parseStreamLog } = await import('../streamEvents.ts')

const src = new URL('../../', import.meta.url)
const read = (rel) => readFileSync(new URL(rel, src), 'utf8')
/** Every .vue / .ts file of the app (tests excluded), path relative to src/. */
const appFiles = readdirSync(src, { recursive: true })
  .map((f) => f.split('\\').join('/'))
  .filter((f) => /\.(vue|ts)$/.test(f) && !f.includes('__tests__'))

const page = '<!doctype html>\n<canvas id="c"></canvas>\n<script>document.getElementById("c").getContext("2d").fillRect(0, 0, 10, 10)</script>\n'
const answer = `Here is the chart:\n\n\`\`\`html\n${page}\`\`\`\n\nDone.`

// Claude: an SDK assistant message. Codex: its sidecar's translated item (see zenEntries.test.mjs).
const claudeLog = [
  { type: 'system', subtype: 'init', session_id: 's', model: 'claude-sonnet-4-5', cwd: '/w', tools: [] },
  { type: 'assistant', message: { id: 'm1', role: 'assistant', content: [{ type: 'text', text: answer }] } },
  { type: 'result', subtype: 'success', num_turns: 1 },
]
const codexLog = [
  { type: 'system', subtype: 'init', session_id: 't', model: 'gpt-5', cwd: '/w', tools: ['Bash'] },
  { type: 'assistant', message: { id: 'c-1', role: 'assistant', content: [{ type: 'text', text: answer }], phase: 'final_answer' } },
  { type: 'result', subtype: 'success', num_turns: 1, model: 'gpt-5' },
]

function answerText(log) {
  const { entries } = parseStreamLog(log.map((e) => JSON.stringify(e)).join('\n'))
  const texts = entries.filter((e) => e.kind === 'text')
  assert.equal(texts.length, 1)
  return texts[0].text
}

/** The run log's markdown setup (lib/markdown.ts) without the DOM-bound plugins. */
function markdown(htmlFence) {
  const md = new MarkdownIt({ html: false, linkify: true, typographer: true, breaks: true })
  if (htmlFence) applyHtmlFence(md)
  return md
}

for (const [engine, log] of [['Claude', claudeLog], ['Codex', codexLog]]) {
  test(`a ${engine} answer's html block renders as the same code block in a wrapper, nothing runnable`, () => {
    const text = answerText(log)
    const html = markdown(true).render(text)
    assert.equal(html.match(/class="html-fence"/g)?.length, 1, html)
    assert.ok(html.includes('<pre><code class="language-html">'), html)
    assert.ok(html.includes('&lt;script&gt;'), html)
    for (const banned of ['<iframe', '<script', '<button', '<canvas', 'data-', 'srcdoc']) {
      assert.ok(!html.includes(banned), `${banned} in ${html}`)
    }
    // The code block inside is exactly what the plain setup renders.
    const plain = markdown(false).render(text)
    assert.equal(html.replace('<div class="html-fence">', '').replace('</div>', ''), plain)
  })
}

test('only a fence whose first info word is html gets the wrapper', () => {
  const md = markdown(true)
  for (const info of ['html', 'HTML', 'Html title="chart"', ' html ']) {
    assert.ok(md.render(`\`\`\`${info}\n<p>a</p>\n\`\`\`\n`).includes('class="html-fence"'), info)
  }
  for (const info of ['', 'htmlx', 'xml', 'svg', 'js', 'xhtml']) {
    assert.ok(!md.render(`\`\`\`${info}\n<p>a</p>\n\`\`\`\n`).includes('html-fence'), info)
  }
  // Raw HTML in the text stays escaped (markdown `html: false`).
  assert.ok(!md.render('<iframe src="x"></iframe>').includes('<iframe'))
})

test('without the plugin (the controller, every other caller) an html block has no wrapper', () => {
  assert.ok(!markdown(false).render(answerText(claudeLog)).includes('html-fence'))
})

test('only the desktop run log turns the plugin on; the controller never reaches the preview', () => {
  const lib = read('lib/markdown.ts')
  assert.match(lib, /html: false/)
  assert.match(lib, /if \(opts\.htmlFence\) applyHtmlFence\(_md\)/)
  const callers = appFiles.filter((f) => /htmlFence: true/.test(read(f)))
  assert.deepEqual(callers, ['components/sessions/useRunLog.ts'])
  for (const f of appFiles.filter((f) => f.startsWith('controller/'))) {
    const code = read(f)
    assert.ok(!/htmlFence/.test(code), f)
    assert.ok(!/inlineHtml|streamLogDesktopParts/.test(code), f)
  }
  // The directive comes from the desktop parts only (main.ts provides them).
  const importers = (name) => appFiles.filter((f) => new RegExp(`from '[^']*/${name}(\\.vue|\\.ts)?'`).test(read(f)))
  assert.deepEqual(importers('vInlineHtml'), ['components/streamLogDesktopParts.ts'])
  assert.deepEqual(importers('streamLogDesktopParts'), ['main.ts'])
})

test('the backend is called only by the preview the Render click mounts', () => {
  const callers = appFiles.filter((f) => /invoke(<[^>]*>)?\(\s*'write_inline_html'/.test(read(f)))
  assert.deepEqual(callers, ['components/inlineHtml/inlineHtmlApi.ts'])
  const importers = (name) => appFiles.filter((f) => new RegExp(`from '[^']*/${name}(\\.vue|\\.ts)?'`).test(read(f)))
  assert.deepEqual(importers('inlineHtmlApi'), ['components/inlineHtml/InlineHtmlPreview.vue'])
  assert.deepEqual(importers('InlineHtmlPreview'), ['components/inlineHtml/vInlineHtml.ts'])
  const directive = read('components/inlineHtml/vInlineHtml.ts')
  // Mounted from the button's click handler, never while decorating.
  assert.match(directive, /addEventListener\('click'/)
  for (const hook of ['mounted', 'updated', 'beforeUnmount']) assert.match(directive, new RegExp(`\\b${hook}:`), hook)
})

test('StreamLog wires the directive on the assistant answer only, hidden while it streams', () => {
  const log = read('components/StreamLog.vue')
  assert.equal(log.match(/v-inline-html=/g)?.length, 1)
  const host = log.slice(log.indexOf('v-inline-html='))
  const tagEnd = host.indexOf('/>')
  assert.ok(host.slice(0, tagEnd).includes('renderText(shown, live)'), 'on the assistant text host')
  assert.match(host.slice(0, tagEnd), /v-inline-html="\{ runId, live \}"/)
  // `live` comes from the StreamingText wrapper around the host.
  const wrapper = log.slice(log.lastIndexOf('<StreamingText', log.indexOf('v-inline-html=')))
  assert.match(wrapper.slice(0, wrapper.indexOf('>')), /:live="\(running && i === entries\.length - 1\) \|\| !!entry\.streaming"/)
  assert.match(log, /const vInlineHtml\b.*= desktop\?\.inlineHtml \?\? \{\}/)
})

test('the preview stays in the message column: full width, 480 px, open and hide', () => {
  const vue = read('components/inlineHtml/InlineHtmlPreview.vue')
  assert.match(vue, /frame-class="[^"]*\bw-full\b[^"]*"/)
  assert.match(vue, /frame-class="[^"]*h-\[480px\][^"]*"/)
  assert.match(vue, /class="[^"]*\bmax-w-full\b[^"]*\boverflow-hidden\b[^"]*"/)
  // Open goes through StreamLog's prose click (`.file-link[data-file-path]` → open-file).
  assert.match(vue, /<button[^>]*class="file-link"[^>]*:data-file-path="path"/)
  assert.match(vue, /emit\('hide'\)/)
})

test('the size check counts UTF-8 bytes against 2 MiB', () => {
  assert.equal(INLINE_HTML_MAX_BYTES, 2 * 1024 * 1024)
  assert.equal(isOverInlineHtmlLimit('a'.repeat(INLINE_HTML_MAX_BYTES)), false)
  assert.equal(isOverInlineHtmlLimit('a'.repeat(INLINE_HTML_MAX_BYTES + 1)), true)
  // 3 bytes a char: a third as many chars as the cap holds.
  const wide = '€'.repeat(Math.floor(INLINE_HTML_MAX_BYTES / 3))
  assert.equal(isOverInlineHtmlLimit(wide + 'ab'), false)
  assert.equal(isOverInlineHtmlLimit(wide + 'abc'), true)
})

test('every backend code maps to a message in each locale; anything else to the generic one', () => {
  const codes = ['too_large', 'invalid_run', 'unknown_run', 'refused', 'write_failed']
  const keys = codes.map(inlineHtmlErrorKey)
  assert.equal(new Set(keys).size, codes.length)
  for (const odd of ['boom', 'constructor', new Error('too_large'), undefined, 42]) {
    assert.equal(inlineHtmlErrorKey(odd), 'streamLog.inlineHtml.errors.generic')
  }
  for (const locale of ['en', 'vi']) {
    const messages = { streamLog: JSON.parse(read(`i18n/locales/${locale}/streamLog.json`)) }
    for (const key of [...keys, 'streamLog.inlineHtml.errors.generic']) {
      const value = key.split('.').reduce((o, k) => o?.[k], messages)
      assert.equal(typeof value, 'string', `${locale}: ${key}`)
    }
  }
})

test('each mounted preview is unmounted exactly once: hidden, gone with the html, or with the host', () => {
  const unmounted = []
  const set = mountSet((c) => unmounted.push(c))
  const [a, b, c] = [{ id: 'a' }, { id: 'b' }, { id: 'c' }]
  set.add(a)
  set.add(b)
  set.add(c)
  // Hide.
  set.drop(a)
  set.drop(a)
  assert.deepEqual(unmounted, [a])
  // v-html replaced the content: b left the host, c is still there.
  set.sweep((x) => x === c)
  assert.deepEqual(unmounted, [a, b])
  set.sweep((x) => x === c)
  assert.equal(set.size(), 1)
  // The host unmounts.
  set.clear()
  assert.deepEqual(unmounted, [a, b, c])
  assert.equal(set.size(), 0)
})
