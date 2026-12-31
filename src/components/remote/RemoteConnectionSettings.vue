<script setup lang="ts">
// Settings › Connection: the relay URL and token (saved together, checked on demand) and
// this computer's name, saved on its own: renaming never needs the relay. The token lives
// in its field until it is saved, then the field is emptied.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button, FormField, Input } from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { useRemoteControlStore } from '@/stores/remoteControl'
import { relayCheckLine } from '@/lib/relayCheck'
import { relayErrorField, relayFieldsError, saveComputerName } from '@/lib/remoteSetup'
import { errorText } from '@/lib/featureGate'
import { enterUnlessIme } from '@/lib/imeKey'

const { t } = useI18n()
const { toast } = useToast()
const store = useRemoteControlStore()

const status = computed(() => store.status)
const hasSavedToken = computed(() => status.value?.has_auth_token ?? false)

const url = ref(status.value?.relay_url ?? '')
const token = ref('')
const urlError = ref('')
const tokenError = ref('')
const savingRelay = ref(false)
const checking = ref(false)
const checkLine = ref('')

const name = ref(status.value?.device_alias ?? '')
const nameError = ref('')
const savingName = ref(false)

watch([url, token], () => {
  urlError.value = ''
  tokenError.value = ''
})
watch(name, () => {
  nameError.value = ''
})

async function saveRelay() {
  if (savingRelay.value) return
  const missing = relayFieldsError(url.value, token.value, hasSavedToken.value)
  if (missing === 'urlRequired') urlError.value = t('remote.setup.relay.urlRequired')
  if (missing === 'tokenRequired') tokenError.value = t('remote.setup.relay.tokenRequired')
  if (missing) return
  savingRelay.value = true
  try {
    await store.setConfig(url.value.trim(), token.value)
    token.value = ''
    toast.success(t('remote.settingsTab.connection.saved'))
  } catch (e) {
    if (relayErrorField(e) === 'token') tokenError.value = errorText(e, t)
    else urlError.value = errorText(e, t)
  } finally {
    savingRelay.value = false
  }
}

/** Tries the typed values without saving them; a blank token checks the saved one. */
async function checkRelay() {
  if (checking.value) return
  if (!url.value.trim()) {
    checkLine.value = t('remote.setup.relay.urlRequired')
    return
  }
  checking.value = true
  checkLine.value = ''
  try {
    checkLine.value = relayCheckLine(await store.checkRelay(url.value.trim(), token.value), t)
  } catch (e) {
    checkLine.value = t('remote.settings.relayCheck.failed', { error: errorText(e, t) })
  } finally {
    checking.value = false
  }
}

async function saveName() {
  if (savingName.value) return
  savingName.value = true
  try {
    const result = await saveComputerName(store, name.value, status.value?.device_alias ?? null)
    if (result === 'invalid') {
      nameError.value = t('remote.setup.computer.nameInvalid')
    } else {
      // Show the name as stored (` Mac-Mini` reads `mac-mini`), saved now or already.
      name.value = status.value?.device_alias ?? ''
      if (result === 'saved') toast.success(t('remote.settingsTab.connection.nameSaved'))
    }
  } catch (e) {
    nameError.value = errorText(e, t)
  } finally {
    savingName.value = false
  }
}
</script>

<template>
  <FormField :label="t('remote.setup.relay.url')" :error="urlError" required>
    <Input
      v-model="url"
      mono
      autocomplete="off"
      spellcheck="false"
      :placeholder="t('remote.setup.relay.urlPlaceholder')"
      :disabled="savingRelay"
      @keydown.enter="enterUnlessIme($event, saveRelay)"
    />
  </FormField>
  <FormField :label="t('remote.setup.relay.token')" :error="tokenError" :required="!hasSavedToken">
    <Input
      v-model="token"
      type="password"
      autocomplete="off"
      :placeholder="hasSavedToken ? t('remote.setup.relay.tokenSavedPlaceholder') : t('remote.setup.relay.tokenPlaceholder')"
      :disabled="savingRelay"
      @keydown.enter="enterUnlessIme($event, saveRelay)"
    />
  </FormField>
  <div class="flex flex-wrap items-center gap-2">
    <Button variant="outline" :disabled="savingRelay" @click="saveRelay">{{ t('remote.settingsTab.connection.save') }}</Button>
    <Button variant="outline" :disabled="savingRelay || checking" @click="checkRelay">
      {{ checking ? t('remote.settingsTab.connection.checking') : t('remote.settingsTab.connection.check') }}
    </Button>
  </div>
  <p aria-live="polite" class="text-2xs text-muted-foreground">{{ checkLine }}</p>

  <div class="space-y-2 border-t border-border/60 pt-4">
    <FormField :label="t('remote.setup.computer.name')" :hint="t('remote.setup.computer.nameHint')" :error="nameError">
      <Input
        v-model="name"
        mono
        autocomplete="off"
        spellcheck="false"
        :placeholder="t('remote.setup.computer.namePlaceholder')"
        :disabled="savingName"
        @keydown.enter="enterUnlessIme($event, saveName)"
      />
    </FormField>
    <p v-if="status?.running && status.login_slot_taken" class="text-2xs text-warning leading-relaxed">
      {{ t('remote.settingsTab.connection.loginSlotTaken') }}
    </p>
    <div class="flex flex-wrap items-center gap-2">
      <Button variant="outline" :disabled="savingName" @click="saveName">{{ t('remote.settingsTab.connection.nameSave') }}</Button>
      <span v-if="status?.device_id" class="ml-auto font-mono text-2xs text-muted-foreground">
        {{ t('remote.settingsTab.connection.computerId', { id: status.device_id.slice(0, 8) }) }}
      </span>
    </div>
  </div>
</template>
