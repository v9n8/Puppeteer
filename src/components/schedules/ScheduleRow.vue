<script setup lang="ts">
// One schedule in the list: its switch, a button that opens it in the drawer (name,
// badges, Project, timing, "next: in …", prompt), the first pin check finding with "Update"
// (opens the drawer at "Runs with"), "Blocked by the previous Session" with a link to it,
// how its last run ended with a link to its session, and "Test run now". Editing and
// deleting live in the drawer.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { Play } from 'lucide-vue-next'
import { Badge, Button, Spinner, ToggleSwitch } from '@/components/ui'
import { formatDateTime } from '@/lib/dateFormat'
import { backendErrorText } from '@/lib/backendError'
import { lastRunChip } from '@/lib/scheduleLastRun'
import { canRunNow, hasTimeLeft, pausedByFailures, timingText, type Schedule } from '@/lib/schedules'
import { canToggle, modeRisk, nextRunIn, type ScheduleSection } from '@/lib/scheduleView'
import { issueView } from '@/lib/scheduleRunWith'
import { useLiveRunsStore } from '@/stores/liveRuns'

const props = defineProps<{
  schedule: Schedule
  projectName: string
  selected: boolean
  toggling: boolean
  running: boolean
  now: number
}>()
const emit = defineEmits<{
  open: [section?: ScheduleSection]
  toggle: []
  'run-now': []
  'show-errors': []
}>()

const { t, locale } = useI18n()
const router = useRouter()
const liveRuns = useLiveRunsStore()

const MODE_TONE = { neutral: 'neutral', warning: 'warning', danger: 'error' } as const
const NEXT_KEY = {
  due: 'schedules.list.nextDue',
  minutes: 'schedules.list.nextMinutes',
  hours: 'schedules.list.nextHours',
  days: 'schedules.list.nextDays',
} as const

/** The switch's name says what a press does; a passed one-time schedule's says why it is locked. */
const toggleLabel = computed(() => {
  const s = props.schedule
  if (!s.enabled && s.timing?.kind === 'once' && !hasTimeLeft(s)) return t('errors.scheduleNoTimeLeft')
  return t(s.enabled ? 'schedules.toggle.off' : 'schedules.toggle.on')
})

const next = computed(() => {
  const n = nextRunIn(props.schedule.next_run_at, props.schedule.enabled, props.now)
  if (!n) return null
  return t(NEXT_KEY[n.key], { n: n.n, at: n.at })
})

/** How the last run ended. `sessions.get` only peeks: `get` would touch the transcript LRU. */
const chip = computed(() => {
  const run = props.schedule.last_run
  const pendingPermissions = run ? liveRuns.sessions.get(run.run_id)?.permissionQueue.length : undefined
  return lastRunChip(run, { pendingPermissions, now: props.now })
})

/**
 * The last slot's status, time and message. With a chip it shows only when the slot opened no
 * session (skipped, failed to start): the chip then describes an older run.
 */
const lastResult = computed(() => {
  const s = props.schedule
  if (!s.last_status || (chip.value && s.last_status === 'started')) return null
  const base = t(`schedules.last.${s.last_status}`, { at: s.last_run_at ? formatDateTime(s.last_run_at) : '—' })
  return {
    text: s.last_message ? `${base} — ${backendErrorText(s.last_message, t)}` : base,
    tone: s.last_status === 'error' ? 'text-destructive' : 'text-muted-foreground',
  }
})

/** The first finding (the backend puts errors first) and how many more. */
const issue = computed(() => {
  const list = props.schedule.issues ?? []
  if (!list.length) return null
  const v = issueView(list[0])
  return { text: t(v.chip.key, v.chip.params), tone: v.tone === 'destructive' ? ('error' as const) : ('warning' as const), more: list.length - 1 }
})

const runNowTitle = computed(() => (props.schedule.proposed ? t('schedules.runNow.lockedProposed') : t('schedules.runNow.title')))

function openRun(runId: string | null) {
  if (runId) void router.push(`/projects/${props.schedule.project_id}/run/${runId}`)
}
</script>

<template>
  <div class="flex items-start gap-3 px-3.5 py-3 text-xs transition-colors" :class="selected ? 'bg-accent' : 'hover:bg-accent/50'">
    <ToggleSwitch
      class="mt-0.5"
      :checked="schedule.enabled"
      :disabled="!canToggle(schedule)"
      :loading="toggling"
      :label="toggleLabel"
      @toggle="emit('toggle')"
    />
    <div class="min-w-0 flex-1 space-y-0.5">
      <button
        :id="`schedule-row-${schedule.id}`"
        type="button"
        class="block w-full min-w-0 cursor-pointer space-y-0.5 rounded-sm text-left focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
        :aria-current="selected || undefined"
        @click="emit('open')"
      >
        <span class="flex flex-wrap items-center gap-2">
          <span class="min-w-0 max-w-full truncate font-semibold">{{ schedule.name }}</span>
          <Badge v-if="schedule.proposed" tone="warning" size="xs">{{ t('schedules.proposed') }}</Badge>
          <Badge v-if="pausedByFailures(schedule)" tone="warning" size="xs">{{ t('schedules.pausedRepeatedFailures') }}</Badge>
          <Badge size="xs" :tone="MODE_TONE[modeRisk(schedule.permission_mode)]">{{ t(`schedules.mode.${schedule.permission_mode}`) }}</Badge>
          <span class="text-2xs text-muted-foreground">{{ projectName }}</span>
        </span>
        <span class="block text-2xs text-muted-foreground">
          {{ timingText(schedule.timing, t, locale) }}<template v-if="next"> · {{ next }}</template>
        </span>
        <span class="line-clamp-2 block text-2xs text-muted-foreground">{{ schedule.prompt }}</span>
        <span v-if="schedule.proposed" class="block text-2xs text-warning">{{ t('schedules.proposedHint') }}</span>
      </button>
      <p v-if="issue" class="flex min-w-0 flex-wrap items-center gap-1 text-2xs">
        <Badge size="xs" :tone="issue.tone" class="min-w-0 max-w-full" :title="issue.text"><span class="min-w-0 truncate">⚠ {{ issue.text }}</span></Badge>
        <Badge v-if="issue.more" size="xs">{{ t('schedules.issues.more', { n: issue.more }) }}</Badge>
        <Button variant="outline" size="xs" :aria-label="t('schedules.issues.updateLabel', { name: schedule.name })" @click="emit('open', 'runWith')">
          {{ t('schedules.issues.update') }}
        </Button>
      </p>
      <p v-if="schedule.blocked_by_run_id" class="text-2xs">
        <Badge size="xs" tone="warning">{{ t('schedules.issues.blocked') }}</Badge>
        <button
          type="button"
          class="ml-1 inline-flex min-h-7 items-center px-1 underline hover:text-foreground"
          :title="t('schedules.issues.openBlocking')"
          :aria-label="t('schedules.issues.openBlocking')"
          @click="openRun(schedule.blocked_by_run_id)"
        >
          {{ t('schedules.openSession') }}
        </button>
      </p>
      <p v-if="chip || lastResult" class="text-2xs" :class="lastResult?.tone ?? 'text-muted-foreground'">
        <Badge v-if="chip" size="xs" :tone="chip.tone">{{ t(`schedules.lastRun.${chip.key}`, chip.params) }}</Badge>
        <span v-if="chip && !lastResult && schedule.last_run_at" class="ml-1">· {{ formatDateTime(schedule.last_run_at) }}</span>
        <span v-if="lastResult" :class="chip && 'ml-1'">{{ lastResult.text }}</span>
        <button v-if="schedule.last_run_id" type="button" class="ml-1 inline-flex min-h-7 items-center px-1 underline hover:text-foreground" @click="openRun(schedule.last_run_id)">
          {{ t('schedules.openSession') }}
        </button>
      </p>
      <Button v-if="pausedByFailures(schedule)" variant="outline" size="xs" :title="t('schedules.history.viewErrorsTitle')" @click="emit('show-errors')">
        {{ t('schedules.history.viewErrors') }}
      </Button>
    </div>
    <Button
      variant="ghost"
      size="icon-sm"
      :disabled="!canRunNow(schedule) || running"
      :title="runNowTitle"
      :aria-label="t('schedules.runNow.title')"
      @click="emit('run-now')"
    >
      <Spinner v-if="running" size="sm" />
      <Play v-else class="h-3.5 w-3.5" />
    </Button>
  </div>
</template>
