<script setup lang="ts">
// Drawer section "Runs with": the engine, Claude or Codex, as two radios, and the account,
// model and effort, each pinned or on "Follow Project ({value})" (= no pin; the value
// names what a run takes today). A schedule without an engine of its own shows the one it
// would run with (the Project's default, else the global one) checked; a pick is saved on
// the schedule (pinned) and sends the account and model back to following.
// A pin check finding outlines its field, orange or red, with its sentence under it.
import { computed, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { RouterLink } from 'vue-router'
import { AlertTriangle } from 'lucide-vue-next'
import { AppSelect, FormField } from '@/components/ui'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import { EFFORT_LEVELS, effortLevelsFor, type SelectOption } from '@/lib/engineOptions'
import { composerDefaults } from '@/lib/composerChips'
import { defaultEffortChoices } from '@/lib/sessionDefaults'
import { livePin } from '@/lib/projectAccountPin'
import {
  accountPinMissing,
  checkedEngine,
  dropGoneModel,
  fieldStillUsable,
  issuesByField,
  patchForEngine,
  withModelLabels,
  type IssueText,
  type IssueTone,
  type RunWithField,
} from '@/lib/scheduleRunWith'
import type { ScheduleForm, ScheduleIssue } from '@/lib/schedules'
import type { Engine } from '@/lib/scheduleView'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useProjectsStore } from '@/stores/projects'
import { useClaudeAccountsStore } from '@/stores/claudeAccounts'
import { useCodexAccountsStore } from '@/stores/codexAccounts'
import { useModelCatalogStore } from '@/stores/modelCatalog'

const props = defineProps<{
  form: ScheduleForm
  /** What the form held when it opened or was last saved. */
  saved: ScheduleForm
  /** The effective engine; null while the global settings are not loaded. */
  defaultEngine: Engine | null
  /** The findings still true of the form (the drawer drops those of a changed field). */
  issues: ScheduleIssue[]
}>()
const emit = defineEmits<{
  patch: [p: Partial<ScheduleForm>]
}>()

const { t } = useI18n()
const appSettings = useAppSettingsStore()
const projects = useProjectsStore()
const claudeAccounts = useClaudeAccountsStore()
const codexAccounts = useCodexAccountsStore()
const modelCatalog = useModelCatalogStore()

// The follow labels and the options read these.
modelCatalog.ensureLoaded().catch((e) => console.warn('[schedules] model catalog load failed', e))
if (!claudeAccounts.loaded) void claudeAccounts.fetch()
if (!codexAccounts.loaded) void codexAccounts.fetch()

const ENGINES: readonly Engine[] = ['claude', 'codex']
const LABEL: Record<Engine, string> = { claude: 'Claude', codex: 'Codex' }
const TONE_BOX: Record<IssueTone, string> = { warning: 'border-warning', destructive: 'border-destructive' }
const TONE_TEXT: Record<IssueTone, string> = { warning: 'text-warning', destructive: 'text-destructive' }
const idBase = useId()
/** The checked radio; none for a stored engine the app does not know, so either pick is a change. */
const checked = computed(() => checkedEngine(props.form, props.defaultEngine, props.issues))
const isChecked = (e: Engine) => checked.value === e

function pick(e: Engine) {
  // Without the global settings the effective engine is not known yet: no pick, and the
  // radios go back to what the form holds (nothing changed, so Vue would not redraw them).
  if (props.defaultEngine === null) {
    for (const other of ENGINES) {
      const input = document.getElementById(`${idBase}-${other}`)
      if (input instanceof HTMLInputElement) input.checked = isChecked(other)
    }
    return
  }
  emit('patch', patchForEngine(props.form, e))
}

const engine = computed<Engine>(() => props.form.engine || props.defaultEngine || 'claude')
const project = computed(() => projects.projects.find((p) => p.id === props.form.project_id))
const follow = (value: string) => t('schedules.runWith.follow', { value })

// ── Account: the engine's accounts, then "Follow Project" (the board's order) ──
const accountStore = computed(() => (engine.value === 'codex' ? codexAccounts : claudeAccounts))
const accountPin = computed(() => livePin(props.form.account_id, accountStore.value.accounts, accountStore.value.loaded))
/** What a run without a pin takes: the Project's account, else the default one, else the machine's sign-in. */
const followAccount = computed(() => {
  const { accounts, loaded } = accountStore.value
  const linked = livePin(engine.value === 'codex' ? project.value?.codex_account_id : project.value?.claude_account_id, accounts, loaded)
  return (accounts.find((a) => a.id === linked) ?? accounts.find((a) => a.is_default))?.label ?? t('schedules.runWith.globalLogin')
})
const accountOptions = computed(() => {
  const { accounts } = accountStore.value
  const rows = accounts.map((a) => ({
    value: a.id,
    label: a.status === 'needs_login' ? t('schedules.runWith.accountNeedsLogin', { account: a.label }) : a.label,
  }))
  const out: { value: string; label: string; disabled?: true }[] = [...rows, { value: '', label: follow(followAccount.value) }]
  // A dangling pin shows as such instead of a blank select, also with no account left for this engine.
  if (accountPinMissing(props.form.account_id, accounts, accountStore.value.loaded)) {
    out.push({ value: props.form.account_id, label: t('schedules.runWith.accountMissing'), disabled: true })
  }
  return out
})

// ── Model: "Follow Project", then the models this engine + account may use ──
const offeredModels = computed(() => modelCatalog.offered(engine.value, null, props.form.project_id, accountPin.value))
const followModel = computed(() => modelCatalog.defaultModel(engine.value, props.form.project_id, accountPin.value))
const modelLabel = (id: string) => offeredModels.value.find((o) => o.value === id)?.label ?? id
const modelListReady = computed(() => modelCatalog.status(engine.value, props.form.project_id, accountPin.value) === 'ready')
// A gone model pin goes back to following once its account or Project changed: the backend re-checks it then.
watch(
  () => dropGoneModel(props.form, props.saved, offeredModels.value.map((o) => o.value), modelListReady.value),
  (p) => {
    if (p.model !== undefined) emit('patch', p)
  },
)
const modelOptions = computed<SelectOption[]>(() => {
  const out: SelectOption[] = [{ value: '', label: follow(followModel.value ? modelLabel(followModel.value) : t('schedules.runWith.engineDecides')) }, ...offeredModels.value]
  const saved = props.form.model
  // A pin the list no longer offers stays selectable, so a save that keeps it is allowed;
  // it is named gone only once the list is known.
  if (saved && !offeredModels.value.some((o) => o.value === saved)) {
    out.push({ value: saved, label: modelListReady.value ? t('schedules.runWith.modelGone', { model: saved }) : saved })
  }
  return out
})

// ── Effort: "Follow Project", then the levels of the engine + model the run takes ──
const effortLevels = computed(() => effortLevelsFor(engine.value, props.form.model || followModel.value, { codex: modelCatalog.codexModels }))
const followEffort = computed(() => composerDefaults({ settings: appSettings.settings, project: project.value?.session_defaults }).effort)
const effortLabel = (level: string) => ((EFFORT_LEVELS as readonly string[]).includes(level) ? t(`settings.ai.effort.${level}`) : level)
const effortOptions = computed<SelectOption[]>(() =>
  defaultEffortChoices(effortLevels.value, props.form.effort).map((c) => {
    if (!c.value) return { value: '', label: follow(followEffort.value ? effortLabel(followEffort.value) : t('schedules.runWith.engineDecides')) }
    const label = effortLabel(c.value)
    return c.supported ? { value: c.value, label } : { value: c.value, label, description: t('settings.ai.effortUnsupported') }
  }),
)

// ── Findings: an outline and its sentences per field; "✓ Still usable" under the fine pins ──
const byField = computed(() => issuesByField(props.issues))
const noteId = (field: RunWithField) => `${idBase}-${field}-note`
type PinKey = 'account_id' | 'model' | 'effort'
function setPin(key: PinKey, value: string) {
  const p: Partial<ScheduleForm> = {}
  p[key] = value
  emit('patch', p)
}
const engineFound = computed(() => byField.value.engine)
const engineStillUsable = computed(() => fieldStillUsable(props.issues, 'engine', props.form.engine))
/** A finding's sentence, its models named as the Model select names them. */
const sentence = (text: IssueText) => t(text.key, withModelLabels(text.params, modelLabel))
const pins = computed(() =>
  ([
    ['account', 'account_id', accountOptions.value],
    ['model', 'model', modelOptions.value],
    ['effort', 'effort', effortOptions.value],
  ] as const).map(([field, key, options]) => ({
    field,
    key,
    options,
    found: byField.value[field],
    stillUsable: fieldStillUsable(props.issues, field, props.form[key]),
  })),
)
</script>

<template>
  <DetailSection id="schedule-section-runWith" :title="t('schedules.section.runWith')">
    <div class="grid grid-cols-2 gap-4">
      <div class="-m-1.5 min-w-0 rounded-md border p-1.5" :class="engineFound ? TONE_BOX[engineFound.tone] : 'border-transparent'">
        <fieldset :aria-describedby="engineFound ? noteId('engine') : undefined">
          <legend class="mb-1.5 text-xs font-medium text-foreground">{{ t('schedules.field.engine') }}</legend>
          <div class="grid grid-cols-2 gap-2">
            <label
              v-for="e in ENGINES"
              :key="e"
              class="flex cursor-pointer items-center gap-2 rounded-lg border px-3 py-1.5 transition-colors hover:bg-accent focus-within:ring-2 focus-within:ring-ring"
              :class="checked === e ? 'border-primary' : 'border-border'"
            >
              <input
                :id="`${idBase}-${e}`"
                type="radio"
                :name="idBase"
                class="h-4 w-4 shrink-0 accent-primary focus-visible:outline-none"
                :checked="checked === e"
                @change="pick(e)"
              >
              <span class="text-sm font-medium">{{ LABEL[e] }}</span>
            </label>
          </div>
        </fieldset>
        <div v-if="engineFound" :id="noteId('engine')" class="mt-1 space-y-0.5 text-2xs" :class="TONE_TEXT[engineFound.tone]">
          <p v-for="(item, i) in engineFound.items" :key="i" class="flex items-start gap-1">
            <AlertTriangle class="mt-px h-3 w-3 shrink-0" aria-hidden="true" />
            <span>{{ sentence(item.field) }}</span>
          </p>
        </div>
        <p v-else-if="engineStillUsable" class="mt-1 text-2xs text-success">{{ t('schedules.runWith.stillUsable') }}</p>
      </div>
      <div
        v-for="pin in pins"
        :key="pin.field"
        class="-m-1.5 min-w-0 rounded-md border p-1.5"
        :class="pin.found ? TONE_BOX[pin.found.tone] : 'border-transparent'"
      >
        <FormField :label="t(`schedules.runWith.${pin.field}`)">
          <AppSelect
            :model-value="form[pin.key]"
            :options="pin.options"
            :invalid="pin.found?.tone === 'destructive'"
            :aria-describedby="pin.found ? noteId(pin.field) : undefined"
            @update:model-value="setPin(pin.key, $event)"
          />
        </FormField>
        <div v-if="pin.found" :id="noteId(pin.field)" class="mt-1 space-y-0.5 text-2xs" :class="TONE_TEXT[pin.found.tone]">
          <p v-for="(item, i) in pin.found.items" :key="i" class="flex items-start gap-1">
            <AlertTriangle class="mt-px h-3 w-3 shrink-0" aria-hidden="true" />
            <span>
              {{ sentence(item.field) }}
              <RouterLink v-if="item.relogin" to="/settings/engines" class="underline underline-offset-2 hover:text-foreground">{{ t('schedules.runWith.relogin') }}</RouterLink>
            </span>
          </p>
        </div>
        <p v-else-if="pin.stillUsable" class="mt-1 text-2xs text-success">{{ t('schedules.runWith.stillUsable') }}</p>
      </div>
    </div>
  </DetailSection>
</template>
