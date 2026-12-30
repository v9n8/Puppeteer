<script setup lang="ts">
// Settings → "Routing" → the routing table in force (`get_routing_table`,
// src-tauri/src/runs/routing/update/manual.rs): each task kind's Default and
// Minimum per engine (Claude | Codex), as model and effort cells. "Edit" offers
// only the models that are on; saving makes a `manual` version and switches
// automatic updates off, "Reset to app" goes back to the app's own table and
// switches them on. The backend checks every save again.
// It reads the version list itself (as the versions card does) for the dots on
// the cells the current version changed: the table payload has no history.
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { useI18n } from 'vue-i18n'
import { Table2 } from 'lucide-vue-next'
import { Banner, Button, Card, InfoTip, SegmentedControl } from '@/components/ui'
import RoutingTierCells from './RoutingTierCells.vue'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { formatDateTime } from '@/lib/dateFormat'
import { isImeKey } from '@/lib/imeKey'
import { startListsSync } from '@/lib/listsSync'
import { SETTINGS_CHANGED, type SettingsChanged } from '@/lib/settingsSync'
import { ERROR_TOAST_MIN_MS, useToast } from '@/composables/useToast'
import { useConfirm } from '@/composables/useConfirm'
import {
  CODEX_SESSION, ROUTING_UPDATED_EVENT, codexKeepOrClear, floorWarnings, noticeSummary, routingTableErrorKey, rowProblems,
  sameTable, sourceLabelKey, tierText,
  type RoutingKindRule, type RoutingPolicies, type RoutingPolicyVersion, type RoutingTableReset, type RoutingTableSaved,
  type RoutingTableState,
} from '@/lib/routing'
import {
  ENGINE_FIELDS, changedCells, chooseCount, chooseCountByEngine, claudeLadder, disabledMinimumEfforts, disabledMinimumModels, draftChanged,
  draftSnapshot, draftTable, effortChoices, keepInRow, ladderFor, modelChoices, pickInRow, rowDraft, rowRule, sideText,
  type CellName, type EditedField, type Engine, type RowDraft, type SideName,
} from '@/lib/routingTableEdit'

// The parent reloads the settings form: save and reset change automatic updates.
const emit = defineEmits<{ changed: [] }>()

const { t } = useI18n()
const { toast } = useToast()
const { confirm } = useConfirm()

const SIDES: SideName[] = ['tier', 'floor']

const state = ref<RoutingTableState | null>(null)
const versions = ref<RoutingPolicyVersion[]>([])
const loadError = ref('')
const editing = ref(false)
const draft = ref<RowDraft[]>([])
// A view choice only: one draft covers both engines and one Save stores both.
const engine = ref<Engine>('claude')
// The version the edit started on: a newer one arriving meanwhile is overwritten by Save.
const editedFrom = ref(0)
// The draft as the edit opened, for Esc / Cancel to tell whether anything was changed.
const editStart = ref('')
const busy = ref(false)
const actionsRef = ref<HTMLElement | null>(null)
const tableRef = ref<HTMLElement | null>(null)

async function load() {
  try {
    const [table, policies] = await Promise.all([
      invoke<RoutingTableState>('get_routing_table'),
      invoke<RoutingPolicies>('list_routing_policies'),
    ])
    // The draft is left alone: a background version must not throw the user's edits away.
    state.value = table
    versions.value = policies.versions
    loadError.value = ''
  } catch (e) {
    loadError.value = errorText(e, t)
  }
}
onMounted(load)

// A recompute, a model turned off, a rescan of Codex or the model list saved in
// another window changes the table or what may be picked.
const unlisteners: (() => void)[] = []
let unmounted = false
function keep(off: unknown) {
  if (typeof off !== 'function') return
  if (unmounted) off()
  else unlisteners.push(off as () => void)
}
function noBridge(e: unknown) {
  // Outside the Tauri shell (browser dev): nothing to hear.
  console.debug('[RoutingPolicyTable] no event bridge', e)
}
onMounted(() => {
  listen(ROUTING_UPDATED_EVENT, () => void load()).then(keep, noBridge)
  startListsSync(listen, 'model_catalog', load).then(keep, noBridge)
  listen<SettingsChanged>(SETTINGS_CHANGED, (e) => {
    if (e.payload?.keys?.includes('enabled_models')) void load()
  }).then(keep, noBridge)
})
onBeforeUnmount(() => {
  unmounted = true
  unlisteners.forEach((off) => off())
})

const rows = computed(() => (editing.value ? draft.value : (state.value?.table ?? []).map((r) => rowDraft(r))))
// The table to save; null while a cell is still to choose.
const table = computed(() => (editing.value ? draftTable(draft.value) : null))
const left = computed(() => (editing.value ? chooseCount(draft.value) : 0))
const leftText = computed(() => t('routing.table.chooseLeft', { n: left.value }, left.value))
// Per engine: the table only shows the cells of the engine picked.
const leftBy = computed(() => (editing.value ? chooseCountByEngine(draft.value) : { claude: 0, codex: 0 }))
const toChoose = (e: Engine) => (leftBy.value[e] ? ` ${t('routing.table.engines.toChoose', { n: leftBy.value[e] }, leftBy.value[e])}` : '')
// Options can change mid-edit (a model turned off elsewhere): rows still to choose wait for their cells.
const problems = computed(() =>
  editing.value && state.value
    ? rowProblems(draft.value.map(rowRule).filter((r): r is RoutingKindRule => r !== null), state.value.options)
    : {},
)
// An empty Codex list may only mean "never listed": a cell is kept or cleared, not changed.
const codexEditable = computed(() => !!state.value?.options.codex.length)
const canSave = computed(
  () => !busy.value && !!state.value && left.value === 0 && !!table.value && !Object.keys(problems.value).length
    && !sameTable(table.value, state.value.table),
)
const engineOptions = computed(() => [
  { value: 'claude' as const, label: t('routing.table.engines.claude') + toChoose('claude') },
  {
    value: 'codex' as const,
    label: t('routing.table.engines.codex', { n: rows.value.filter((r) => r.codex).length, total: rows.value.length }) + toChoose('codex'),
  },
])
const ladder = computed(() => (state.value ? ladderFor(engine.value, state.value.options) : claudeLadder))
const dots = computed(() => changedCells(versions.value.find((v) => v.version === state.value?.version)))

function sourceLabel(source: string): string {
  const key = sourceLabelKey(source)
  return key ? t(key) : source
}

const fieldOf = (s: SideName): EditedField => ENGINE_FIELDS[engine.value][s]
const sideOf = (r: RowDraft, s: SideName) => r[fieldOf(s)]
// A row without Codex has no Codex Minimum: only its Default model can be picked. Nor has an
// effort-only Default (the session's model): no slug to hold a Minimum on.
function lockedSide(r: RowDraft, s: SideName): boolean {
  return engine.value === 'codex' && s === 'floor' && (!r.codex || r.codex.model === CODEX_SESSION)
}
// Only the Codex Default can be effort only.
function sessionLabel(s: SideName): string | undefined {
  return engine.value === 'codex' && s === 'tier' ? t('routing.table.sameAsSession') : undefined
}
function noneLabel(s: SideName): string {
  if (s === 'floor') return t('routing.table.noFloor')
  return t(engine.value === 'claude' ? 'routing.table.agentPicks' : 'routing.table.noCodex')
}
const groupLabel = (r: RowDraft, s: SideName) =>
  `${r.kind} · ${t(s === 'tier' ? 'routing.table.groups.default' : 'routing.table.groups.minimum')}`
const models = computed(() => (state.value ? modelChoices(engine.value, state.value.options) : []))
const efforts = (r: RowDraft, s: SideName) => (state.value ? effortChoices(engine.value, state.value.options, sideOf(r, s)?.model ?? null) : [])
// Only the Minimum is limited by the Default, never the other way round.
const disabledModels = (r: RowDraft, s: SideName) => (s === 'floor' ? disabledMinimumModels(ladder.value, sideOf(r, 'tier'), models.value) : [])
const disabledEfforts = (r: RowDraft, s: SideName) =>
  s === 'floor' ? disabledMinimumEfforts(ladder.value, sideOf(r, 'tier'), sideOf(r, 'floor'), efforts(r, s)) : []
// The stored cell, so clearing it can be undone in the same edit.
function keepOrClear(r: RowDraft, s: SideName): string[] | undefined {
  if (engine.value !== 'codex' || codexEditable.value) return undefined
  return codexKeepOrClear(state.value?.table.find((x) => x.kind === r.kind)?.[fieldOf(s)])
}
function dotText(r: RowDraft, s: SideName): string | undefined {
  const dot = dots.value[r.kind]?.[fieldOf(s)]
  if (!dot || !state.value) return undefined
  const changed = t('routing.table.changedIn', { n: state.value.version, source: sourceLabel(state.value.source) })
  if (dot.before === undefined) return changed
  const before = dot.before ? sideText(dot.before, t('routing.table.sameAsSession')) : noneLabel(s)
  return `${changed} · ${t('routing.table.changedBefore', { value: before })}`
}
const hasDots = computed(() => !editing.value && rows.value.some((r) => SIDES.some((s) => dotText(r, s))))

function onPick(i: number, s: SideName, cell: CellName, value: string) {
  if (!state.value) return
  const done = pickInRow(draft.value[i], engine.value, { side: s, cell }, value, state.value.options)
  draft.value[i] = done.row
  if (!done.cleared) return
  const key = done.cleared.what === 'pair' ? 'routing.table.clearedMinimum' : 'routing.table.clearedMinimumEffort'
  // Long text: shown as long as an error toast.
  toast.info(t(key, { kind: done.row.kind, value: done.cleared.before }), ERROR_TOAST_MIN_MS)
}
function onKeep(i: number, s: SideName, value: string) {
  const f = fieldOf(s)
  if (f === 'codex' || f === 'codex_floor') draft.value[i] = keepInRow(draft.value[i], f, value)
}

function startEdit() {
  if (!state.value) return
  const stored = JSON.parse(JSON.stringify(state.value.table)) as RoutingKindRule[]
  draft.value = stored.map((r) => rowDraft(r, state.value?.options))
  editedFrom.value = state.value.version
  editStart.value = draftSnapshot(draft.value)
  editing.value = true
  void nextTick(() => tableRef.value?.querySelector<HTMLElement>('[role="combobox"]:not(:disabled)')?.focus())
}

// Cancel, or after a save. Leaving edit mode removes the focused control: focus goes back to "Edit".
function stopEdit() {
  editing.value = false
  draft.value = []
  void nextTick(() => actionsRef.value?.querySelector<HTMLElement>('button')?.focus())
}

// The Esc that closes an open list never gets here (useEscapeClose stops it first).
function onEsc(e: KeyboardEvent) {
  if (editing.value && !busy.value && !isImeKey(e)) void requestStop()
}

// Esc / Cancel: a changed draft is only thrown away once the user says so. Save leaves through stopEdit directly.
async function requestStop() {
  if (busy.value) return
  if (!state.value || !draftChanged(draft.value, state.value.table, editStart.value)) return stopEdit()
  const ok = await confirm({
    title: t('routing.table.discardTitle'),
    message: t('routing.table.discardMessage'),
    confirmLabel: t('routing.table.discard'),
    variant: 'destructive',
    // Enter after a reflex Esc keeps the draft.
    focusCancel: true,
  })
  if (ok) stopEdit()
}

function tableErrorText(e: unknown): string {
  const coded = routingTableErrorKey(e)
  return coded ? t(coded.key, { kind: coded.kind }) : errorText(e, t)
}

async function save() {
  const rules = table.value
  if (!state.value || !canSave.value || !rules) return
  const warnings = floorWarnings(rules, state.value.app_floor, state.value.codex_floor).map((w) =>
    t(w.engine === 'claude' ? 'routing.table.warnApp' : 'routing.table.warnCodex', { kind: w.kind, floor: tierText(w.floor) }),
  )
  const ok = await confirm({
    title: t('routing.table.saveTitle'),
    message: [t('routing.table.saveMessage'), ...warnings].join('\n'),
    confirmLabel: t('routing.table.save'),
    variant: 'primary',
  })
  if (!ok) return
  busy.value = true
  try {
    const saved = await invoke<RoutingTableSaved>('save_routing_table', { table: rules })
    if (saved.created) toast.success(t('routing.table.saved', { n: saved.version }))
    else toast.info(t('routing.table.unchanged', { n: saved.version }))
    stopEdit()
    emit('changed')
    await load()
  } catch (e) {
    // The draft stays: the user fixes the row the backend named.
    toast.error(tableErrorText(e))
  } finally {
    busy.value = false
  }
}

async function reset() {
  if (!state.value || state.value.base == null) return
  const ok = await confirm({
    title: t('routing.table.resetTitle'),
    message: t('routing.table.resetMessage', { n: state.value.base }),
    confirmLabel: t('routing.table.reset'),
    variant: 'primary',
  })
  if (!ok) return
  busy.value = true
  try {
    const done = await invoke<RoutingTableReset>('reset_routing_table')
    if (!done.created) toast.info(t('routing.table.resetSame', { n: done.version }))
    else if (!done.adjusted.length) toast.success(t('routing.table.resetDone', { n: done.version }))
    else toast.success(t('routing.table.resetMoved', { n: done.version, summary: noticeSummary(done.adjusted) }))
    // Automatic updates are on again even when no version was made.
    emit('changed')
    await load()
  } catch (e) {
    toast.error(tableErrorText(e))
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <Card body-class="p-4 space-y-3">
    <template #header>
      <Table2 class="h-3.5 w-3.5 text-muted-foreground" />
      <span class="text-xs font-semibold">
        {{ t('routing.table.name') }}<template v-if="state"> · v{{ state.version }}</template>
      </span>
      <span v-if="state" class="text-2xs text-muted-foreground">
        {{ t('routing.table.created', { at: formatDateTime(state.created_at), source: sourceLabel(state.source) }) }}
      </span>
      <InfoTip :text="t('routing.table.hint')" />
      <span ref="actionsRef" role="none" class="ml-auto flex gap-1.5" @keydown.esc="onEsc">
        <template v-if="!editing">
          <Button variant="outline" size="xs" :disabled="!state || busy" data-settings-id="routing-table" @click="startEdit">
            {{ t('routing.table.edit') }}
          </Button>
          <Button variant="ghost" size="xs" :disabled="!state || state.base == null || busy" @click="reset">
            {{ t('routing.table.reset') }}
          </Button>
        </template>
        <template v-else>
          <span v-if="left" role="status" class="self-center text-2xs text-destructive">{{ leftText }}</span>
          <Button variant="ghost" size="xs" :disabled="busy" @click="requestStop">{{ t('routing.table.cancel') }}</Button>
          <Button size="xs" :disabled="!canSave" :title="left ? leftText : undefined" @click="save">{{ t('routing.table.save') }}</Button>
        </template>
      </span>
    </template>

    <Banner v-if="loadError" tone="destructive" live>{{ loadError }}</Banner>
    <template v-if="state">
      <p class="text-2xs text-muted-foreground">{{ t('routing.table.appliesNew') }}</p>
      <Banner v-if="editing && state.version !== editedFrom" tone="warning">
        {{ t('routing.table.changedWhileEditing', { n: state.version }) }}
      </Banner>
      <div class="flex flex-wrap items-center gap-3">
        <SegmentedControl v-model="engine" :options="engineOptions" radio :stretch="false" :aria-label="t('routing.table.engines.label')" />
        <span v-if="hasDots" class="flex items-center gap-1.5 text-2xs text-muted-foreground">
          <span class="inline-block h-1.5 w-1.5 rounded-full bg-primary" aria-hidden="true" />{{ t('routing.table.changedLegend') }}
        </span>
      </div>
      <div ref="tableRef" role="none" class="overflow-x-auto" @keydown.esc="onEsc">
        <table class="data-table w-full text-xs">
          <thead class="text-muted-foreground">
            <tr>
              <th />
              <th colspan="2" class="text-left font-medium">{{ t('routing.table.groups.default') }}</th>
              <th colspan="2" class="text-left font-medium">{{ t('routing.table.groups.minimum') }}</th>
            </tr>
            <tr>
              <th class="text-left font-medium">{{ t('routing.table.columns.kind') }}</th>
              <template v-for="s in SIDES" :key="s">
                <th class="text-left font-medium">{{ t('routing.table.columns.model') }}</th>
                <th class="text-left font-medium">{{ t('routing.table.columns.effort') }}</th>
              </template>
            </tr>
          </thead>
          <tbody>
            <template v-for="(r, i) in rows" :key="r.kind">
              <tr>
                <td class="py-1 pr-2 font-mono">{{ r.kind }}</td>
                <RoutingTierCells
                  v-for="s in SIDES"
                  :key="s"
                  :editing="editing"
                  :side="sideOf(r, s)"
                  :none-label="noneLabel(s)"
                  :label="groupLabel(r, s)"
                  :models="models"
                  :efforts="efforts(r, s)"
                  :disabled-models="disabledModels(r, s)"
                  :disabled-efforts="disabledEfforts(r, s)"
                  :locked="lockedSide(r, s)"
                  :keep="keepOrClear(r, s)"
                  :dot="editing ? undefined : dotText(r, s)"
                  :session-label="sessionLabel(s)"
                  @pick="(cell, value) => onPick(i, s, cell, value)"
                  @keep="(value) => onKeep(i, s, value)"
                />
              </tr>
              <tr v-if="problems[r.kind]">
                <td colspan="5" class="pb-1 text-2xs text-destructive">
                  {{ t(`routing.table.problems.${problems[r.kind]}`) }}
                </td>
              </tr>
            </template>
          </tbody>
        </table>
      </div>
      <p v-if="editing && !codexEditable" class="text-2xs text-muted-foreground">{{ t('routing.table.codexUnknown') }}</p>
    </template>
  </Card>
</template>
