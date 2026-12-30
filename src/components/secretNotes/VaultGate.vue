<script setup lang="ts">
// What the Secret notes window shows while the notes are out of reach: loading,
// "create the vault" (no vault yet), "unlock" (password or recovery key) and,
// right after setup or a password change, the recovery key (shown once, until
// acknowledged). Each step is an EmptyState (icon tile, title, one line of help)
// with its form in the slot.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Check, Copy, KeyRound, LockKeyhole, ShieldCheck } from 'lucide-vue-next'
import { Banner, Button, EmptyState, FormField, Input, Spinner } from '@/components/ui'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { backendErrorText } from '@/lib/backendError'
import { featureErrorMessage } from '@/lib/featureGate'
import {
  passwordProblem,
  vaultCopyRecovery,
  vaultError,
  vaultSetup,
  vaultUnlock,
  vaultUnlockRecovery,
  type VaultStatus,
} from '@/lib/secretVault'

const props = defineProps<{
  status: VaultStatus | null
  loadError: string
  /** Shown once after setup / a password change, until acknowledged. */
  recoveryKey: string | null
}>()

const emit = defineEmits<{
  /** The vault was created: show this recovery key. */
  created: [recoveryKey: string]
  /** Unlocked; `viaRecovery` = with the recovery key (a new password is due). */
  unlocked: [viaRecovery: boolean]
  ackRecovery: []
}>()

const { t } = useI18n()
const { toastError } = useFeatureErrorToast()

function errText(e: unknown): string {
  const { code, wait } = vaultError(e)
  return code ? t(`secretNotes.errors.${code}`, { n: wait ?? 0 }) : backendErrorText(e, t)
}

// ── Recovery key ─────────────────────────────────────────────────────────────
// Copied in the backend, so the 30 s clear survives this window closing.
const copiedSecs = ref<number | null>(null)
let copiedTimer: ReturnType<typeof setTimeout> | undefined

/** The "Copied" line holds only while the backend still holds the key on the clipboard. */
function clearCopied() {
  clearTimeout(copiedTimer)
  copiedSecs.value = null
}

async function copyRecovery(key: string | null) {
  if (!key) return
  try {
    const secs = await vaultCopyRecovery(key)
    clearCopied()
    copiedSecs.value = secs
    copiedTimer = setTimeout(clearCopied, secs * 1000)
  } catch (e) {
    const { code, wait } = vaultError(e)
    if (code) toastError(e, { fallback: t(`secretNotes.errors.${code}`, { n: wait ?? 0 }) })
    else toastError(e, { summary: t('secretNotes.errors.clipboard_failed') })
  }
}

function ackRecovery() {
  clearCopied()
  emit('ackRecovery')
}

// A lock clears the clipboard at once; this gate stays mounted through it.
watch(
  () => props.status?.unlocked,
  (open) => {
    if (!open) clearCopied()
  },
)
onBeforeUnmount(clearCopied)

// ── Setup ────────────────────────────────────────────────────────────────────
const setupPw = ref('')
const setupPw2 = ref('')
const settingUp = ref(false)
const setupProblem = computed(() => (setupPw.value ? passwordProblem(setupPw.value, setupPw2.value) : null))

async function setup() {
  if (settingUp.value || passwordProblem(setupPw.value, setupPw2.value)) return
  settingUp.value = true
  try {
    const key = await vaultSetup(setupPw.value)
    setupPw.value = ''
    setupPw2.value = ''
    emit('created', key)
  } catch (e) {
    const { code, wait } = vaultError(e)
    if (code) toastError(e, { fallback: t(`secretNotes.errors.${code}`, { n: wait ?? 0 }) })
    else toastError(e, { summary: t('errors.secretNotes.setupFailed') })
  } finally {
    settingUp.value = false
  }
}

// ── Unlock ───────────────────────────────────────────────────────────────────
const unlockPw = ref('')
const useRecovery = ref(false)
const recoveryInput = ref('')
const unlocking = ref(false)
const unlockError = ref('')

async function unlock() {
  if (unlocking.value) return
  unlocking.value = true
  unlockError.value = ''
  const viaRecovery = useRecovery.value
  try {
    if (viaRecovery) await vaultUnlockRecovery(recoveryInput.value)
    else await vaultUnlock(unlockPw.value)
    unlockPw.value = ''
    recoveryInput.value = ''
    useRecovery.value = false
    emit('unlocked', viaRecovery)
  } catch (e) {
    unlockError.value = featureErrorMessage(e, t) ?? errText(e)
  } finally {
    unlocking.value = false
  }
}

function toggleRecovery() {
  useRecovery.value = !useRecovery.value
  unlockError.value = ''
}
</script>

<template>
  <div class="flex min-w-0 flex-1 items-center justify-center p-6">
    <!-- Loading / error -->
    <div v-if="!status" class="text-center text-xs">
      <Banner v-if="loadError" tone="destructive" live>{{ loadError }}</Banner>
      <Spinner v-else class="mx-auto" tone="muted" size="md" />
    </div>

    <!-- Recovery key, once (only while unlocked: it waits out a lock) -->
    <EmptyState
      v-else-if="recoveryKey && status.unlocked"
      class="w-full max-w-md"
      :icon="KeyRound"
      :title="t('secretNotes.recovery.title')"
      title-as="h2"
      :hint="t('secretNotes.recovery.help')"
    >
      <div class="mt-3 w-full">
        <p
          class="select-all break-all rounded-md border border-border/60 bg-muted/40 px-3 py-2.5 font-mono text-sm tracking-wide"
        >
          {{ recoveryKey }}
        </p>
        <Button variant="outline" size="sm" class="mt-2" @click="copyRecovery(recoveryKey)">
          <component :is="copiedSecs === null ? Copy : Check" class="h-3.5 w-3.5" />
          {{ t('secretNotes.copy') }}
        </Button>
        <!-- Always rendered: a live region added together with its text is often not read. -->
        <p role="status" class="mt-1 min-h-4 text-2xs text-muted-foreground">
          {{ copiedSecs === null ? '' : t('secretNotes.copied', { n: copiedSecs }) }}
        </p>
        <p class="mt-2 text-2xs text-warning">{{ t('secretNotes.recovery.warning') }}</p>
        <Button size="sm" class="mt-4" @click="ackRecovery">{{ t('secretNotes.recovery.done') }}</Button>
      </div>
    </EmptyState>

    <!-- No vault yet -->
    <form v-else-if="!status.exists" class="w-full max-w-sm" @submit.prevent="setup">
      <EmptyState
        :icon="ShieldCheck"
        :title="t('secretNotes.setup.title')"
        title-as="h2"
        :hint="t('secretNotes.setup.help')"
      >
        <p v-if="status.pending_count" class="text-2xs text-warning">
          {{ t('secretNotes.pending', { n: status.pending_count }) }}
        </p>
        <div class="mt-3 flex w-full flex-col gap-3 text-left">
          <FormField
            :label="t('secretNotes.setup.password')"
            :error="setupProblem === 'short' ? t('secretNotes.password.short') : null"
          >
            <Input v-model="setupPw" type="password" autocomplete="new-password" />
          </FormField>
          <FormField
            :label="t('secretNotes.setup.confirm')"
            :error="setupProblem === 'mismatch' ? t('secretNotes.password.mismatch') : null"
          >
            <Input v-model="setupPw2" type="password" autocomplete="new-password" />
          </FormField>
        </div>
        <Button type="submit" size="sm" class="mt-3 w-full" :disabled="settingUp || !!passwordProblem(setupPw, setupPw2)">
          <Spinner v-if="settingUp" size="sm" />
          <ShieldCheck v-else class="h-3.5 w-3.5" />
          {{ t('secretNotes.setup.button') }}
        </Button>
      </EmptyState>
    </form>

    <!-- Locked -->
    <form v-else class="w-full max-w-sm" @submit.prevent="unlock">
      <EmptyState
        :icon="LockKeyhole"
        :title="t('secretNotes.unlock.title')"
        title-as="h2"
        :hint="t('secretNotes.unlock.help', { n: status.note_count })"
      >
        <div class="mt-3 w-full text-left">
          <FormField v-if="!useRecovery" :label="t('secretNotes.unlock.password')" :error="unlockError || null">
            <Input v-model="unlockPw" type="password" autocomplete="current-password" autofocus />
          </FormField>
          <FormField v-else :label="t('secretNotes.unlock.recovery')" :error="unlockError || null">
            <Input v-model="recoveryInput" autocomplete="off" spellcheck="false" mono />
          </FormField>
        </div>
        <Button
          type="submit"
          size="sm"
          class="mt-3 w-full"
          :disabled="unlocking || (useRecovery ? !recoveryInput.trim() : !unlockPw)"
        >
          <Spinner v-if="unlocking" size="sm" />
          <LockKeyhole v-else class="h-3.5 w-3.5" />
          {{ t('secretNotes.unlock.button') }}
        </Button>
        <button
          v-if="status.has_recovery"
          type="button"
          class="mt-1.5 cursor-pointer text-2xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline"
          @click="toggleRecovery"
        >
          {{ useRecovery ? t('secretNotes.unlock.usePassword') : t('secretNotes.unlock.useRecovery') }}
        </button>
      </EmptyState>
    </form>
  </div>
</template>
