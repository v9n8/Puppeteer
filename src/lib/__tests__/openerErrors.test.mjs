// Source-level checks that a link / file the user clicked open, and the OS refused,
// reaches puppeteer.log through `logIgnored` and shows a toast, instead of the old
// `.catch(() => { /* opener unavailable */ })`. Reads the sources because
// globalErrors.ts imports `@/lib/tauri`, which Node cannot load, and most of these
// components are out of reach for a runtime mount.
// Run: node --test src/lib/__tests__/openerErrors.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'

const SRC = new URL('../../', import.meta.url).pathname
const read = (p) => readFileSync(join(SRC, p), 'utf8')

// [file, composable function, context label]
const SITES = [
  ['composables/useNoteLinks.ts', 'openExternalLink', 'note.openLink'],
  ['components/FileViewer.vue', 'openFileInApp', 'fileViewer.openInApp'],
  ['components/FileViewer.vue', 'revealFile', 'fileViewer.reveal'],
  ['components/projects/ProjectOverview.vue', 'openLink', 'project.openRepo'],
  ['components/sessions/SubagentDetail.vue', 'openLink', 'subagent.openLink'],
  ['components/sessions/SideChatPanel.vue', 'openLink', 'sideChat.openLink'],
  ['components/sessions/RunLogPane.vue', 'openLink', 'runLog.openLink'],
  ['components/prInbox/MyPrRow.vue', 'openLink', 'prInbox.openMyPr'],
  ['components/prInbox/PrInboxCard.vue', 'openLink', 'prInbox.openPr'],
  ['views/GithubMentionsView.vue', 'openLink', 'githubMentions.open'],
  ['components/calendar/EventPanel.vue', 'openLink', 'calendar.openLink'],
  ['components/calendar/CalendarNextCard.vue', 'openLink', 'calendar.nextMeet'],
  ['components/calendar/CalendarReminderPopover.vue', 'openLink', 'calendarReminders.openSettings'],
  ['views/PrInboxView.vue', 'openLink', 'prInbox.openPrMenu'],
  ['views/FileViewerWindow.vue', 'openLink', 'fileViewer.openLink'],
  ['components/TranslatePopover.vue', 'openLink', 'translate.openLink'],
  ['components/board/BoardCard.vue', 'openLink', 'board.openPr'],
  ['components/board/useBoardRunActions.ts', 'revealFile', 'board.revealLog'],
  ['components/board/useBoardRunActions.ts', 'openLink', 'board.openGithub'],
  // Still imports revealItemInDir for its own, already toasting, reveal handler.
  ['components/sessions/useRunHistoryList.ts', 'openLink', 'runHistory.openGithub', { keepsOpener: true }],
]

function sourceFiles(dir) {
  const out = []
  for (const e of readdirSync(join(SRC, dir), { withFileTypes: true })) {
    const rel = `${dir}${e.name}`
    if (e.isDirectory()) {
      if (e.name !== '__tests__') out.push(...sourceFiles(`${rel}/`))
    } else if (/\.(ts|vue)$/.test(e.name)) out.push(rel)
  }
  return out
}

test('no source file still swallows an opener failure silently', () => {
  for (const f of sourceFiles('')) {
    const src = read(f)
    assert.doesNotMatch(src, /opener unavailable/, f)
    assert.doesNotMatch(src, /VS Code unavailable/, f)
  }
})

for (const [file, fn, ctx, opts] of SITES) {
  test(`${file}: ${fn}(…, '${ctx}') goes through useOpenExternal`, () => {
    const src = read(file)
    assert.match(src, /import \{ useOpenExternal \} from '@\/composables\/useOpenExternal'/)
    if (!opts?.keepsOpener) assert.doesNotMatch(src, /from '@tauri-apps\/plugin-opener'/)
    assert.match(src, new RegExp(`\\b${fn}\\([^\\n]*, '${ctx.replace('.', '\\.')}'\\)`))
  })
}

// A label is the only thing that tells two log lines apart, so it must name one place.
// Collected from the sources (not from SITES), so a new site or a copy-pasted label is
// covered too. `logIgnored` / `onOpenerFail` take the label first, the composable's
// functions take it last.
test('every context label in src/ is unique', () => {
  const first = /\b(?:logIgnored|onOpenerFail)\(\s*'([A-Za-z]+\.[A-Za-z]+)'/g
  const last = /\b(?:openLink|openExternalLink|openFileInApp|revealFile)\([^\n]*?, '([A-Za-z]+\.[A-Za-z]+)'\)/g
  const seen = new Map()
  for (const f of sourceFiles('')) {
    const src = read(f)
    for (const re of [first, last]) {
      for (const m of src.matchAll(re)) seen.set(m[1], [...(seen.get(m[1]) ?? []), f])
    }
  }
  assert.ok(seen.size >= SITES.length, `found ${seen.size} labels`)
  const dupes = [...seen].filter(([, files]) => files.length > 1).map(([label, files]) => `${label}: ${files.join(', ')}`)
  assert.deepEqual(dupes, [])
})

test('fileActions.ts logs a failed reveal / open and toasts with the matching key', () => {
  const src = read('lib/fileActions.ts')
  assert.match(src, /import \{ logIgnored \} from '@\/lib\/globalErrors'/)
  assert.match(src, /logIgnored\(context, e\)/)
  assert.match(src, /onOpenerFail\('files\.reveal', 'files\.tree\.toastRevealFailed'\)/)
  // A folder is revealed, not opened: its failure says "show", a file's says "open".
  assert.match(src, /onOpenerFail\('files\.openInApp', target\.isDir \? 'files\.tree\.toastRevealFailed' : 'files\.tree\.toastOpenFailed'\)/)
})

test('FileViewer.vue logs and toasts a failed "Open in VS Code"', () => {
  const src = read('components/FileViewer.vue')
  assert.match(src, /logIgnored\('fileViewer\.openVscode', e\)/)
  assert.match(src, /toast\.error\(t\('files\.tree\.toastOpenVscodeFailed'\)/)
})

test('useOpenExternal logs with the context and toasts the translated summary', () => {
  const src = read('composables/useOpenExternal.ts')
  assert.match(src, /logIgnored\(context, err\)/)
  assert.match(src, /toastError\(err, \{ summary: t\(summaryKey\) \}\)/)
  assert.match(src, /openUrl\(url\)\.catch\(onFail\(context, 'common\.openLinkFailed'\)\)/)
  assert.match(src, /openPath\(path\)\.catch\(onFail\(context, 'files\.tree\.toastOpenFailed'\)\)/)
  assert.match(src, /revealItemInDir\(path\)\.catch\(onFail\(context, 'files\.tree\.toastRevealFailed'\)\)/)
})

test('App.vue logs a failed full-screen toggle instead of swallowing it', () => {
  const src = read('App.vue')
  assert.match(src, /logIgnored\('view\.toggleFullscreen', err\)/)
  assert.doesNotMatch(src, /setFullscreen\([^\n]*\.catch\(\(\) => \{\}\)/)
})

test('en and vi have files.tree.toastOpenFailed', () => {
  for (const lang of ['en', 'vi']) {
    const msg = JSON.parse(read(`i18n/locales/${lang}/files.json`)).tree.toastOpenFailed
    assert.equal(typeof msg, 'string', lang)
    assert.ok(msg.length > 0, lang)
  }
})
