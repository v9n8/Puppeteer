<script setup lang="ts">
// Settings → "Routing" → the routing table in force (`get_routing_table`,
// src-tauri/src/runs/routing/update/manual.rs): each task kind's Claude tier,
// floor and Codex tier, and which version last changed the row. "Edit" offers
// only the models that are on; saving makes a `manual` version and switches
// automatic updates off, "Reset to app" goes back to the app's own table and
// switches them on. The backend checks every save again.
// It reads the version list itself (as the versions card does) for the row
// sources: the table payload has no history.
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { useI18n } from 'vue-i18n'
import { Table2 } from 'lucide-vue-next'
import { AppSelect, Badge, Banner, Button, Card, InfoTip } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { formatDateTime } from '@/lib/dateFormat'
import { isImeKey } from '@/lib/imeKey'
import { startListsSync } from '@/lib/listsSync'
import { SETTINGS_CHANGED, type SettingsChanged } from '@/lib/settingsSync'
import { useToast } from '@/composables/useToast'
import { useConfirm } from '@/composables/useConfirm'
import {
  ROUTING_UPDATED_EVENT, claudeTierChoices, codexEffortChoices, codexEffortFor, codexKeepOrClear, codexSlugChoices, floorWarnings, noticeSummary,
  parseTierValue, routingTableErrorKey, rowProblems, rowSources, sameTable, sourceLabelKey, tierText, tierValue,
  type RoutingKindRule, type RoutingPolicies, type RoutingPolicyVersion, type RoutingTableReset, type RoutingTableSaved,
  type RoutingTableState,
} from '@/lib/routing'

// The parent reloads the settings form: save and reset change automatic updates.
const emit = defineEmits<{ changed: [] }>()

const { t } = useI18n()
const { toast } = useToast()
const { confirm } = useConfirm()

const COLUMNS = ['kind', 'claude', 'floor', 'codex', 'source'] as const

const state = ref<RoutingTableState | null>(null)
const versions = ref<RoutingPolicyVersion[]>([])
const loadError = ref('')
const editing = ref(false)
const draft = ref<RoutingKindRule[]>([])
// The version the edit started on: a newer one arriving meanwhile is overwritten by Save.
const editedFrom = ref(0)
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
// "Go back to this version" in the versions card makes a version without the event.
defineExpose({ load })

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

const rows = computed(() => (editing.value ? draft.value : (state.value?.table ?? [])))
const sources = computed(() => rowSources(rows.value.map((r) => r.kind), versions.value))
const problems = computed(() => (editing.value && state.value ? rowProblems(draft.value, state.value.options) : {}))
const claudeChoices = computed(() => (state.value ? claudeTierChoices(state.value.options) : []))
const slugChoices = computed(() => (state.value ? codexSlugChoices(state.value.options) : []))
// An empty Codex list may only mean "never listed": a cell is kept or cleared, not changed.
const codexEditable = computed(() => slugChoices.value.length > 0)
// The stored cell of a kind, so clearing it can be undone in the same edit.
function keepOrClear(kind: string): string[] {
  return codexKeepOrClear(state.value?.table.find((r) => r.kind === kind)?.codex)
}
const canSave = computed(
  () => !busy.value && !!state.value && !Object.keys(problems.value).length && !sameTable(draft.value, state.value.table),
)

function sourceLabel(source: string): string {
  const key = sourceLabelKey(source)
  return key ? t(key) : source
}
const cellLabel = (kind: string, column: string) => `${kind} · ${t(`routing.table.columns.${column}`)}`

function choices(none: string, values: string[]) {
  return [{ value: '', label: none }, ...values.map((v) => ({ value: v, label: v }))]
}
// A stored value that is no longer a choice (its model was turned off) reads "(off)".
function offLabel(value: string, values: string[]): string | undefined {
  return value && !values.includes(value) ? t('routing.table.off', { value }) : undefined
}
function effortValues(r: RoutingKindRule): string[] {
  return state.value && r.codex ? codexEffortChoices(state.value.options, r.codex.model) : []
}

function setCodexSlug(r: RoutingKindRule, slug: string) {
  if (!slug || !state.value) {
    r.codex = null
    return
  }
  const effort = codexEffortFor(codexEffortChoices(state.value.options, slug), r.codex?.effort ?? null)
  r.codex = effort ? { model: slug, effort } : null
}
function setCodexEffort(r: RoutingKindRule, effort: string) {
  if (r.codex) r.codex = { ...r.codex, effort }
}

function startEdit() {
  if (!state.value) return
  draft.value = JSON.parse(JSON.stringify(state.value.table)) as RoutingKindRule[]
  editedFrom.value = state.value.version
  editing.value = true
  void nextTick(() => tableRef.value?.querySelector<HTMLElement>('[role="combobox"]')?.focus())
}

// Cancel, or after a save. Leaving edit mode removes the focused control: focus goes back to "Edit".
function stopEdit() {
  editing.value = false
  draft.value = []
  void nextTick(() => actionsRef.value?.querySelector<HTMLElement>('button')?.focus())
}

// The Esc that closes an open list never gets here (useEscapeClose stops it first).
function onEsc(e: KeyboardEvent) {
  if (editing.value && !busy.value && !isImeKey(e)) stopEdit()
}

function tableErrorText(e: unknown): string {
  const coded = routingTableErrorKey(e)
  return coded ? t(coded.key, { kind: coded.kind }) : errorText(e, t)
}

async function save() {
  if (!state.value || !canSave.value) return
  const warnings = floorWarnings(draft.value, state.value.app_floor, state.value.codex_floor).map((w) =>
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
    const saved = await invoke<RoutingTableSaved>('save_routing_table', { table: draft.value })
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
      <Badge v-if="state">{{ sourceLabel(state.source) }}</Badge>
      <span v-if="state" class="text-2xs text-muted-foreground">{{ formatDateTime(state.created_at) }}</span>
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
          <Button variant="ghost" size="xs" :disabled="busy" @click="stopEdit">{{ t('routing.table.cancel') }}</Button>
          <Button size="xs" :disabled="!canSave" @click="save">{{ t('routing.table.save') }}</Button>
        </template>
      </span>
    </template>

    <p v-if="loadError" class="text-2xs text-destructive">{{ loadError }}</p>
    <template v-if="state">
      <p class="text-2xs text-muted-foreground">{{ t('routing.table.appliesNew') }}</p>
      <Banner v-if="editing && state.version !== editedFrom" tone="warning">
        {{ t('routing.table.changedWhileEditing', { n: state.version }) }}
      </Banner>
      <div ref="tableRef" role="none" class="overflow-x-auto" @keydown.esc="onEsc">
        <table class="data-table w-full text-xs">
          <thead class="text-muted-foreground">
            <tr>
              <th v-for="c in COLUMNS" :key="c" class="text-left font-medium">{{ t(`routing.table.columns.${c}`) }}</th>
            </tr>
          </thead>
          <tbody>
            <template v-for="r in rows" :key="r.kind">
              <tr>
                <td class="py-1 font-mono">{{ r.kind }}</td>
                <template v-if="!editing">
                  <td class="py-1 font-mono">{{ r.tier ? tierText(r.tier) : t('routing.table.agentPicks') }}</td>
                  <td class="py-1 font-mono">{{ tierText(r.floor) }}</td>
                  <td class="py-1 font-mono">{{ tierText(r.codex ?? null) }}</td>
                </template>
                <template v-else>
                  <td class="py-1 pr-2">
                    <div class="w-32">
                      <AppSelect
                        size="xs"
                        :model-value="tierValue(r.tier)"
                        :options="choices(t('routing.table.agentPicks'), claudeChoices)"
                        :placeholder="offLabel(tierValue(r.tier), claudeChoices)"
                        :aria-label="cellLabel(r.kind, 'claude')"
                        @update:model-value="r.tier = parseTierValue($event)"
                      />
                    </div>
                  </td>
                  <td class="py-1 pr-2">
                    <div class="w-32">
                      <AppSelect
                        size="xs"
                        :model-value="tierValue(r.floor)"
                        :options="choices(t('routing.table.noFloor'), claudeChoices)"
                        :placeholder="offLabel(tierValue(r.floor), claudeChoices)"
                        :aria-label="cellLabel(r.kind, 'floor')"
                        @update:model-value="r.floor = parseTierValue($event)"
                      />
                    </div>
                  </td>
                  <td class="py-1 pr-2">
                    <div v-if="!codexEditable && keepOrClear(r.kind).length" class="w-40">
                      <AppSelect
                        size="xs"
                        :model-value="tierValue(r.codex)"
                        :options="choices(t('routing.table.noCodex'), keepOrClear(r.kind))"
                        :aria-label="cellLabel(r.kind, 'codex')"
                        @update:model-value="r.codex = parseTierValue($event)"
                      />
                    </div>
                    <span v-else-if="!codexEditable" class="font-mono">{{ tierText(r.codex ?? null) }}</span>
                    <div v-else class="flex gap-1">
                      <div class="w-36">
                        <AppSelect
                          size="xs"
                          :model-value="r.codex?.model ?? ''"
                          :options="choices(t('routing.table.noCodex'), slugChoices)"
                          :placeholder="offLabel(r.codex?.model ?? '', slugChoices)"
                          :aria-label="cellLabel(r.kind, 'codex')"
                          @update:model-value="setCodexSlug(r, $event)"
                        />
                      </div>
                      <div class="w-24">
                        <AppSelect
                          size="xs"
                          :model-value="r.codex?.effort ?? ''"
                          :options="effortValues(r).map((e) => ({ value: e, label: e }))"
                          :placeholder="r.codex ? offLabel(r.codex.effort, effortValues(r)) : '—'"
                          :disabled="!r.codex"
                          :aria-label="`${r.kind} · ${t('routing.table.codexEffort')}`"
                          @update:model-value="setCodexEffort(r, $event)"
                        />
                      </div>
                    </div>
                  </td>
                </template>
                <td class="py-1"><Badge>{{ sourceLabel(sources[r.kind] ?? 'default') }}</Badge></td>
              </tr>
              <tr v-if="problems[r.kind]">
                <td :colspan="COLUMNS.length" class="pb-1 text-2xs text-destructive">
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
