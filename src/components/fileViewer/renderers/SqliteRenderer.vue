<script setup lang="ts">
// A SQLite database, read-only: its tables and views (with row counts) on the
// left, one page of the chosen one on the right. The backend opens the file
// read-only for each call and takes no SQL (sqlite_schema / sqlite_rows). A file
// that is not SQLite shows the fallback screen; one that cannot be opened
// (locked, corrupt, refused) shows the reason above it. Names and cells come
// from the file: they are only ever shown as text.
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronLeft, ChevronRight } from 'lucide-vue-next'
import { Badge, Button } from '@/components/ui'
import { SQLITE_PAGE, cellView, nextOffset, openError, pageRange, prevOffset, rowsError, shortName, type RowsErrorKey } from '@/lib/sqliteView'
import { backendErrorText } from '@/lib/backendError'
import { useFileViewer } from '../context'
import { sqliteRows, sqliteSchema, type SqliteRows, type SqliteTable } from '../sqliteApi'
import FallbackRenderer from './FallbackRenderer.vue'

const { t } = useI18n()
const ctx = useFileViewer()
const { fontSize } = ctx

const tables = ref<SqliteTable[] | null>(null)
const table = ref<string | null>(null)
const page = ref<SqliteRows | null>(null)
const offset = ref(0)
// The schema call failed: the whole view is the fallback screen.
const openFailure = ref<unknown>(null)
// The page failed to read: shown in the right pane, the list stays.
const pageError = ref<{ key: RowsErrorKey; reason: string } | null>(null)
const loading = ref(true)
// A reply for a file or table the view has since left is dropped.
let gen = 0

// The line above the fallback screen; '' for a file that is not SQLite (the fallback screen alone).
const openFailureText = computed(() => {
  if (openFailure.value === null) return ''
  const failure = openError(openFailure.value)
  if (failure.key === 'notSqlite') return ''
  if (failure.key === 'fileChanged') return t('files.viewer.sqlite.fileChanged')
  return t('files.viewer.sqlite.openFailed', { reason: backendErrorText(failure.reason, t) })
})
const pageErrorText = computed(() => {
  const failure = pageError.value
  if (!failure) return ''
  if (failure.key === 'rowsTimeout') return t('files.viewer.sqlite.rowsTimeout')
  if (failure.key === 'unknownTable') return t('files.viewer.sqlite.unknownTable')
  if (failure.key === 'notSqlite') return t('files.viewer.sqlite.notSqliteNow')
  if (failure.key === 'fileChanged') return t('files.viewer.sqlite.fileChanged')
  return t('files.viewer.sqlite.rowsFailed', { reason: backendErrorText(failure.reason, t) })
})
const cells = computed(() => page.value?.rows.map((row) => row.map(cellView)) ?? [])
const range = computed(() => pageRange(offset.value, cells.value.length))
const prev = computed(() => prevOffset(offset.value))
const next = computed(() => (page.value ? nextOffset(offset.value, page.value.rows.length, page.value.hasMore) : null))

async function show(name: string, off: number, g = ++gen) {
  // Another table: its rows, not the last table's, are what the pane may show.
  if (name !== table.value) page.value = null
  table.value = name
  pageError.value = null
  loading.value = true
  try {
    const r = await sqliteRows(ctx.projectPath.value, ctx.curPath.value, name, off, SQLITE_PAGE)
    if (g !== gen) return
    page.value = r
    offset.value = off
  } catch (e) {
    if (g !== gen) return
    console.warn('sqlite_rows', e)
    page.value = null
    pageError.value = rowsError(e)
  } finally {
    if (g === gen) loading.value = false
  }
}

async function open() {
  const g = ++gen
  tables.value = null
  table.value = null
  page.value = null
  offset.value = 0
  openFailure.value = null
  pageError.value = null
  loading.value = true
  try {
    const s = await sqliteSchema(ctx.projectPath.value, ctx.curPath.value)
    if (g !== gen) return
    tables.value = s.tables
    const first = s.tables[0]
    if (first) await show(first.name, 0, g)
  } catch (e) {
    if (g !== gen) return
    console.warn('sqlite_schema', e)
    openFailure.value = e
  } finally {
    if (g === gen) loading.value = false
  }
}

function go(off: number | null) {
  if (off !== null && table.value !== null) void show(table.value, off)
}

onMounted(open)
watch(ctx.loadSeq, open)
onUnmounted(() => { gen++ })
</script>

<template>
  <div v-if="openFailure !== null">
    <p v-if="openFailureText" class="px-4 pt-4 text-xs text-center text-muted-foreground break-all">
      {{ openFailureText }}
    </p>
    <FallbackRenderer />
  </div>
  <div v-else class="flex h-full min-h-0">
    <nav class="w-56 shrink-0 overflow-auto border-r border-border p-2" :aria-label="t('files.viewer.sqlite.tables')">
      <div class="flex items-center justify-between gap-2 px-1 pb-2">
        <span class="text-xs font-semibold text-foreground/80">{{ t('files.viewer.sqlite.tables') }}</span>
        <Badge>{{ t('files.viewer.sqlite.readOnly') }}</Badge>
      </div>
      <p v-if="tables && !tables.length" class="px-1 text-xs text-muted-foreground">{{ t('files.viewer.sqlite.noTables') }}</p>
      <ul v-else-if="tables">
        <li v-for="tb in tables" :key="tb.name">
          <button
            type="button"
            class="flex w-full items-center justify-between gap-2 rounded px-2 py-1 text-left text-xs hover:bg-muted"
            :class="tb.name === table ? 'bg-muted font-medium' : ''"
            :aria-current="tb.name === table ? 'true' : undefined"
            @click="show(tb.name, 0)"
          >
            <span class="truncate font-mono" :title="shortName(tb.name)">{{ shortName(tb.name) }}</span>
            <span class="shrink-0 tabular-nums text-muted-foreground">
              {{ t('files.viewer.sqlite.columns', { n: tb.columns }, tb.columns) }} ·
              <span v-if="tb.rows === null" :title="t('files.viewer.sqlite.notCounted')">?</span>
              <template v-else>{{ t('files.viewer.sqlite.rows', { n: tb.rows }, tb.rows) }}</template>
            </span>
          </button>
        </li>
      </ul>
    </nav>
    <section class="flex min-w-0 flex-1 flex-col">
      <p v-if="loading && !page" class="p-4 text-xs text-muted-foreground">{{ t('common.loading') }}</p>
      <p v-else-if="pageError !== null" class="p-4 text-xs text-muted-foreground break-all">
        {{ pageErrorText }}
      </p>
      <template v-else-if="page">
        <div class="min-h-0 flex-1 overflow-auto">
          <table class="border-collapse font-mono text-foreground/90" :style="{ fontSize: fontSize + 'px' }">
            <thead>
              <tr>
                <th
                  v-for="(col, ci) in page.columns"
                  :key="ci"
                  class="sticky top-0 z-[1] max-w-[32ch] truncate whitespace-pre border border-border bg-muted px-3 py-1 text-left font-semibold"
                  :title="shortName(col)"
                >{{ shortName(col) }}</th>
                <th v-if="page.columnsCut" class="sticky top-0 z-[1] border border-border bg-muted px-3 py-1">…</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="(row, ri) in cells" :key="ri" class="even:bg-muted/20">
                <td
                  v-for="(c, ci) in row"
                  :key="ci"
                  class="max-w-[32ch] truncate whitespace-pre border border-border px-3 py-1"
                  :title="c.kind === 'value' && c.text ? c.text : undefined"
                >
                  <span v-if="c.kind === 'null'" class="italic text-muted-foreground">NULL</span>
                  <span v-else-if="c.kind === 'blob'" class="text-muted-foreground">{{ t('files.viewer.sqlite.blob', { n: c.n }) }}</span>
                  <template v-else>{{ c.text }}<span v-if="c.cut" class="text-muted-foreground">…</span></template>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
        <div class="flex shrink-0 items-center justify-end gap-2 border-t border-border px-3 py-1 text-xs text-muted-foreground">
          <span>{{ t('files.viewer.sqlite.page', range) }}</span>
          <Button variant="ghost" size="icon-xs" :title="t('files.viewer.sqlite.prevPage')" :aria-label="t('files.viewer.sqlite.prevPage')" :disabled="prev === null" @click="go(prev)">
            <ChevronLeft class="h-3.5 w-3.5" />
          </Button>
          <Button variant="ghost" size="icon-xs" :title="t('files.viewer.sqlite.nextPage')" :aria-label="t('files.viewer.sqlite.nextPage')" :disabled="next === null" @click="go(next)">
            <ChevronRight class="h-3.5 w-3.5" />
          </Button>
        </div>
      </template>
    </section>
  </div>
</template>
