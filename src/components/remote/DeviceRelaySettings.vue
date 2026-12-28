<script setup lang="ts">
// Settings → Devices, top card: what Remote Control uses — the relay (URL + auth token),
// this device's name and its master password. Another device enters that name + password
// to drive this one.
import { onMounted, ref, computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button, Input, Card, InfoTip, ToggleSwitch } from '@/components/ui'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useConfirm } from '@/composables/useConfirm'
import { useRemoteControlStore } from '@/stores/remoteControl'
import { DEVICE_ALIAS_RE } from '@/lib/remoteLogin'
import { KeyRound } from 'lucide-vue-next'
import { errorText } from '@/lib/featureGate'
import { invoke } from '@/lib/tauri'
import { relayCheckLine, type RelayCheck } from '@/lib/relayCheck'
import { enterUnlessIme } from '@/lib/imeKey'
import { legacySaltSwitch } from '@/lib/remoteLegacySalt'

// Must match `MIN_MASTER_PASSWORD_LEN` in `src-tauri/src/secrets.rs`.
const MIN_MASTER_PASSWORD_LEN = 12

const store = useRemoteControlStore()
const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { confirm } = useConfirm()

const relayUrl = ref('')
const authToken = ref('')
const savingConfig = ref(false)
const masterPassword = ref('')
const savingMasterPw = ref(false)
const deviceAlias = ref('')
// "Check relay" runs from the typed values.
const checkingRelay = ref(false)
const relayResult = ref<string | null>(null)

const status = computed(() => store.status)
const legacySalt = computed(() => legacySaltSwitch(store.status))
const savingLegacySalt = ref(false)

function fill() {
  relayUrl.value = store.status?.relay_url ?? ''
  deviceAlias.value = store.status?.device_alias ?? ''
}

onMounted(async () => {
  try {
    await store.refreshStatus()
    fill()
  } catch (e) {
    toastError(e, { summary: t('errors.remote.loadFailed') })
  }
})

async function saveConfig() {
  const url = relayUrl.value.trim()
  if (!url) {
    toast.error(t('remote.settings.toast.relayRequired'))
    return
  }
  const alias = deviceAlias.value.trim().toLowerCase()
  if (!DEVICE_ALIAS_RE.test(alias)) {
    toast.error(t('remote.settings.toast.deviceNameInvalid'))
    return
  }
  // Same rule as the backend (counts characters, like Rust's `chars()`).
  if (masterPassword.value.trim() && [...masterPassword.value].length < MIN_MASTER_PASSWORD_LEN) {
    toast.error(t('remote.settings.toast.masterTooShort', { min: MIN_MASTER_PASSWORD_LEN }))
    return
  }
  savingConfig.value = true
  try {
    await store.setConfig(url, authToken.value)
    authToken.value = '' // never keep the token around in the field
    if (alias !== (store.status?.device_alias ?? '')) await store.setDeviceAlias(alias)
    deviceAlias.value = alias
    // A non-empty field sets/updates the master password; blank leaves it
    // untouched (same "blank keeps current" convention as the auth token).
    // Clearing is done explicitly via the Clear link.
    if (masterPassword.value.trim()) {
      await store.setMasterPassword(masterPassword.value)
      masterPassword.value = ''
    }
    toast.success(t('remote.settings.toast.settingsSaved'))
  } catch (e) {
    toastError(e, { summary: t('errors.remote.saveFailed') })
  } finally {
    savingConfig.value = false
  }
}

async function checkRelay() {
  const url = relayUrl.value.trim()
  if (!url || checkingRelay.value) return
  checkingRelay.value = true
  relayResult.value = null
  try {
    const r = await invoke<RelayCheck>('remote_check_relay', {
      relayUrl: url,
      authToken: authToken.value.trim() || null,
    })
    relayResult.value = relayCheckLine(r, t)
  } catch (e) {
    relayResult.value = t('remote.settings.relayCheck.failed', { error: errorText(e, t) })
  } finally {
    checkingRelay.value = false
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

async function clearMasterPassword() {
  if (savingMasterPw.value) return
  const ok = await confirm({
    title: t('remote.settings.confirmClearMaster.title'),
    message: t('remote.settings.confirmClearMaster.message'),
    confirmLabel: t('remote.settings.confirmClearMaster.confirmLabel'),
    variant: 'destructive',
  })
  if (!ok) return
  savingMasterPw.value = true
  try {
    await store.setMasterPassword('')
    masterPassword.value = ''
    toast.success(t('remote.settings.toast.masterCleared'))
  } catch (e) {
    toastError(e, { summary: t('errors.remote.masterClearFailed') })
  } finally {
    savingMasterPw.value = false
  }
}
</script>

<template>
  <Card>
    <template #header>
      <KeyRound class="h-4 w-4 text-primary" />
      <h3 class="text-sm font-semibold">{{ t('remote.settings.identity.title') }}</h3>
      <InfoTip :text="t('remote.settings.identity.intro')" />
    </template>
    <div class="p-4 space-y-4">
      <SettingsRow search-id="devices-relayUrl" :label="t('remote.settings.relayUrl')">
        <Input
          v-model="relayUrl"
          :placeholder="t('remote.settings.relayUrlPlaceholder')"
          :disabled="savingConfig"
        />
      </SettingsRow>

      <SettingsRow search-id="devices-authToken" :label="t('remote.settings.authToken')" :hint="t('remote.settings.authTokenHint')">
        <div class="flex items-center gap-2">
          <Input
            v-model="authToken"
            type="password"
            class="flex-1"
            :placeholder="t('remote.settings.authTokenPlaceholder')"
            :disabled="savingConfig"
          />
          <span v-if="status?.has_auth_token" class="shrink-0 text-2xs text-success">{{ t('remote.settings.saved') }}</span>
        </div>
      </SettingsRow>

      <!-- Device name: picks this host's password-login code, so several
           Puppeteer hosts can share one relay (and one master password). -->
      <SettingsRow search-id="devices-deviceName" :label="t('remote.settings.deviceName')" :hint="t('remote.settings.deviceNameHint')">
        <Input
          v-model="deviceAlias"
          autocomplete="off"
          spellcheck="false"
          :placeholder="t('remote.settings.deviceNamePlaceholder')"
          :disabled="savingConfig"
          class="font-mono"
          @keydown.enter="enterUnlessIme($event, saveConfig)"
        />
        <p v-if="status?.running && status.login_slot_taken" class="mt-1 text-2xs text-warning leading-relaxed">
          {{ t('remote.settings.loginSlotTaken') }}
        </p>
      </SettingsRow>

      <!-- Master password: an optional stable code that replaces the per-join
           OTP for a single owner (falls back to OTP when unset). -->
      <SettingsRow search-id="devices-masterPassword" :label="t('remote.settings.masterPassword')" :hint="t('remote.settings.masterPasswordHint')">
        <div class="flex items-center gap-2">
          <Input
            v-model="masterPassword"
            type="password"
            class="flex-1"
            :placeholder="status?.has_master_password
              ? t('remote.settings.masterPasswordReplace')
              : t('remote.settings.masterPasswordSet')"
            :disabled="savingConfig || savingMasterPw"
            @keydown.enter="enterUnlessIme($event, saveConfig)"
          />
          <template v-if="status?.has_master_password">
            <span class="shrink-0 text-2xs text-success">{{ t('remote.settings.set') }}</span>
            <button
              type="button"
              :disabled="savingMasterPw"
              class="shrink-0 text-2xs text-muted-foreground hover:text-destructive transition-colors disabled:opacity-50"
              @click="clearMasterPassword"
            >
              {{ t('common.clear') }}
            </button>
          </template>
        </div>
      </SettingsRow>

      <!-- Old controller pages stretch the password with the salt every Host
           shared before each got its own; the Host ignores this switch until
           it has its own salt (it would refuse every password). -->
      <div class="space-y-1.5">
        <SettingsRow search-id="devices-legacyLoginSalt" :label="t('remote.settings.legacySalt')" :hint="t('remote.settings.legacySaltHint')">
          <div class="flex min-[901px]:justify-end">
            <ToggleSwitch
              size="md"
              :checked="legacySalt.checked"
              :disabled="legacySalt.disabled || savingLegacySalt"
              :loading="savingLegacySalt"
              :label="t('remote.settings.legacySalt')"
              @toggle="toggleLegacySalt"
            />
          </div>
        </SettingsRow>
        <p v-if="status && !status.has_login_salt" class="text-2xs text-muted-foreground leading-relaxed">
          {{ t('remote.settings.legacySaltNoSalt') }}
        </p>
      </div>

      <div class="flex items-center gap-2 pt-1">
        <Button variant="outline" :disabled="savingConfig" @click="saveConfig">
          {{ t('remote.settings.saveSettings') }}
        </Button>
        <Button variant="outline" data-settings-id="devices-checkRelay" :disabled="savingConfig || checkingRelay || !relayUrl.trim()" @click="checkRelay">
          {{ checkingRelay ? t('remote.settings.checkingRelay') : t('remote.settings.checkRelay') }}
        </Button>
        <span v-if="status?.device_id" class="ml-auto text-2xs text-muted-foreground font-mono">
          {{ t('remote.settings.hostLabel', { id: status.device_id.slice(0, 8) }) }}
        </span>
      </div>
      <p aria-live="polite" class="text-2xs text-muted-foreground">{{ relayResult }}</p>
    </div>
  </Card>
</template>
