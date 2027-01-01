<script setup lang="ts">
// Settings › Model (V3-63): which models each engine may use. One tab per
// engine, "Scan models" (Claude: `discover_claude_models`, the CLI's `/model`
// list, no prompt; Codex: `refresh_codex_models`), the "Available" / "Turned
// off" blocks drawn from the SAVED list, and switches that only change a draft
// until "Save" (so a row does not jump while it is being changed). Saving goes
// through the impact dialog (useImpactConfirm): `preview_save_enabled_models`
// lists the defaults, routing table rows and sessions the save moves, then
// `save_enabled_models` writes exactly that plan. When nothing moves, the old
// on/off summary (ModelSaveDialog) asks instead. Settings, the shared settings
// and the projects are reloaded after it, since the save may move their defaults.
import { formatDateTime } from '@/lib/dateFormat'
import { computed, onBeforeUnmount, onMounted, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { modKey } from '@/lib/platformLabels'
import { emit as emitEvent } from '@tauri-apps/api/event'
import { CircleDot, Folder, History, RotateCw, ScanSearch } from 'lucide-vue-next'
import { Badge, Banner, Button, EmptyState, InfoTip, Skeleton, Spinner, ToggleSwitch } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useImpactConfirm } from '@/composables/useImpactConfirm'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useModelCatalogStore } from '@/stores/modelCatalog'
import { useClaudeAccountsStore } from '@/stores/claudeAccounts'
import { useCodexAccountsStore } from '@/stores/codexAccounts'
import { useProjectsStore } from '@/stores/projects'
import { discoveredOptions } from '@/lib/engineOptions'
import { otherScannedIds, pickSettingsSource, verifiedRows } from '@/lib/modelCatalog'
import { draftOn, draftSummary, engineListToSave, modelBlocks, parseEnabledModels, type ModelRow } from '@/lib/enabledModels'
import { modelDefaultsUsage, type ModelEngine } from '@/lib/modelDefaultsUsage'
import type { ImpactPlan } from '@/lib/impactPlan'
import { sectionFromQuery } from '@/lib/projectSections'
import { SCREEN_OPEN_ROUTE, type ScreenOpenRoute } from '@/lib/detachedScreens'
import { onTablistKeydown } from '@/lib/tablistKeys'
import ModelSaveDialog from './ModelSaveDialog.vue'
import ModelSourceNotice from './ModelSourceNotice.vue'

const props = defineProps<{
  /** The section is on screen: ⌘S saves, and opening it reloads the lists. */
  active: boolean
}>()

const { t, locale } = useI18n()
const mod = modKey()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { confirmImpact } = useImpactConfirm()
const appSettings = useAppSettingsStore()
const modelCatalog = useModelCatalogStore()
const claudeAccounts = useClaudeAccountsStore()
const codexAccounts = useCodexAccountsStore()
const projects = useProjectsStore()

const ENGINES: ModelEngine[] = ['claude', 'codex']
const tab = ref<ModelEngine>('claude')
const uid = useId()

// ── Load ──
const loadError = ref<string | null>(null)
const loaded = ref(false)
async function load() {
  loadError.value = null
  try {
    await appSettings.refresh()
    await modelCatalog.ensureLoaded(true)
    if (!projects.projects.length) await projects.fetchProjects()
    loaded.value = true
  } catch (e) {
    loadError.value = errorText(e, t)
  }
}
watch(() => props.active, (on) => {
  if (on) void load()
}, { immediate: true })

// ── The source each engine's list comes from: the active one, or, while the
// default account needs a sign-in, another ready account's (pickSettingsSource). ──
const sources = computed(() => ({
  claude: pickSettingsSource(modelCatalog.state, 'claude', claudeAccounts.accounts),
  codex: pickSettingsSource(modelCatalog.state, 'codex', codexAccounts.accounts),
}))
const source = computed(() => sources.value[tab.value])
const shownEntry = computed(() => {
  const key = source.value.key
  return key ? modelCatalog.state.byAccount[tab.value][key] ?? null : null
})

// ── Models that source discovered, in engine order (the order the list is saved
// in). Turned-off ones stay listed here so they can be turned back on; pickers
// elsewhere offer only the eligible ones. ──
const models = computed<Record<ModelEngine, { id: string; description?: string }[]>>(() => {
  const rows = (e: ModelEngine) =>
    discoveredOptions(verifiedRows(modelCatalog.state, e, sources.value[e].key))
      .filter((o) => o.value)
      .map((o) => ({ id: o.value, description: o.description }))
  return { claude: rows('claude'), codex: rows('codex') }
})
const ids = (e: ModelEngine) => models.value[e].map((m) => m.id)
const description = (id: string) => models.value[tab.value].find((m) => m.id === id)?.description
const saved = computed(() => parseEnabledModels(appSettings.settings?.enabled_models))
const blocksOf = (e: ModelEngine) => modelBlocks(ids(e), saved.value[e])
const blocks = computed(() => blocksOf(tab.value))
// The "Available" texts predate the split; the "Turned off" block has its own namespace.
const AVAILABLE_TEXT = { title: 'settings.model.available', hint: 'settings.model.availableHint', empty: 'settings.model.availableEmpty' }
const blockText = (b: 'available' | 'off', part: 'title' | 'hint' | 'empty') =>
  t(b === 'available' ? AVAILABLE_TEXT[part] : `modelSettings.blocks.${b}.${part}`)
const BLOCKS = ['available', 'off'] as const
const tabCount = (e: ModelEngine) => `${blocksOf(e).available.length}/${ids(e).length}`

// ── Draft: the rows whose switch differs from the saved list, per engine ──
const flipped = ref<Record<ModelEngine, Set<string>>>({ claude: new Set(), codex: new Set() })
const flippedIn = (e: ModelEngine) => new Set(ids(e).filter((id) => flipped.value[e].has(id)))
const changeCount = computed(() => ENGINES.reduce((n, e) => n + flippedIn(e).size, 0))
const isDirty = (id: string) => flipped.value[tab.value].has(id)
const isOn = (row: ModelRow) => draftOn(saved.value[tab.value], flipped.value[tab.value], row.id)
function toggle(row: ModelRow) {
  const set = flipped.value[tab.value]
  if (set.has(row.id)) set.delete(row.id)
  else set.add(row.id)
}
function discard() {
  flipped.value = { claude: new Set(), codex: new Set() }
}

// ── "In use" badges ──
const usage = computed(() => modelDefaultsUsage(appSettings.settings, projects.projects))
function badgesOf(id: string): { key: string; label: string; title: string }[] {
  const uses = usage.value[tab.value][id] ?? []
  const out = uses
    .filter((u) => u.place !== 'project')
    .map((u) => {
      const label = t(`settings.model.usage.${u.place}`)
      return { key: u.place, label, title: t('settings.model.usage.title', { place: label }) }
    })
  const inProjects = uses.filter((u) => u.place === 'project').map((u) => u.projectName ?? '')
  if (inProjects.length) {
    out.push({
      key: 'project',
      label: inProjects.length === 1
        ? t('settings.model.usage.project', { name: inProjects[0] })
        : t('settings.model.usage.projects', { n: inProjects.length }),
      title: t('settings.model.usage.title', { place: inProjects.join(', ') }),
    })
  }
  return out
}

// ── Scan (both engines: read the list, no prompt) ──
const sourceStatus = computed(() => modelCatalog.status(tab.value, null, source.value.scanAccount))
const scanning = computed(() => sourceStatus.value === 'scanning')
const scannedAt = computed(() => shownEntry.value?.refreshed_at ?? null)
// "account Work" for a Claude account; Codex has one shared login, named by the backend.
const claudeAccount = (label: string) => (label ? t('settings.model.account', { name: label }) : '')
const account = computed(() => {
  const label = shownEntry.value?.account_label ?? ''
  return tab.value === 'claude' ? claudeAccount(label) : label
})
// The thrown error first (it names no source), then the scanned account's own one when it is not the active source.
const scanError = computed(() => {
  const thrownOrActive = tab.value === 'claude' ? modelCatalog.claudeError : modelCatalog.codexError
  const scanAccount = source.value.scanAccount
  return thrownOrActive ?? (scanAccount ? modelCatalog.sourceError(tab.value, null, scanAccount) : null)
})
// No signed-in source: nothing can be scanned or offered until one exists.
const neverScanned = computed(() => sourceStatus.value === 'none')
const scanTip = computed(() => t(tab.value === 'claude' ? 'settings.model.scanTipClaude' : 'settings.model.scanTipCodex'))
function scan() {
  void modelCatalog.rescan(tab.value, source.value.scanAccount)
}

/** "09:12 today", else the date and time. */
function fmtWhen(iso: string | null): string {
  if (!iso) return ''
  const d = new Date(iso)
  if (isNaN(d.getTime())) return ''
  const time = d.toLocaleTimeString(locale.value, { hour: '2-digit', minute: '2-digit' })
  if (d.toDateString() === new Date().toDateString()) return t('settings.model.today', { time })
  return formatDateTime(d)
}

// ── Save ──
const busy = ref(false)
/** The on/off summary asked for when the save moves nothing; `fingerprint` is that empty plan's. */
const pending = ref<{ value: string; summary: { on: string[]; off: string[] }; fingerprint: string } | null>(null)

async function startSave() {
  if (!changeCount.value || busy.value || pending.value) return
  busy.value = true
  try {
    const lists = Object.fromEntries(
      ENGINES.map((e) => [e, engineListToSave(ids(e), saved.value[e], flippedIn(e), otherScannedIds(modelCatalog.state, e, ids(e)))]),
    )
    const value = JSON.stringify(lists)
    // The empty plan's fingerprint goes with the summary dialog's save.
    const last = { fingerprint: '' }
    const r = await confirmImpact({
      preview: async () => {
        const plan = await invoke<ImpactPlan>('preview_save_enabled_models', { value })
        last.fingerprint = plan.fingerprint
        return plan
      },
      apply: (fingerprint) => invoke('save_enabled_models', { value, expectedFingerprint: fingerprint }),
      opLabel: t('impactModel.op.saveList'),
    })
    // 'cancelled' leaves the draft; 'failed' was already toasted by the dialog.
    if (r.status === 'applied') await afterSave()
    else if (r.status === 'empty') {
      const summary = { on: [] as string[], off: [] as string[] }
      for (const e of ENGINES) {
        const s = draftSummary(ids(e), saved.value[e], flippedIn(e))
        summary.on.push(...s.on)
        summary.off.push(...s.off)
      }
      pending.value = { value, summary, fingerprint: last.fingerprint }
    }
  } catch (e) {
    toastError(e, { summary: t('errors.models.saveFailed') })
  } finally {
    busy.value = false
  }
}

async function confirmSave() {
  if (!pending.value || busy.value) return
  busy.value = true
  try {
    // A move that appeared since the preview fails with `impact_changed:`; saving again shows it.
    await invoke('save_enabled_models', { value: pending.value.value, expectedFingerprint: pending.value.fingerprint })
    pending.value = null
    await afterSave()
  } catch (e) {
    toastError(e, { summary: t('errors.models.saveFailed') })
  } finally {
    busy.value = false
  }
}

async function afterSave() {
  discard()
  // The save may have moved defaults: reload everything that shows them.
  // The open form follows the shared store (settingsToFollow) without losing its unsaved fields.
  await Promise.all([appSettings.refresh(), projects.fetchProjects()])
  void appSettings.notifyChanged(['enabled_models'])
  toast.success(t('settings.model.saved'))
}

// Project › Model (V3-64) narrows the list per project; the line shows once that section exists.
const hasProjectModels = sectionFromQuery('model') !== null
function openProjects() {
  void emitEvent(SCREEN_OPEN_ROUTE, { path: '/projects' } satisfies ScreenOpenRoute)
}

// ⌘S = Save, while this section is on screen.
function onKeydown(e: KeyboardEvent) {
  if (!props.active || !(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey || e.key.toLowerCase() !== 's') return
  if (!changeCount.value) return
  e.preventDefault()
  void startSave()
}
onMounted(() => window.addEventListener('keydown', onKeydown))
onBeforeUnmount(() => window.removeEventListener('keydown', onKeydown))
</script>

<template>
  <div class="space-y-4">
    <div data-settings-id="model-allowed">
      <div class="flex items-center gap-1.5">
        <h2 class="text-base font-semibold text-foreground">{{ t('settings.sections.model') }}</h2>
        <InfoTip :text="t('settings.model.description')" />
      </div>
    </div>

    <Banner v-if="loadError" tone="destructive" live>
      <p class="font-medium">{{ t('settings.model.loadError') }}</p>
      <p class="break-words text-2xs text-muted-foreground">{{ loadError }}</p>
      <template #actions>
        <Button variant="outline" size="xs" @click="load">{{ t('settings.model.retry') }}</Button>
      </template>
    </Banner>

    <Skeleton v-else-if="!loaded" class="h-28 rounded-lg" />

    <template v-else>
      <!-- Engine tabs: "Claude 5/8" = available / all -->
      <!-- eslint-disable-next-line vuejs-accessibility/interactive-supports-focus -- the tabs are the focus stops (roving tabindex); a focusable tablist would add a second Tab stop -->
      <div class="flex flex-wrap items-end gap-1 border-b border-border" role="tablist" :aria-label="t('projectDetail.model.engineTabs')" @keydown="onTablistKeydown">
        <button
          v-for="e in ENGINES"
          :id="`${uid}-engine-${e}`"
          :key="e"
          type="button"
          role="tab"
          :aria-selected="tab === e"
          :aria-controls="tab === e ? `${uid}-engine-panel` : undefined"
          :tabindex="tab === e ? 0 : -1"
          class="-mb-px inline-flex h-9 cursor-pointer items-center gap-1.5 border-b-2 px-2.5 text-sm font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          :class="tab === e ? 'border-primary text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground'"
          @click="tab = e"
        >
          {{ e === 'claude' ? 'Claude' : 'Codex' }}
          <span class="text-2xs font-normal tabular-nums text-muted-foreground">{{ tabCount(e) }}</span>
        </button>
      </div>

      <div :id="`${uid}-engine-panel`" role="tabpanel" :aria-labelledby="`${uid}-engine-${tab}`" class="space-y-4">
        <!-- The default account needs a sign-in: name it and offer the fixes -->
        <ModelSourceNotice v-if="source.needsLogin" :engine="tab" :source="source" />

        <!-- Never scanned: nothing to show beyond "everything is allowed" -->
        <EmptyState
          v-if="neverScanned && !source.needsLogin"
          :icon="ScanSearch"
          :title="t('settings.model.neverTitle')"
          :hint="t('settings.model.neverHint')"
        >
          <Button class="mt-1.5" :title="scanTip" :disabled="!source.scannable" @click="scan">
            <ScanSearch class="h-3.5 w-3.5" />{{ t('settings.model.scan') }}
          </Button>
          <p v-if="!source.scannable" class="text-2xs text-muted-foreground">{{ t('modelSettings.scanNoSource') }}</p>
        </EmptyState>

        <!-- Scan line -->
        <div v-else-if="!neverScanned" class="flex min-h-8 flex-wrap items-center gap-2">
          <span v-if="scanning" class="inline-flex items-center gap-1.5 text-2xs text-muted-foreground" role="status">
            <Spinner size="md" />
            {{ tab === 'claude' ? t('modelSettings.scanningClaude') : t('settings.model.scanningCodex') }}
          </span>
          <span v-else class="inline-flex items-center gap-1.5 text-2xs text-muted-foreground">
            <History class="h-4 w-4" />
            {{ scannedAt ? t('settings.model.scannedAt', { when: fmtWhen(scannedAt) }) : t('settings.model.notScanned') }}<template v-if="account"> · {{ account }}</template>
          </span>
          <InfoTip v-if="saved[tab] !== null" :text="t('modelSettings.newOff')" />
          <span class="flex-1" />
          <Button variant="outline" size="xs" :disabled="scanning" :title="scanTip" @click="scan">
            <Spinner v-if="scanning" size="sm" />
            <ScanSearch v-else class="h-3.5 w-3.5" />
            {{ scanning ? t('settings.model.scanning') : t('settings.model.scan') }}
          </Button>
        </div>
        <!-- A failed scan shows even while there is no source (the thrown error) -->
        <Banner v-if="scanError && !scanning" tone="destructive" live>
          <span class="font-medium">{{ t('settings.model.scanFailed') }}</span>
          {{ scannedAt
            ? t('settings.model.scanFailedPrev', { when: fmtWhen(scannedAt), error: scanError })
            : t('settings.model.scanFailedNoPrev', { error: scanError }) }}
          <!-- No Retry when nothing can be reached: it would only fail the same way again. -->
          <template v-if="source.scannable" #actions>
            <Button variant="outline" size="xs" @click="scan">
              <RotateCw class="h-3.5 w-3.5" />{{ t('settings.model.retry') }}
            </Button>
          </template>
        </Banner>

        <!-- Available / Turned off, from the saved list -->
        <template v-if="!neverScanned">
          <section
            v-for="b in BLOCKS"
            :key="b"
            class="space-y-1.5"
          >
            <div class="flex flex-wrap items-baseline gap-x-2.5 gap-y-0.5">
              <h3 class="inline-flex items-baseline gap-1.5 text-sm font-semibold">
                {{ blockText(b, 'title') }}
                <span class="text-2xs font-normal tabular-nums text-muted-foreground">{{ blocks[b].length }}</span>
              </h3>
              <span class="text-2xs text-muted-foreground">{{ blockText(b, 'hint') }}</span>
            </div>
            <div class="divide-y divide-border rounded-lg border border-border bg-card">
              <p v-if="!blocks[b].length" class="p-3 text-2xs text-muted-foreground">{{ blockText(b, 'empty') }}</p>
              <div
                v-for="row in blocks[b]"
                :key="row.id"
                class="relative flex min-h-12 min-w-0 items-center gap-2 px-3 py-1.5"
                :class="isDirty(row.id) && 'before:absolute before:left-0 before:inset-y-1.5 before:w-0.5 before:rounded-r-sm before:bg-warning'"
              >
                <span class="min-w-0 flex-1">
                  <span class="block truncate font-mono text-sm" :title="row.id">{{ row.id }}</span>
                  <span v-if="description(row.id)" class="block text-2xs text-muted-foreground">{{ description(row.id) }}</span>
                </span>
                <Badge v-for="u in badgesOf(row.id)" :key="u.key" :title="u.title">{{ u.label }}</Badge>
                <span
                  v-if="isDirty(row.id)"
                  class="inline-flex h-[22px] shrink-0 items-center gap-1 whitespace-nowrap rounded-full border border-warning px-[7px] text-2xs font-medium text-warning"
                >{{ t('settings.model.unsaved') }}</span>
                <ToggleSwitch
                  size="md"
                  :checked="isOn(row)"
                  :label="t('settings.model.allow', { id: row.id })"
                  @toggle="toggle(row)"
                />
              </div>
            </div>
          </section>
        </template>
      </div>

      <p v-if="hasProjectModels" class="flex items-start gap-2 text-2xs text-muted-foreground">
        <Folder class="mt-0.5 h-3.5 w-3.5 shrink-0" />
        <span>
          {{ t('settings.model.projectLine') }}
          <button type="button" class="cursor-pointer text-primary hover:underline" @click="openProjects">{{ t('settings.model.projectLink') }}</button>.
        </span>
      </p>

      <!-- Unsaved changes: sticky at the bottom of the panel -->
      <div
        v-if="changeCount"
        class="sticky bottom-3 z-[5] flex min-h-12 flex-wrap items-center gap-2 rounded-[10px] border border-border bg-card px-3.5 py-1.5"
      >
        <span class="inline-flex items-center gap-1.5 text-2xs font-medium text-warning" role="status">
          <CircleDot class="h-4 w-4" />{{ t('settings.model.changes', { n: changeCount }, changeCount) }}
        </span>
        <span class="flex-1" />
        <Button variant="ghost" size="xs" :disabled="busy" @click="discard">{{ t('settings.model.cancel') }}</Button>
        <Button size="xs" :disabled="busy" :title="t('settings.model.saveTip', { mod })" @click="startSave">{{ t('settings.model.save.action') }}</Button>
      </div>
    </template>

    <ModelSaveDialog
      :open="!!pending"
      :summary="pending?.summary ?? { on: [], off: [] }"
      :busy="busy"
      @cancel="pending = null"
      @confirm="confirmSave"
    />
  </div>
</template>
