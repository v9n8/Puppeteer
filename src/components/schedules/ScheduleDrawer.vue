<script setup lang="ts">
// The schedule panel on the right of the list: the editor of one schedule, or of a new one.
// Not a modal: it sits below the page header and tabs and the list stays usable beside it,
// so leaving it with unsaved changes (Esc, X, another row, New, another screen) asks first.
// New and an agent's proposal save with "Save & enable" / "Save only"; a saved schedule
// with "Save changes", which waits for a change.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Play, X } from 'lucide-vue-next'
import { Banner, Button, Spinner } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { backendErrorText } from '@/lib/backendError'
import { isImeKey } from '@/lib/imeKey'
import { hasOpenModal } from '@/lib/modalStack'
import { composerDefaults } from '@/lib/composerChips'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { useTrashToast } from '@/composables/useTrashToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useProjectsStore } from '@/stores/projects'
import { useAppSettingsStore } from '@/stores/appSettings'
import {
  canRunNow,
  emptyForm,
  formError,
  formFromSchedule,
  shownFormError,
  touchedAtOpen,
  trashSchedule,
  type FormError,
  type Schedule,
  type ScheduleForm,
} from '@/lib/schedules'
import {
  canSubmit,
  deleteWithConfirm,
  drawerMode,
  engineToSave,
  inputToSave,
  isDirty,
  nextRunIn,
  saveAndEnable,
  saveSchedule,
  switchedOffBySave,
  type Engine,
  type ScheduleSection,
} from '@/lib/scheduleView'
import { bannerDetail, issueFieldCount, pinsForEngine, visibleIssues } from '@/lib/scheduleRunWith'
import ScheduleWhatSection from './ScheduleWhatSection.vue'
import ScheduleWhenSection from './ScheduleWhenSection.vue'
import ScheduleRunWithSection from './ScheduleRunWithSection.vue'
import SchedulePermissionSection from './SchedulePermissionSection.vue'
import ScheduleHistoryButton from './ScheduleHistoryButton.vue'

const props = defineProps<{
  /** null = a new schedule. */
  schedule: Schedule | null
  defaultProjectId: string
  focusSection?: ScheduleSection
  /** Its "Test run now" is waiting for the backend. */
  running?: boolean
}>()
const emit = defineEmits<{
  close: []
  /** `handoff`: saved but not switched on, so the drawer stays open on it. */
  saved: [s: Schedule, handoff?: boolean]
  deleted: [id: string]
  'show-history': [scheduleId: string]
  'run-now': [s: Schedule]
}>()

const { t } = useI18n()
const { confirm } = useConfirm()
const { toast } = useToast()
const { movedToTrash } = useTrashToast()
const { toastError } = useFeatureErrorToast()
const projects = useProjectsStore()
const appSettings = useAppSettingsStore()
const titleId = useId()
const heading = ref<HTMLElement | null>(null)

const cloneForm = (f: ScheduleForm): ScheduleForm => ({ ...f, weekdays: [...f.weekdays], times: [...f.times] })
const openForm = (s: Schedule | null) => (s ? formFromSchedule(s) : emptyForm(props.defaultProjectId))

const form = ref<ScheduleForm>(openForm(props.schedule))
/** What the form held when it opened or was last saved: the dirty check compares with it. */
const baseline = ref<ScheduleForm>(cloneForm(form.value))
/** Fields the user left or changed since the editor opened. */
const touched = ref<Set<FormError>>(props.schedule ? touchedAtOpen(form.value) : new Set())
const formErr = ref<string | null>(null)
/** "Save & enable" saved it but could not switch it on: shown on the saved schedule. */
const enableErr = ref<string | null>(null)
const saving = ref(false)
/** A time / date picker holds typed text it could not read; the form still has its last good value. */
const pickerInvalid = ref(false)
/** The user chose to drop the changes: the next way out does not ask again. */
let discardConfirmed = false
/** The schedule a failed "Save & enable" hands over to: it opens with `enableErr` kept. */
let handoffId: string | null = null

const mode = computed(() => drawerMode(props.schedule))
const invalidField = computed(() => formError(form.value))
const shownError = computed(() => shownFormError(invalidField.value, touched.value))
const dirty = computed(() => isDirty(form.value, baseline.value))
const canSave = computed(() => !pickerInvalid.value && canSubmit(mode.value, invalidField.value, dirty.value, saving.value, engineToSave(form.value, mode.value, defaultEngine.value)))
// No engine of its own: a run takes the project's default engine, else the global one.
const defaultEngine = computed<Engine | null>(() => {
  if (!appSettings.settings) return null
  const project = projects.projects.find((p) => p.id === form.value.project_id)
  return composerDefaults({ settings: appSettings.settings, project: project?.session_defaults }).engine === 'codex' ? 'codex' : 'claude'
})
// The engine "Runs with" shows (its lists fall back to Claude while the settings load).
const shownEngine = computed<Engine>(() => form.value.engine || defaultEngine.value || 'claude')
/** The engine the form's pins were made for. */
let pinsEngine: Engine = shownEngine.value
// With no engine picked, the shown one follows the Project and the settings. When it changes, the
// pins made for the other engine go back to following, as a radio pick does: the backend refuses them.
watch(shownEngine, (next) => {
  if (next === pinsEngine) return
  pinsEngine = next
  if (form.value.engine) return
  const p = pinsForEngine(form.value, next)
  if (Object.keys(p).length) patch(p)
})
// The pin check findings come with the list's copy (a save returns none; the reload after it brings them).
const issues = computed(() => (props.schedule ? visibleIssues(props.schedule.issues, form.value, baseline.value) : []))
const issueCount = computed(() => issueFieldCount(issues.value))
const issueDetail = computed(() => {
  const s = props.schedule
  return bannerDetail(issues.value, s ? nextRunIn(s.next_run_at, s.enabled, Date.now())?.at ?? null : null)
})
const title = computed(() => {
  if (mode.value === 'create') return t('schedules.newTitle')
  if (mode.value === 'review') return t('schedules.drawer.reviewTitle')
  return props.schedule?.name ?? ''
})

function reset(s: Schedule | null) {
  const f = openForm(s)
  form.value = f
  baseline.value = cloneForm(f)
  pinsEngine = shownEngine.value
  // A stored value that already fails (a passed one-time slot) shows its error at once.
  touched.value = s ? touchedAtOpen(f) : new Set()
  formErr.value = null
  enableErr.value = null
  discardConfirmed = false
}

function markClean() {
  baseline.value = cloneForm(form.value)
  pinsEngine = shownEngine.value
}

function patch(p: Partial<ScheduleForm>) {
  form.value = { ...form.value, ...p }
}

function touch(field: FormError) {
  if (!touched.value.has(field)) touched.value = new Set(touched.value).add(field)
}

/** On open: the asked section (scrolled to, its first field focused), else the title. */
function focusOnOpen() {
  void nextTick(() => {
    const section = props.focusSection ? document.getElementById(`schedule-section-${props.focusSection}`) : null
    section?.scrollIntoView({ block: 'start' })
    const field = section?.querySelector<HTMLElement>('input, textarea, button, [tabindex="0"]')
    ;(field ?? heading.value)?.focus()
  })
}

watch(
  () => props.schedule,
  (s, old) => {
    if (s?.id !== old?.id) {
      const kept = s && s.id === handoffId ? enableErr.value : null
      handoffId = null
      reset(s)
      enableErr.value = kept
      focusOnOpen()
    } else if (s && !dirty.value) {
      // A reload brought it again (maybe changed elsewhere): show it, unless the user is editing.
      form.value = formFromSchedule(s)
      markClean()
    }
  },
)

// The row asked for a section of the schedule already open (e.g. its engine).
watch(() => props.focusSection, focusOnOpen)

// A new form opened before the projects loaded gets its Project when they arrive.
watch(
  () => props.defaultProjectId,
  (id) => {
    if (mode.value !== 'create' || form.value.project_id) return
    form.value = { ...form.value, project_id: id }
    baseline.value = { ...baseline.value, project_id: id }
  },
)

/** True when the drawer may go: nothing unsaved, or the user drops it. */
async function confirmDiscard(): Promise<boolean> {
  if (discardConfirmed || !dirty.value) return true
  const ok = await confirm({ message: t('schedules.drawer.discardAsk'), confirmLabel: t('schedules.drawer.discard') })
  if (ok) discardConfirmed = true
  return ok
}
defineExpose({ confirmDiscard, refocus: focusOnOpen })

async function requestClose() {
  if (await confirmDiscard()) emit('close')
}

function onKeydown(e: KeyboardEvent) {
  // The Esc that cancels IME text, or one a popover or a dialog on top took, is not a close.
  if (e.key !== 'Escape' || isImeKey(e) || e.defaultPrevented || hasOpenModal()) return
  void requestClose()
}
onMounted(() => {
  window.addEventListener('keydown', onKeydown)
  focusOnOpen()
})
onBeforeUnmount(() => window.removeEventListener('keydown', onKeydown))

const input = () => inputToSave(form.value, mode.value, defaultEngine.value)

async function submitAndEnable() {
  if (!canSave.value) return
  saving.value = true
  formErr.value = null
  enableErr.value = null
  try {
    const result = await saveAndEnable({ invoke }, input())
    markClean()
    if (result.status === 'enabled') {
      toast.success(t('schedules.drawer.savedOn', { name: result.schedule.name }))
      emit('saved', result.schedule)
      emit('close')
      return
    }
    // Saved, not on: the drawer stays, now on the saved schedule, and says why.
    enableErr.value = t('schedules.drawer.enableFailed', { reason: backendErrorText(result.error, t) })
    handoffId = result.schedule.id
    emit('saved', result.schedule, true)
  } catch (e) {
    formErr.value = errorText(e, t)
  } finally {
    saving.value = false
  }
}

async function submitOnly() {
  if (!canSave.value) return
  saving.value = true
  formErr.value = null
  try {
    const saved = await saveSchedule({ invoke }, input())
    markClean()
    toast.success(t('schedules.drawer.savedOff', { name: saved.name }))
    emit('saved', saved)
    emit('close')
  } catch (e) {
    formErr.value = errorText(e, t)
  } finally {
    saving.value = false
  }
}

async function submitChanges() {
  const before = props.schedule
  if (!before || !canSave.value) return
  saving.value = true
  formErr.value = null
  try {
    const saved = await saveSchedule({ invoke }, input())
    form.value = formFromSchedule(saved)
    markClean()
    // The backend switches an enabled schedule off when its new timing has no slot left.
    if (switchedOffBySave(before, saved)) toast.error(t('schedules.drawer.switchedOff'))
    else toast.success(t('schedules.drawer.savedChanges'))
    emit('saved', saved)
  } catch (e) {
    formErr.value = errorText(e, t)
  } finally {
    saving.value = false
  }
}

async function remove() {
  const s = props.schedule
  if (!s) return
  try {
    const done = await deleteWithConfirm(
      {
        confirm: () => confirm({ message: t('schedules.drawer.deleteAsk', { name: s.name }), confirmLabel: t('schedules.delete') }),
        trash: () => trashSchedule({ invoke, movedToTrash }, s),
      },
      s,
    )
    if (!done) return
    markClean()
    emit('deleted', s.id)
  } catch (e) {
    toastError(e)
  }
}
</script>

<template>
  <aside :aria-labelledby="titleId" class="absolute inset-y-0 right-0 z-10 flex w-[520px] max-w-full flex-col border-l border-border bg-card">
    <div class="flex shrink-0 items-center gap-2 border-b border-border px-4 py-2.5">
      <h2 :id="titleId" ref="heading" tabindex="-1" class="min-w-0 flex-1 truncate text-sm font-semibold focus:outline-none">{{ title }}</h2>
      <ScheduleHistoryButton v-if="mode === 'edit' && schedule" :schedule="schedule" @click="emit('show-history', schedule.id)" />
      <Button variant="ghost" size="icon-sm" :title="t('common.close')" :aria-label="t('common.close')" @click="requestClose">
        <X class="h-3.5 w-3.5" />
      </Button>
    </div>

    <div class="min-h-0 flex-1 overflow-auto px-4 text-xs">
      <Banner v-if="enableErr" tone="destructive" live class="mt-3">{{ enableErr }}</Banner>
      <Banner v-if="formErr" tone="destructive" live class="mt-3">{{ formErr }}</Banner>
      <!-- Always rendered: a live region inserted with its text is often not announced. -->
      <div role="status">
        <Banner v-if="issueCount" :tone="issueDetail.tone" class="mt-3">
          <strong class="font-semibold">{{ t('schedules.issues.banner', { n: issueCount }, issueCount) }}</strong>
          {{ t(issueDetail.key, issueDetail.params) }}
        </Banner>
      </div>
      <ScheduleWhatSection :form="form" :shown-error="shownError" @patch="patch" @touch="touch" />
      <ScheduleWhenSection :form="form" :shown-error="shownError" @patch="patch" @touch="touch" @picker-invalid="pickerInvalid = $event" />
      <ScheduleRunWithSection :form="form" :saved="baseline" :default-engine="defaultEngine" :issues="issues" @patch="patch" />
      <SchedulePermissionSection :form="form" @patch="patch" />
      <p class="pb-4 text-2xs text-muted-foreground">{{ t('schedules.keepAwake.hint') }}</p>
    </div>

    <!-- Disabled until valid (an edit also until changed); the title says why, also before that field's error shows. -->
    <div class="flex shrink-0 flex-wrap items-center gap-2 border-t border-border px-4 py-3">
      <template v-if="mode === 'edit' && schedule">
        <Button variant="outline" size="sm" :disabled="!canRunNow(schedule) || running" :title="t('schedules.runNow.title')" @click="emit('run-now', schedule)">
          <Spinner v-if="running" size="sm" />
          <Play v-else class="h-3.5 w-3.5" />
          {{ t('schedules.drawer.runNow') }}
        </Button>
        <Button variant="destructive" size="sm" @click="remove">{{ t('schedules.delete') }}</Button>
        <span class="flex-1" />
        <Button size="sm" :disabled="!canSave" :title="invalidField ? t(`schedules.formError.${invalidField}`) : undefined" @click="submitChanges">
          {{ t('schedules.drawer.saveChanges') }}
        </Button>
      </template>
      <template v-else>
        <!-- An unwanted proposal goes to the Trash as it is (never enabled: no confirm, Undo kept). -->
        <Button v-if="mode === 'review'" variant="destructive" size="sm" @click="remove">{{ t('schedules.delete') }}</Button>
        <span class="flex-1" />
        <Button variant="outline" size="sm" :disabled="!canSave" :title="invalidField ? t(`schedules.formError.${invalidField}`) : undefined" @click="submitOnly">
          {{ t('schedules.drawer.saveOnly') }}
        </Button>
        <Button size="sm" :disabled="!canSave" :title="invalidField ? t(`schedules.formError.${invalidField}`) : undefined" @click="submitAndEnable">
          {{ t('schedules.drawer.saveAndEnable') }}
        </Button>
      </template>
    </div>
  </aside>
</template>
