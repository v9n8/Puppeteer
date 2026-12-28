<script setup lang="ts">
// The backup's AWS SSO profile definitions in the import dialog: what appending them to ~/.aws/config would do,
// with a button of its own (the Import button never writes that file). After the write, each added profile
// offers the existing SSO sign-in. Hidden while the AWS accounts feature is off.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { backendErrorText } from '@/lib/backendError'
import { FilePlus, Loader2, LogIn } from 'lucide-vue-next'
import { Badge, Button, Checkbox, InfoTip } from '@/components/ui'
import { useFeaturesStore } from '@/stores/features'
import { useAwsAccountsStore } from '@/stores/awsAccounts'
import { invoke } from '@/lib/tauri'
import {
  defaultTicks,
  errorKey,
  isSelectable,
  pickedNames,
  reasonKey,
  stateKey,
  type ApplyResult,
  type ProfilePreview,
  type ProfileRow,
  type ProfileState,
} from '@/lib/awsProfileImport'

const props = defineProps<{ path: string }>()
const { t } = useI18n()
const features = useFeaturesStore()
const awsAccounts = useAwsAccountsStore()

const rows = ref<ProfileRow[]>([])
const ticks = ref<Record<string, boolean>>({})
const loadError = ref('')
const applying = ref(false)
const result = ref<ApplyResult | null>(null)
const signingIn = ref<Record<string, boolean>>({})
const signInErrors = ref<Record<string, string>>({})

const enabled = computed(() => features.isOn('infra_access.aws'))
const picked = computed(() => pickedNames(rows.value, ticks.value))
const canApply = computed(() => rows.value.some(isSelectable))
const visible = computed(() => enabled.value && (rows.value.length > 0 || !!loadError.value || !!result.value))

const STATE_TONE: Record<ProfileState, 'primary' | 'neutral' | 'warning' | 'error'> = {
  willAdd: 'primary',
  exists: 'neutral',
  conflict: 'warning',
  refused: 'error',
}

// Bumped by every preview request: an answer for an older file (or an older click) is dropped.
let latest = 0

async function load() {
  const request = ++latest
  loadError.value = ''
  if (!enabled.value) {
    rows.value = []
    return
  }
  try {
    const preview = await invoke<ProfilePreview>('aws_profiles_preview', { path: props.path })
    if (request !== latest) return
    rows.value = preview.rows
    ticks.value = defaultTicks(preview.rows)
    if (preview.failure) loadError.value = t(errorKey(preview.failure.code), { detail: preview.failure.detail })
  } catch (e) {
    if (request !== latest) return
    rows.value = []
    loadError.value = backendErrorText(e, t)
  }
}

watch(
  () => [props.path, enabled.value] as const,
  () => {
    result.value = null
    void load()
  },
  { immediate: true },
)

function setTick(row: ProfileRow, on: boolean) {
  ticks.value = { ...ticks.value, [row.name]: on }
}

async function apply() {
  if (applying.value || !picked.value.length) return
  const path = props.path
  applying.value = true
  try {
    const answer = await invoke<ApplyResult>('aws_profiles_apply', { path, names: picked.value })
    if (path !== props.path) return
    result.value = answer
    await load()
  } catch (e) {
    if (path === props.path) loadError.value = backendErrorText(e, t)
  } finally {
    applying.value = false
  }
}

async function signIn(name: string) {
  signingIn.value = { ...signingIn.value, [name]: true }
  signInErrors.value = { ...signInErrors.value, [name]: '' }
  try {
    await awsAccounts.ssoLoginProfile(name)
  } catch (e) {
    signInErrors.value = { ...signInErrors.value, [name]: backendErrorText(e, t) }
  } finally {
    signingIn.value = { ...signingIn.value, [name]: false }
  }
}
</script>

<template>
  <div v-if="visible" class="space-y-1.5">
    <div class="flex items-center gap-1.5">
      <p class="text-xs font-medium">{{ t('backupImport.aws.title') }}</p>
      <InfoTip :text="t('backupImport.aws.help')" />
    </div>
    <p v-if="loadError" class="text-2xs text-destructive">{{ loadError }}</p>

    <ul v-if="rows.length" class="rounded-md border border-border/60 divide-y divide-border/60">
      <li v-for="(row, i) in rows" :key="`${row.name}#${i}`" class="flex items-center gap-2 px-2 py-1.5 text-xs">
        <Checkbox
          v-if="isSelectable(row)"
          :model-value="ticks[row.name] === true"
          :label="row.name"
          @update:model-value="setTick(row, $event)"
        />
        <span v-else class="inline-block w-4" />
        <span class="min-w-0 flex-1">
          <span class="block truncate font-mono" :title="row.name">{{ row.name }}</span>
          <span v-if="row.startUrl" class="block truncate text-2xs text-muted-foreground" :title="row.startUrl">
            {{ row.startUrl }}
          </span>
          <span v-if="row.reason" class="block text-2xs text-warning">
            {{ t(reasonKey(row.reason), { session: row.ssoSession ?? '' }) }}
          </span>
        </span>
        <Badge :tone="STATE_TONE[row.state] ?? 'neutral'" size="xs" class="shrink-0">{{ t(stateKey(row)) }}</Badge>
      </li>
    </ul>

    <Button v-if="canApply" variant="outline" size="sm" :disabled="applying || !picked.length" @click="apply">
      <component :is="applying ? Loader2 : FilePlus" class="h-3.5 w-3.5" :class="{ 'animate-spin': applying }" />
      {{ applying ? t('backupImport.aws.applying') : t('backupImport.aws.apply') }}
    </Button>

    <div v-if="result" class="space-y-1 text-2xs">
      <p v-if="result.failure" class="text-destructive">
        {{ t(errorKey(result.failure.code), { detail: result.failure.detail }) }}
      </p>
      <template v-else>
        <p>
          {{ result.added.length ? t('backupImport.aws.added', { n: result.added.length }, result.added.length) : t('backupImport.aws.nothingAdded') }}
        </p>
        <p v-if="result.backupPath" class="break-all text-muted-foreground">
          {{ t('backupImport.aws.backupAt', { path: result.backupPath }) }}
        </p>
        <ul v-if="result.added.length" class="space-y-1">
          <li v-for="profile in result.added" :key="profile.name" class="flex items-center gap-2">
            <span class="min-w-0 flex-1">
              <span class="block truncate font-mono text-xs">{{ profile.name }}</span>
              <span v-if="profile.startUrl" class="block truncate text-muted-foreground" :title="profile.startUrl">
                {{ profile.startUrl }}
              </span>
              <span v-if="signInErrors[profile.name]" class="block text-destructive">
                {{ t('backupImport.aws.loginFailed', { error: signInErrors[profile.name] }) }}
              </span>
            </span>
            <Button variant="ghost" size="sm" :disabled="signingIn[profile.name]" @click="signIn(profile.name)">
              <component
                :is="signingIn[profile.name] ? Loader2 : LogIn"
                class="h-3.5 w-3.5"
                :class="{ 'animate-spin': signingIn[profile.name] }"
              />
              {{ t('backupImport.aws.login') }}
            </Button>
          </li>
        </ul>
      </template>
    </div>
  </div>
</template>
