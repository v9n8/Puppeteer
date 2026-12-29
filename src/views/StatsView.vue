<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { invoke } from '@/lib/tauri'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import {
  Chart as ChartJS,
  Title,
  Tooltip,
  Legend,
  BarController,
  BarElement,
  LineController,
  LineElement,
  PointElement,
  DoughnutController,
  ArcElement,
  CategoryScale,
  LinearScale,
} from 'chart.js'
import { Doughnut } from 'vue-chartjs'
import KeyboardChart from '@/components/stats/KeyboardChart.vue'
import StorageTab from '@/components/stats/StorageTab.vue'
import SessionsTab from '@/components/stats/SessionsTab.vue'
import DetachButton from '@/components/app/DetachButton.vue'
import MergeBackButton from '@/components/app/MergeBackButton.vue'
import { STATS_PATH, STATS_WINDOW_OPEN_TAB, openStatsWindow, statsTarget } from '@/lib/statsWindow'
import { sessionsOpenKey, statsOpenFromPayload, statsProjectFromQuery, statsTabFromQuery, statsTabPath, statsTabQuery, type StatsTab } from '@/lib/statsTab'
import {
  Coins, DollarSign, Play, Repeat, RefreshCw, Trash2, Info, Gauge, Star,
} from 'lucide-vue-next'
import { Button, Input, Card, AppSelect, PageHeader, Banner, InfoTip, Spinner, Modal } from '@/components/ui'
import { useProjectsStore } from '@/stores/projects'
import { useClaudeAccountsStore } from '@/stores/claudeAccounts'
import { errorText } from '@/lib/featureGate'
import { createLatestRead } from '@/lib/latestRead'
import { localYmd } from '@/lib/dateFormat'
import { enterUnlessIme } from '@/lib/imeKey'
import { onTablistKeydown } from '@/lib/tablistKeys'
import { visibleInterval } from '@/lib/visibleInterval'
import { useChartTheme } from '@/composables/useChartTheme'
import {
  getUsageStats, backfillUsage, resetUsageStats, NO_ACCOUNT,
  type StatsResult, type StatsFilter, type AccountStat,
} from '@/stores/stats'

// Register controllers explicitly. The mixed bar/line daily chart needs both
// BarController and LineController. Relying on vue-chartjs's import side effects
// (createTypedChart calls Chart.register) breaks in production: those calls are
// marked /* #__PURE__ */, so Rollup tree-shakes away the unused Line component
// and LineController never registers — the daily chart then fails only in builds.
ChartJS.register(
  Title, Tooltip, Legend,
  BarController, BarElement,
  LineController, LineElement, PointElement,
  DoughnutController, ArcElement,
  CategoryScale, LinearScale,
)

// windowed: rendered by StatsWindow, the screen's own window (lib/statsWindow).
const props = defineProps<{ windowed?: boolean }>()
// Chart.js draws on a canvas, which cannot read var(--font-ui): give it the resolved
// stack on every mount so labels follow Settings › General (KeyboardChart shares it).
ChartJS.defaults.font.family = getComputedStyle(document.body).fontFamily

const { t } = useI18n()
const projectsStore = useProjectsStore()
const accountsStore = useClaudeAccountsStore()

// ── tabs: Usage (below), Storage and Sessions (StorageTab, SessionsTab, their own data) ──
// The tab lives in `?tab=` (lib/statsTab). The Stats window has no route of the
// app: it reads its first tab from its own URL, and later ones from openStatsWindow.
const route = useRoute()
const router = useRouter()
const windowTab = ref<StatsTab>(
  statsTabFromQuery(props.windowed ? new URLSearchParams(window.location.search).get('tab') : null) ?? 'usage',
)
const tab = computed<StatsTab>(() => (props.windowed ? windowTab.value : statsTabFromQuery(route.query.tab) ?? 'usage'))
// The Sessions tab's project filter, from a project's "Manage sessions…" link.
const windowProject = ref<string | null>(
  props.windowed ? statsProjectFromQuery(new URLSearchParams(window.location.search).get('project')) : null,
)
// Counts the window's requests, so the same project asked again is a new one (sessionsOpenKey).
const windowOpens = ref(0)
const sessionsProject = computed(() => (props.windowed ? windowProject.value : statsProjectFromQuery(route.query.project)))
const sessionsOpen = computed(() => sessionsOpenKey(sessionsProject.value, props.windowed ? windowOpens.value : route.query.open))
const tabs = computed(() => [
  { id: 'usage' as const, label: t('stats.tabs.usage') },
  { id: 'storage' as const, label: t('stats.tabs.storage') },
  { id: 'sessions' as const, label: t('stats.tabs.sessions') },
])
function selectTab(id: StatsTab) {
  if (props.windowed) windowTab.value = id
  else router.replace({ path: STATS_PATH, query: statsTabQuery(id) }).catch(() => {})
}
// Moving between the main window and the Stats window keeps the tab.
const detachTarget = computed(() => ({ ...statsTarget, openWindow: () => openStatsWindow(tab.value) }))
const mergePath = computed(() => statsTabPath(STATS_PATH, tab.value))
let unlistenTab: UnlistenFn | null = null

// ── filters ────────────────────────────────────────────────────────────────
const RANGE_OPTIONS = computed(() => [
  { value: '7', label: t('stats.range.last7') },
  { value: '30', label: t('stats.range.last30') },
  { value: '90', label: t('stats.range.last90') },
  { value: 'all', label: t('stats.range.all') },
])
const range = ref('30')
const engine = ref('') // '' = all
const projectId = ref('') // '' = all
const accountId = ref('') // '' = all; NO_ACCOUNT = global ~/.claude

const engineOptions = computed(() => [
  { value: '', label: t('stats.engine.all') },
  { value: 'claude', label: 'Claude' },
  { value: 'codex', label: 'Codex' },
])
const projectOptions = computed(() => [
  { value: '', label: t('stats.project.all') },
  ...projectsStore.projects.map((p) => ({ value: p.id, label: p.name })),
])

// Only meaningful once managed Claude accounts exist; picking one implies Claude.
const hasAccounts = computed(
  () => accountsStore.accounts.length > 0 || (stats.value?.by_account ?? []).some((a) => a.engine === 'codex'),
)
const accountOptions = computed(() => [
  { value: '', label: t('stats.account.all') },
  ...accountsStore.accounts.map((a) => ({ value: a.id, label: a.label, isDefault: a.is_default })),
  { value: NO_ACCOUNT, label: t('stats.account.none') },
])
function accountName(a: AccountStat): string {
  if (!a.account_id && a.engine === 'codex') return t('stats.account.codexShared')
  if (!a.account_id) return t('stats.account.none')
  return a.account_label ?? t('stats.account.deleted')
}

function rangeToDates(r: string): { from: string | null; to: string | null } {
  if (r === 'all') return { from: null, to: null }
  const days = parseInt(r, 10)
  const now = new Date()
  const start = new Date(now)
  start.setDate(now.getDate() - (days - 1))
  // Local days, as the backend groups them (toISOString would give UTC days).
  return { from: localYmd(start), to: localYmd(now) }
}

const currentFilter = computed<StatsFilter>(() => {
  const { from, to } = rangeToDates(range.value)
  return {
    from,
    to,
    engine: engine.value || null,
    project_id: projectId.value || null,
    account_id: accountId.value || null,
    tz_offset_min: -new Date().getTimezoneOffset(),
  }
})

// ── data ─────────────────────────────────────────────────────────────────────
const stats = ref<StatsResult | null>(null)
const loading = ref(false)
const error = ref<string | null>(null)

// Quick filter changes overlap: only the newest request may land.
const latestLoad = createLatestRead()

async function load() {
  const isLatest = latestLoad.begin('stats')
  loading.value = true
  error.value = null
  try {
    const res = await getUsageStats(currentFilter.value)
    if (isLatest()) stats.value = res
  } catch (e) {
    if (!isLatest()) return
    // The old numbers belong to the previous filter: show the error alone.
    stats.value = null
    error.value = errorText(e, t)
  } finally {
    if (isLatest()) loading.value = false
  }
}

watch(currentFilter, load, { deep: true })

onMounted(async () => {
  if (props.windowed) {
    unlistenTab = await listen<unknown>(STATS_WINDOW_OPEN_TAB, (e) => {
      const open = statsOpenFromPayload(e.payload)
      if (!open) return
      windowTab.value = open.tab
      if (open.tab !== 'sessions') return
      windowProject.value = open.project
      windowOpens.value++
    })
  }
  if (projectsStore.projects.length === 0) await projectsStore.fetchProjects()
  if (accountsStore.accounts.length === 0) await accountsStore.fetch()
  now.value = Date.now()
  stopClock = visibleInterval(() => { now.value = Date.now() }, 30_000)
  await Promise.all([load(), refreshPlanUsage(), refreshPlanUsageCodex()])
  unlistenPlanUsage = await listen<{ provider?: string }>('plan_usage_updated', (e) => {
    if (e.payload?.provider === 'codex') {
      refreshPlanUsageCodex().catch(() => {})
    } else {
      refreshPlanUsage().catch(() => {})
    }
  })
})

onUnmounted(() => {
  stopClock?.()
  if (unlistenPlanUsage) unlistenPlanUsage()
  if (unlistenTab) unlistenTab()
})

// ── formatting ────────────────────────────────────────────────────────────────
function fmtNum(n: number): string {
  return n.toLocaleString('en-US')
}
function fmtCompact(n: number): string {
  if (n >= 1_000_000) return (n / 1_000_000).toFixed(2) + 'M'
  if (n >= 1_000) return (n / 1_000).toFixed(1) + 'k'
  return String(n)
}
function fmtCost(n: number): string {
  if (n === 0) return '$0'
  if (n < 0.01) return '$' + n.toFixed(4)
  return '$' + n.toFixed(2)
}

const hasData = computed(() => (stats.value?.summary.total_turns ?? 0) > 0)

// ── chart palette ────────────────────────────────────────────────────────────
// Series colours are fixed (the design system's allowed exception); axis and
// legend text is UI text, so it follows the theme tokens and the app text size.
const INDIGO = '#6366f1'
const AMBER = '#f59e0b'
const PALETTE = ['#6366f1', '#22c55e', '#f59e0b', '#ec4899', '#06b6d4', '#a855f7', '#ef4444', '#14b8a6']

const chartTheme = useChartTheme()

// Daily tokens (bars) + cost (line, right axis).
// Typed `any` because this is a mixed bar/line dataset, which doesn't fit
// vue-chartjs's `ChartData<'bar'>` prop type.
// eslint-disable-next-line @typescript-eslint/no-explicit-any
const dailyChartData = computed((): any => {
  const d = stats.value?.daily ?? []
  return {
    labels: d.map((p) => p.date.slice(5)), // MM-DD
    datasets: [
      {
        type: 'bar' as const,
        label: t('stats.charts.tokens'),
        data: d.map((p) => p.tokens),
        backgroundColor: 'rgba(99,102,241,0.55)',
        borderColor: INDIGO,
        borderWidth: 1,
        borderRadius: 3,
        yAxisID: 'y',
        order: 2,
      },
      {
        type: 'line' as const,
        label: t('stats.charts.cost'),
        data: d.map((p) => p.cost),
        borderColor: AMBER,
        backgroundColor: AMBER,
        borderWidth: 2,
        pointRadius: 2,
        tension: 0.3,
        yAxisID: 'y1',
        order: 1,
      },
    ],
  }
})

function describeDay(i: number): string {
  const p = stats.value?.daily[i]
  return p ? t('stats.charts.dailySpoken', { date: p.date, tokens: fmtNum(p.tokens), cost: fmtCost(p.cost) }) : ''
}

const dailyChartOptions = computed(() => {
  const c = chartTheme.value
  const font = { size: c.fontSize }
  return {
    responsive: true,
    maintainAspectRatio: false,
    interaction: { mode: 'index' as const, intersect: false },
    plugins: {
      legend: { labels: { color: c.tick, boxWidth: 12, font } },
    },
    scales: {
      x: { grid: { color: c.grid }, ticks: { color: c.tick, font, maxRotation: 0, autoSkip: true } },
      y: {
        position: 'left' as const,
        grid: { color: c.grid },
        ticks: { color: c.tick, font, callback: (v: number | string) => fmtCompact(Number(v)) },
      },
      y1: {
        position: 'right' as const,
        grid: { drawOnChartArea: false },
        ticks: { color: c.warning, font, callback: (v: number | string) => '$' + Number(v).toFixed(2) },
      },
    },
  }
})

const engineChartData = computed(() => {
  const e = stats.value?.by_engine ?? []
  return {
    labels: e.map((x) => x.engine),
    datasets: [
      {
        data: e.map((x) => x.tokens),
        backgroundColor: e.map((_, i) => PALETTE[i % PALETTE.length]),
        borderWidth: 0,
      },
    ],
  }
})

const doughnutOptions = computed(() => {
  const c = chartTheme.value
  return {
    responsive: true,
    maintainAspectRatio: false,
    cutout: '62%',
    plugins: {
      legend: { position: 'bottom' as const, labels: { color: c.tick, boxWidth: 12, font: { size: c.fontSize } } },
    },
  }
})

function pct(part: number, total: number): string {
  if (!total) return '0%'
  return ((part / total) * 100).toFixed(0) + '%'
}

// ── real subscription plan usage (read live from /usage during runs) ────────────
// The budget store only holds the single guardrail verdict, so Stats fetches the
// raw `/usage` snapshot itself for the detailed breakdown below.
interface PlanWindowData { utilization: number | null; resets_at: string | null }
interface PlanUsageData {
  subscription_type: string | null
  rate_limits_available: boolean
  windows: Record<'five_hour' | 'seven_day' | 'seven_day_opus' | 'seven_day_sonnet', PlanWindowData>
}
const planUsage = ref<PlanUsageData | null>(null)
// With managed accounts each one keeps its own snapshot, keyed by account id.
const planUsageByAccount = ref<Record<string, PlanUsageData | null>>({})
const planUsageCodex = ref<PlanUsageData | null>(null)
const now = ref(Date.now())
let unlistenPlanUsage: UnlistenFn | null = null
let stopClock: (() => void) | null = null

async function refreshPlanUsage() {
  if (!hasAccounts.value) {
    planUsage.value = await invoke<PlanUsageData | null>('get_plan_usage')
    return
  }
  const entries = await Promise.all(accountsStore.accounts.map(async (a) =>
    [a.id, await invoke<PlanUsageData | null>('get_plan_usage', { accountId: a.id })] as const))
  planUsageByAccount.value = Object.fromEntries(entries)
}
async function refreshPlanUsageCodex() {
  planUsageCodex.value = await invoke<PlanUsageData | null>('get_plan_usage_codex')
}

const PLAN_WINDOWS: { key: 'five_hour' | 'seven_day' | 'seven_day_opus' | 'seven_day_sonnet'; label: string }[] = [
  { key: 'five_hour', label: t('stats.plan.windowFiveHour') },
  { key: 'seven_day', label: t('stats.plan.windowSevenDay') },
  { key: 'seven_day_opus', label: t('stats.plan.windowSevenDayOpus') },
  { key: 'seven_day_sonnet', label: t('stats.plan.windowSevenDaySonnet') },
]
function planRowsFor(u: PlanUsageData | null, windows: typeof PLAN_WINDOWS) {
  if (!u || !u.rate_limits_available) return []
  return windows.map((w) => {
    const win = u.windows[w.key]
    return {
      label: w.label,
      utilization: win?.utilization ?? null,
      resets_at: win?.resets_at ?? null,
    }
  }).filter((r) => r.utilization != null)
}
// The i18n pieces are the sentence around the bold "real" and the slash command.
const claudePlanHint = computed(() =>
  `${t('stats.plan.claudeDescPrefix')} ${t('stats.plan.real')} ${t('stats.plan.claudeDescSuffix')} /usage ${t('stats.plan.claudeDescEnd')}`,
)
const codexPlanHint = computed(() =>
  `${t('stats.plan.codexDescPrefix')} ${t('stats.plan.real')} ${t('stats.plan.codexDescSuffix')} /status${t('stats.plan.codexDescEnd')}`,
)

// One block per managed account in the store's fixed order (the default only gets a ★,
// so an auto-balance switch does not move blocks); a single unlabeled block otherwise.
const claudePlanGroups = computed(() => {
  if (!hasAccounts.value) {
    return [{ key: 'global', label: null as string | null, isDefault: false, usage: planUsage.value, rows: planRowsFor(planUsage.value, PLAN_WINDOWS) }]
  }
  return accountsStore.accounts.map((a) => {
    const usage = planUsageByAccount.value[a.id] ?? null
    return { key: a.id, label: a.label as string | null, isDefault: a.is_default, usage, rows: planRowsFor(usage, PLAN_WINDOWS) }
  })
})
// Codex only reports two windows: rolling 5h + weekly (no per-model split).
const CODEX_PLAN_WINDOWS: typeof PLAN_WINDOWS = [
  { key: 'five_hour', label: t('stats.plan.windowFiveHour') },
  { key: 'seven_day', label: t('stats.plan.windowCodexWeek') },
]
const planRowsCodex = computed(() => planRowsFor(planUsageCodex.value, CODEX_PLAN_WINDOWS))
function planResetText(iso: string | null): string {
  if (!iso) return ''
  const ms = new Date(iso).getTime() - now.value
  if (ms <= 0) return t('stats.plan.resetsSoon')
  const totalMinutes = Math.max(1, Math.ceil(ms / 60_000))
  const days = Math.floor(totalMinutes / 1440)
  const hours = Math.floor((totalMinutes % 1440) / 60)
  const minutes = totalMinutes % 60
  if (days > 0) return hours > 0 ? t('stats.plan.resetsInDaysHours', { days, hours }) : t('stats.plan.resetsInDays', { days })
  if (hours > 0) return minutes > 0 ? t('stats.plan.resetsInHoursMinutes', { hours, minutes }) : t('stats.plan.resetsInHours', { hours })
  return t('stats.plan.resetsInMinutes', { minutes })
}

// ── actions: backfill + reset ──────────────────────────────────────────────────
const backfilling = ref(false)
const actionMsg = ref<string | null>(null)

async function doBackfill() {
  backfilling.value = true
  actionMsg.value = null
  try {
    const r = await backfillUsage()
    actionMsg.value = t('stats.action.backfilled', { inserted: r.inserted, scanned: r.runs_scanned })
    await load()
  } catch (e) {
    actionMsg.value = t('stats.action.backfillFailed', { error: errorText(e, t) })
  } finally {
    backfilling.value = false
  }
}

const showReset = ref(false)
const resetConfirm = ref('')
const resetting = ref(false)

function openReset() {
  resetConfirm.value = ''
  showReset.value = true
}

async function doReset() {
  if (resetConfirm.value !== 'RESET') return
  if (resetting.value) return
  resetting.value = true
  try {
    const r = await resetUsageStats()
    actionMsg.value = t('stats.action.resetDone', { runs: r.runs_deleted, usage: r.usage_cleared })
    showReset.value = false
    await load()
  } catch (e) {
    actionMsg.value = t('stats.action.resetFailed', { error: errorText(e, t) })
  } finally {
    resetting.value = false
  }
}
</script>

<template>
  <div class="flex flex-col h-full">
    <!-- Header -->
    <PageHeader :title="t('stats.title')">
      <template #actions>
        <!-- Usage actions: their message shows in the Usage tab. -->
        <template v-if="tab === 'usage'">
          <Button
            variant="outline"
            :disabled="backfilling"
            :title="t('stats.backfillTitle')"
            @click="doBackfill"
          >
            <Spinner v-if="backfilling" size="sm" />
            <RefreshCw v-else class="h-3.5 w-3.5" />
            {{ t('stats.backfill') }}
          </Button>
          <Button
            variant="destructive"
            :title="t('stats.resetTitle')"
            @click="openReset"
          >
            <Trash2 class="h-3.5 w-3.5" />
            {{ t('stats.reset') }}
          </Button>
        </template>
        <MergeBackButton v-if="windowed" screen="stats" :path="mergePath" />
        <DetachButton v-else :target="detachTarget" />
      </template>
    </PageHeader>
    <!-- eslint-disable-next-line vuejs-accessibility/interactive-supports-focus -- the tabs are the focus stops (roving tabindex); a focusable tablist would add a second Tab stop -->
    <div class="flex shrink-0 gap-1 bg-card px-4" role="tablist" @keydown="onTablistKeydown">
      <button
        v-for="x in tabs"
        :id="`stats-tab-${x.id}`"
        :key="x.id"
        type="button"
        role="tab"
        :aria-selected="tab === x.id"
        :aria-controls="tab === x.id ? 'stats-panel' : undefined"
        :tabindex="tab === x.id ? 0 : -1"
        class="-mb-px flex h-9 cursor-pointer items-center gap-1.5 border-b-2 px-2.5 text-sm font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :class="tab === x.id
          ? 'border-primary text-foreground'
          : 'border-transparent text-muted-foreground hover:text-foreground'"
        @click="selectTab(x.id)"
      >
        {{ x.label }}
      </button>
    </div>

    <!-- Body -->
    <div id="stats-panel" role="tabpanel" :aria-labelledby="`stats-tab-${tab}`" class="flex-1 overflow-auto p-6 space-y-5">
      <!-- Storage and Sessions keep their scan across tab switches; each mounts on first visit, so Usage never waits for it. -->
      <KeepAlive>
        <StorageTab v-if="tab === 'storage'" />
        <SessionsTab v-else-if="tab === 'sessions'" :project-id="sessionsProject" :open-key="sessionsOpen" />
      </KeepAlive>

      <template v-if="tab === 'usage'">
        <!-- Filters -->
        <div class="flex flex-wrap items-center gap-2">
          <AppSelect v-model="range" :aria-label="t('stats.filterLabel.range')" :options="RANGE_OPTIONS" class="w-[150px]" />
          <AppSelect v-model="engine" :aria-label="t('stats.filterLabel.engine')" :options="engineOptions" class="w-[150px]" />
          <AppSelect v-model="projectId" :aria-label="t('stats.filterLabel.project')" :options="projectOptions" class="w-[150px]" />
          <AppSelect v-if="hasAccounts" v-model="accountId" :aria-label="t('stats.filterLabel.account')" :options="accountOptions" class="w-[150px]" />
          <span v-if="loading" class="flex items-center gap-1.5 text-xs text-muted-foreground">
            <Spinner size="sm" /> {{ t('common.loading') }}
          </span>
        </div>

        <p v-if="actionMsg" class="text-xs text-muted-foreground">{{ actionMsg }}</p>
        <Banner v-if="error" tone="destructive" live>{{ error }}
          <template #actions><Button variant="outline" size="xs" :disabled="loading" @click="load">{{ t('common.retry') }}</Button></template>
        </Banner>

        <!-- Real subscription plan usage (independent of token stats) -->
        <div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
          <!-- Claude subscription plan usage (from /usage) -->
          <Card body-class="px-4 py-3.5 space-y-3">
            <div>
              <h2 class="flex items-center gap-1.5 text-md font-semibold text-foreground">
                <Gauge class="h-3.5 w-3.5" /> {{ t('stats.plan.claudeTitle') }}
                <InfoTip :text="claudePlanHint" />
              </h2>
            </div>
            <div v-for="g in claudePlanGroups" :key="g.key" class="space-y-2">
              <p v-if="g.label" class="flex items-center gap-1.5 text-2xs font-semibold">
                {{ g.label }}
                <span
                  v-if="g.isDefault"
                  class="inline-flex shrink-0"
                  role="img"
                  :title="t('stats.account.default')"
                  :aria-label="t('stats.account.default')"
                >
                  <Star class="h-3 w-3 fill-primary text-primary" />
                </span>
              </p>
              <div v-if="g.rows.length" class="space-y-2">
                <div v-for="row in g.rows" :key="row.label" class="space-y-1">
                  <div class="flex items-baseline justify-between text-2xs">
                    <span class="font-medium">{{ row.label }}</span>
                    <span class="font-mono text-muted-foreground">
                      {{ Math.round(row.utilization!) }}%
                      <span v-if="planResetText(row.resets_at)"> · {{ planResetText(row.resets_at) }}</span>
                    </span>
                  </div>
                  <div class="h-1.5 w-full overflow-hidden rounded-full bg-muted">
                    <div
                      class="h-full rounded-full transition-all"
                      :class="row.utilization! >= 100 ? 'bg-destructive' : row.utilization! >= 80 ? 'bg-warning' : 'bg-info'"
                      :style="{ width: Math.min(100, Math.round(row.utilization!)) + '%' }"
                    />
                  </div>
                </div>
                <p v-if="g.usage?.subscription_type" class="text-2xs text-muted-foreground">
                  {{ t('stats.plan.label') }} <b class="capitalize">{{ g.usage.subscription_type }}</b>
                </p>
              </div>
              <p v-else class="text-2xs text-muted-foreground italic">
                {{ g.label ? t('stats.plan.emptyAccount') : t('stats.plan.empty') }}
              </p>
            </div>
          </Card>

          <!-- Codex subscription plan usage (from account/rateLimits) -->
          <Card body-class="px-4 py-3.5 space-y-3">
            <div>
              <h2 class="flex items-center gap-1.5 text-md font-semibold text-foreground">
                <Gauge class="h-3.5 w-3.5" /> {{ t('stats.plan.codexTitle') }}
                <InfoTip :text="codexPlanHint" />
              </h2>
            </div>
            <div v-if="planRowsCodex.length" class="space-y-2">
              <div v-for="row in planRowsCodex" :key="row.label" class="space-y-1">
                <div class="flex items-baseline justify-between text-2xs">
                  <span class="font-medium">{{ row.label }}</span>
                  <span class="font-mono text-muted-foreground">
                    {{ Math.round(row.utilization!) }}%
                    <span v-if="planResetText(row.resets_at)"> · {{ planResetText(row.resets_at) }}</span>
                  </span>
                </div>
                <div class="h-1.5 w-full overflow-hidden rounded-full bg-muted">
                  <div
                    class="h-full rounded-full transition-all"
                    :class="row.utilization! >= 100 ? 'bg-destructive' : row.utilization! >= 80 ? 'bg-warning' : 'bg-info'"
                    :style="{ width: Math.min(100, Math.round(row.utilization!)) + '%' }"
                  />
                </div>
              </div>
              <p v-if="planUsageCodex?.subscription_type" class="text-2xs text-muted-foreground">
                {{ t('stats.plan.label') }} <b class="capitalize">{{ planUsageCodex.subscription_type }}</b>
              </p>
            </div>
            <p v-else class="text-2xs text-muted-foreground italic">
              {{ t('stats.plan.emptyCodex') }}
            </p>
          </Card>
        </div>

        <!-- Empty state -->
        <div
          v-if="!loading && !hasData && !error"
          class="flex flex-col items-center justify-center py-20 text-center"
        >
          <Coins class="h-8 w-8 text-muted-foreground/40 mb-3" />
          <p class="text-sm text-muted-foreground">{{ t('stats.empty.title') }}</p>
          <p class="text-xs text-muted-foreground mt-1">
            {{ t('stats.empty.hint') }}
          </p>
        </div>

        <template v-if="hasData && stats">
          <!-- Summary cards -->
          <div class="grid grid-cols-2 lg:grid-cols-4 gap-3">
            <Card body-class="px-3.5 py-3">
              <div class="flex items-center gap-1.5 text-xs text-muted-foreground mb-1">
                <Coins class="h-3.5 w-3.5" /> {{ t('stats.summary.totalTokens') }}
              </div>
              <p class="text-stat font-semibold tabular-nums">{{ fmtNum(stats.summary.total_tokens) }}</p>
              <p class="text-2xs text-muted-foreground mt-1">
                {{ t('stats.summary.tokensBreakdown', { input: fmtCompact(stats.summary.total_input), output: fmtCompact(stats.summary.total_output), cache: fmtCompact(stats.summary.total_cache) }) }}
              </p>
            </Card>
            <Card body-class="px-3.5 py-3">
              <div class="flex items-center gap-1.5 text-xs text-muted-foreground mb-1">
                <DollarSign class="h-3.5 w-3.5" /> {{ t('stats.summary.estCost') }}
                <span :title="t('stats.summary.estCostTooltip')">
                  <Info class="h-3 w-3 text-muted-foreground/50" />
                </span>
              </div>
              <p class="text-stat font-semibold tabular-nums">{{ fmtCost(stats.summary.total_cost) }}</p>
              <p class="text-2xs text-muted-foreground mt-1">
                {{ t('stats.summary.estimated', { cost: fmtCost(stats.summary.estimated_cost) }) }}
              </p>
            </Card>
            <Card body-class="px-3.5 py-3">
              <div class="flex items-center gap-1.5 text-xs text-muted-foreground mb-1">
                <Play class="h-3.5 w-3.5" /> {{ t('stats.summary.runs') }}
              </div>
              <p class="text-stat font-semibold tabular-nums">{{ fmtNum(stats.summary.total_runs) }}</p>
            </Card>
            <Card body-class="px-3.5 py-3">
              <div class="flex items-center gap-1.5 text-xs text-muted-foreground mb-1">
                <Repeat class="h-3.5 w-3.5" /> {{ t('stats.summary.turns') }}
              </div>
              <p class="text-stat font-semibold tabular-nums">{{ fmtNum(stats.summary.total_turns) }}</p>
            </Card>
          </div>

          <!-- Daily chart -->
          <Card body-class="p-4">
            <h2 class="text-xs font-medium text-muted-foreground mb-3">{{ t('stats.charts.dailyTitle') }}</h2>
            <div class="h-64">
              <KeyboardChart
                :data="dailyChartData"
                :options="dailyChartOptions"
                :describe="describeDay"
                :label="t('stats.charts.dailyAria')"
              />
            </div>
          </Card>

          <!-- Engine + project breakdown -->
          <div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
            <Card body-class="p-4">
              <h2 class="text-xs font-medium text-muted-foreground mb-3">{{ t('stats.charts.byEngine') }}</h2>
              <div class="h-52">
                <Doughnut :data="engineChartData" :options="doughnutOptions" />
              </div>
              <div class="mt-3 overflow-x-auto">
                <table class="data-table w-full text-xs">
                  <tbody>
                    <tr v-for="(e, i) in stats.by_engine" :key="e.engine">
                      <td class="py-1.5">
                        <span class="inline-block h-2.5 w-2.5 rounded-sm mr-1.5 align-middle"
                          :style="{ background: PALETTE[i % PALETTE.length] }" />
                        {{ e.engine }}
                      </td>
                      <td class="py-1.5 text-right tabular-nums">{{ fmtNum(e.tokens) }}</td>
                      <td class="py-1.5 text-right tabular-nums text-muted-foreground">{{ fmtCost(e.cost) }}</td>
                    </tr>
                  </tbody>
                </table>
              </div>
            </Card>

            <Card body-class="p-4">
              <h2 class="text-xs font-medium text-muted-foreground mb-3">{{ t('stats.charts.byProject') }}</h2>
              <div class="overflow-x-auto">
                <table class="data-table w-full text-xs">
                  <thead>
                    <tr class="text-muted-foreground text-left">
                      <th class="font-normal">{{ t('stats.table.project') }}</th>
                      <th class="font-normal text-right">{{ t('stats.table.tokens') }}</th>
                      <th class="font-normal text-right">{{ t('stats.table.cost') }}</th>
                      <th class="font-normal text-right">{{ t('stats.table.percent') }}</th>
                    </tr>
                  </thead>
                  <tbody>
                    <tr v-for="p in stats.by_project" :key="p.project_id ?? 'none'">
                      <td class="py-1.5 truncate max-w-[160px]">{{ p.project_name ?? t('stats.table.deletedProject') }}</td>
                      <td class="py-1.5 text-right tabular-nums">{{ fmtNum(p.tokens) }}</td>
                      <td class="py-1.5 text-right tabular-nums text-muted-foreground">{{ fmtCost(p.cost) }}</td>
                      <td class="py-1.5 text-right tabular-nums text-muted-foreground">
                        {{ pct(p.tokens, stats.summary.total_tokens) }}
                      </td>
                    </tr>
                  </tbody>
                </table>
              </div>
            </Card>
          </div>

          <!-- By Claude account -->
          <Card v-if="hasAccounts && stats.by_account.length" body-class="p-4">
            <h2 class="text-xs font-medium text-muted-foreground mb-3">{{ t('stats.table.byAccount') }}</h2>
            <div class="overflow-x-auto">
              <table class="data-table w-full text-xs">
                <thead>
                  <tr class="text-muted-foreground text-left">
                    <th class="font-normal">{{ t('stats.table.account') }}</th>
                    <th class="font-normal text-right">{{ t('stats.table.tokens') }}</th>
                    <th class="font-normal text-right">{{ t('stats.table.cost') }}</th>
                    <th class="font-normal text-right">{{ t('stats.table.runs') }}</th>
                    <th class="font-normal text-right">{{ t('stats.table.percent') }}</th>
                  </tr>
                </thead>
                <tbody>
                  <tr v-for="a in stats.by_account" :key="`${a.engine}:${a.account_id ?? 'none'}`">
                    <td class="py-1.5 truncate max-w-[200px]">{{ accountName(a) }}
                      <span v-if="a.engine === 'codex' && a.account_id" class="ml-1 text-muted-foreground">{{ t('stats.account.codexTag') }}</span>
                    </td>
                    <td class="py-1.5 text-right tabular-nums">{{ fmtNum(a.tokens) }}</td>
                    <td class="py-1.5 text-right tabular-nums text-muted-foreground">{{ fmtCost(a.cost) }}</td>
                    <td class="py-1.5 text-right tabular-nums text-muted-foreground">{{ fmtNum(a.runs) }}</td>
                    <td class="py-1.5 text-right tabular-nums text-muted-foreground">
                      {{ pct(a.tokens, stats.summary.total_tokens) }}
                    </td>
                  </tr>
                </tbody>
              </table>
            </div>
          </Card>

          <!-- By model -->
          <Card body-class="p-4">
            <h2 class="text-xs font-medium text-muted-foreground mb-3">{{ t('stats.table.byModel') }}</h2>
            <div class="overflow-x-auto">
              <table class="data-table w-full text-xs">
                <thead>
                  <tr class="text-muted-foreground text-left">
                    <th class="font-normal">{{ t('stats.table.model') }}</th>
                    <th class="font-normal text-right">{{ t('stats.table.tokens') }}</th>
                    <th class="font-normal text-right">{{ t('stats.table.cost') }}</th>
                    <th class="font-normal text-right">{{ t('stats.table.runs') }}</th>
                  </tr>
                </thead>
                <tbody>
                  <tr v-for="m in stats.by_model" :key="m.model ?? 'unknown'">
                    <td class="py-1.5 font-mono">{{ m.model ?? t('stats.table.unknownModel') }}</td>
                    <td class="py-1.5 text-right tabular-nums">{{ fmtNum(m.tokens) }}</td>
                    <td class="py-1.5 text-right tabular-nums text-muted-foreground">{{ fmtCost(m.cost) }}</td>
                    <td class="py-1.5 text-right tabular-nums text-muted-foreground">{{ fmtNum(m.runs) }}</td>
                  </tr>
                </tbody>
              </table>
            </div>
          </Card>
        </template>
      </template>
    </div>

    <!-- Reset confirm modal -->
    <Modal :open="showReset" :title="t('stats.resetModal.title')" size="sm" @close="showReset = false">
      <div class="px-4 py-4">
        <p class="text-xs text-muted-foreground leading-relaxed mb-1">
          {{ t('stats.resetModal.line1') }}
        </p>
        <p class="text-xs text-destructive mb-4">{{ t('stats.resetModal.irreversible') }}</p>
        <label for="stats-reset-confirm" class="block text-xs text-muted-foreground">
          <span class="block mb-1.5">{{ t('stats.resetModal.typeToConfirm', { word: 'RESET' }) }}</span>
          <Input
            id="stats-reset-confirm"
            v-model="resetConfirm"
            type="text"
            size="sm"
            placeholder="RESET"
            @keydown.enter="enterUnlessIme($event, doReset)"
          />
        </label>
      </div>
      <template #footer>
        <Button
          variant="outline"
          @click="showReset = false"
        >
          {{ t('common.cancel') }}
        </Button>
        <Button
          variant="destructive"
          :disabled="resetConfirm !== 'RESET' || resetting"
          @click="doReset"
        >
          <Spinner v-if="resetting" size="sm" />
          <Trash2 v-else class="h-3.5 w-3.5" />
          {{ t('stats.resetModal.resetEverything') }}
        </Button>
      </template>
    </Modal>
  </div>
</template>
