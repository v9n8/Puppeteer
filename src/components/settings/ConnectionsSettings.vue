<script setup lang="ts">
// Settings → Connections: every account of every enabled connection type
// (lib/connectionTypes) in one list, filtered by type. A row's Validate runs the
// type's validate command; clicking the row opens the account in its type's own
// editor (edit, delete, sign in again…), and "Add connection" opens that
// editor's add flow. `filter` is v-model so `?section=github` deep links land
// on that type.
import { formatDateTime } from '@/lib/dateFormat'
import { computed, onBeforeUnmount, onMounted, ref, watch, type Component } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlertTriangle, CheckCircle2, KeyRound, LogIn, Plug, Plus, ShieldCheck } from 'lucide-vue-next'
import { invoke } from '@/lib/tauri'
import SettingsSectionHead from './SettingsSectionHead.vue'
import OffChoiceHint from './OffChoiceHint.vue'
import { Button, Card, DropdownItem, DropdownMenu, Modal, SegmentedControl, Spinner, type SegmentedOption } from '@/components/ui'
import GithubAccountsSettings from '@/components/settings/GithubAccountsSettings.vue'
import GitlabAccountsSettings from '@/components/settings/GitlabAccountsSettings.vue'
import AwsAccountsSettings from '@/components/settings/AwsAccountsSettings.vue'
import AzureAccountsSettings from '@/components/AzureAccountsSettings.vue'
import GoogleAccountsSettings from '@/components/settings/GoogleAccountsSettings.vue'
import { useConnectionSources } from '@/components/settings/useConnectionSources'
import { useProjectsStore } from '@/stores/projects'
import { useToast } from '@/composables/useToast'
import { nextRow, summarizeChecks } from '@/lib/validateAll'
import {
  CONNECTION_TYPES, buildConnectionRows, checkResult, connectionType, consumerLabelKey, editorAfterAdd, effectiveFilter, filterConnectionRows,
  type CheckResult, type ConnectionEditor, type ConnectionFilter, type ConnectionRow, type ConnectionTypeId,
} from '@/lib/connectionTypes'
import { logIgnored } from '@/lib/globalErrors'

const filter = defineModel<ConnectionFilter>('filter', { default: 'all' })
// The section stays mounted (v-show), so leaving it must stop "Validate all" too.
const props = withDefaults(defineProps<{ active?: boolean }>(), { active: true })

const { t } = useI18n()
const { sources, fetchers, types } = useConnectionSources()
const projectsStore = useProjectsStore()
const { toast } = useToast()

// Each type's editor: its add flow (no `accountId`) and one account's
// validate / edit / delete / sign-in (with it). A successful add emits `added`
// so the dialog opens the new account.
const EDITORS: Record<ConnectionTypeId, Component> = {
  github: GithubAccountsSettings,
  gitlab: GitlabAccountsSettings,
  aws: AwsAccountsSettings,
  azure: AzureAccountsSettings,
  google: GoogleAccountsSettings,
}

// SettingsView fetches GitHub / GitLab / AWS before first paint; Azure and Google
// were fetched by their own sections, now by the list that shows them.
onMounted(() => {
  fetchers.azure().catch(() => {})
  fetchers.google().catch((err) => logIgnored('connections.google', err))
  if (projectsStore.projects.length === 0) projectsStore.fetchProjects().catch(() => {})
})

const rows = computed(() => buildConnectionRows(types.value, sources.value, projectsStore.projects))
const activeFilter = computed(() => effectiveFilter(filter.value, types.value))
const visibleRows = computed(() => filterConnectionRows(rows.value, activeFilter.value))
const filterOptions = computed<SegmentedOption<ConnectionFilter>[]>(() => [
  { value: 'all', label: t('settings.connections.all') },
  ...types.value.map((def) => ({ value: def.id as ConnectionTypeId, label: t(def.labelKey), icon: def.icon })),
])

// --- Validate from the row (the editor keeps its own, fuller result) ---
const rowKey = (r: { type: string; id: string }) => `${r.type}:${r.id}`
const checks = ref<Record<string, CheckResult>>({})
const checking = ref<Record<string, boolean>>({})

async function validate(row: ConnectionRow) {
  const key = rowKey(row)
  if (checking.value[key]) return
  const def = connectionType(row.type)
  checking.value[key] = true
  delete checks.value[key]
  try {
    checks.value[key] = checkResult(def, { ok: await invoke(def.validateCommand, { id: row.id }) })
  } catch (e) {
    checks.value[key] = checkResult(def, { error: e })
  } finally {
    checking.value[key] = false
  }
  // Validating stores what it learnt (username, last check, sign-in state).
  await fetchers[row.type]().catch((err) => logIgnored('connections.refresh', err))
}

// --- Validate all: the rows on screen, one after another (never in parallel) ---
const validatingAll = ref<{ index: number; total: number } | null>(null)
let leaving = false
onBeforeUnmount(() => { leaving = true })
watch(() => props.active, (on) => { if (!on) leaving = true })

async function validateAll() {
  if (validatingAll.value) return
  leaving = false
  const list = [...visibleRows.value]
  const keys = list.map(rowKey)
  let i = 0
  for (let row = nextRow(list, i); row && !leaving; row = nextRow(list, ++i)) {
    validatingAll.value = { index: i + 1, total: list.length }
    await validate(row)
  }
  validatingAll.value = null
  if (leaving) return
  const sum = summarizeChecks(keys.map((k) => checks.value[k]))
  toast.info(t('settings.connections.validateAllSummary', { a: sum.ok, b: sum.needsLogin, c: sum.failed }), 6000)
}

// The row's last Validate result as shown: tone + text.
function checkLine(row: ConnectionRow): { outcome: CheckResult['outcome']; text: string } | null {
  const c = checks.value[rowKey(row)]
  if (!c) return null
  if (c.outcome === 'ok') return { outcome: 'ok', text: t(c.messageKey ?? 'settings.connections.check.ok') }
  if (c.outcome === 'error') return { outcome: 'error', text: c.message }
  return { outcome: c.outcome, text: t(c.messageKey) }
}

function statusText(row: ConnectionRow): string {
  if (row.status === 'validated' && row.validatedAt) {
    const d = new Date(row.validatedAt)
    if (!isNaN(d.getTime())) return t('settings.connections.status.validatedAt', { time: formatDateTime(d) })
  }
  return t(`settings.connections.status.${row.status}`)
}

// --- Editor dialog: one account, or a type's add flow ---
const editor = ref<ConnectionEditor | null>(null)
const editorDef = computed(() => (editor.value ? connectionType(editor.value.type) : null))
const editorRow = computed(() =>
  editor.value?.accountId ? rows.value.find((r) => r.type === editor.value!.type && r.id === editor.value!.accountId) : undefined,
)
const editorTitle = computed(() => {
  if (!editor.value || !editorDef.value) return ''
  const type = t(editorDef.value.labelKey)
  return editor.value.accountId ? `${type} · ${editorRow.value?.label ?? ''}` : t('settings.connections.addTitle', { type })
})

function openAccount(row: ConnectionRow) {
  editor.value = { type: row.type, accountId: row.id }
}
function openAdd(type: ConnectionTypeId) {
  editor.value = { type, accountId: null }
}
function onAdded(id: string) {
  editor.value = editorAfterAdd(editor.value, id, rows.value)
}

// Close once the account is deleted, or its type is switched off meanwhile.
watch([rows, types], () => {
  const e = editor.value
  if (!e) return
  if (!types.value.some((def) => def.id === e.type)) editor.value = null
  else if (e.accountId && !editorRow.value) editor.value = null
})
</script>

<template>
  <div class="space-y-4">
  <SettingsSectionHead :title="t('settings.sections.connections')" :intro="t('settings.connections.intro')" />
  <Card body-class="p-4 space-y-4" data-settings-id="connections-list">
    <template #header>
      <Plug class="h-3.5 w-3.5 text-muted-foreground" />
      <span class="text-xs font-semibold">{{ t('settings.connections.title') }}</span>
      <Button
        size="xs"
        variant="outline"
        class="ml-auto"
        data-settings-id="connections-validateAll"
        :disabled="!visibleRows.length || !!validatingAll"
        @click="validateAll"
      >
        <ShieldCheck class="h-3 w-3" />
        {{ validatingAll
          ? t('settings.connections.validatingAll', { i: validatingAll.index, n: validatingAll.total })
          : t('settings.connections.validateAll') }}
      </Button>
      <DropdownMenu align="right">
        <template #trigger>
          <Button size="xs">
            <Plus class="h-3 w-3" />
            {{ t('settings.connections.add') }}
          </Button>
        </template>
        <DropdownItem v-for="def in types" :key="def.id" @click="openAdd(def.id as ConnectionTypeId)">
          <component :is="def.icon" class="h-3.5 w-3.5 text-muted-foreground" />
          {{ t(def.labelKey) }}
        </DropdownItem>
        <OffChoiceHint :types="CONNECTION_TYPES" />
      </DropdownMenu>
    </template>

    <SegmentedControl v-if="types.length > 1" :model-value="activeFilter" :options="filterOptions" @update:model-value="filter = $event" />

    <!-- Unified list -->
    <div v-if="visibleRows.length" class="space-y-2">
      <div
        v-for="row in visibleRows"
        :key="rowKey(row)"
        role="button"
        tabindex="0"
        class="border border-border rounded-md p-3 flex items-center gap-3 cursor-pointer hover:bg-accent/40 transition-colors"
        :title="t('settings.connections.openHint')"
        @click="openAccount(row)"
        @keydown.enter.self="openAccount(row)"
      >
        <component :is="connectionType(row.type).icon" class="h-4 w-4 shrink-0 text-muted-foreground" />
        <div class="min-w-0 flex-1">
          <div class="text-sm font-medium flex items-center gap-1.5">
            <span class="min-w-0 truncate">{{ row.label }}</span>
            <span v-if="row.isDefault" class="shrink-0 text-2xs font-medium text-primary border border-primary/40 rounded px-1">{{ t('cloudAccounts.google.default') }}</span>
          </div>
          <div class="text-2xs text-muted-foreground truncate">
            <span>{{ t(connectionType(row.type).labelKey) }}</span>
            <span v-if="row.detail"> · {{ row.detail }}</span>
            <span v-if="row.projectCount !== null"> · {{ t('settings.connections.projects', row.projectCount) }}</span>
          </div>
          <!-- Latest row Validate result, else the stored status -->
          <div
            v-if="checkLine(row)"
            class="text-2xs truncate flex items-center gap-1"
            :class="{ ok: 'text-success', error: 'text-destructive', warn: 'text-warning', needsLogin: 'text-warning' }[checkLine(row)!.outcome]"
            :title="checkLine(row)!.text"
          >
            <CheckCircle2 v-if="checkLine(row)!.outcome === 'ok'" class="h-3 w-3 shrink-0" />
            <LogIn v-else-if="checkLine(row)!.outcome === 'needsLogin'" class="h-3 w-3 shrink-0" />
            <AlertTriangle v-else class="h-3 w-3 shrink-0" />
            <span class="truncate">{{ checkLine(row)!.text }}</span>
          </div>
          <div
            v-else
            class="text-2xs truncate"
            :class="row.status === 'needsLogin' ? 'text-warning' : 'text-muted-foreground'"
          >{{ statusText(row) }}</div>
        </div>
        <Button
          variant="outline"
          size="xs"
          class="shrink-0"
          :disabled="checking[rowKey(row)]"
          @click.stop="validate(row)"
        >
          <Spinner v-if="checking[rowKey(row)]" size="xs" />
          {{ t('settings.connections.validate') }}
        </Button>
      </div>
    </div>
    <p v-else class="text-2xs text-muted-foreground">
      {{ activeFilter === 'all'
        ? t('settings.connections.empty')
        : t('settings.connections.emptyType', { type: t(connectionType(activeFilter).labelKey) }) }}
    </p>
  </Card>

  <Modal
    :open="!!editor"
    :title="editorTitle"
    :dismiss-on-overlay="false"
    scroll-body
    @close="editor = null"
  >
    <div v-if="editor && editorDef" class="p-4 space-y-3">
      <div v-if="editor.accountId" class="text-2xs text-muted-foreground space-y-1">
        <p>
          <span class="font-medium">{{ t('settings.connections.usedBy') }}:</span>
          {{ editorDef.consumers.map((c) => t(consumerLabelKey(c))).join(' · ') }}
        </p>
        <p v-if="editorDef.secretKeys.length" class="flex items-center gap-1">
          <KeyRound class="h-3 w-3 shrink-0" />
          <span>{{ t('settings.connections.keychain') }}: {{ editorDef.secretKeys.map((k) => t(k)).join(', ') }}</span>
        </p>
      </div>
      <component :is="EDITORS[editor.type]" :account-id="editor.accountId" @added="onAdded" />
    </div>
  </Modal>
  </div>
</template>
