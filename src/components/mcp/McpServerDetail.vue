<script setup lang="ts">
// Right pane of the MCP servers screen for a user server (or a new draft):
// header with the live name, meta (transport · enabled · added) and actions
// laid out like SkillDetail (Test · Save · ⋯ with export / duplicate / delete),
// then a Status section (enabled switch) and the form in flat sections. Test sits
// beside Save because both act on the form as filled in.
//
// A saved server's enable/disable applies at once (like the sidebar's power
// button), so it is not part of the dirty check; on a draft it is a form field.
// Secret VALUEs are write-only: stored keys come back without values, a blank
// value on a stored key keeps it (see lib/mcpRows toSecretEntries).
import { formatDate } from '@/lib/dateFormat'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  AlertCircle, AlertTriangle, CheckCircle2, Copy, Download, MoreHorizontal, Plug, Plus, Trash2, X, XCircle,
} from 'lucide-vue-next'
import {
  AppSelect, Badge, Banner, Button, DropdownItem, DropdownMenu, DropdownSeparator, FormField, InfoTip, Input, ToggleSwitch, Textarea, Spinner,
} from '@/components/ui'
import DetailHeader from '@/components/listDetail/DetailHeader.vue'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { backendErrorText } from '@/lib/backendError'
import {
  isFormServer,
  useMcpServersStore,
  type FormMcpServer,
  type McpTransport,
  type TestConnectionResult,
} from '@/stores/mcpServers'
import {
  blankForm,
  formFromServer,
  formPayload,
  formSnapshot,
  isRemote,
  markBlankRows,
  serverLine,
  validateForm,
  validateHintedValues,
  validateTarget,
  type FormError,
  type McpForm,
} from '@/lib/mcpRows'

const props = defineProps<{
  /** null = a new draft. A claude.ai connector has its own pane (McpConnectorDetail). */
  server: FormMcpServer | null
  /** A draft's prefill (Duplicate). */
  seed?: McpForm | null
  defaultIsCodex: boolean
  /** The enabled switch is being applied. */
  toggling: boolean
  /** One-column layout: the Test button keeps its icon and title, not its label. */
  compact?: boolean
}>()

const emit = defineEmits<{
  /** Saved; a created server reports its new id. */
  saved: [id: string]
  toggleEnabled: []
  /** `true`: the file carries the secret values too. */
  export: [includeSecrets: boolean]
  duplicate: []
  delete: []
}>()

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const store = useMcpServersStore()

const isNew = computed(() => props.server === null)

const form = ref<McpForm>(props.server ? formFromServer(props.server) : { ...blankForm(), ...props.seed })
// A draft compares against a blank form, so a prefilled one can be saved at once.
const baseline = ref(formSnapshot(props.server ? formFromServer(props.server) : blankForm(), isNew.value))

const dirty = computed(() => formSnapshot(form.value, isNew.value) !== baseline.value)

const saving = ref(false)
const testing = ref(false)
const testResult = ref<TestConnectionResult | null>(null)
const validationError = ref<FormError | null>(null)
// Errors of a single field show on that field; the env / header row errors have
// no field of their own and stay in the Banner under the header.
const ERROR_FIELD: Record<string, 'name' | 'command' | 'url'> = {
  nameRequired: 'name',
  nameFormat: 'name',
  commandRequired: 'command',
  urlRequired: 'url',
}
const rowError = computed(() =>
  validationError.value && !ERROR_FIELD[validationError.value.key] ? errorText(validationError.value) : null,
)

const remote = computed(() => isRemote(form.value.transport))
const isSse = computed(() => form.value.transport === 'sse')
/** The switch shows the saved state for a server, the draft's own otherwise. */
const enabled = computed(() => props.server?.enabled ?? form.value.enabled)

// stdio (local process) / http (remote) / sse (remote) are technical protocol
// tokens and stay verbatim.
const transportOptions = [
  { value: 'stdio', label: 'stdio (local process)' },
  { value: 'http', label: 'http (remote)' },
  { value: 'sse', label: 'sse (remote)' },
]

function seedFrom(server: FormMcpServer) {
  form.value = formFromServer(server)
  baseline.value = formSnapshot(form.value, false)
  void unmarkBlankKeys(server.id)
}

// A key saved without a value (a catalog stub) asks for one instead of showing "stored". Applied to
// the untouched form only, with its baseline, so it never marks the form dirty or drops typing. Only
// the latest ask counts: an older answer can predate a save that filled a key, and unmarking that key
// would send its blank field as an empty value on the next save.
let blankAsk = 0
async function unmarkBlankKeys(id: string) {
  const ask = ++blankAsk
  const blank = await store.blankSecretKeys(id).catch((e: unknown) => {
    console.warn('[mcp] blank secret keys failed', e)
    return null
  })
  if (!blank || ask !== blankAsk || dirty.value) return
  form.value = markBlankRows(form.value, blank)
  baseline.value = formSnapshot(form.value, false)
}
if (props.server) void unmarkBlankKeys(props.server.id)

// The store refetched (a sidebar toggle, a save, a refresh): follow it unless
// the user is mid-edit — then only the enabled state, which isn't theirs.
watch(
  () => props.server,
  (server) => {
    if (!server) return
    if (dirty.value) form.value.enabled = server.enabled
    else seedFrom(server)
  },
)

function errorText(err: FormError): string {
  return t(`mcp.editor.validation.${err.key}`, err.params ?? {})
}

function fieldError(field: 'name' | 'command' | 'url'): string | null {
  const err = validationError.value
  return err && ERROR_FIELD[err.key] === field ? errorText(err) : null
}

function toggleEnabled() {
  if (isNew.value) form.value.enabled = !form.value.enabled
  else emit('toggleEnabled')
}

function addEnvRow() {
  form.value.envRows.push({ key: '', value: '', existing: false })
}
function addHeaderRow() {
  form.value.headerRows.push({ key: '', value: '', existing: false })
}

// Tests the form as currently filled in — no save needed, new or existing.
async function handleTest() {
  const err = validateTarget(form.value) ?? validateHintedValues(form.value)
  if (err) {
    testResult.value = { ok: false, message: errorText(err) }
    return
  }
  testing.value = true
  testResult.value = null
  const p = formPayload(form.value)
  try {
    testResult.value = await store.testConnection({
      // Lets omitted secret VALUEs fall back to the stored ones.
      id: props.server?.id,
      transport: p.transport,
      command: p.command,
      args: p.args,
      url: p.url,
      env: p.env,
      headers: p.headers,
    })
  } catch (e) {
    testResult.value = { ok: false, message: backendErrorText(e, t) }
  } finally {
    testing.value = false
  }
}

async function save() {
  if (!dirty.value || saving.value) return
  const err = validateForm(form.value)
  if (err) {
    validationError.value = err
    return
  }
  validationError.value = null
  saving.value = true
  try {
    const payload = formPayload(form.value)
    if (props.server) {
      const saved = await store.updateServer({ ...payload, id: props.server.id, enabled: props.server.enabled })
      // Typed secret values are stored now: back to key-only rows.
      if (isFormServer(saved)) seedFrom(saved)
      emit('saved', saved.id)
    } else {
      const created = await store.createServer(payload)
      baseline.value = formSnapshot(form.value, true)
      emit('saved', created.id)
    }
    toast.success(t('mcp.editor.toast.saved'))
  } catch (e) {
    toastError(e, { summary: t('errors.mcp.saveFailed') })
  } finally {
    saving.value = false
  }
}

// An agent proposed this server (`mcp_server_propose`): say where from, and show what
// it would start in full — it runs with the user's rights once turned on.
const proposal = computed(() => {
  const s = props.server
  if (!s?.proposed) return null
  return {
    session: s.proposed_run_title || s.proposed_run_id || t('mcp.detail.proposal.sessionGone'),
    line: serverLine(s),
  }
})

const meta = computed(() => {
  const parts = [form.value.transport, enabled.value ? t('mcp.editor.enabled') : t('mcp.editor.disabled')]
  parts.push(
    props.server
      ? t('mcp.detail.addedOn', {
          date: formatDate(props.server.created_at),
        })
      : t('mcp.detail.notSaved'),
  )
  return parts.join(' · ')
})

function onKeydown(e: KeyboardEvent) {
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
    e.preventDefault()
    void save()
  }
}

defineExpose({ dirty })
</script>

<template>
  <section class="flex min-h-0 min-w-0 flex-1 flex-col" @keydown="onKeydown">
    <DetailHeader :title="form.name.trim() || (server?.name ?? '')" :placeholder="t('mcp.editor.newTitle')">
      <template #meta>
        {{ meta }}<template v-if="isSse && defaultIsCodex">
          ·
          <span class="font-medium text-warning" :title="t('mcp.list.claudeOnlyTitle')">
            {{ t('mcp.list.claudeOnly') }}
          </span>
        </template>
      </template>
      <template #actions>
        <Button
          variant="outline"
          size="sm"
          :disabled="testing"
          :title="t('mcp.detail.testHint')"
          :aria-label="t('mcp.editor.testConnection')"
          @click="handleTest"
        >
          <Spinner v-if="testing" size="sm" />
          <Plug v-else class="h-3.5 w-3.5" />
          <template v-if="!compact">{{ testing ? t('mcp.editor.testing') : t('mcp.editor.testConnection') }}</template>
        </Button>
        <Button size="sm" :disabled="!dirty || saving" :title="t('mcp.detail.saveHint')" @click="save">
          {{ saving ? t('mcp.editor.saving') : t('common.save') }}
        </Button>
        <DropdownMenu v-if="server" align="right">
          <template #trigger>
            <Button variant="outline" size="icon" :title="t('mcp.detail.moreActions')" :aria-label="t('mcp.detail.moreActions')">
              <MoreHorizontal class="h-3.5 w-3.5" />
            </Button>
          </template>
          <DropdownItem @click="emit('export', false)">
            <Download class="h-3.5 w-3.5" />
            {{ t('mcp.list.exportTitle') }}
          </DropdownItem>
          <DropdownItem :title="t('mcp.list.exportWithSecretsHint')" @click="emit('export', true)">
            <Download class="h-3.5 w-3.5" />
            {{ t('mcp.list.exportWithSecrets') }}
          </DropdownItem>
          <DropdownItem @click="emit('duplicate')">
            <Copy class="h-3.5 w-3.5" />
            {{ t('mcp.detail.duplicate') }}
          </DropdownItem>
          <DropdownSeparator />
          <DropdownItem variant="destructive" @click="emit('delete')">
            <Trash2 class="h-3.5 w-3.5" />
            {{ t('common.delete') }}
          </DropdownItem>
        </DropdownMenu>
      </template>
    </DetailHeader>

    <Banner
      v-if="proposal"
      tone="warning"
      :icon="AlertTriangle"
      flush
      class="shrink-0"
    >
      <p>{{ t('mcp.detail.proposal.from', { session: proposal.session }) }}</p>
      <p class="mt-1 whitespace-pre-wrap break-all font-mono">{{ proposal.line }}</p>
      <p class="mt-1">{{ t('mcp.detail.proposal.check') }}</p>
    </Banner>

    <Banner
      v-if="rowError"
      tone="warning"
      :icon="AlertCircle"
      live
      flush
      class="shrink-0"
    >
      <p class="truncate" :title="rowError">{{ rowError }}</p>
    </Banner>

    <!-- Test connection result, under the header so it shows wherever the form is scrolled. -->
    <Banner
      v-if="testResult"
      :tone="testResult.ok ? 'success' : 'destructive'"
      :icon="testResult.ok ? CheckCircle2 : XCircle"
      flush
      class="shrink-0"
    >
      {{ testResult.message }}
      <template #actions>
        <Button
          variant="ghost"
          size="icon-xs"
          :title="t('mcp.detail.dismiss')"
          :aria-label="t('mcp.detail.dismiss')"
          @click="testResult = null"
        >
          <X class="h-3 w-3" />
        </Button>
      </template>
    </Banner>

    <div class="min-h-0 flex-1 overflow-y-auto px-5">
      <div class="max-w-xl">
        <!-- Status: the enabled switch (a saved server applies at once). -->
        <DetailSection :title="t('mcp.detail.status')">
          <div class="flex items-center gap-3">
            <div class="min-w-0 flex-1">
              <div class="flex items-center gap-1.5">
                <span class="text-xs font-medium">{{ enabled ? t('mcp.editor.enabled') : t('mcp.editor.disabled') }}</span>
                <InfoTip :text="t(isNew ? 'mcp.detail.enabledHintDraft' : 'mcp.detail.enabledHint')" />
              </div>
            </div>
            <ToggleSwitch
              :checked="enabled"
              :loading="toggling"
              :label="enabled ? t('mcp.list.disable') : t('mcp.list.enable')"
              @toggle="toggleEnabled"
            />
          </div>
        </DetailSection>

        <DetailSection :title="t('mcp.editor.general')" :hint="t('mcp.detail.generalHint')">
          <FormField :label="t('mcp.editor.name')" :error="fieldError('name')">
            <Input v-model="form.name" size="sm" mono :placeholder="t('mcp.editor.namePlaceholder')" />
          </FormField>
          <FormField :label="t('mcp.editor.description')">
            <Input v-model="form.description" size="sm" :placeholder="t('mcp.editor.descriptionPlaceholder')" />
          </FormField>
          <FormField :label="t('mcp.editor.transport')">
            <AppSelect
              size="sm"
              :model-value="form.transport"
              :options="transportOptions"
              @update:model-value="(v: string) => (form.transport = v as McpTransport)"
            />
            <p v-if="isSse" class="mt-1 flex items-center gap-1 text-2xs text-warning">
              <AlertTriangle class="h-3 w-3 shrink-0" />
              {{ t('mcp.editor.sseWarning') }}
            </p>
          </FormField>
        </DetailSection>

        <!-- stdio: the process to spawn -->
        <template v-if="!remote">
          <DetailSection :title="t('mcp.editor.process')">
            <FormField :label="t('mcp.editor.command')" :error="fieldError('command')">
              <Input v-model="form.command" size="sm" mono :placeholder="t('mcp.editor.commandPlaceholder')" />
            </FormField>
            <FormField :label="t('mcp.editor.args')">
              <Textarea
                v-model="form.argsText"
                rows="3"
                placeholder="-y&#10;@modelcontextprotocol/server-filesystem"
                mono
              />
            </FormField>
          </DetailSection>

          <DetailSection :title="t('mcp.editor.environment')" :hint="t('mcp.detail.secretsHint')">
            <template #actions>
              <Button variant="outline" size="xs" @click="addEnvRow">
                <Plus class="h-3 w-3" />
                {{ t('common.add') }}
              </Button>
            </template>
            <div v-if="form.envRows.length === 0" class="text-2xs text-muted-foreground">{{ t('mcp.editor.noEnv') }}</div>
            <div v-for="(row, i) in form.envRows" :key="i" class="flex items-center gap-1.5">
              <Input v-model="row.key" size="sm" :placeholder="t('mcp.editor.keyPlaceholder')" :aria-label="t('mcp.editor.envKeyLabel')" mono class="flex-1" />
              <Input
                v-model="row.value"
                size="sm"
                type="password"
                autocomplete="off"
                :aria-label="t('mcp.editor.envValueLabel')"
                :placeholder="row.hint || (row.existing ? t('mcp.editor.unchangedPlaceholder') : t('mcp.editor.valuePlaceholder'))"
                mono
                class="flex-1"
              />
              <Badge v-if="row.existing" tone="neutral" size="xs" class="shrink-0" :title="t('mcp.editor.storedTitle')">
                {{ t('mcp.editor.stored') }}
              </Badge>
              <Button
                variant="destructive-ghost"
                size="icon-sm"
                class="shrink-0"
                :title="t('common.remove')"
                :aria-label="t('common.remove')"
                @click="form.envRows.splice(i, 1)"
              >
                <Trash2 class="h-3.5 w-3.5" />
              </Button>
            </div>
          </DetailSection>
        </template>

        <!-- http / sse: the endpoint -->
        <template v-else>
          <DetailSection :title="t('mcp.editor.endpoint')">
            <FormField :label="t('mcp.editor.url')" :error="fieldError('url')">
              <Input v-model="form.url" size="sm" mono :placeholder="t('mcp.editor.urlPlaceholder')" />
            </FormField>
          </DetailSection>

          <DetailSection :title="t('mcp.editor.headers')" :hint="t('mcp.detail.secretsHint')">
            <template #actions>
              <Button variant="outline" size="xs" @click="addHeaderRow">
                <Plus class="h-3 w-3" />
                {{ t('common.add') }}
              </Button>
            </template>
            <div v-if="form.headerRows.length === 0" class="text-2xs text-muted-foreground">{{ t('mcp.editor.noHeaders') }}</div>
            <div v-for="(row, i) in form.headerRows" :key="i" class="flex items-center gap-1.5">
              <Input v-model="row.key" size="sm" :placeholder="t('mcp.editor.authorizationPlaceholder')" :aria-label="t('mcp.editor.headerKeyLabel')" mono class="flex-1" />
              <Input
                v-model="row.value"
                size="sm"
                type="password"
                autocomplete="off"
                :aria-label="t('mcp.editor.headerValueLabel')"
                :placeholder="row.hint || (row.existing ? t('mcp.editor.unchangedPlaceholder') : t('mcp.editor.valuePlaceholder'))"
                mono
                class="flex-1"
              />
              <Badge v-if="row.existing" tone="neutral" size="xs" class="shrink-0" :title="t('mcp.editor.storedTitle')">
                {{ t('mcp.editor.stored') }}
              </Badge>
              <Button
                variant="destructive-ghost"
                size="icon-sm"
                class="shrink-0"
                :title="t('common.remove')"
                :aria-label="t('common.remove')"
                @click="form.headerRows.splice(i, 1)"
              >
                <Trash2 class="h-3.5 w-3.5" />
              </Button>
            </div>
          </DetailSection>
        </template>
      </div>
    </div>
  </section>
</template>
