<script setup lang="ts">
// Settings → Backup & restore → Automatic backup: the same file as a manual export, written on a
// schedule into a folder the user picks. Every setting is per computer (never in a backup); the
// password for the secrets lives in the OS secret store, never in the UI after it is set.
import { computed, onMounted, onUnmounted, ref, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { open } from '@tauri-apps/plugin-dialog'
import { documentDir } from '@tauri-apps/api/path'
import { FolderOpen, KeyRound, RefreshCw } from 'lucide-vue-next'
import { Button, InfoTip, Input, SectionLabel, SegmentedControl, Spinner, ToggleSwitch, type SegmentedOption } from '@/components/ui'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { invoke } from '@/lib/tauri'
import { formatDateTimeFull } from '@/lib/dateFormat'
import { formatSize } from '@/lib/formatSize'
import {
  BUSY,
  MAX_KEEP,
  MIN_KEEP,
  canEnable,
  errorKey,
  keepInRange,
  passwordError,
  refreshDelay,
  type AutoBackupInterval,
  type AutoBackupStatus,
} from '@/lib/autoBackup'

const MIN_PASSWORD = 8
/** Quick status reads after a save that can start a run (the backend runs it in the background). */
const QUICK_READS = 3

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()

const status = ref<AutoBackupStatus | null>(null)
const saving = ref(false)
const running = ref(false)
const password = ref('')
const passwordConfirm = ref('')

const intervalOptions = computed<SegmentedOption<AutoBackupInterval>[]>(() => [
  { value: 'daily', label: t('autoBackup.daily') },
  { value: 'weekly', label: t('autoBackup.weekly') },
])

const passwordProblemKind = computed(() => passwordError(password.value, passwordConfirm.value, MIN_PASSWORD))
const passwordProblem = computed(() => {
  switch (passwordProblemKind.value) {
    case 'tooShort': return t('autoBackup.passwordTooShort', { n: MIN_PASSWORD })
    case 'mismatch': return t('autoBackup.passwordMismatch')
    default: return ''
  }
})
// A FormField cannot sit in a SettingsRow (the row is the field frame), so the two fields wire the
// error by hand: shown once a password is typed, on the field it is about.
const passwordErrorId = useId()
const shownPasswordProblem = computed(() => (password.value ? passwordProblem.value : ''))
function passwordFieldInvalid(field: 'tooShort' | 'mismatch') {
  return !!shownPasswordProblem.value && passwordProblemKind.value === field
}

function when(value: string | null) {
  if (!value) return ''
  const date = new Date(value)
  return Number.isNaN(date.getTime()) ? value : formatDateTimeFull(date)
}

const lastLine = computed(() => {
  const s = status.value
  if (!s?.lastAt) return t('autoBackup.never')
  const line = t('autoBackup.last', { time: when(s.lastAt), size: formatSize(s.lastSize ?? 0) })
  if (s.lastWithSecrets === null) return line
  return `${line} · ${t(s.lastWithSecrets ? 'autoBackup.withSecrets' : 'autoBackup.withoutSecrets')}`
})

const lastError = computed(() => {
  const e = status.value?.lastError
  if (!e) return ''
  const reason = t(errorKey(e.code))
  return t('autoBackup.lastError', { error: e.detail ? `${reason} (${e.detail})` : reason })
})

// `failed` names what the command was doing; the raw error shows under it.
async function call(command: string, args?: Record<string, unknown>, failed = t('autoBackup.saveFailed')) {
  try {
    status.value = await invoke<AutoBackupStatus>(command, args)
    return true
  } catch (e) {
    if (String(e) === BUSY) toast.error(t('autoBackup.alreadyRunning'))
    else toastError(e, { summary: failed })
    return false
  }
}

// No event comes from the backend's check: the status is read again while the panel is open,
// soon after a save (which may start a run) and while a run is going, else once a minute.
let quickLeft = 0
let timer: ReturnType<typeof setTimeout> | undefined
let mounted = true

function schedule() {
  clearTimeout(timer)
  if (!mounted) return
  timer = setTimeout(async () => {
    quickLeft = Math.max(0, quickLeft - 1)
    await refresh()
    schedule()
  }, refreshDelay(status.value?.running ?? false, quickLeft))
}

/** Read the status again without a toast (also after a manual export / import, see `SettingsBackup.vue`). */
async function refresh() {
  try {
    status.value = await invoke<AutoBackupStatus>('get_auto_backup_status')
  } catch (e) {
    console.warn('[auto-backup] status read failed', e)
  }
}

async function save(patch: Partial<Pick<AutoBackupStatus, 'enabled' | 'dir' | 'interval' | 'keep'>>) {
  const s = status.value
  if (!s || saving.value) return
  const next = { enabled: s.enabled, dir: s.dir, interval: s.interval, keep: s.keep, ...patch }
  saving.value = true
  try {
    if (await call('set_auto_backup_config', next) && next.enabled) {
      quickLeft = QUICK_READS
      schedule()
    }
  } finally {
    saving.value = false
  }
}

async function chooseFolder() {
  // Opens on Documents; no sync folder is guessed for the user.
  const defaultPath = await documentDir().catch(() => undefined)
  const selected = await open({ directory: true, multiple: false, defaultPath })
  if (!selected || Array.isArray(selected)) return
  await save({ dir: selected })
}

async function openFolder() {
  if (!status.value?.dir) return
  try {
    await invoke('open_in_folder', { path: status.value.dir })
  } catch (e) {
    toastError(e, { summary: t('autoBackup.openFolderFailed') })
  }
}

function setKeep(input: HTMLInputElement) {
  const n = Number(input.value)
  if (!keepInRange(n)) {
    // Back to the saved value, so the field never shows a number that is not in effect.
    input.value = String(status.value?.keep ?? '')
    toast.error(t('autoBackup.keepRange', { min: MIN_KEEP, max: MAX_KEEP }))
    return
  }
  if (n !== status.value?.keep) void save({ keep: n })
}

async function setPassword() {
  if (passwordProblem.value) return
  if (await call('set_auto_backup_password', { password: password.value })) {
    password.value = ''
    passwordConfirm.value = ''
  }
}

async function runNow() {
  if (running.value) return
  running.value = true
  try {
    if (await call('run_auto_backup_now', undefined, t('autoBackup.runFailed')) && !status.value?.lastError) toast.success(t('autoBackup.done'))
  } finally {
    running.value = false
  }
}

onMounted(async () => {
  await call('get_auto_backup_status', undefined, t('autoBackup.loadFailed'))
  schedule()
})
onUnmounted(() => {
  mounted = false
  clearTimeout(timer)
})

defineExpose({ refresh })
</script>

<template>
  <section v-if="status" class="space-y-3">
    <SectionLabel>
      {{ t('autoBackup.title') }}
      <template #actions><InfoTip :text="`${t('autoBackup.help')}\n\n${t('autoBackup.oneFolderPerComputer')}`" /></template>
    </SectionLabel>

    <SettingsRow :label="t('autoBackup.enable')">
      <div class="flex min-[901px]:justify-end">
        <ToggleSwitch
          size="md"
          :checked="status.enabled"
          :disabled="saving || (!status.enabled && !canEnable(status))"
          :label="t('autoBackup.enable')"
          @toggle="save({ enabled: !status.enabled })"
        />
      </div>
    </SettingsRow>

    <SettingsRow :label="t('autoBackup.folder')" stacked>
      <div class="flex flex-wrap items-center gap-2">
        <span class="min-w-0 flex-1 truncate font-mono text-2xs" :class="!status.dir && 'text-muted-foreground'" :title="status.dir ?? ''">
          {{ status.dir ?? t('autoBackup.noFolder') }}
        </span>
        <Button variant="outline" size="sm" :disabled="saving" @click="chooseFolder">{{ t('autoBackup.choose') }}</Button>
        <Button variant="ghost" size="sm" :disabled="!status.dir" @click="openFolder">
          <FolderOpen class="h-3.5 w-3.5" />
          {{ t('autoBackup.openFolder') }}
        </Button>
      </div>
    </SettingsRow>

    <SettingsRow :label="t('autoBackup.every')">
      <SegmentedControl
        :model-value="status.interval"
        :options="intervalOptions"
        :stretch="false"
        radio
        :aria-label="t('autoBackup.every')"
        @update:model-value="save({ interval: $event })"
      />
    </SettingsRow>

    <SettingsRow :label="t('autoBackup.keepCount')" :hint="t('autoBackup.keep', { n: status.keep })">
      <Input
        class="w-24"
        type="number"
        :min="MIN_KEEP"
        :max="MAX_KEEP"
        :model-value="status.keep"
        :aria-label="t('autoBackup.keepCount')"
        @change="setKeep($event.target as HTMLInputElement)"
      />
    </SettingsRow>

    <SettingsRow :label="t('autoBackup.password')" :hint="t('autoBackup.passwordHint')" stacked>
      <div v-if="status.hasPassword" class="flex flex-wrap items-center gap-2">
        <p class="flex flex-1 items-start gap-1.5 text-2xs text-muted-foreground">
          <KeyRound class="mt-px h-3 w-3 shrink-0" />
          {{ t('autoBackup.passwordSet') }}
        </p>
        <Button variant="ghost" size="sm" @click="call('clear_auto_backup_password')">{{ t('autoBackup.clearPassword') }}</Button>
      </div>
      <div v-else class="space-y-2">
        <p class="flex items-start gap-1.5 text-2xs text-warning">
          <KeyRound class="mt-px h-3 w-3 shrink-0" />
          {{ t('autoBackup.noSecrets') }}
        </p>
        <!-- Two fields in one row: each needs its own name, or both read as the row label. -->
        <Input
          v-model="password"
          type="password"
          autocomplete="new-password"
          :placeholder="t('autoBackup.passwordNew', { n: MIN_PASSWORD })"
          :aria-label="t('autoBackup.passwordNew', { n: MIN_PASSWORD })"
          :aria-invalid="passwordFieldInvalid('tooShort') || undefined"
          :aria-describedby="passwordFieldInvalid('tooShort') ? passwordErrorId : undefined"
        />
        <Input
          v-model="passwordConfirm"
          type="password"
          autocomplete="new-password"
          :placeholder="t('autoBackup.passwordConfirm')"
          :aria-label="t('autoBackup.passwordConfirm')"
          :aria-invalid="passwordFieldInvalid('mismatch') || undefined"
          :aria-describedby="passwordFieldInvalid('mismatch') ? passwordErrorId : undefined"
        />
        <p v-if="shownPasswordProblem" :id="passwordErrorId" role="alert" class="text-2xs text-destructive">{{ shownPasswordProblem }}</p>
        <Button size="sm" variant="outline" :disabled="!!passwordProblem" @click="setPassword">{{ t('autoBackup.setPassword') }}</Button>
      </div>
    </SettingsRow>

    <div class="space-y-0.5 text-2xs text-muted-foreground">
      <div>{{ lastLine }}</div>
      <div v-if="lastError" class="text-destructive">{{ lastError }}</div>
      <div v-if="status.lastExportAt">{{ t('autoBackup.lastExport', { time: when(status.lastExportAt) }) }}</div>
      <div v-if="status.lastImportAt">{{ t('autoBackup.lastImport', { time: when(status.lastImportAt) }) }}</div>
    </div>

    <Button size="sm" :disabled="running || !status.dir" @click="runNow">
      <Spinner v-if="running" size="sm" />
      <RefreshCw v-else class="h-3.5 w-3.5" />
      {{ t('autoBackup.runNow') }}
    </Button>
  </section>
</template>
