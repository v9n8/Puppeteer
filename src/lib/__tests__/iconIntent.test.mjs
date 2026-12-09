// One icon per meaning (CA-39): reload / refresh / resync = RefreshCw,
// retry after an error = RotateCw, reset to defaults = RotateCcw.
// Run: node --test src/lib/__tests__/iconIntent.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const SRC = new URL('../../', import.meta.url).pathname
const REFRESH = 'RefreshCw'
const RETRY = 'RotateCw'
const RESET = 'RotateCcw'

// [file, i18n key of the button's label, icon, which use of the key in the
// template (default the first)]. A button in an error banner is a retry, whatever
// its label says.
const CASES = [
  ['components/FileTree.vue', 'files.tree.reload', REFRESH],
  ['components/files/ViewerReloadButton.vue', 'files.viewer.reloadFromDisk', REFRESH],
  ['components/files/ViewerReloadButton.vue', 'files.viewer.changedOnDiskHint', REFRESH],
  ['components/BackupImportReport.vue', 'settings.backup.report.reload', REFRESH],
  ['components/import/ConfigImportDialog.vue', 'configImport.refresh', REFRESH],
  ['components/notes/NotesBrowser.vue', 'item.reload', REFRESH],
  ['components/library/LibraryMaterializeDialog.vue', 'common.refresh', REFRESH],
  ['components/projects/ProjectList.vue', 'common.refresh', RETRY],
  ['components/projects/ProjectMcpConnections.vue', 'mcp.discovery.reload', REFRESH],
  ['components/settings/McpSuggestionsOverview.vue', 'mcp.discovery.reload', REFRESH],
  ['components/settings/McpSettings.vue', 'common.refresh', REFRESH],
  ['components/settings/MemorySettings.vue', 'memory.reload', REFRESH],
  ['components/slack/SlackSidebar.vue', 'item.reload', REFRESH],
  ['components/slack/SlackThreadHeader.vue', 'slackThread.header.refresh', REFRESH],
  ['views/LibraryView.vue', 'common.refresh', REFRESH],
  ['views/SchedulesView.vue', 'schedules.refresh', REFRESH],
  ['views/TrashView.vue', 'trash.refresh', REFRESH],
  ['components/RunActionItems.vue', 'run.resync.action', REFRESH],
  ['components/TranslatePopover.vue', 'misc.translate.retry', RETRY],
  ['components/fileTransfer/FileTransferQueue.vue', 'fileTransfer.queue.retryFailed', RETRY],
  ['components/fileTransfer/FileTransferQueue.vue', 'fileTransfer.queue.retry', RETRY],
  ['components/items/ItemListPane.vue', 'item.reload', RETRY],
  ['components/settings/ModelSettings.vue', 'settings.model.retry', RETRY, 1],
  ['components/KeymapSettings.vue', 'keymap.resetAll', RESET],
  ['components/CommandPaletteSettings.vue', 'palette.settings.resetOrder', RESET],
]

/** Refresh-family icons on the label's line, the line before, and the 6 after. */
function iconsNear(file, key, nth = 0) {
  const source = readFileSync(SRC + file, 'utf8')
  const lines = source.slice(source.indexOf('<template>')).split('\n')
  const uses = lines.flatMap((l, i) => (l.includes(`t('${key}'`) ? [i] : []))
  const at = uses[nth] ?? -1
  assert.notEqual(at, -1, `${file}: use ${nth} of t('${key}') not found in the template`)
  const near = lines.slice(Math.max(0, at - 1), at + 7).join('\n')
  return [...new Set([...near.matchAll(/<(RefreshCw|RotateCw|RotateCcw)\b/g)].map((m) => m[1]))]
}

for (const [file, key, icon, nth] of CASES) {
  test(`${file}: the "${key}" button shows ${icon}`, () => {
    assert.deepEqual(iconsNear(file, key, nth), [icon])
  })
}

test('engine icons use EngineMark', () => {
  const composer = readFileSync(SRC + 'components/sessions/RunComposer.vue', 'utf8')
  assert.match(composer, /<EngineMark :engine="effectiveEngine"/)
  const usage = readFileSync(SRC + 'components/UsagePanel.vue', 'utf8')
  assert.match(usage, /<EngineMark :engine="b.engine"/)
  const addAccount = readFileSync(SRC + 'components/settings/AddAccountDialog.vue', 'utf8')
  assert.match(addAccount, /<EngineMark :engine="k.id"/)
  const mark = readFileSync(SRC + 'components/sessions/EngineMark.vue', 'utf8')
  assert.match(mark, /@\/assets\/brand\/claude\.svg\?raw/)
  assert.match(mark, /@\/assets\/brand\/openai\.svg\?raw/)
})
