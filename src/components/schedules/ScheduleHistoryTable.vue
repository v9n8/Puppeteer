<script setup lang="ts">
// The run history rows of one page, newest slot first, and the pager. Columns as on the
// board: Schedule, Project, slot, when and how it ran, result, Session. Engine is only a
// filter. The first two hide once one schedule is filtered: every row would repeat them.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { ChevronLeft, ChevronRight } from 'lucide-vue-next'
import { AppSelect, Button } from '@/components/ui'
import { formatDateTime } from '@/lib/dateFormat'
import { sessionPath } from '@/lib/sidebarNav'
import { pageCount } from '@/lib/sessionList'
import {
  PER_PAGE, firedAtText, lateLabel, pageRange, resultLabel, sessionLink, showScheduleColumns, triggerKey,
  type FiringPage, type FiringRow, type HistoryFilter, type ResultTone,
} from '@/lib/scheduleHistory'

const props = defineProps<{
  page: FiringPage
  filter: HistoryFilter
  loading: boolean
  now: number
}>()
const emit = defineEmits<{
  page: [page: number]
  per: [per: number]
}>()

const { t } = useI18n()
const router = useRouter()

const TONE_CLASS: Record<ResultTone, string> = {
  success: 'text-success',
  running: 'text-info',
  warning: 'text-warning',
  error: 'text-destructive',
  neutral: 'text-muted-foreground',
}

const columns = computed(() => showScheduleColumns(props.filter))
const pages = computed(() => pageCount(props.page.total, props.filter.per))
// Not in the template: a `>` in an attribute cuts the source scans' tag match (schedulesUi.test.mjs).
const isLast = computed(() => props.filter.page >= pages.value)
const range = computed(() => pageRange(props.filter.page, props.filter.per, props.page.total))
const perOptions = PER_PAGE.map((n) => ({ value: String(n), label: String(n) }))

const rows = computed(() => props.page.rows.map((row) => {
  const result = resultLabel(row, props.now, t)
  const late = lateLabel(row)
  const link = sessionLink(row)
  const trigger = triggerKey(row)
  return {
    row,
    firedAt: firedAtText(row),
    late: late ? t(late.key, late.params) : null,
    trigger: trigger ? t(trigger) : null,
    result: t(result.key, result.params),
    tone: TONE_CLASS[result.tone],
    link,
  }
}))

function openSession(row: FiringRow) {
  if (row.run_id) void router.push(sessionPath({ projectId: row.project_id, runId: row.run_id }))
}
</script>

<template>
  <div class="overflow-x-auto rounded-card border border-border bg-card">
    <table class="data-table w-full min-w-[760px] text-xs" :class="loading && 'opacity-60'">
      <thead>
        <tr class="text-left text-muted-foreground">
          <th v-if="columns" scope="col" class="font-normal">{{ t('schedules.history.col.schedule') }}</th>
          <th v-if="columns" scope="col" class="font-normal">{{ t('schedules.history.col.project') }}</th>
          <th scope="col" class="font-normal">{{ t('schedules.history.col.slot') }}</th>
          <th scope="col" class="font-normal">{{ t('schedules.history.col.firedAt') }}</th>
          <th scope="col" class="font-normal">{{ t('schedules.history.col.trigger') }}</th>
          <th scope="col" class="font-normal">{{ t('schedules.history.col.result') }}</th>
          <th scope="col" class="font-normal">{{ t('schedules.history.col.session') }}</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="r in rows" :key="r.row.id" class="align-top">
          <td v-if="columns" class="max-w-[14rem] truncate py-1.5" :title="r.row.schedule_name">{{ r.row.schedule_name }}</td>
          <td v-if="columns" class="max-w-[10rem] truncate py-1.5" :title="r.row.project_name">{{ r.row.project_name }}</td>
          <td class="whitespace-nowrap py-1.5 tabular-nums">{{ formatDateTime(r.row.slot_at) }}</td>
          <td class="whitespace-nowrap py-1.5 tabular-nums" :class="!r.firedAt && 'text-muted-foreground'">
            {{ r.firedAt ?? '—' }}<span v-if="r.late" class="ml-1 text-warning">{{ r.late }}</span>
          </td>
          <td class="whitespace-nowrap py-1.5" :class="!r.trigger && 'text-muted-foreground'">{{ r.trigger ?? '—' }}</td>
          <td class="max-w-[24rem] py-1.5" :class="r.tone">
            <span class="line-clamp-2 break-words" :title="r.result">{{ r.result }}</span>
          </td>
          <td class="whitespace-nowrap py-1.5">
            <button
              v-if="r.link"
              type="button"
              class="inline-flex min-h-7 cursor-pointer items-center underline hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
              :title="t(r.link === 'open' ? 'schedules.history.openSessionTitle' : 'schedules.history.previousSessionTitle')"
              @click="openSession(r.row)"
            >
              {{ t(r.link === 'open' ? 'schedules.history.openSession' : 'schedules.history.previousSession') }}
            </button>
          </td>
        </tr>
      </tbody>
    </table>
  </div>

  <nav :aria-label="t('schedules.history.pager')" class="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
    <span class="tabular-nums">{{ t('schedules.history.range', { from: range.from, to: range.to, total: page.total }, page.total) }}</span>
    <span class="flex-1" />
    <span>{{ t('schedules.history.perPage') }}</span>
    <AppSelect :model-value="String(filter.per)" :options="perOptions" size="xs" class="w-16" :aria-label="t('schedules.history.perPage')" @update:model-value="emit('per', Number($event))" />
    <Button variant="ghost" size="icon-xs" :disabled="loading || filter.page <= 1" :title="t('schedules.history.prev')" :aria-label="t('schedules.history.prev')" @click="emit('page', filter.page - 1)">
      <ChevronLeft class="h-3.5 w-3.5" />
    </Button>
    <span class="tabular-nums">{{ filter.page }} / {{ pages }}</span>
    <Button variant="ghost" size="icon-xs" :disabled="loading || isLast" :title="t('schedules.history.next')" :aria-label="t('schedules.history.next')" @click="emit('page', filter.page + 1)">
      <ChevronRight class="h-3.5 w-3.5" />
    </Button>
  </nav>
</template>
