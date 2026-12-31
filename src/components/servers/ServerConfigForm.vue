<script setup lang="ts">
// Config tab of a server's detail (ServerDetail): the form of one server (or of
// a new draft when `server` is null), edited inline and saved with Save /
// ⌘/Ctrl+S (bound on the shell, which calls `save`). The shell keeps it
// mounted across tab switches, so typing is never lost, and reads `dirty`
// through it.
// The host keys the shell per selection, so the form is seeded once from the
// props and later store refreshes (e.g. a test updating the status) never
// overwrite what is being typed.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useEventListener } from '@vueuse/core'
import { open } from '@tauri-apps/plugin-dialog'
import { KeyRound, Upload, X } from 'lucide-vue-next'
import { Banner, Button, FormField, InfoTip, Input, SegmentedControl } from '@/components/ui'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import ServerProtectionField from '@/components/servers/ServerProtectionField.vue'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { splitTags } from '@/lib/listGroups'
import { addTags, joinTags } from '@/lib/serverRows'
import { agentStatusWanted, ENABLE_AGENT_COMMAND, showAgentWarning, type SshAgentStatus } from '@/lib/sshAgentWarning'
import { useServersStore, type AuthMethod, type VpsServer } from '@/stores/servers'

export type ServerPrefill = Pick<VpsServer, 'label' | 'host' | 'port' | 'username' | 'auth_method' | 'tags' | 'protected'>

type Field = 'label' | 'host' | 'port' | 'username' | 'key'

const props = withDefaults(
  defineProps<{
    /** null = a new, unsaved draft. */
    server: VpsServer | null
    /** Seeds a new draft (Duplicate). */
    prefill?: ServerPrefill | null
  }>(),
  { prefill: null },
)

const emit = defineEmits<{
  saved: [server: VpsServer, created: boolean]
  /** The Label field as typed: the shell's header title follows it. */
  label: [value: string]
}>()

const store = useServersStore()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { t } = useI18n()

const label = ref('')
const host = ref('')
const port = ref('22')
const username = ref('')
const authMethod = ref<AuthMethod>('agent')
const privateKeyPath = ref('')
const privateKeySourcePath = ref('')
const tags = ref<string[]>([])
const tagInput = ref('')
const passphrase = ref('')
const isProtected = ref(false)
// True for an existing server that already has a stored passphrase; leaving
// the field blank then keeps it.
const hasStoredPassphrase = ref(false)

const saving = ref(false)
const validationError = ref<{ field: Field; message: string } | null>(null)

const isKey = computed(() => authMethod.value === 'key')

// Windows: a passphrase key needs the OpenSSH agent service (AU-30). Asked when the
// form shows key auth, and again when the window regains focus or a passphrase is
// first typed (the user may have just enabled the service); `not_applicable` off Windows.
const agentStatus = ref<SshAgentStatus | null>(null)
let agentAsking = false
async function refreshAgentStatus() {
  if (agentAsking || !agentStatusWanted(agentStatus.value, isKey.value)) return
  agentAsking = true
  // A failed ask (null) keeps the last known status, so a known `unavailable` banner stays.
  try { agentStatus.value = (await store.agentStatus()) ?? agentStatus.value } finally { agentAsking = false }
}
watch(isKey, refreshAgentStatus, { immediate: true })
watch(() => passphrase.value.length > 0, (typed) => { if (typed) void refreshAgentStatus() })
useEventListener(window, 'focus', refreshAgentStatus)
const agentWarning = computed(() => showAgentWarning(agentStatus.value, {
  isKey: isKey.value, hasStoredPassphrase: hasStoredPassphrase.value, typedPassphrase: passphrase.value,
}))

function snapshot(): string {
  return JSON.stringify([
    label.value, host.value, String(port.value), username.value, authMethod.value,
    privateKeyPath.value, privateKeySourcePath.value, joinTags(tags.value), passphrase.value, isProtected.value,
  ])
}

function applyServer(s: ServerPrefill & Partial<VpsServer>) {
  label.value = s.label
  host.value = s.host
  port.value = String(s.port)
  username.value = s.username
  authMethod.value = s.auth_method
  privateKeyPath.value = s.private_key_path ?? ''
  privateKeySourcePath.value = ''
  tags.value = splitTags(s.tags)
  tagInput.value = ''
  passphrase.value = ''
  isProtected.value = s.protected ?? false
  hasStoredPassphrase.value = s.has_passphrase ?? false
}

// A new draft's baseline is the blank form, so a duplicate's prefilled values
// count as changes and can be saved straight away.
const baseline = ref(snapshot())
if (props.server) {
  applyServer(props.server)
  baseline.value = snapshot()
} else if (props.prefill) {
  applyServer(props.prefill)
}

const dirty = computed(() => snapshot() !== baseline.value || tagInput.value.trim() !== '')
const canSave = computed(() => dirty.value && !saving.value)

// `save`: ⌘/Ctrl+S is bound on the shell, so it also works with focus on the tab strip.
defineExpose({ dirty, save: handleSave })

// Outside edits (another window, the AI via the puppeteer MCP tools) refresh a
// pane with nothing unsaved, so the next save doesn't overwrite them.
watch(
  () => props.server,
  (s) => {
    if (!s || dirty.value || saving.value) return
    applyServer(s)
    baseline.value = snapshot()
  },
)

watch(label, (value) => emit('label', value), { immediate: true })

// ── Private key ─────────────────────────────────────────────────────────────

function basename(path: string): string {
  const clean = path.trim().replace(/[/\\]+$/, '')
  if (!clean) return ''
  const slash = Math.max(clean.lastIndexOf('/'), clean.lastIndexOf('\\'))
  return slash >= 0 ? clean.slice(slash + 1) : clean
}

const selectedPrivateKeyName = computed(() => basename(privateKeySourcePath.value))
const storedPrivateKeyName = computed(() => basename(privateKeyPath.value))
const privateKeyName = computed(() => selectedPrivateKeyName.value || storedPrivateKeyName.value)
const privateKeyStateLabel = computed(() => {
  if (selectedPrivateKeyName.value) return t('servers.editor.selectedKeyFile')
  if (storedPrivateKeyName.value) return t('servers.editor.storedKeyFile')
  return t('servers.editor.noPrivateKey')
})

const authOptions = computed<{ value: AuthMethod; label: string }[]>(() => [
  { value: 'agent', label: t('servers.editor.authOptionAgent') },
  { value: 'key', label: t('servers.editor.authOptionKey') },
])

async function handleChoosePrivateKey() {
  const selected = await open({
    multiple: false,
    title: t('servers.editor.selectKeyDialog'),
  })
  const path = Array.isArray(selected) ? selected[0] : selected
  if (path) privateKeySourcePath.value = path
}

// ── Tags ────────────────────────────────────────────────────────────────────

function commitTagInput() {
  tags.value = addTags(tags.value, tagInput.value)
  tagInput.value = ''
}

function onTagKeydown(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229) return
  if (e.key === 'Enter' || e.key === ',') {
    e.preventDefault()
    commitTagInput()
  } else if (e.key === 'Backspace' && !tagInput.value && tags.value.length > 0) {
    tags.value = tags.value.slice(0, -1)
  }
}

function removeTag(tag: string) {
  tags.value = tags.value.filter((x) => x !== tag)
}

// ── Validation + save ───────────────────────────────────────────────────────

function validate(): { field: Field; message: string } | null {
  if (!label.value.trim()) return { field: 'label', message: t('servers.editor.validation.labelRequired') }
  if (!host.value.trim()) return { field: 'host', message: t('servers.editor.validation.hostRequired') }
  if (!username.value.trim()) return { field: 'username', message: t('servers.editor.validation.usernameRequired') }
  const p = Number(port.value)
  if (!Number.isInteger(p) || p < 1 || p > 65535) {
    return { field: 'port', message: t('servers.editor.validation.portRange') }
  }
  if (isKey.value && !privateKeyPath.value.trim() && !privateKeySourcePath.value.trim()) {
    return { field: 'key', message: t('servers.editor.validation.keyRequired') }
  }
  return null
}

// A shown error goes away (or moves on) as soon as the form is fixed.
watch(snapshot, () => {
  if (validationError.value) validationError.value = validate()
})

function fieldError(field: Field): string | null {
  return validationError.value?.field === field ? validationError.value.message : null
}

async function handleSave() {
  if (!canSave.value) return
  if (tagInput.value.trim()) commitTagInput()
  const err = validate()
  if (err) {
    validationError.value = err
    return
  }
  validationError.value = null
  saving.value = true

  const base = {
    label: label.value.trim(),
    host: host.value.trim(),
    port: Number(port.value),
    username: username.value.trim(),
    auth_method: authMethod.value,
    private_key_path: isKey.value ? privateKeyPath.value.trim() : null,
    private_key_source_path: isKey.value && privateKeySourcePath.value.trim()
      ? privateKeySourcePath.value.trim()
      : null,
    tags: joinTags(tags.value),
    // Omitted when blank so an existing secret is kept untouched.
    passphrase: passphrase.value.length > 0 ? passphrase.value : null,
    protected: isProtected.value,
  }
  try {
    if (props.server) {
      const updated = await store.updateServer({ id: props.server.id, ...base })
      applyServer(updated)
      baseline.value = snapshot()
      toast.success(t('servers.editor.toast.saved'))
      emit('saved', updated, false)
    } else {
      const created = await store.createServer(base)
      baseline.value = snapshot()
      toast.success(t('servers.editor.toast.saved'))
      emit('saved', created, true)
    }
  } catch (e) {
    toastError(e, { summary: t('errors.servers.saveFailed') })
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <section>
    <div class="sticky top-0 z-10 flex justify-end bg-background py-2">
      <!-- A new server is tested right after it is saved (the host does it); an edit is not. -->
      <Button
        size="xs"
        :disabled="!canSave"
        :title="server ? t('servers.detail.saveHint') : t('servers.create.saveAndTestHint')"
        @click="handleSave"
      >
        {{ saving ? t('servers.editor.saving') : server ? t('common.save') : t('servers.create.saveAndTest') }}
      </Button>
    </div>
    <!-- Connection -->
    <DetailSection :title="t('servers.editor.connection')">
      <FormField :label="t('servers.editor.label')" :error="fieldError('label')">
        <Input v-model="label" size="sm" :placeholder="t('servers.editor.labelPlaceholder')" />
      </FormField>
      <div class="flex gap-3">
        <FormField class="flex-1" :label="t('servers.editor.host')" :error="fieldError('host')">
          <Input v-model="host" size="sm" mono :placeholder="t('servers.editor.hostPlaceholder')" />
        </FormField>
        <FormField class="w-24" :label="t('servers.editor.port')" :error="fieldError('port')">
          <Input v-model="port" size="sm" type="number" mono placeholder="22" />
        </FormField>
      </div>
      <FormField :label="t('servers.editor.username')" :error="fieldError('username')">
        <Input v-model="username" size="sm" mono :placeholder="t('servers.editor.usernamePlaceholder')" />
      </FormField>
    </DetailSection>

    <!-- Authentication -->
    <DetailSection :title="t('servers.editor.authentication')">
      <div class="space-y-1.5">
        <div class="flex items-center gap-1.5">
          <SegmentedControl v-model="authMethod" :options="authOptions" class="max-w-md" />
          <InfoTip v-if="!isKey" :text="t('servers.editor.agentHint')" />
        </div>
      </div>
      <!-- The key row has no input to label, so the field names the whole group. -->
      <FormField
        v-if="isKey"
        group
        :label="t('servers.editor.privateKeyFile')"
        :tip="t('servers.editor.keyCopiedHint')"
        :error="fieldError('key')"
      >
        <div class="flex items-center gap-2">
          <div class="flex h-8 min-w-0 flex-1 items-center gap-2 rounded-md border border-border bg-muted/30 px-2.5 text-xs">
            <KeyRound class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
            <div class="min-w-0 flex-1">
              <div class="truncate font-mono" :class="privateKeyName ? 'text-foreground' : 'text-muted-foreground'">
                {{ privateKeyName || privateKeyStateLabel }}
              </div>
            </div>
            <span
              v-if="privateKeyName"
              class="shrink-0 rounded bg-muted px-1.5 py-0.5 text-2xs text-muted-foreground"
            >
              {{ privateKeyStateLabel }}
            </span>
          </div>
          <Button variant="outline" size="sm" @click="handleChoosePrivateKey">
            <Upload class="h-3.5 w-3.5" />
            {{ privateKeyName ? t('servers.editor.change') : t('servers.editor.choose') }}
          </Button>
          <Button
            v-if="privateKeySourcePath"
            variant="ghost"
            size="icon-sm"
            :title="t('servers.editor.clearSelectedKey')"
            :aria-label="t('servers.editor.clearSelectedKey')"
            @click="privateKeySourcePath = ''"
          >
            <X class="h-3.5 w-3.5" />
          </Button>
        </div>
      </FormField>
      <template v-if="isKey">
        <FormField :label="t('servers.editor.passphrase')" :tip="t('servers.editor.passphraseHint')">
          <Input
            v-model="passphrase"
            size="sm"
            type="password"
            :placeholder="hasStoredPassphrase ? t('servers.editor.passphraseUnchanged') : t('servers.editor.passphraseOptional')"
            mono
          />
        </FormField>
        <Banner v-if="agentWarning" tone="warning">
          <p class="font-medium">{{ t('servers.editor.agentUnavailableTitle') }}</p>
          <p>{{ t('servers.editor.agentUnavailableBody') }}</p>
          <code class="mt-1 block select-all break-all font-mono text-2xs">{{ ENABLE_AGENT_COMMAND }}</code>
        </Banner>
      </template>
    </DetailSection>

    <!-- Tags -->
    <DetailSection :title="t('servers.editor.tags')" :hint="t('servers.detail.tagsHint')">
      <div
        class="flex min-h-8 flex-wrap items-center gap-1 rounded-md border border-border bg-background px-1.5 py-1 focus-within:ring-1 focus-within:ring-ring"
      >
        <span
          v-for="(tag, index) in tags"
          :key="tag"
          class="flex items-center gap-0.5 rounded bg-muted py-0.5 pl-1.5 pr-0.5 text-2xs"
        >
          <!-- The first tag is the sidebar group: say so on the chip, not only in the hint. -->
          <span v-if="index === 0" class="pr-0.5 text-muted-foreground">{{ t('servers.detail.groupTag') }}</span>
          {{ tag }}
          <button
            type="button"
            class="flex h-7 w-7 cursor-pointer items-center justify-center rounded text-muted-foreground hover:bg-accent hover:text-foreground"
            :title="t('common.remove')"
            :aria-label="t('common.remove')"
            @click="removeTag(tag)"
          >
            <X class="h-2.5 w-2.5" />
          </button>
        </span>
        <input
          v-model="tagInput"
          class="h-7 min-w-24 flex-1 bg-transparent px-1 text-xs outline-none placeholder:text-muted-foreground"
          :placeholder="tags.length ? '' : t('servers.detail.tagsPlaceholder')"
          :aria-label="t('servers.editor.tags')"
          @keydown="onTagKeydown"
          @blur="commitTagInput"
        >
      </div>
    </DetailSection>

    <ServerProtectionField v-model="isProtected" />
  </section>
</template>
