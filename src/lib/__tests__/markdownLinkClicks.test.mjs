import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

// A link in markdown rendered with v-html must never navigate the webview: the
// click handler opens a web / mail address in the OS browser and drops any other
// href (these views open no files). An open failure is surfaced, not swallowed.
const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const template = (src) => src.slice(src.indexOf('<template>'))
const handler = (src) => {
  const start = src.indexOf('function onMarkdownLinkClick(')
  assert.ok(start >= 0, 'onMarkdownLinkClick is defined')
  return src.slice(start, src.indexOf('\n}\n', start) + 2)
}

const views = [
  ['components/PermissionPrompt.vue', 'planHtml'],
  ['components/TranslatePopover.vue', 'renderedHtml'],
  ['components/library/LibraryEntryDetail.vue', 'previewHtml'],
]

for (const [path, html] of views) {
  test(`${path}: a link in the rendered markdown opens outside, never in the webview`, () => {
    const src = read(path)
    // The element carrying the v-html also carries the click handler (same tag).
    const tag = template(src).match(new RegExp(`<div[^>]*v-html="${html}"[^>]*>`))
    assert.ok(tag, `element with v-html="${html}"`)
    assert.match(tag[0], /@click="onMarkdownLinkClick"/)

    assert.match(src, /import \{ openUrl \} from '@tauri-apps\/plugin-opener'/)
    assert.match(src, /import \{ noteLinkTarget \} from '@\/lib\/noteLinks'/)

    const fn = handler(src)
    assert.match(fn, /closest\('a'\)/)
    assert.match(fn, /e\.preventDefault\(\)/)
    assert.match(fn, /if \(target\?\.kind === 'url'\) openUrl\(target\.url\)\.catch\(\(err\) => toastError\(err, \{ summary: t\('common\.openLinkFailed'\) \}\)\)/)
    // A relative href is dropped: nothing else in the handler can move the webview.
    assert.equal(fn.match(/openUrl\(/g).length, 1)
    assert.doesNotMatch(fn, /location|router\.push|window\.open/)

    assert.doesNotMatch(src, /catch\s*\(\s*\)\s*=>\s*\{\s*(\/\*[^*]*\*\/\s*)?\}/)
  })
}
