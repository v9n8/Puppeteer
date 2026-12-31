<script setup lang="ts">
// The remote-control audit log as readable sentences ("Someone entered a wrong
// code"), with group filter chips and a link to the session each row touched.
// It loads itself and refreshes on the remote:// events instead of polling.
// Phone commands and master-password sign-ins write a row without an event, so
// those show on the next event or Refresh. `limit` gives a compact view: the latest rows, no chips, no clear.
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { RouterLink } from 'vue-router'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { Button, Card, Badge, SegmentedControl, Spinner, type SegmentedOption } from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useConfirm } from '@/composables/useConfirm'
import { useRemoteControlStore, type AuditEntry } from '@/stores/remoteControl'
import { useRunsStore } from '@/stores/runs'
import { useProjectsStore } from '@/stores/projects'
import { AUDIT_GROUPS, auditLine, filterAudit, type AuditGroup } from '@/lib/remoteAudit'
import { resolveRunProjects } from '@/lib/runReconcile'
import { sessionPath } from '@/lib/sidebarNav'
import { formatDateTime } from '@/lib/dateFormat'
import { errorText } from '@/lib/featureGate'
import { ShieldCheck, RefreshCw, Trash2, CheckCircle2, AlertTriangle, Circle } from 'lucide-vue-next'

const props = defineProps<{ limit?: number }>()

// Same list the store's status feed listens to: each one may come with a row.
const REFRESH_EVENTS = [
  'remote://controller-requested-session',
  'remote://connection-authenticated',
  'remote://auth-failed',
  'remote://disconnected',
  'remote://session-expired',
]

const store = useRemoteControlStore()
const runs = useRunsStore()
const projects = useProjectsStore()
const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { confirm } = useConfirm()

const group = ref<AuditGroup | 'all'>('all')
const clearing = ref(false)
// Run ids already looked up; one still missing from runMeta after that is gone.
const lookedUp = ref(new Set<string>())
const lookingUp = new Set<string>()
let unlisteners: UnlistenFn[] = []
let unmounted = false

const compact = computed(() => props.limit !== undefined)
const groupOptions = computed<SegmentedOption<AuditGroup | 'all'>[]>(() => [
  { value: 'all', label: t('remote.activity.group.all') },
  ...AUDIT_GROUPS.map((g) => ({ value: g, label: t(`remote.activity.group.${g}`) })),
])

type RunCell = { to: string; title: string } | 'gone' | null

const rows = computed(() => {
  const list = compact.value
    ? store.audit.slice(0, props.limit)
    : filterAudit(store.audit, group.value === 'all' ? null : group.value)
  return list.map((entry) => ({ entry, line: auditLine(entry), time: fmtTime(entry.ts), run: runCell(entry.run_id) }))
})

function fmtTime(ts: string | null): string {
  if (!ts) return '—'
  const d = new Date(ts)
  return Number.isNaN(d.getTime()) ? ts : formatDateTime(d)
}

function runCell(runId: string | null): RunCell {
  if (!runId) return null
  const meta = runs.runMeta.get(runId)
  if (meta) {
    return { to: sessionPath({ projectId: meta.project_id, runId }), title: meta.title || t('remote.activity.runUntitled') }
  }
  return lookedUp.value.has(runId) ? 'gone' : null
}

/** Find the project of runs the sidebar has not loaded, once per run id. */
async function lookUpRuns(entries: readonly AuditEntry[]) {
  const missing = [...new Set(entries.flatMap((e) => (e.run_id ? [e.run_id] : [])))]
    .filter((id) => !runs.runMeta.has(id) && !lookedUp.value.has(id) && !lookingUp.has(id))
  if (!missing.length) return
  missing.forEach((id) => lookingUp.add(id))
  // A failed lookup marks nothing gone, so the next refresh tries again.
  let failed = false
  try {
    if (!projects.projects.length) await projects.fetchProjects()
    await resolveRunProjects(
      missing, (id) => runs.runMeta.get(id)?.project_id, projects.projects.map((p) => p.id),
      (projectId) => runs.refreshMeta(projectId).catch((e) => {
        failed = true
        console.warn('[remoteActivity] session list failed', projectId, e)
      }),
    )
  } catch (e) {
    failed = true
    console.warn('[remoteActivity] could not look up sessions', e)
  } finally {
    missing.forEach((id) => lookingUp.delete(id))
    if (!failed) lookedUp.value = new Set([...lookedUp.value, ...missing])
  }
}

async function refresh(): Promise<void> {
  const entries = await store.refreshAudit()
  void lookUpRuns(entries)
}

async function onRefresh() {
  try {
    await refresh()
  } catch (e) {
    toast.error(t('remote.settings.refreshAuditFailed', { error: errorText(e, t) }))
  }
}

async function clearAudit() {
  if (clearing.value) return
  const ok = await confirm({
    title: t('remote.settings.confirmClearAudit.title'),
    message: t('remote.settings.confirmClearAudit.message'),
    confirmLabel: t('remote.settings.confirmClearAudit.confirmLabel'),
    variant: 'destructive',
  })
  if (!ok) return
  clearing.value = true
  try {
    const removed = await store.clearAudit()
    toast.success(
      removed > 0
        ? t('remote.settings.toast.auditCleared', { count: removed })
        : t('remote.settings.toast.auditAlreadyEmpty'),
    )
  } catch (e) {
    toastError(e, { summary: t('errors.remote.auditClearFailed') })
  } finally {
    clearing.value = false
  }
}

onMounted(async () => {
  void onRefresh()
  try {
    const fns = await Promise.all(
      REFRESH_EVENTS.map((ev) => listen(ev, () => {
        refresh().catch((e) => console.warn('[remoteActivity] refresh after event failed', ev, e))
      })),
    )
    // Unmounted while the listeners were being registered.
    if (unmounted) fns.forEach((un) => un())
    else unlisteners = fns
  } catch (e) {
    console.warn('[remoteActivity] could not listen for remote events', e)
  }
})

onUnmounted(() => {
  unmounted = true
  unlisteners.forEach((un) => un())
  unlisteners = []
})
</script>

<template>
  <Card>
    <template #header>
      <ShieldCheck class="h-4 w-4 text-primary" />
      <h3 class="flex-1 text-sm font-semibold">{{ t('remote.activity.title') }}</h3>
      <div class="flex items-center gap-1">
        <Button
          variant="ghost"
          size="icon-sm"
          :title="t('common.refresh')"
          :aria-label="t('common.refresh')"
          @click="onRefresh"
        >
          <RefreshCw class="h-3.5 w-3.5" />
        </Button>
        <Button
          v-if="!compact"
          variant="destructive-ghost"
          size="icon-sm"
          :title="t('remote.settings.clearLog')"
          :aria-label="t('remote.settings.clearLog')"
          :disabled="clearing || !store.audit.length"
          @click="clearAudit"
        >
          <Spinner v-if="clearing" size="sm" />
          <Trash2 v-else class="h-3.5 w-3.5" />
        </Button>
      </div>
    </template>
    <div v-if="!compact && store.audit.length" class="border-b border-border/40 px-4 py-2">
      <SegmentedControl
        v-model="group"
        :options="groupOptions"
        :stretch="false"
        radio
        :aria-label="t('remote.activity.filterLabel')"
      />
    </div>
    <ul v-if="rows.length" class="divide-y divide-border/40" :class="!compact && 'max-h-80 overflow-auto'">
      <li v-for="{ entry, line, time, run } in rows" :key="entry.id" class="flex items-start gap-2 px-4 py-2 text-xs">
        <CheckCircle2 v-if="line.tone === 'success'" class="mt-0.5 h-3.5 w-3.5 shrink-0 text-success" aria-hidden="true" />
        <AlertTriangle v-else-if="line.tone === 'error'" class="mt-0.5 h-3.5 w-3.5 shrink-0 text-destructive" aria-hidden="true" />
        <Circle v-else class="mt-0.5 h-3.5 w-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
        <div class="min-w-0 flex-1">
          <div class="flex flex-wrap items-center gap-x-1.5 gap-y-0.5">
            <span v-if="line.textKey" class="text-foreground">{{ t(line.textKey) }}</span>
            <span v-else class="font-mono text-foreground">{{ line.text }}</span>
            <Badge v-if="line.resultKey || line.result" :tone="line.tone" size="xs">
              {{ line.resultKey ? t(line.resultKey) : line.result }}
            </Badge>
            <span v-if="line.reasonKeys.length" class="text-muted-foreground">· {{ line.reasonKeys.map((k) => t(k)).join(', ') }}</span>
            <span v-else-if="line.reason" class="font-mono text-muted-foreground">· {{ line.reason }}</span>
          </div>
          <div class="mt-0.5 flex flex-wrap items-center gap-x-1.5 text-2xs text-muted-foreground">
            <time :datetime="entry.ts">{{ time }}</time>
            <template v-if="run === 'gone'">
              <span aria-hidden="true">·</span>
              <span>{{ t('remote.activity.runGone') }}</span>
            </template>
            <template v-else-if="run">
              <span aria-hidden="true">·</span>
              <RouterLink :to="run.to" :title="t('remote.activity.openRun')" class="truncate text-primary hover:underline">
                {{ run.title }} →
              </RouterLink>
            </template>
          </div>
        </div>
      </li>
    </ul>
    <div v-else class="px-4 py-6 text-center text-xs text-muted-foreground">
      {{ store.audit.length ? t('remote.activity.emptyFiltered') : t('remote.activity.empty') }}
    </div>
  </Card>
</template>
