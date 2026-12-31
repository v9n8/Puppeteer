<script setup lang="ts">
// Schedules (`orchestration.schedules`, src-tauri/src/schedules): the list and, beside it, the
// drawer of `?id=` (or of a new one); `?project=` filters the list, `?tab=history` shows the runs.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { onBeforeRouteLeave, onBeforeRouteUpdate, useRoute, useRouter } from 'vue-router'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { Plus, RefreshCw } from 'lucide-vue-next'
import { AppSelect, Banner, BetaBadge, Button, InfoTip, PageHeader } from '@/components/ui'
import ScheduleList from '@/components/schedules/ScheduleList.vue'
import ScheduleDrawer from '@/components/schedules/ScheduleDrawer.vue'
import ScheduleHistoryTab from '@/components/schedules/ScheduleHistoryTab.vue'
import SchedulesTabs from '@/components/schedules/SchedulesTabs.vue'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { useToast } from '@/composables/useToast'
import { useScheduleActions } from '@/components/schedules/useScheduleActions'
import { useProjectsStore } from '@/stores/projects'
import { RUN_UNREAD_EVENT } from '@/stores/unreadRuns'
import { EVT_TRASH_CHANGED } from '@/lib/trash'
import { CMD_LIST_SCHEDULES, EVT_SCHEDULES_CHANGED, type Schedule } from '@/lib/schedules'
import { historyRoute } from '@/lib/scheduleHistory'
import { defaultProjectId, endsListedRun, idFromQuery, knownProjectId, queryValue, tabFromQuery, withSchedule, withSchedulesQuery, type ScheduleSection, type SchedulesTab } from '@/lib/scheduleView'

defineOptions({ name: 'SchedulesView' })

const NEW_ID = 'schedules-new'
const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const projects = useProjectsStore()
const { toast } = useToast()

const schedules = shallowRef<Schedule[]>([])
const loading = ref(false)
const loaded = ref(false)
const error = ref<string | null>(null)
const { toggling, running, toggle, runNow } = useScheduleActions(load)
const now = ref(Date.now()) // for "next: in …"; the runner ticks every 30 s
const creating = ref(false)
const createKey = ref(0) // a second New starts from an empty form
const focusSection = ref<ScheduleSection>()
const drawer = ref<InstanceType<typeof ScheduleDrawer> | null>(null)

const noProjects = computed(() => projects.projects.length === 0)
const tab = computed(() => tabFromQuery(route.query))
const projectFilter = computed(() => knownProjectId(queryValue(route.query, 'project'), projects.projects))
const projectOptions = computed(() => [{ value: '', label: t('schedules.list.allProjects') }].concat(projects.projects.map((p) => ({ value: p.id, label: p.name }))))
const opened = computed(() => idFromQuery(route.query, schedules.value, loaded.value && !loading.value))
const openSchedule = computed(() => schedules.value.find((s) => s.id === opened.value.open) ?? null)
const drawerOpen = computed(() => tab.value === 'config' && (creating.value || openSchedule.value !== null))
const newProjectId = computed(() => defaultProjectId([queryValue(route.query, 'project'), projectFilter.value], projects.projects))

function setQuery(patch: Record<string, string | undefined>, push = false) {
  const to = { query: withSchedulesQuery(route.query, patch) }
  return push ? router.push(to) : router.replace(to)
}

async function load() {
  loading.value = true
  try {
    schedules.value = await invoke<Schedule[]>(CMD_LIST_SCHEDULES)
    loaded.value = true
    error.value = null
  } catch (e) {
    error.value = errorText(e, t)
  } finally {
    loading.value = false
  }
}

// A run's end changes its schedule's last result; no schedule event says so.
let reloadTimer: ReturnType<typeof setTimeout> | undefined
function reloadSoon() {
  clearTimeout(reloadTimer)
  reloadTimer = setTimeout(() => void load(), 500)
}

let unlisten: UnlistenFn[] = []
let disposed = false
const ticker = setInterval(() => (now.value = Date.now()), 30_000)
onMounted(async () => {
  if (projects.projects.length === 0) void projects.fetchProjects()
  void load()
  const uns = await Promise.all([
    listen(EVT_SCHEDULES_CHANGED, () => void load()),
    // A restore from the Trash brings one back.
    listen(EVT_TRASH_CHANGED, () => void load()),
    listen<{ run_id?: string; unread?: boolean }>(RUN_UNREAD_EVENT, (e) => {
      if (endsListedRun(e.payload, schedules.value)) reloadSoon()
    }),
  ])
  if (disposed) uns.forEach((un) => un())
  else unlisten = uns
})
onBeforeUnmount(() => {
  disposed = true
  unlisten.forEach((un) => un())
  clearInterval(ticker)
  clearTimeout(reloadTimer)
})

// Each way out of the drawer (a row, Back, a tab, another screen) asks about unsaved changes.
onBeforeRouteUpdate((to, from) => {
  const leaves = queryValue(to.query, 'id') !== queryValue(from.query, 'id') || tabFromQuery(to.query) !== tabFromQuery(from.query)
  return leaves && drawer.value ? drawer.value.confirmDiscard() : true
})
onBeforeRouteLeave(() => (drawer.value ? drawer.value.confirmDiscard() : true))

// A row or the other tab ends a New drawer.
watch([() => queryValue(route.query, 'id'), tab], ([id, tb]) => {
  if (id || tb !== 'config') creating.value = false
})

// Focus returns to what opened the drawer: a row, or New.
let opener = NEW_ID
// The open schedule left the list (trashed elsewhere): close it and say so. An unknown id on arrival goes silently.
let shownId: string | null = null
watch(openSchedule, (s) => {
  if (!s) return
  shownId = s.id
  opener = `schedule-row-${s.id}`
})
watch(() => opened.value.dropId, (drop) => {
  if (!drop) return
  if (queryValue(route.query, 'id') === shownId) toast.info(t('schedules.drawer.gone'))
  shownId = null
  void setQuery({ id: undefined })
})

watch(drawerOpen, (open) => {
  if (open || tab.value !== 'config') return
  void nextTick(() => (document.getElementById(opener) ?? document.getElementById(NEW_ID))?.focus())
})

async function openRow(id: string, section?: ScheduleSection) {
  focusSection.value = section
  if (id === opened.value.open && !creating.value) return
  await setQuery({ id }, !drawerOpen.value)
}

async function openNew() {
  if (queryValue(route.query, 'id') || tab.value !== 'config') {
    if (await setQuery({ id: undefined, tab: undefined })) return
  } else if (drawer.value && !(await drawer.value.confirmDiscard())) return
  opener = NEW_ID
  focusSection.value = undefined
  createKey.value++
  creating.value = true
}

function closeDrawer() {
  creating.value = false
  if (queryValue(route.query, 'id')) void setQuery({ id: undefined })
}

function onSaved(s: Schedule, handoff?: boolean) {
  schedules.value = withSchedule(schedules.value, s)
  // Saved but not switched on: it stays open, now as itself.
  if (handoff) void setQuery({ id: s.id })
}

function onDeleted(id: string) {
  schedules.value = schedules.value.filter((s) => s.id !== id)
  shownId = null
  closeDrawer()
}

function selectTab(next: SchedulesTab) {
  void setQuery({ tab: next === 'config' ? undefined : next, id: undefined })
}
</script>

<template>
  <div class="flex h-full flex-col">
    <PageHeader :title="t('schedules.title')" :count="schedules.length || null">
      <template #meta>
        <BetaBadge />
        <InfoTip :text="t('schedules.hint')" />
      </template>
      <template #actions>
        <AppSelect :model-value="projectFilter ?? ''" :options="projectOptions" size="xs" class="w-40" :aria-label="t('schedules.list.projectFilter')" @update:model-value="setQuery({ project: $event || undefined })" />
        <Button variant="ghost" size="icon-xs" :disabled="loading" :title="t('schedules.refresh')" :aria-label="t('schedules.refresh')" @click="load">
          <RefreshCw class="h-3.5 w-3.5" :class="loading && 'animate-spin'" />
        </Button>
        <Button id="schedules-new" size="xs" :disabled="noProjects" :title="noProjects ? t('schedules.needProject') : undefined" @click="openNew">
          <Plus class="h-3.5 w-3.5" />
          {{ t('schedules.new') }}
        </Button>
      </template>
    </PageHeader>
    <SchedulesTabs :model-value="tab" @update:model-value="selectTab" />

    <div class="relative min-h-0 flex-1">
      <div :id="`schedules-panel-${tab}`" role="tabpanel" :aria-labelledby="`schedules-tab-${tab}`" class="h-full overflow-auto p-6" :class="drawerOpen && 'xl:pr-[544px]'">
        <ScheduleHistoryTab v-if="tab === 'history'" :schedules="schedules" :now="now" />
        <div v-else class="max-w-4xl space-y-4">
          <Banner v-if="error" tone="destructive">
            {{ error }}
            <template #actions>
              <Button variant="outline" size="xs" :disabled="loading" @click="load">{{ t('common.retry') }}</Button>
            </template>
          </Banner>
          <Banner v-if="projects.error !== null" tone="destructive">
            {{ t('schedules.list.projectsError', { error: projects.error }) }}
            <template #actions>
              <Button variant="outline" size="xs" :disabled="projects.loading" @click="projects.fetchProjects()">{{ t('common.retry') }}</Button>
            </template>
          </Banner>
          <ScheduleList
            :schedules="schedules"
            :project-id="projectFilter"
            :loading="loading"
            :loaded="loaded"
            :selected-id="creating ? null : opened.open"
            :toggling="toggling"
            :running="running"
            :now="now"
            @open="openRow"
            @toggle="toggle"
            @run-now="runNow"
            @show-errors="router.push(historyRoute(route, $event, 'failed'))"
            @create="openNew"
          />
        </div>
      </div>
      <ScheduleDrawer
        v-if="drawerOpen"
        ref="drawer"
        :key="createKey"
        :schedule="creating ? null : openSchedule"
        :default-project-id="newProjectId"
        :focus-section="focusSection"
        :running="running.has(opened.open ?? '')"
        @close="closeDrawer"
        @saved="onSaved"
        @deleted="onDeleted"
        @run-now="runNow"
        @show-history="router.push(historyRoute(route, $event))"
      />
    </div>
  </div>
</template>
