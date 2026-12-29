// Small count chips (sidebar rail, runs dock, phone tab bar, group headings) use
// `CountPill size="sm"` instead of hand-written 16px spans: one shape, named tones, and a
// box that grows with the text size instead of clipping the digits. Hand-written 16px / 20px
// chips are banned outside CountPill; the few numbered badges that stay hand-written use
// `min-h-*` so they grow too. Source checks only.
// Run: node --test src/lib/__tests__/countPillSmall.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

const SRC = fileURLToPath(new URL('../../', import.meta.url))

// Comments removed, so a commented-out line cannot satisfy a check.
const read = (path) =>
  readFileSync(join(SRC, path), 'utf8')
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')

// The opening tag that starts at `from`; a `>` inside a quoted value does not end it.
function openTag(text, from) {
  let quoted = false
  for (let i = from; i < text.length; i++) {
    if (text[i] === '"') quoted = !quoted
    else if (text[i] === '>' && !quoted) return text.slice(from, i + 1)
  }
  return ''
}
const tagsOf = (text, re) => [...text.matchAll(re)].map((m) => openTag(text, m.index))

// Class strings live in `.vue` templates and in `.ts` style tables (e.g. calendarStyles.ts).
function sourceFiles(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name)
    if (entry.isDirectory()) return entry.name === '__tests__' ? [] : sourceFiles(path)
    return /\.(vue|ts)$/.test(entry.name) ? [path] : []
  })
}

test('CountPill has a small size that grows with the text, and success / primary tones', () => {
  const src = read('components/ui/CountPill.vue')
  assert.match(src, /size\?: 'sm' \| 'md'/)
  assert.match(src, /size: 'md'/)
  assert.match(src, /'min-w-4 min-h-4 px-\[3px\]': size === 'sm'/)
  assert.match(src, /'h-5 min-w-5 px-\[5px\]': size === 'md'/)
  // A fixed height would clip the digits at a larger text size (`min-h-4` is fine).
  assert.doesNotMatch(src, /(?<![\w-])h-4\b/)
  assert.match(src, /'border-success bg-success text-success-foreground': tone === 'success'/)
  assert.match(src, /'border-primary bg-primary text-primary-foreground': tone === 'primary'/)
})

// `(?<![\w-])` / `(?![\w-])`: `min-h-5 min-w-5` (the fixed chip) contains `h-5 min-w-5` as a
// substring, so a plain `\b` would flag the very class this guard asks for.
test('no hand-written 16px chip is left', () => {
  const chip = /(?<![\w-])h-4 min-w-(4|\[16px\])(?![\w-])|(?<![\w-])min-w-(4|\[16px\]) h-4(?![\w-])/
  const hits = sourceFiles(SRC)
    .filter((path) => chip.test(readFileSync(path, 'utf8')))
    .map((path) => relative(SRC, path))
  assert.deepEqual(hits, [])
})

test('no hand-written 20px chip outside CountPill', () => {
  const chip = /(?<![\w-])h-5 min-w-5(?![\w-])|(?<![\w-])min-w-5 h-5(?![\w-])/
  const hits = sourceFiles(SRC)
    .filter((path) => chip.test(readFileSync(path, 'utf8')))
    .map((path) => relative(SRC, path))
  assert.deepEqual(hits, ['components/ui/CountPill.vue'])
})

test('the numbered badges have a minimum height, not a fixed one, so they grow with the text', () => {
  const badges = [
    ['components/sessions/RunLogPane.vue', '{{ ti + 1 }}', 'min-h-4', 'min-w-4', true],
    ['components/SentQuoteCard.vue', '{{ index + 1 }}', 'min-h-5', 'min-w-5', false],
    ['components/sessions/ComposerQuoteBlock.vue', '{{ qi + 1 }}', 'min-h-5', 'min-w-5', false],
    ['components/sessions/SessionBookmarksMenu.vue', '{{ placed.seq + 1 }}', 'min-h-5', 'min-w-5', false],
  ]
  for (const [file, digits, minH, minW, tightLine] of badges) {
    const src = read(file)
    const at = src.indexOf(digits)
    assert.ok(at > 0, `${file}: number span not found`)
    const tag = openTag(src, src.lastIndexOf('<span', at))
    const has = (token) => new RegExp(`(?<![\\w-])${token}(?![\\w-])`).test(tag)
    assert.ok(has(minH), `${file}: ${minH}`)
    assert.ok(has(minW), `${file}: ${minW}`)
    assert.ok(has('items-center') && has('justify-center'), `${file}: digits centred`)
    assert.ok(!has('h-[45]'), `${file}: no fixed height`)
    // `text-2xs` has an 18px line at the default size, taller than the 16px box: `leading-none`
    // keeps that box at 16px and lets it grow only once the text outgrows it. The 20px
    // badges sit above the line and need nothing.
    assert.equal(has('leading-none'), tightLine, `${file}: leading-none`)
  }
})

test('the small count chips are CountPill size="sm"', () => {
  const files = [
    'components/ActiveRunsDock.vue',
    'components/app/SidebarRailRuns.vue',
    'controller/components/BottomTabBar.vue',
    'components/projects/ProjectMcpConnections.vue',
    'components/projects/ProjectLibrary.vue',
    'components/projects/ProjectMcp.vue',
    'components/projects/ProjectServers.vue',
    'components/projects/AddProjectModal.vue',
    'components/slack/SlackSidebar.vue',
    'components/notes/NotesBrowser.vue',
    'components/prInbox/PrInboxSectionHeader.vue',
    'components/prInbox/PrInboxFiltersPopover.vue',
    'components/prInbox/MyPrList.vue',
    'views/PrInboxView.vue',
  ]
  for (const file of files) {
    const pills = tagsOf(read(file), /<CountPill\b/g)
    assert.ok(pills.some((tag) => /\bsize="sm"/.test(tag)), file)
  }
  const rail = tagsOf(read('components/app/SidebarRailRuns.vue'), /<CountPill\b/g)
  assert.ok(rail.some((tag) => tag.includes(`:tone="waitingCount > 0 ? 'warning' : 'primary'"`)))
})

test('the Notes rail and linked-session counts are CountPill size="sm", not hand-written chips', () => {
  const handChip = /<span\b[^>]*class="[^"]*rounded-full[^"]*text-2xs/
  for (const file of ['components/notes/RailSection.vue', 'components/sessions/LinkedSessionsMenu.vue']) {
    const src = read(file)
    assert.doesNotMatch(src, handChip, file)
    assert.ok(tagsOf(src, /<CountPill\b/g).every((tag) => /\bsize="sm"/.test(tag)), file)
  }
  const rail = tagsOf(read('components/notes/RailSection.vue'), /<CountPill\b/g)
  assert.equal(rail.length, 2)
  assert.ok(rail.some((tag) => /\btone="primary"/.test(tag)))
  // Neutral at 0 links keeps the "nothing linked" look; the chip stays on the button corner.
  const [link] = tagsOf(read('components/sessions/LinkedSessionsMenu.vue'), /<CountPill\b/g)
  assert.ok(link?.includes(`:tone="links.length ? 'primary' : 'default'"`))
  assert.match(link, /\babsolute -right-1 -top-1\b/)
})
