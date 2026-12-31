<script setup lang="ts">
// Settings › Security: set, change or clear the master password (a fixed password for
// signing in from a browser instead of a pairing code), and the old-controller switch,
// shown only once it can do anything. The password lives in its field until it is saved.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button, FormField, Input, ToggleSwitch } from '@/components/ui'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useConfirm } from '@/composables/useConfirm'
import { useRemoteControlStore } from '@/stores/remoteControl'
import { MIN_MASTER_PASSWORD_LEN, masterPasswordError } from '@/lib/remoteSetup'
import { legacySaltSwitch } from '@/lib/remoteLegacySalt'
import { enterUnlessIme } from '@/lib/imeKey'

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { confirm } = useConfirm()
const store = useRemoteControlStore()

const status = computed(() => store.status)
const password = ref('')
const passwordError = ref('')
const saving = ref(false)
const legacySalt = computed(() => legacySaltSwitch(store.status))
const savingLegacySalt = ref(false)

watch(password, () => {
  passwordError.value = ''
})

async function savePassword() {
  if (saving.value || !password.value.trim()) return
  if (masterPasswordError(password.value)) {
    passwordError.value = t('remote.setup.computer.passwordTooShort', { min: MIN_MASTER_PASSWORD_LEN })
    return
  }
  saving.value = true
  try {
    await store.setMasterPassword(password.value)
    password.value = ''
    toast.success(t('remote.settingsTab.security.saved'))
  } catch (e) {
    toastError(e, { summary: t('errors.remote.saveFailed') })
  } finally {
    saving.value = false
  }
}

async function clearPassword() {
  if (saving.value) return
  const ok = await confirm({
    title: t('remote.settingsTab.security.confirmClear.title'),
    message: t('remote.settingsTab.security.confirmClear.message'),
    confirmLabel: t('remote.settingsTab.security.confirmClear.confirmLabel'),
    variant: 'destructive',
  })
  if (!ok) return
  saving.value = true
  try {
    await store.setMasterPassword('')
    password.value = ''
    toast.success(t('remote.settingsTab.security.cleared'))
  } catch (e) {
    toastError(e, { summary: t('errors.remote.masterClearFailed') })
  } finally {
    saving.value = false
  }
}

async function toggleLegacySalt() {
  if (savingLegacySalt.value || legacySalt.value.disabled) return
  savingLegacySalt.value = true
  try {
    await store.setLegacyLoginSalt(!legacySalt.value.checked)
  } catch (e) {
    toastError(e, { summary: t('errors.remote.saveFailed') })
  } finally {
    savingLegacySalt.value = false
  }
}
</script>

<template>
  <FormField
    :label="t('remote.settingsTab.security.password')"
    :hint="t('remote.settingsTab.security.passwordHint', { min: MIN_MASTER_PASSWORD_LEN })"
    :error="passwordError"
  >
    <Input
      v-model="password"
      type="password"
      autocomplete="off"
      :placeholder="status?.has_master_password
        ? t('remote.settingsTab.security.placeholderReplace')
        : t('remote.settingsTab.security.placeholderNew')"
      :disabled="saving"
      @keydown.enter="enterUnlessIme($event, savePassword)"
    />
  </FormField>
  <div class="flex flex-wrap items-center gap-2">
    <Button variant="outline" :disabled="saving || !password.trim()" @click="savePassword">
      {{ t('remote.settingsTab.security.save') }}
    </Button>
    <template v-if="status?.has_master_password">
      <Button variant="destructive-ghost" :disabled="saving" @click="clearPassword">
        {{ t('remote.settingsTab.security.clear') }}
      </Button>
      <span class="text-2xs text-success">{{ t('remote.settingsTab.security.isSet') }}</span>
    </template>
  </div>

  <!-- Until this computer has its own salt (made on the first password sign-in) the backend
       ignores the switch, so it is not shown before then. -->
  <SettingsRow
    v-if="status?.has_login_salt"
    :label="t('remote.settingsTab.security.legacySalt')"
    :hint="t('remote.settingsTab.security.legacySaltHint')"
  >
    <div class="flex min-[901px]:justify-end">
      <ToggleSwitch
        size="md"
        :checked="legacySalt.checked"
        :disabled="legacySalt.disabled || savingLegacySalt"
        :loading="savingLegacySalt"
        :label="t('remote.settingsTab.security.legacySalt')"
        @toggle="toggleLegacySalt"
      />
    </div>
  </SettingsRow>
</template>
