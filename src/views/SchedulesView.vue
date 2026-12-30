<script setup lang="ts">
// Schedules (`orchestration.schedules`): prompts sent to a new session of a project
// on a timer, only while the app is open (src-tauri/src/schedules). A schedule is
// created off; an agent's proposal (MCP `schedule_propose`) must be opened and saved
// before it can be switched on.
import { formatDateTime } from '@/lib/dateFormat'
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { CalendarClock, Pencil, Play, Plus, Trash2, RefreshCw } from 'lucide-vue-next'
import { AppSelect, Badge, Banner, BetaBadge, Button, Checkbox, EmptyState, FormField, InfoTip, Input, Modal, PageHeader, Spinner, Textarea, ToggleSwitch } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { backendErrorText } from '@/lib/backendError'
import { useToast } from '@/composables/useToast'
import { useTrashToast } from '@/composables/useTrashToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useProjectsStore } from '@/stores/projects'
import { useAppSettingsStore } from '@/stores/appSettings'
import { composerDefaults } from '@/lib/composerChips'
import { EVT_TRASH_CHANGED } from '@/lib/trash'
import { projectDefaultSelect, projectValueForPick } from '@/lib/defaultMark'
import {
  CMD_LIST_SCHEDULES,
  CMD_SAVE_SCHEDULE,
  CMD_RUN_SCHEDULE_NOW,
  CMD_SET_SCHEDULE_ENABLED,
  EVT_SCHEDULES_CHANGED,
  PERMISSION_MODES,
  TIMING_KINDS,
  canRunNow,
  emptyForm,
  pausedByFailures,
  formError,
  shownFormError,
  touchedAtOpen,
  formFromSchedule,
  inputFromForm,
  runNowToast,
  timingSummary,
  toggleWeekday,
  trashSchedule,
  type FormError,
  type RunNowOutcome,
  type Schedule,
  type ScheduleForm,
} from '@/lib/schedules'

defineOptions({ name: 'SchedulesView' })

const { t, locale } = useI18n()
// The weekday <label for> points at its Checkbox button, so the day text toggles it.
const dayIdBase = useId()
const router = useRouter()
const projects = useProjectsStore()
const appSettings = useAppSettingsStore()
const { toast } = useToast()
const { movedToTrash } = useTrashToast()
const { toastError } = useFeatureErrorToast()

const schedules = shallowRef<Schedule[]>([])
const loading = ref(false)
const error = ref<string | null>(null)
/** Ids whose switch is being written. */
const toggling = ref(new Set<string>())
/** Ids whose "Run now" is waiting for the backend. */
const running = ref(new Set<string>())

const form = ref<ScheduleForm | null>(null)
const saving = ref(false)
const formErr = ref<string | null>(null)

const projectName = (id: string) => projects.projects.find((p) => p.id === id)?.name ?? id
const projectOptions = computed(() => projects.projects.map((p) => ({ value: p.id, label: p.name })))
// A schedule runs in a project: with none, the empty list points to Projects instead of New.
const noProjects = computed(() => projects.projects.length === 0)
// No engine of its own: the run uses the project's default engine, else the
// global one; the select shows it and ★ marks it. Picking ★ keeps following
// that default when it fires; the other engine is the schedule's own.
const engineSelect = computed(() => {
  const project = projects.projects.find((p) => p.id === form.value?.project_id)
  const def = composerDefaults({ settings: appSettings.settings, project: project?.session_defaults }).engine
  return { ...projectDefaultSelect([{ value: 'claude', label: 'Claude' }, { value: 'codex', label: 'Codex' }], form.value?.engine, def), def }
})
function pickEngine(picked: string) {
  // Without the global settings the ★ engine is not known yet.
  if (!form.value || !appSettings.settings) return
  const engine = picked === 'codex' ? 'codex' : 'claude'
  form.value.engine = (projectValueForPick(engine, engineSelect.value.def) ?? '') as ScheduleForm['engine']
}
const modeOptions = computed(() => PERMISSION_MODES.map((m) => ({ value: m, label: t(`schedules.mode.${m}`) })))
const kindOptions = computed(() => TIMING_KINDS.map((k) => ({ value: k, label: t(`schedules.kind.${k}`) })))
const WEEK = [1, 2, 3, 4, 5, 6, 0]
const invalidField = computed(() => (form.value ? formError(form.value) : null))
/** Fields the user left or changed since the editor opened. */
const touched = ref(new Set<FormError>())
function touch(field: FormError) {
  if (!touched.value.has(field)) touched.value = new Set(touched.value).add(field)
}
const shownError = computed(() => shownFormError(invalidField.value, touched.value))
/** The form's one error, shown under the field it belongs to. */
function fieldError(field: FormError): string | null {
  return shownError.value === field ? t(`schedules.formError.${field}`) : null
}

async function load() {
  loading.value = true
  try {
    schedules.value = await invoke<Schedule[]>(CMD_LIST_SCHEDULES)
    error.value = null
  } catch (e) {
    error.value = errorText(e, t)
  } finally {
    loading.value = false
  }
}

let unlisten: UnlistenFn[] = []
let disposed = false
onMounted(async () => {
  if (projects.projects.length === 0) projects.fetchProjects().catch(() => {})
  void load()
  const uns = await Promise.all([
    listen(EVT_SCHEDULES_CHANGED, () => void load()),
    // A restore from the Trash brings one back.
    listen(EVT_TRASH_CHANGED, () => void load()),
  ])
  if (disposed) uns.forEach((un) => un())
  else unlisten = uns
})
onBeforeUnmount(() => {
  disposed = true
  unlisten.forEach((un) => un())
})

function dayName(day: number): string {
  // 2026-11-08 is a Sunday: day 0.
  return new Date(2026, 10, 8 + day).toLocaleDateString(locale.value, { weekday: 'short' })
}

function timingText(s: Schedule): string {
  const { key, params } = timingSummary(s.timing)
  const days = Array.isArray(params.days) ? (params.days as number[]).map(dayName).join(', ') : undefined
  return t(`schedules.timing.${key}`, { ...params, days })
}

function when(iso: string | null): string {
  return iso ? formatDateTime(iso) : '—'
}

function lastText(s: Schedule): string | null {
  if (!s.last_status) return null
  const base = t(`schedules.last.${s.last_status}`, { at: when(s.last_run_at) })
  return s.last_message ? `${base} — ${backendErrorText(s.last_message, t)}` : base
}

function openRun(s: Schedule) {
  if (s.last_run_id) void router.push(`/projects/${s.project_id}/run/${s.last_run_id}`)
}

/** Switching off is always allowed; switching on needs a reviewed, valid schedule. */
const canToggle = (s: Schedule) => s.enabled || (!s.proposed && s.timing !== null)

async function toggle(s: Schedule) {
  if (!canToggle(s) || toggling.value.has(s.id)) return
  toggling.value = new Set(toggling.value).add(s.id)
  try {
    await invoke(CMD_SET_SCHEDULE_ENABLED, { id: s.id, enabled: !s.enabled })
    await load()
  } catch (e) {
    toastError(e)
  } finally {
    const next = new Set(toggling.value)
    next.delete(s.id)
    toggling.value = next
  }
}

function runNowTitle(s: Schedule): string {
  return s.proposed ? t('schedules.runNow.lockedProposed') : t('schedules.runNow.title')
}

async function runNow(s: Schedule) {
  if (!canRunNow(s) || running.value.has(s.id)) return
  running.value = new Set(running.value).add(s.id)
  try {
    const outcome = await invoke<RunNowOutcome>(CMD_RUN_SCHEDULE_NOW, { id: s.id })
    const { variant, key } = runNowToast(outcome)
    const message = t(`schedules.runNow.${key}`, { name: s.name, project: projectName(s.project_id) })
    const action = {
      label: t('schedules.openSession'),
      run: () => void router.push(`/projects/${s.project_id}/run/${outcome.run_id}`),
    }
    if (variant === 'success') toast.success(message, 6000, action)
    else toast.error(message, 6000, action)
  } catch (e) {
    toastError(e)
  } finally {
    const next = new Set(running.value)
    next.delete(s.id)
    running.value = next
    await load()
  }
}

function openNew() {
  formErr.value = null
  touched.value = new Set()
  form.value = emptyForm(projects.projects[0]?.id ?? '')
}

function openEdit(s: Schedule) {
  formErr.value = null
  const f = formFromSchedule(s)
  // A stored value that already fails (a passed one-time slot) shows its error at once.
  touched.value = touchedAtOpen(f)
  form.value = f
}

async function save() {
  const f = form.value
  if (!f || invalidField.value || saving.value) return
  saving.value = true
  formErr.value = null
  try {
    await invoke(CMD_SAVE_SCHEDULE, { input: inputFromForm(f) })
    form.value = null
    await load()
  } catch (e) {
    formErr.value = errorText(e, t)
  } finally {
    saving.value = false
  }
}

async function remove(s: Schedule) {
  try {
    await trashSchedule({ invoke, movedToTrash }, s)
    await load()
  } catch (e) {
    toastError(e)
  }
}
</script>

<template>
  <div class="flex flex-col h-full">
    <PageHeader :title="t('schedules.title')" :count="schedules.length || null">
      <template #meta>
        <BetaBadge />
        <InfoTip :text="t('schedules.hint')" />
      </template>
      <template #actions>
        <Button variant="ghost" size="icon-xs" :disabled="loading" :title="t('schedules.refresh')" :aria-label="t('schedules.refresh')" @click="load">
          <RefreshCw class="h-3.5 w-3.5" :class="loading && 'animate-spin'" />
        </Button>
        <!-- Same title twice: the span shows it on hover while the button is disabled (no pointer
             events); the button's own is its description for screen readers and its tooltip when enabled. -->
        <span class="inline-flex" :title="noProjects ? t('schedules.needProject') : undefined">
          <Button size="xs" :disabled="noProjects" :title="noProjects ? t('schedules.needProject') : undefined" @click="openNew">
            <Plus class="h-3.5 w-3.5" />
            {{ t('schedules.new') }}
          </Button>
        </span>
      </template>
    </PageHeader>

    <div class="flex-1 overflow-auto p-6">
      <div class="max-w-4xl space-y-4">
        <Banner v-if="error" tone="destructive">
          {{ error }}
          <template #actions>
            <Button variant="outline" size="xs" :disabled="loading" @click="load">{{ t('common.retry') }}</Button>
          </template>
        </Banner>

        <EmptyState v-if="!loading && !error && schedules.length === 0" :icon="CalendarClock" :title="t(noProjects ? 'schedules.emptyNoProject' : 'schedules.empty')" :hint="t(noProjects ? 'schedules.needProject' : 'schedules.emptyHint')">
          <Button v-if="noProjects" variant="outline" size="sm" class="mt-2" @click="router.push('/projects')">{{ t('schedules.openProjects') }}</Button>
          <Button v-else size="sm" class="mt-2" @click="openNew"><Plus class="h-3.5 w-3.5" />{{ t('schedules.new') }}</Button>
        </EmptyState>

        <div v-if="schedules.length > 0" class="rounded-card border border-border bg-card">
          <div v-for="s in schedules" :key="s.id" class="flex items-start gap-3 px-3.5 py-3 text-xs">
            <ToggleSwitch
              class="mt-0.5"
              :checked="s.enabled"
              :disabled="!canToggle(s)"
              :loading="toggling.has(s.id)"
              :label="t('schedules.enabled')"
              @toggle="toggle(s)"
            />
            <div class="min-w-0 flex-1 space-y-0.5">
              <div class="flex flex-wrap items-center gap-2">
                <span class="font-semibold">{{ s.name }}</span>
                <Badge v-if="s.proposed" tone="warning" size="xs">{{ t('schedules.proposed') }}</Badge>
                <Badge v-if="pausedByFailures(s)" tone="warning" size="xs">{{ t('schedules.pausedRepeatedFailures') }}</Badge>
                <Badge size="xs">{{ t(`schedules.mode.${s.permission_mode}`) }}</Badge>
                <span class="text-2xs text-muted-foreground">{{ projectName(s.project_id) }}</span>
              </div>
              <p class="text-2xs text-muted-foreground">
                {{ timingText(s) }}<template v-if="s.enabled"> · {{ t('schedules.next', { at: when(s.next_run_at) }) }}</template>
              </p>
              <p class="line-clamp-2 text-2xs text-muted-foreground">{{ s.prompt }}</p>
              <p v-if="s.proposed" class="text-2xs text-warning">{{ t('schedules.proposedHint') }}</p>
              <p v-if="lastText(s)" class="text-2xs" :class="s.last_status === 'error' ? 'text-destructive' : 'text-muted-foreground'">
                {{ lastText(s) }}
                <button v-if="s.last_run_id" type="button" class="ml-1 inline-flex min-h-7 items-center px-1 underline hover:text-foreground" @click="openRun(s)">
                  {{ t('schedules.openSession') }}
                </button>
              </p>
            </div>
            <!-- Span title = hover while disabled; Button title = description for screen readers + tooltip when enabled. -->
            <span class="inline-flex" :title="runNowTitle(s)">
              <Button
                variant="ghost"
                size="icon-sm"
                :disabled="!canRunNow(s) || running.has(s.id)"
                :title="runNowTitle(s)"
                :aria-label="t('schedules.runNow.title')"
                @click="runNow(s)"
              >
                <Spinner v-if="running.has(s.id)" size="sm" />
                <Play v-else class="h-3.5 w-3.5" />
              </Button>
            </span>
            <Button variant="ghost" size="icon-sm" :title="t('schedules.edit')" :aria-label="t('schedules.edit')" @click="openEdit(s)">
              <Pencil class="h-3.5 w-3.5" />
            </Button>
            <Button variant="destructive-ghost" size="icon-sm" :title="t('schedules.delete')" :aria-label="t('schedules.delete')" @click="remove(s)">
              <Trash2 class="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>
      </div>
    </div>

    <Modal
      :open="form !== null"
      :title="form?.id ? t('schedules.editTitle') : t('schedules.newTitle')"
      size="lg"
      scroll-body
      :dismiss-on-overlay="false"
      @close="form = null"
    >
      <div v-if="form" class="space-y-3 p-4 text-xs">
        <FormField :label="t('schedules.field.name')" :error="fieldError('name')" @focusout="touch('name')">
          <Input v-model="form.name" size="sm" @update:model-value="touch('name')" />
        </FormField>
        <div class="grid grid-cols-3 gap-3">
          <FormField :label="t('schedules.field.project')" :error="fieldError('project')" @focusout="touch('project')">
            <AppSelect v-model="form.project_id" :options="projectOptions" @update:model-value="touch('project')" />
          </FormField>
          <FormField :label="t('schedules.field.engine')">
            <AppSelect :model-value="engineSelect.value" :options="engineSelect.options" @update:model-value="pickEngine" />
          </FormField>
          <FormField :label="t('schedules.field.mode')">
            <AppSelect v-model="form.permission_mode" :options="modeOptions" />
          </FormField>
        </div>
        <!-- Visible, not a tip: for Accept edits / Bypass it warns that nobody watches a scheduled run. -->
        <p class="text-2xs text-muted-foreground">{{ t(`schedules.modeHint.${form.permission_mode}`) }}</p>
        <FormField :label="t('schedules.field.prompt')" :error="fieldError('prompt')" @focusout="touch('prompt')">
          <Textarea v-model="form.prompt" rows="5" @update:model-value="touch('prompt')" />
        </FormField>
        <div class="flex flex-wrap items-start gap-3">
          <FormField :label="t('schedules.field.kind')">
            <AppSelect v-model="form.kind" :options="kindOptions" class="w-40" />
          </FormField>
          <FormField v-if="form.kind === 'interval'" :label="t('schedules.field.everyMinutes')" :error="fieldError('every_minutes')" @focusout="touch('every_minutes')">
            <Input
              :model-value="form.every_minutes"
              type="number"
              size="sm"
              class="w-28"
              @update:model-value="form.every_minutes = Number($event); touch('every_minutes')"
            />
          </FormField>
          <FormField v-if="form.kind === 'daily' || form.kind === 'weekly'" :label="t('schedules.field.time')" :error="fieldError('time')" @focusout="touch('time')">
            <Input v-model="form.time" type="time" size="sm" class="w-28" @update:model-value="touch('time')" />
          </FormField>
          <FormField v-if="form.kind === 'once'" :label="t('schedules.field.onceAt')" :error="fieldError('once_at') ?? fieldError('once_past')" @focusout="touch('once_at')">
            <Input v-model="form.once_at" type="datetime-local" size="sm" class="w-52" @update:model-value="touch('once_at')" />
          </FormField>
        </div>
        <FormField v-if="form.kind === 'weekly'" :label="t('schedules.field.weekdays')" :error="fieldError('weekdays')" group @focusout="touch('weekdays')">
          <div class="flex flex-wrap gap-1.5">
            <label v-for="d in WEEK" :key="d" :for="`${dayIdBase}-${d}`" class="flex items-center gap-1 rounded border border-border px-2 py-1">
              <Checkbox
                :id="`${dayIdBase}-${d}`"
                :model-value="form.weekdays.includes(d)"
                :label="dayName(d)"
                @update:model-value="form.weekdays = toggleWeekday(form.weekdays, d); touch('weekdays')"
              />
              <span aria-hidden="true">{{ dayName(d) }}</span>
            </label>
          </div>
        </FormField>
        <Banner v-if="formErr" tone="destructive" live>{{ formErr }}</Banner>
        <p class="text-2xs text-muted-foreground">{{ t('schedules.saveHint') }}</p>
      </div>
      <template #footer>
        <Button variant="ghost" @click="form = null">{{ t('schedules.cancel') }}</Button>
        <!-- Disabled until valid; the title says why, also before that field's error shows. The span
             shows it on hover while disabled (no pointer events); the button's is for screen readers. -->
        <span class="inline-flex" :title="invalidField ? t(`schedules.formError.${invalidField}`) : undefined">
          <Button :disabled="!!invalidField || saving" :title="invalidField ? t(`schedules.formError.${invalidField}`) : undefined" @click="save">{{ t('schedules.save') }}</Button>
        </span>
      </template>
    </Modal>
  </div>
</template>
