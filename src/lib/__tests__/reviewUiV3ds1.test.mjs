// UI review v3, design round DS-1 (compact account menu + one usage block,
// option A): source-level checks of template rules that have no pure function
// to test, in the style of reviewUiV3ds3.test.mjs.
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const json = (p) => JSON.parse(read(p))

test('UR-55: the account menu lists names only — no usage figures, email, "Default" row or Manage accounts', () => {
  // The model picker's account menu (its footer's Account button) holds the rows now.
  const menu = read('../../components/sessions/modelPicker/ModelPickerAccount.vue')
  assert.match(menu, /w-\[300px\][^"]*p-1/)
  assert.match(menu, /<div class="px-2 pb-1 pt-1">\s*<DropdownLabel>/)
  assert.match(menu, /flex h-8 w-full items-center gap-2 rounded px-2 text-left/)
  assert.match(menu, /<Star class="h-3 w-3 fill-primary text-primary"/)
  assert.match(menu, /t\('run\.accountMenu\.expiredShort'\)/)
  assert.doesNotMatch(menu, /accountUsage|followsProject|run\.accountMenu\.manage|a\.detail/)
  assert.match(read('../../components/sessions/useComposerModelPicker.ts'), /accountMenuRows\(/)
  for (const file of ['useRunComposer.ts', 'useComposerAccount.ts']) {
    assert.doesNotMatch(read(`../../components/sessions/${file}`), /defaultClaudeAccountLabel|claudeAccountDefaultWith/, file)
  }
  assert.doesNotMatch(read('../../components/sessions/useComposerChips.ts'), /accountUsage/)
  for (const lang of ['en', 'vi']) {
    const run = json(`../../i18n/locales/${lang}/run.json`)
    assert.equal(typeof run.accountMenu.expiredShort, 'string', lang)
    assert.equal(run.accountMenu.followsProject, undefined, lang)
    assert.equal(run.claudeAccountDefaultWith, undefined, lang)
  }
})

test('UR-65: the account menu puts ★ before the account name, as AppSelect does', () => {
  const menu = read('../../components/sessions/modelPicker/ModelPickerAccount.vue')
  const star = menu.indexOf('<Star class="h-3 w-3 fill-primary text-primary"')
  const label = menu.indexOf('{{ a.label }}')
  assert.ok(star > 0 && label > 0 && star < label, 'Star should come before the label')
})

test('UR-57: one usage block — a summary button and a panel with a bordered block per engine', () => {
  const rings = read('../../components/UsageRings.vue')
  assert.match(rings, /<UsageSummary/)
  assert.doesNotMatch(rings, /v-for="r in visibleRows"/)
  // the data, timers and quota toast stay
  assert.match(rings, /budget\.takeQuotaWarnings/)
  assert.match(rings, /visibleInterval\(reloadAll, 60_000\)/)
  const summary = read('../../components/UsageSummary.vue')
  assert.match(summary, /inline-flex h-7 min-w-0 shrink-0 items-center gap-1\.5 rounded px-1\.5 text-2xs text-muted-foreground/)
  assert.match(summary, /rounded-full border border-border px-1\.5/)
  assert.match(summary, /barRows\(/)
  assert.match(summary, /<Teleport to="body">/)
  const panel = read('../../components/UsagePanel.vue')
  assert.match(panel, /w-\[460px\][^"]*bg-popover p-3/)
  assert.match(panel, /overflow-hidden rounded-md border border-border bg-card/)
  assert.match(panel, /h-8[^"]*border-b border-border bg-muted/)
  assert.match(panel, /divide-y divide-border/)
  assert.match(panel, /grid-cols-\[minmax\(0,1fr\)_112px_112px\]/)
  assert.match(panel, /t\('run\.accountMenu\.manage'\)/)
  assert.match(panel, /usageColumns\(/)
  const keys = ['title', 'summaryTitle', 'using', 'refreshAll', 'noData', 'refresh', 'windowOf', 'more']
  for (const lang of ['en', 'vi']) {
    const usage = json(`../../i18n/locales/${lang}/misc.json`).budget.usage
    for (const k of keys) assert.equal(typeof usage[k], 'string', `${lang} misc.budget.usage.${k}`)
  }
})

test('UR-66: the summary lists every account by its 5h window in half the bar, the rest in "+n"', () => {
  const summary = read('../../components/UsageSummary.vue')
  assert.match(summary, /barCell\(/)
  assert.match(summary, /const BAR_SHARE = 0\.5/)
  assert.match(summary, /new ResizeObserver\(/)
  assert.match(summary, /v-show="i < shownCount"/)
  assert.match(summary, /max-w-\[72px\] truncate/)
  assert.match(summary, /data-usage-more/)
  // no donut per account, no chip per hot account
  assert.doesNotMatch(summary, /UsageRing\.vue|<UsageRing |data-usage-hot|summaryRows|max-\[901px\]:hidden/)
})

test('UR-67: an engine block heads with its name only — no "5h · resets in" / "Week · resets in" columns', () => {
  const panel = read('../../components/UsagePanel.vue')
  assert.match(panel, /flex h-8 min-w-0 items-center gap-1\.5 border-b border-border bg-muted/)
  assert.doesNotMatch(panel, /usage\.col5h|usage\.colWeek/)
  for (const lang of ['en', 'vi']) {
    const usage = json(`../../i18n/locales/${lang}/misc.json`).budget.usage
    assert.equal(usage.col5h, undefined, lang)
    assert.equal(usage.colWeek, undefined, lang)
  }
})
