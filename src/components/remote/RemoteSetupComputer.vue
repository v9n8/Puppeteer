<script setup lang="ts">
// Setup step 2: this computer's name (picks its password sign-in, so several computers
// can share one relay) and an optional master password. Both are checked before anything
// is saved; the password lives in this field until it is saved, then the field is emptied.
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button, FormField, Input } from '@/components/ui'
import { useRemoteControlStore } from '@/stores/remoteControl'
import { MIN_MASTER_PASSWORD_LEN, masterPasswordError, normalizeAlias, saveComputerName } from '@/lib/remoteSetup'
import { errorText } from '@/lib/featureGate'
import { enterUnlessIme } from '@/lib/imeKey'

const emit = defineEmits<{ next: [] }>()

const { t } = useI18n()
const store = useRemoteControlStore()

const name = ref(store.status?.device_alias ?? '')
const password = ref('')
const nameError = ref('')
const passwordError = ref('')
const saving = ref(false)

/** "Skip" saves the name only and drops whatever was typed as a password. */
async function save(withPassword: boolean) {
  if (saving.value) return
  if (!withPassword) password.value = ''
  nameError.value = ''
  passwordError.value = ''
  if (!normalizeAlias(name.value).ok) nameError.value = t('remote.setup.computer.nameInvalid')
  if (masterPasswordError(password.value)) {
    passwordError.value = t('remote.setup.computer.passwordTooShort', { min: MIN_MASTER_PASSWORD_LEN })
  }
  if (nameError.value || passwordError.value) return
  saving.value = true
  let savingPassword = false
  try {
    await saveComputerName(store, name.value, store.status?.device_alias ?? null)
    if (password.value.trim()) {
      savingPassword = true
      await store.setMasterPassword(password.value)
    }
    password.value = ''
    emit('next')
  } catch (e) {
    // A retry finds the name saved already and sends only the password.
    if (savingPassword) passwordError.value = errorText(e, t)
    else nameError.value = errorText(e, t)
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <section class="space-y-4">
    <h2 class="text-base font-semibold text-foreground">{{ t('remote.setup.computer.title') }}</h2>

    <FormField :label="t('remote.setup.computer.name')" :hint="t('remote.setup.computer.nameHint')" :error="nameError">
      <Input
        v-model="name"
        mono
        autocomplete="off"
        spellcheck="false"
        :placeholder="t('remote.setup.computer.namePlaceholder')"
        :disabled="saving"
        @keydown.enter="enterUnlessIme($event, () => save(true))"
      />
    </FormField>

    <FormField
      :label="t('remote.setup.computer.password')"
      :hint="t('remote.setup.computer.passwordHint', { min: MIN_MASTER_PASSWORD_LEN })"
      :error="passwordError"
    >
      <Input
        v-model="password"
        type="password"
        autocomplete="off"
        :disabled="saving"
        @keydown.enter="enterUnlessIme($event, () => save(true))"
      />
    </FormField>

    <div class="flex flex-wrap items-center gap-2">
      <Button :disabled="saving" @click="save(true)">{{ t('remote.setup.computer.continue') }}</Button>
      <Button variant="outline" :disabled="saving" @click="save(false)">{{ t('remote.setup.computer.skip') }}</Button>
    </div>
  </section>
</template>
