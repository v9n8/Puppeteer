// Hover-only buttons must also show on touch screens and on keyboard focus: `hover:` /
// `group-hover:` never apply on a phone (Tailwind 4 only matches devices that can
// hover), so a button that is `opacity-0` until hover is unreachable there.
// Run: node --test src/lib/__tests__/hoverOnlyButtons.test.mjs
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

// Every `<button …>` opening tag of a template (attributes span several lines).
const buttonTags = (src) => [...src.matchAll(/<button\b[^>]*>/g)].map((m) => m[0])
const classOf = (tag) => tag.match(/\sclass="([^"]*)"/)?.[1] ?? ''

const COMPOSERS = {
  'controller/components/SessionComposer.vue': 'controller.composer',
  'components/sessions/RunComposer.vue': 'run',
  'components/sessions/SideChatComposer.vue': 'run',
}

for (const [file, ns] of Object.entries(COMPOSERS)) {
  test(`${file}: every opacity-0 button shows on focus and on touch, and has an aria-label`, () => {
    const hidden = buttonTags(read(file)).filter((tag) => /(^|\s)opacity-0(\s|$)/.test(classOf(tag)))
    assert.ok(hidden.length > 0, 'expected the image remove button to be found')
    for (const tag of hidden) {
      const cls = classOf(tag).split(/\s+/)
      assert.ok(cls.includes('focus-visible:opacity-100'), tag)
      assert.ok(cls.includes('pointer-coarse:opacity-100'), tag)
      assert.match(tag, /\s:aria-label=/)
    }
  })

  test(`${file}: the image remove button is 24 px with its label, the image alt is translated`, () => {
    const src = read(file)
    const tag = buttonTags(src).find((t) => t.includes(`t('${ns}.removeImage')`))
    assert.ok(tag, 'image remove button not found')
    assert.ok(classOf(tag).split(/\s+/).includes('h-6'), tag)
    assert.ok(classOf(tag).split(/\s+/).includes('w-6'), tag)
    assert.match(tag, new RegExp(`:aria-label="t\\('${ns.replace('.', '\\.')}\\.removeImage'\\)"`))
    assert.ok(src.includes(`:alt="t('${ns}.attachedImage')"`), 'translated alt missing')
  })
}

test('controller file remove button has an aria-label and a 24 px hit area', () => {
  const tag = buttonTags(read('controller/components/SessionComposer.vue')).find((t) =>
    t.includes("t('controller.composer.removeFile')"),
  )
  assert.ok(tag, 'file remove button not found')
  assert.match(tag, /:aria-label="t\('controller\.composer\.removeFile'\)"/)
  assert.ok(classOf(tag).split(/\s+/).includes('before:-inset-1'), tag)
})

test('no hardcoded alt="attachment" in any .vue file', () => {
  const found = []
  for (const path of vueFiles(SRC)) {
    const file = relative(SRC, path)
    if (read(file).includes('alt="attachment"')) found.push(file)
  }
  assert.deepEqual(found, [])
})

test('attachedImage keys exist in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const run = JSON.parse(read(`i18n/locales/${lang}/run.json`))
    const controller = JSON.parse(read(`i18n/locales/${lang}/controller.json`))
    assert.equal(typeof run.attachedImage, 'string', `${lang}/run.json`)
    assert.equal(typeof controller.composer?.attachedImage, 'string', `${lang}/controller.json`)
  }
})

test('SentQuoteCard jump button shows on touch screens', () => {
  const tag = buttonTags(read('components/SentQuoteCard.vue')).find((t) => t.includes("emit('open')"))
  assert.ok(tag, 'jump button not found')
  assert.ok(classOf(tag).split(/\s+/).includes('pointer-coarse:opacity-100'), tag)
})

test('controller HeaderButton is 44 px on narrow screens', () => {
  const cls = classOf(buttonTags(read('controller/components/HeaderButton.vue'))[0]).split(/\s+/)
  assert.ok(cls.includes('max-sm:h-11'))
  assert.ok(cls.includes('max-sm:w-11'))
})
