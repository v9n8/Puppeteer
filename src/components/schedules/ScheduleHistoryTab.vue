<script setup lang="ts">
// Tab "Run history" of the Schedules screen (`list_schedule_firings`): filters, the
// filters in force as chips, a quick card per result with its count, and the table.
// The filter lives in the route query (lib/scheduleHistory), so Back from a Session
// returns to the same page; a filter change replaces the entry instead of stacking one.
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { History, X } from 'lucide-vue-next'
import { AppSelect, Banner, Button, Card, EmptyState, FormField, Input, Spinner } from '@/components/ui'
import DateRangePicker from '@/components/ui/DateRangePicker.vue'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { enterUnlessIme } from '@/lib/imeKey'
import { EVT_SCHEDULES_CHANGED, type Schedule } from '@/lib/schedules'
import { endsListedRun, withSchedulesQuery } from '@/lib/scheduleView'
import {
  ENGINES, MAX_SEARCH, RESULTS, TRIGGERS, activeChips, afterProjectChange, clampPage, clearAll, clearChip, dateRangeText, firingsArgs,
  historyFilterFromQuery, historyQuery, listFirings, withFilter, withKnownProject, type ChipKey, type FiringPage, type HistoryFilter,
} from '@/lib/scheduleHistory'
import { RUN_UNREAD_EVENT } from '@/stores/unreadRuns'
import { useProjectsStore } from '@/stores/projects'
import { useDebouncedSearch } from '@/composables/useDebouncedSearch'
import ScheduleHistoryTable from './ScheduleHistoryTable.vue'

const props = defineProps<{
  /** The live schedules (the list's), for the Schedule filter. */
  schedules: Schedule[]
  /** Epoch ms, ticking: a running row's time so far. */
  now: number
}>()

const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const projects = useProjectsStore()

// A Project the loaded list lacks is not sent, as the header does not show it.
const filter = computed(() => withKnownProject(historyFilterFromQuery(route.query), projects.loading ? [] : projects.projects))
const page = shallowRef<FiringPage | null>(null)
const loading = ref(false)
const loadError = ref<string | null>(null)
let ticket = 0

function setFilter(next: HistoryFilter) {
  void router.replace({ query: withSchedulesQuery(route.query, historyQuery(next)) })
}
const patch = (p: Partial<HistoryFilter>) => setFilter(withFilter(filter.value, p))

// The header's Project select writes the query itself: here that change starts at page 1.
watch(() => filter.value.project, () => setFilter(afterProjectChange(filter.value, props.schedules)))

// `searched` follows the box 1 s after the last key, or on Enter; Back puts the URL's search back in the box.
const { typed: search, applied: searched, flush: applySearch } = useDebouncedSearch(ref(filter.value.q))
watch(searched, (q) => {
  const next = q.trim().slice(0, MAX_SEARCH)
  if (next !== filter.value.q) patch({ q: next })
})
watch(() => filter.value.q, (q) => {
  if (q !== searched.value.trim()) search.value = q
})

// The range picker sends both ends, `from` first: one URL write for the pair.
let pickedFrom = ''
function pickFrom(from: string) {
  pickedFrom = from
}
function setDates(to: string) {
  patch({ from: pickedFrom || null, to: to || null })
}

// The rows name it too while the list is still loading; neither has a trashed one.
const scheduleName = (id: string | null) =>
  props.schedules.find((s) => s.id === id)?.name ?? page.value?.rows.find((r) => r.schedule_id === id)?.schedule_name ?? t('schedules.history.scheduleGone')
const projectName = (id: string | null) =>
  projects.projects.find((p) => p.id === id)?.name ?? page.value?.rows.find((r) => r.project_id === id)?.project_name ?? t('schedules.history.projectGone')
const engineName = (engine: string | null) => (engine === 'codex' ? 'Codex' : 'Claude')

const all = computed(() => ({ value: '', label: t('schedules.history.all') }))
const scheduleOptions = computed(() => {
  const f = filter.value
  const shown = props.schedules.filter((s) => !f.project || s.project_id === f.project).map((s) => ({ value: s.id, label: s.name }))
  // A trashed schedule's id from a link still names the filter in force.
  if (f.schedule && !shown.some((o) => o.value === f.schedule)) shown.push({ value: f.schedule, label: scheduleName(f.schedule) })
  return [{ value: '', label: t('schedules.history.allSchedules') }, ...shown]
})
const resultOptions = computed(() => [all.value, ...RESULTS.map((r) => ({ value: r, label: t(`schedules.history.results.${r}`) }))])
const triggerOptions = computed(() => [all.value, ...TRIGGERS.map((x) => ({ value: x, label: t(`schedules.history.triggers.${x}`) }))])
const engineOptions = computed(() => [all.value, ...ENGINES.map((e) => ({ value: e, label: engineName(e) }))])

function chipValue(key: ChipKey): { name: string; value: string } {
  const f = filter.value
  switch (key) {
    case 'q': return { name: t('schedules.history.search'), value: f.q }
    case 'schedule': return { name: t('schedules.history.schedule'), value: scheduleName(f.schedule) }
    case 'project': return { name: t('schedules.history.project'), value: projectName(f.project) }
    case 'result': return { name: t('schedules.history.result'), value: t(`schedules.history.results.${f.result}`) }
    case 'trigger': return { name: t('schedules.history.trigger'), value: t(`schedules.history.triggers.${f.trigger}`) }
    case 'engine': return { name: t('schedules.history.engine'), value: engineName(f.engine) }
    case 'date': return { name: t('schedules.history.dates'), value: dateRangeText(f.from, f.to) }
  }
}
const chips = computed(() => activeChips(filter.value).map((key) => {
  const { name, value } = chipValue(key)
  return { key, label: t('schedules.history.chip', { name, value }) }
}))

const cards = computed(() => (['all', ...RESULTS] as const).map((key) => ({
  key,
  label: t(key === 'all' ? 'schedules.history.all' : `schedules.history.results.${key}`),
  count: page.value?.counts[key] ?? 0,
  pressed: (filter.value.result ?? 'all') === key,
})))

async function load() {
  const f = filter.value
  const mine = ++ticket
  loading.value = true
  try {
    const answer = await listFirings({ invoke }, firingsArgs(f))
    if (mine !== ticket) return
    page.value = answer
    loadError.value = null
    // Past the last page (rows pruned meanwhile, an old link): go to the last one.
    const last = clampPage(f.page, answer.total, f.per)
    if (last !== f.page) patch({ page: last })
  } catch (e) {
    if (mine !== ticket) return
    // No rows of the last filter under the new one's chips and cards.
    page.value = null
    loadError.value = t('schedules.history.loadFailed', { error: errorText(e, t) })
  } finally {
    if (mine === ticket) loading.value = false
  }
}

watch(() => JSON.stringify(firingsArgs(filter.value)), () => void load())

let unlisten: UnlistenFn[] = []
let disposed = false
onMounted(async () => {
  void load()
  const uns = await Promise.all([
    listen(EVT_SCHEDULES_CHANGED, () => void load()),
    // A run on this page ended: its row turns Done / Failed.
    listen<{ run_id?: string; unread?: boolean }>(RUN_UNREAD_EVENT, (e) => {
      if (endsListedRun(e.payload, (page.value?.rows ?? []).map((r) => ({ last_run_id: r.run_id })))) void load()
    }),
  ])
  if (disposed) uns.forEach((un) => un())
  else unlisten = uns
})
onBeforeUnmount(() => {
  disposed = true
  ticket++
  unlisten.forEach((un) => un())
})
</script>

<template>
  <div class="space-y-4">
    <Card body-class="space-y-3 p-4">
      <div class="flex flex-wrap items-end gap-3">
        <FormField :label="t('schedules.history.search')" class="min-w-[200px] flex-1">
          <Input
            v-model="search"
            type="search"
            :maxlength="MAX_SEARCH"
            :placeholder="t('schedules.history.searchPlaceholder')"
            @keydown.enter="enterUnlessIme($event, applySearch)"
          />
        </FormField>
        <FormField :label="t('schedules.history.schedule')">
          <AppSelect :model-value="filter.schedule ?? ''" :options="scheduleOptions" class="w-44" @update:model-value="patch({ schedule: $event || null })" />
        </FormField>
        <FormField :label="t('schedules.history.result')">
          <AppSelect :model-value="filter.result ?? ''" :options="resultOptions" class="w-36" @update:model-value="patch({ result: RESULTS.find((r) => r === $event) ?? null })" />
        </FormField>
        <FormField :label="t('schedules.history.trigger')">
          <AppSelect :model-value="filter.trigger ?? ''" :options="triggerOptions" class="w-32" @update:model-value="patch({ trigger: TRIGGERS.find((x) => x === $event) ?? null })" />
        </FormField>
        <FormField :label="t('schedules.history.engine')">
          <AppSelect :model-value="filter.engine ?? ''" :options="engineOptions" class="w-28" @update:model-value="patch({ engine: ENGINES.find((e) => e === $event) ?? null })" />
        </FormField>
        <FormField :label="t('schedules.history.dates')">
          <DateRangePicker :from="filter.from ?? ''" :to="filter.to ?? ''" class="w-52" @update:from="pickFrom" @update:to="setDates" />
        </FormField>
      </div>
      <div v-if="chips.length" class="flex flex-wrap items-center gap-2 border-t border-border pt-3 text-xs">
        <span class="text-muted-foreground">{{ t('schedules.history.filtering') }}</span>
        <button
          v-for="c in chips"
          :key="c.key"
          type="button"
          class="inline-flex min-h-7 max-w-full cursor-pointer items-center gap-1.5 rounded-full border border-primary bg-primary/5 pl-2.5 pr-1.5 text-primary hover:bg-primary/10 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
          :title="t('schedules.history.removeFilter', { label: c.label })"
          :aria-label="t('schedules.history.removeFilter', { label: c.label })"
          @click="setFilter(clearChip(filter, c.key))"
        >
          <span class="truncate">{{ c.label }}</span>
          <X class="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
        </button>
        <span class="flex-1" />
        <Button variant="ghost" size="xs" @click="setFilter(clearAll(filter))">{{ t('schedules.history.clearFilters') }}</Button>
      </div>
    </Card>

    <div role="group" :aria-label="t('schedules.history.quick')" class="flex flex-wrap gap-2.5">
      <button
        v-for="c in cards"
        :key="c.key"
        type="button"
        class="flex min-w-[110px] cursor-pointer flex-col items-start gap-0.5 rounded-card border bg-card px-3.5 py-2 text-left text-xs transition-colors hover:bg-accent/50 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
        :class="c.pressed ? 'border-primary bg-primary/5' : 'border-border'"
        :aria-pressed="c.pressed"
        @click="patch({ result: c.key === 'all' ? null : c.key })"
      >
        <span class="text-muted-foreground">{{ c.label }}</span>
        <span class="text-lg font-semibold tabular-nums">{{ c.count }}</span>
      </button>
    </div>

    <Banner v-if="loadError" tone="destructive" live>
      {{ loadError }}
      <template #actions>
        <Button variant="outline" size="xs" :disabled="loading" @click="load">{{ t('common.retry') }}</Button>
      </template>
    </Banner>

    <div v-if="!page && loading" role="status" class="flex items-center gap-2 py-4 text-xs text-muted-foreground">
      <Spinner size="sm" />
      {{ t('schedules.history.loading') }}
    </div>

    <EmptyState v-else-if="page && page.total === 0" :icon="History" :title="t(chips.length ? 'schedules.history.emptyFiltered' : 'schedules.history.empty')">
      <Button v-if="chips.length" variant="outline" size="sm" class="mt-2" @click="setFilter(clearAll(filter))">{{ t('schedules.history.clearFilters') }}</Button>
    </EmptyState>

    <ScheduleHistoryTable
      v-else-if="page"
      :page="page"
      :filter="filter"
      :loading="loading"
      :now="now"
      @page="patch({ page: $event })"
      @per="patch({ per: $event })"
    />

    <p class="text-2xs text-muted-foreground">{{ t('schedules.history.keepNote') }}</p>
  </div>
</template>
