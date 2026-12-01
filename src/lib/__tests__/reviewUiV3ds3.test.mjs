// UI review v3, design round DS-3 (one Quote style): source-level checks of template
// rules that have no pure function to test, in the style of reviewUiV3b.test.mjs.
// UR-58 moved the style from option A (left bar, border hover) to option B (quote
// mark + italic, note under a dashed line with a corner arrow, foreground/5 hover
// fill), so the class pins of UR-48/49 below follow B. UR-59 then gave the composer
// rows an accent hover: foreground/5 over bg-card barely showed in the dark theme.
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
// Every static class string (class="…" and '…' literals) of a file.
const classStrings = (src) => [...src.matchAll(/class="([^"]*)"|'([^'\n]*)'/g)].map((m) => m[1] ?? m[2])

test('UR-58: the excerpt has a quote mark and italic text (upright mono for a file), no left bar, never `block` next to `line-clamp`', () => {
  const src = read('../../components/QuoteExcerpt.vue')
  assert.doesNotMatch(src, /border-l-/)
  assert.match(src, /class="flex min-w-0 gap-1\.5 text-muted-foreground"/)
  assert.match(src, /<Quote class="h-3 w-3 shrink-0" :class="truncate \? '' : 'mt-1'"/)
  assert.match(src, /mono \? 'font-mono' : 'italic'/)
  assert.match(src, /'line-clamp-3'/)
  for (const cls of classStrings(src)) {
    if (/\bline-clamp-\d/.test(cls)) assert.doesNotMatch(cls, /\bblock\b/, `block with line-clamp: ${cls}`)
  }
})

// UX-92: the card itself is plain, selectable text (no <button>, no hover tint);
// only its arrow button leads to the source. Excerpt and note are cut to two lines.
test('UR-48/58, UX-92: StreamLog draws sent quotes with SentQuoteCard; text selectable, the arrow leads to the source, the note sits under a dashed line', () => {
  const log = read('../../components/StreamLog.vue')
  assert.match(log, /<SentQuoteCard :card="card" :index="ci" @open="openQuote\(card\)" \/>/)
  assert.doesNotMatch(log, /function quoteSourceLabel/)
  const card = read('../../components/SentQuoteCard.vue')
  assert.doesNotMatch(card, /hover:bg-accent|hover:border-|select-none/)
  assert.match(card, /<template>\s*<div\s+class="group flex w-full items-start gap-2 rounded-md border border-border bg-card px-2\.5 py-2 text-left"/)
  assert.match(card, /gone \? 'border-dashed'/)
  assert.match(card, /<QuoteExcerpt[\s\S]*?:lines="expanded \? undefined : 2"/)
  assert.match(card, /class="mt-1\.5 flex gap-1\.5 border-t border-dashed border-border pt-1\.5 text-foreground">\s*<CornerDownRight class="mt-0\.5 h-3\.5 w-3\.5 shrink-0 text-muted-foreground"/)
  assert.match(card, /class="min-w-0 whitespace-pre-wrap text-md leading-\[1\.6\][^"]*"\s*:class="expanded \? 'block' : 'line-clamp-2'"/)
  // The one way to the source: a real button, named, shown on hover and on keyboard focus.
  assert.equal(card.match(/emit\('open'\)/g)?.length, 1)
  assert.match(card, /<button\s+v-if="card\.jumpable"\s+type="button"\s+class="[^"]*hover:bg-foreground\/5[^"]*focus-visible:opacity-100[^"]*focus-visible:ring-2 focus-visible:ring-ring[^"]*group-hover:opacity-100"\s+:title="title"\s+:aria-label="title"\s+@click="emit\('open'\)"/)
  assert.match(card, /expanded \? t\('common\.showLess'\) : t\('common\.showMore'\)/)
})

test('UR-49/58/59: composer rows use the Quote style; hover fills the row with accent, a dead row says why', () => {
  const src = read('../../components/sessions/ComposerQuoteBlock.vue')
  assert.match(src, /<QuoteExcerpt :text="q\.excerpt" truncate :mono="q\.kind === 'file'"/)
  assert.doesNotMatch(src, /hover:bg-accent\/60|hover:bg-foreground\/5/)
  assert.match(src, /:class="linkOf\(q\) \? 'transition-colors hover:bg-accent' : ''"/)
  assert.match(src, /class="mt-1 flex gap-1\.5 border-t border-dashed border-border pt-1 text-foreground"[\s\S]*?<CornerDownRight class="mt-0\.5 h-3\.5 w-3\.5 shrink-0 text-muted-foreground"[\s\S]*?class="block min-w-0 truncate text-xs"/)
  assert.doesNotMatch(src, /pl-2\.5 text-xs text-foreground/)
  assert.match(src, /<History v-if="missing\(q\) === 'notLoaded'"[\s\S]*?<Unlink v-else[\s\S]*?t\('run\.quotes\.notLoadedShort'\) : t\('streamLog\.quotes\.sourceGone'\)/)
  for (const [lang, text] of [['en', 'Not loaded'], ['vi', 'Chưa nạp']]) {
    assert.equal(JSON.parse(read(`../../i18n/locales/${lang}/run.json`)).quotes.notLoadedShort, text)
  }
})

test('UR-59: the composer list starts as tall as its first rows are on screen', () => {
  const src = read('../../components/sessions/ComposerQuoteBlock.vue')
  assert.match(src, /defaultQuoteListHeight\(rowsBox\.value, ROW_PX, conversationPx\.value\)/)
  assert.match(src, /const rows = lis\.map\(\(li\) => li\.offsetHeight\)/)
  assert.match(src, /watch\(\(\) => \[props\.quotes, editingId\.value, collapsed\.value\], measureRows/)
})

test('UR-69: the note editor starts two lines tall, drags taller to a cap, and the list re-measures', () => {
  const src = read('../../components/sessions/ComposerQuoteBlock.vue')
  assert.match(src, /<div v-if="editingId === q\.id" class="flex items-start gap-2 pb-1\.5 pl-6">/)
  assert.match(src, /rows="2"\s+class="max-h-32 min-w-0 flex-1 resize-y /)
  assert.doesNotMatch(src, /rows="1"|resize-none/)
  // The key hint stays beside the field, level with its first line.
  assert.match(src, /<span class="shrink-0 pt-\[5px\] text-2xs text-muted-foreground">\{\{ t\('run\.quotes\.noteKeys'\) \}\}<\/span>/)
  assert.match(src, /observedNote = el\s+observer\.observe\(el\)/)
  for (const fn of ['saveEdit', 'cancelEdit', 'reset']) {
    assert.match(src, new RegExp(`function ${fn}\\(\\) \\{[^}]*stopObservingNote\\(\\)`), fn)
  }
  assert.match(src, /if \(e\.key === 'Enter' && !e\.shiftKey && !e\.isComposing\)/)
})

test('UR-50: the Quote note popover follows the v3 popover frame and shows the excerpt in the Quote style', () => {
  const src = read('../../components/QuoteNotePopover.vue')
  assert.match(src, /rounded-xl border border-border bg-popover shadow-xl/)
  assert.doesNotMatch(src, /bg-card|bg-muted\/40/)
  assert.match(src, /class="flex h-9 shrink-0 cursor-move select-none items-center gap-1\.5 border-b border-border px-3 text-sm font-medium"\s+:title="t\('selection\.quoteNote\.move'\)"\s+@pointerdown="startMove"/)
  assert.match(src, /<Quote class="h-3\.5 w-3\.5 shrink-0 text-muted-foreground"/)
  assert.match(src, /class="flex min-h-0 flex-1 flex-col gap-2 p-3">\s*<div class="max-h-\[8\.2em\] shrink-0 overflow-y-auto">\s*<QuoteExcerpt :text="text" class="text-md leading-\[1\.6\]" \/>/)
  assert.match(src, /<Textarea[^>]*size="md"/)
  assert.match(src, /class="flex shrink-0 justify-end gap-2 px-3 pb-3">\s*<Button variant="ghost" size="xs"[\s\S]*?<Button size="xs" @click="save">/)
  assert.match(src, /@pointerdown="startResize"/)
})
