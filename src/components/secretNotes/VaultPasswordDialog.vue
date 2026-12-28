<script setup lang="ts">
// Change password of the secret notes vault: re-encrypts the vault under a new
// key and hands back the new recovery key (the pane shows it once). Opened from
// the vault footer, or `forced` right after an unlock with the recovery key —
// then there is no current password to type and no way to close it.
// The typed passwords live here only and are cleared whenever the dialog closes.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button, Input, Modal } from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { passwordProblem, vaultChangePassword, vaultError } from '@/lib/secretVault'

const props = defineProps<{
  open: boolean
  /** Unlocked with the recovery key: a new password is due. */
  forced: boolean
}>()

const emit = defineEmits<{
  close: []
  /** Saved; the vault's new recovery key. */
  changed: [recoveryKey: string]
  /** The change failed (the vault may have locked meanwhile). */
  failed: []
}>()

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()

const currentPw = ref('')
const newPw = ref('')
const newPw2 = ref('')
const saving = ref(false)
const newPwProblem = computed(() => (newPw.value ? passwordProblem(newPw.value, newPw2.value) : null))

watch(
  () => props.open,
  (open) => {
    if (open) return
    currentPw.value = ''
    newPw.value = ''
    newPw2.value = ''
  },
)

async function save() {
  if (saving.value || passwordProblem(newPw.value, newPw2.value)) return
  if (!props.forced && !currentPw.value) return
  saving.value = true
  try {
    const key = await vaultChangePassword(props.forced ? null : currentPw.value, newPw.value)
    toast.success(t('secretNotes.password.changed'))
    emit('changed', key)
  } catch (e) {
    const { code, wait } = vaultError(e)
    if (code) toastError(e, { fallback: t(`secretNotes.errors.${code}`, { n: wait ?? 0 }) })
    else toastError(e, { summary: t('errors.secretNotes.passwordFailed') })
    emit('failed')
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <Modal
    :open="open"
    size="sm"
    :closable="!forced"
    :dismiss-on-overlay="false"
    :title="forced ? t('secretNotes.password.afterRecovery') : t('secretNotes.password.title')"
    @close="emit('close')"
  >
    <form class="space-y-2 p-4" @submit.prevent="save">
      <p class="text-xs text-muted-foreground">{{ t('secretNotes.password.help') }}</p>
      <Input
        v-if="!forced"
        v-model="currentPw"
        type="password"
        autocomplete="current-password"
        :placeholder="t('secretNotes.password.current')"
      />
      <Input v-model="newPw" type="password" autocomplete="new-password" :placeholder="t('secretNotes.setup.password')" />
      <Input v-model="newPw2" type="password" autocomplete="new-password" :placeholder="t('secretNotes.setup.confirm')" />
      <p v-if="newPwProblem" class="text-2xs text-destructive">{{ t(`secretNotes.password.${newPwProblem}`) }}</p>
      <div class="flex items-center justify-end gap-2 pt-2">
        <Button v-if="!forced" variant="outline" size="sm" @click="emit('close')">
          {{ t('common.cancel') }}
        </Button>
        <Button
          type="submit"
          size="sm"
          :disabled="saving || !!passwordProblem(newPw, newPw2) || (!forced && !currentPw)"
        >
          {{ t('secretNotes.password.save') }}
        </Button>
      </div>
    </form>
  </Modal>
</template>
