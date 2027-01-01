<script setup lang="ts">
// Settings → "Routing" (QO-06), in three tabs (QO-T51). Configuration: the three
// routing switches (`routing.*` keys of the settings form) and the routing table in
// force (RoutingPolicyTable). Performance: the routing report of the last 7 / 30 days
// (`get_routing_report`, src-tauri/src/runs/routing/report.rs) with each line's
// cost per accepted result (`get_routing_costs`, routing/cost.rs), and the plan
// window calibration (RoutingCostCalibration). History: the policy versions
// (RoutingPolicyVersions).
import { computed, onMounted, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Route, ChartBar } from 'lucide-vue-next'
import { Banner, Card, InfoTip, SegmentedControl, ToggleSwitch, type SegmentedOption } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { onTablistKeydown } from '@/lib/tablistKeys'
import {
  ROUTING_PERIODS, adoptionRates, groupCostOf, referenceAccount, routingCostCells, routingReportCells, switchOn, unitOptions,
  windowK, type RoutingCostUnit, type RoutingCosts, type RoutingPeriod, type RoutingReport, type RoutingSwitch,
} from '@/lib/routing'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useSettingsForm } from './useSettingsForm'
import SettingsRow from './SettingsRow.vue'
import RoutingPolicyVersions from './RoutingPolicyVersions.vue'
import RoutingPolicyTable from './RoutingPolicyTable.vue'
import RoutingCostCalibration from './RoutingCostCalibration.vue'

const { t, te } = useI18n()

// Tabs keep the page about one screen tall. The choice is not saved: the page opens on Configuration.
export type RoutingTab = 'config' | 'report' | 'history'
const TABS: RoutingTab[] = ['config', 'report', 'history']
const tab = defineModel<RoutingTab>('tab', { default: 'config' })
const uid = useId()

const { settings, load: reloadSettings } = useSettingsForm()
const appSettings = useAppSettingsStore()

// Save, reset and going back write automatic updates in the backend: read the form
// again here, and tell the other windows (their form follows `settings:changed`).
function onPolicyWritten() {
  void reloadSettings()
  void appSettings.notifyChanged(['routing.auto_update'])
}

const SWITCHES: { key: RoutingSwitch; id: string; label: string; hint: string }[] = [
  { key: 'routing.policy_enabled', id: 'routing-policy', label: 'routing.switches.policy', hint: 'routing.switches.policyHint' },
  { key: 'routing.escalation_enabled', id: 'routing-escalation', label: 'routing.switches.escalation', hint: 'routing.switches.escalationHint' },
  { key: 'routing.auto_update', id: 'routing-autoUpdate', label: 'routing.switches.autoUpdate', hint: 'routing.switches.autoUpdateHint' },
]

function flip(key: RoutingSwitch) {
  settings.value[key] = switchOn(settings.value[key]) ? 'false' : 'true'
}

const period = ref<RoutingPeriod>(7)
const periodOptions = computed<SegmentedOption<RoutingPeriod>[]>(() =>
  ROUTING_PERIODS.map((days) => ({ value: days, label: t('routing.report.days', { n: days }) })),
)
const report = ref<RoutingReport | null>(null)
const loadError = ref('')
const costs = ref<RoutingCosts | null>(null)
// Kept apart from loadError: the report still shows when only its costs fail.
const costError = ref('')

async function loadReport() {
  try {
    report.value = await invoke<RoutingReport>('get_routing_report', { days: period.value })
    loadError.value = ''
  } catch (e) {
    loadError.value = errorText(e, t)
  }
}
async function loadCosts() {
  try {
    costs.value = await invoke<RoutingCosts>('get_routing_costs', { days: period.value })
    costError.value = ''
  } catch (e) {
    costError.value = errorText(e, t)
  }
}
function loadAll() {
  void loadReport()
  void loadCosts()
}
onMounted(loadAll)
watch(period, loadAll)

// The cost unit is a view choice only: no setting key.
const unit = ref<RoutingCostUnit>('usd')
const UNIT_LABELS: Record<RoutingCostUnit, string> = { usd: 'routing.cost.unit.usd', five_hour: 'routing.cost.unit.fiveHour', seven_day: 'routing.cost.unit.week' }
const unitChoices = computed(() => unitOptions(costs.value?.calibration))
const unitOpts = computed<SegmentedOption<RoutingCostUnit>[]>(() =>
  unitChoices.value.map((o) => ({
    value: o.value,
    label: t(UNIT_LABELS[o.value]),
    disabled: o.disabled,
    title: o.disabled ? t('routing.cost.notCalibrated') : undefined,
  })),
)
// A % chosen before a reload that lost its calibration falls back to dollars.
const shownUnit = computed<RoutingCostUnit>(() => (unitChoices.value.find((o) => o.value === unit.value)?.disabled ? 'usd' : unit.value))
const kOf = (engine: string) => (shownUnit.value === 'usd' ? null : windowK(referenceAccount(costs.value?.calibration, engine), shownUnit.value))
const referenceNames = computed(() => {
  const cal = costs.value?.calibration ?? []
  const names = [...new Set(cal.map((a) => a.engine))]
    .map((e) => referenceAccount(cal, e))
    .filter((a) => a != null)
    .map((a) => `${a.engine}: ${a.label || t('routing.cost.calibration.sharedLogin')}`)
  return names.length ? names.join(' · ') : t('routing.cost.noReference')
})

const rows = computed(() =>
  (report.value?.groups ?? []).map((g) => ({
    key: `${g.engine}|${g.task_kind}|${g.model}|${g.effort}`,
    ...routingReportCells(g),
    ...routingCostCells(groupCostOf(costs.value?.groups, g), shownUnit.value, kOf(g.engine)),
  })),
)
const adoption = computed(() => (report.value ? adoptionRates(report.value.adoption) : null))
// Effort levels read as the effort pickers do; anything else ("—", an id) as stored.
const effortLabel = (e: string) => (te(`settings.ai.effort.${e}`) ? t(`settings.ai.effort.${e}`) : e)
const COLUMNS = ['engine', 'kind', 'model', 'effort', 'runs', 'strong', 'success', 'avgTokens', 'cpa', 'rounds', 'resolved', 'retried', 'byAgent'] as const
const COST_COLUMNS: readonly string[] = ['cpa', 'rounds', 'resolved']
const columnLabel = (c: string) => t(COST_COLUMNS.includes(c) ? `routing.cost.columns.${c}` : `routing.report.columns.${c}`)
// The columns that hold words, not counts.
const TEXT_COLUMNS = 4
</script>

<template>
  <div class="max-w-4xl space-y-4">
    <!-- eslint-disable-next-line vuejs-accessibility/interactive-supports-focus -- the tabs are the focus stops (roving tabindex); a focusable tablist would add a second Tab stop -->
    <div class="flex flex-wrap items-end gap-1 border-b border-border" role="tablist" :aria-label="t('routing.title')" @keydown="onTablistKeydown">
      <button
        v-for="id in TABS"
        :id="`${uid}-routing-${id}`"
        :key="id"
        type="button"
        role="tab"
        :aria-selected="tab === id"
        :aria-controls="tab === id ? `${uid}-routing-panel-${id}` : undefined"
        :tabindex="tab === id ? 0 : -1"
        class="-mb-px inline-flex h-9 cursor-pointer items-center border-b-2 px-2.5 text-sm font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :class="tab === id ? 'border-primary text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground'"
        @click="tab = id"
      >
        {{ t(`routing.tabs.${id}`) }}
      </button>
    </div>

    <!-- v-show, not v-if: a table draft survives a tab switch and every card loads as before. -->
    <div v-show="tab === 'config'" :id="`${uid}-routing-panel-config`" role="tabpanel" :aria-labelledby="`${uid}-routing-config`" class="space-y-4">
      <Card body-class="p-4 space-y-4">
        <template #header>
          <Route class="h-3.5 w-3.5 text-muted-foreground" />
          <span class="text-xs font-semibold">{{ t('routing.title') }}</span>
          <InfoTip :text="t('routing.hint')" />
        </template>
        <SettingsRow v-for="s in SWITCHES" :key="s.key" :search-id="s.id" :label="t(s.label)" :hint="t(s.hint)">
          <div class="flex min-[901px]:justify-end">
            <ToggleSwitch size="md" :checked="switchOn(settings[s.key])" :label="t(s.label)" @toggle="flip(s.key)" />
          </div>
        </SettingsRow>
      </Card>

      <RoutingPolicyTable @changed="onPolicyWritten" />
    </div>

    <div v-show="tab === 'report'" :id="`${uid}-routing-panel-report`" role="tabpanel" :aria-labelledby="`${uid}-routing-report`" class="space-y-4">
      <Card body-class="p-4 space-y-3">
        <template #header>
          <ChartBar class="h-3.5 w-3.5 text-muted-foreground" />
          <span class="text-xs font-semibold">{{ t('routing.report.title') }}</span>
          <InfoTip :text="t('routing.report.hint')" />
        </template>
        <div class="flex flex-wrap items-center gap-3">
          <div data-settings-id="routing-report" class="w-48">
            <SegmentedControl v-model="period" :options="periodOptions" radio :aria-label="t('routing.report.title')" />
          </div>
          <div class="flex items-center gap-1.5">
            <SegmentedControl v-model="unit" :options="unitOpts" :stretch="false" radio :aria-label="t('routing.cost.unit.label')" />
            <InfoTip :text="t('routing.cost.estimateHint', { accounts: referenceNames })" />
          </div>
        </div>
        <Banner v-if="loadError" tone="destructive" live>{{ loadError }}</Banner>
        <p v-else-if="report && !rows.length" class="text-2xs text-muted-foreground">{{ t('routing.report.empty') }}</p>
        <div v-else-if="rows.length" class="overflow-x-auto">
          <table class="data-table w-full text-xs whitespace-nowrap">
            <thead class="text-muted-foreground">
              <tr>
                <th
                  v-for="(c, i) in COLUMNS"
                  :key="c"
                  class="font-medium"
                  :class="i < TEXT_COLUMNS ? 'text-left' : 'text-right'"
                >{{ columnLabel(c) }}</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="r in rows" :key="r.key">
                <td class="py-1 font-mono">{{ r.engine }}</td>
                <td class="py-1 font-mono">{{ r.kind }}</td>
                <td class="py-1 font-mono">{{ r.model }}</td>
                <td class="py-1">{{ effortLabel(r.effort) }}</td>
                <td class="py-1 text-right tabular-nums">{{ r.runs }}</td>
                <td class="py-1 text-right tabular-nums">{{ r.strong }}</td>
                <td class="py-1 text-right tabular-nums">{{ r.success }}</td>
                <td class="py-1 text-right tabular-nums">{{ r.avgTokens }}</td>
                <td class="py-1 text-right tabular-nums">{{ r.cpa }}</td>
                <td class="py-1 text-right tabular-nums">{{ r.rounds }}</td>
                <td class="py-1 text-right tabular-nums whitespace-nowrap">{{ r.resolved }}</td>
                <td class="py-1 text-right tabular-nums">{{ r.retried }}</td>
                <td class="py-1 text-right tabular-nums">{{ r.byAgent }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <Banner v-if="costError" tone="destructive" live>{{ costError }}</Banner>
        <p v-if="report && adoption" class="text-2xs text-muted-foreground leading-relaxed">
          {{ t('routing.report.adoption', { calls: report.adoption.calls, model: adoption.model, effort: adoption.effort, both: adoption.both }) }}
        </p>
      </Card>

      <RoutingCostCalibration :calibration="costs?.calibration ?? []" />
    </div>

    <div v-show="tab === 'history'" :id="`${uid}-routing-panel-history`" role="tabpanel" :aria-labelledby="`${uid}-routing-history`">
      <RoutingPolicyVersions :auto-update="switchOn(settings['routing.auto_update'])" @reverted="onPolicyWritten" />
    </div>
  </div>
</template>
