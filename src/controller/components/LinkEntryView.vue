<script setup lang="ts">
/**
 * Link entry (Phase 4): auto-parse the session link from the URL hash (a QR is a
 * clickable controller URL) and, on success, emit `link` WITHOUT connecting —
 * the parent then connects and waits for the Host OTP gate. A parse failure just
 * leaves the manual paste box for the user.
 */
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { KeyRound, Link2, ShieldCheck } from 'lucide-vue-next'
import { Button, Input, Spinner, Textarea } from '@/components/ui'
import { parseSessionLink, SessionLinkParseError, type SessionLinkPayload } from '../protocol'
import { LoginError, loginWithPassword, type LoginErrorCode, type LoginGrant } from '../login'
import { DEVICE_ALIAS_RE } from '@/lib/remoteLogin'
import { enterUnlessIme } from '@/lib/imeKey'

const { t } = useI18n()

const emit = defineEmits<{ link: [payload: SessionLinkPayload]; granted: [grant: LoginGrant] }>()

// Password login: for when the link is lost. The owner's master password alone
// reaches the Host through its login slot; the optional device name picks
// which Host when several share the relay (remembered for next time).
const DEVICE_KEY = 'puppeteer.controller.loginDevice'
const device = ref(readDevice())
const password = ref('')
const loggingIn = ref(false)
const loginError = ref<string | null>(null)

function readDevice(): string {
  try {
    return localStorage.getItem(DEVICE_KEY) ?? ''
  } catch {
    return ''
  }
}

function rememberDevice(name: string): void {
  try {
    if (name) localStorage.setItem(DEVICE_KEY, name)
    else localStorage.removeItem(DEVICE_KEY)
  } catch {
    // storage unavailable (private mode) — just don't remember
  }
}

async function submitPassword(): Promise<void> {
  if (loggingIn.value) return
  const name = device.value.trim().toLowerCase()
  if (!DEVICE_ALIAS_RE.test(name)) {
    loginError.value = t('controller.link.deviceInvalid')
    return
  }
  if (!password.value) {
    loginError.value = t('controller.link.passwordFirst')
    return
  }
  loggingIn.value = true
  loginError.value = null
  rememberDevice(name)
  try {
    const grant = await loginWithPassword(password.value, { device: name })
    password.value = ''
    emit('granted', grant)
  } catch (e) {
    const code = e instanceof LoginError ? e.code : 'network'
    loginError.value = loginErrorText(code)
  } finally {
    loggingIn.value = false
  }
}

const manual = ref('')
const error = ref<string | null>(null)
const autoFromUrl = ref(false)

function tryLink(raw: string): void {
  error.value = null
  try {
    emit('link', parseSessionLink(raw))
  } catch (e) {
    error.value = e instanceof SessionLinkParseError ? e.message : t('controller.link.couldNotRead')
  }
}

function submitManual(): void {
  if (!manual.value.trim()) {
    error.value = t('controller.link.pasteFirst')
    return
  }
  tryLink(manual.value)
}

// A QR that is a controller deep-link lands here with the params in the hash.
onMounted(() => {
  const hash = window.location.hash.replace(/^#/, '')
  if (!hash) return
  try {
    const payload = parseSessionLink(
      hash.includes('=') || hash.startsWith('{') ? hash : decodeURIComponent(hash),
    )
    autoFromUrl.value = true
    emit('link', payload)
  } catch {
    // Not a valid link in the URL — show the manual entry.
  }
})
/** The message for a failed password sign-in (no "connect anyway": a host
 * mismatch is recovered by pairing through a fresh session link). */
function loginErrorText(code: LoginErrorCode): string {
  switch (code) {
    case 'wrong_password':
      return t('controller.link.loginWrongPassword')
    case 'host_offline':
      return t('controller.link.loginHostOffline')
    case 'host_mismatch':
      return t('controller.link.loginHostMismatch')
    case 'host_outdated':
      return t('controller.link.loginHostOutdated')
    default:
      return t('controller.link.loginNetwork')
  }
}
</script>

<template>
  <div class="min-h-dvh flex items-center justify-center px-4 py-10 bg-background text-foreground">
    <div class="w-full max-w-md space-y-6">
      <div class="text-center space-y-2">
        <div class="inline-flex h-12 w-12 items-center justify-center rounded-xl bg-primary/15 text-primary">
          <ShieldCheck class="h-6 w-6" />
        </div>
        <h1 class="text-lg font-semibold">{{ t('controller.link.title') }}</h1>
        <p class="text-sm text-muted-foreground">
          {{ t('controller.link.subtitle') }}
        </p>
      </div>

      <div v-if="autoFromUrl" class="text-center text-sm text-muted-foreground">
        {{ t('controller.link.connectingFromScan') }}
      </div>

      <div class="space-y-3">
        <label for="controller-link" class="block text-xs font-medium uppercase tracking-wider text-muted-foreground">
          {{ t('controller.link.controllerLink') }}
        </label>
        <Textarea
          id="controller-link"
          v-model="manual"
          :rows="4"
          :placeholder="t('controller.link.linkPlaceholder')"
          class="font-mono text-xs"
          @keydown.meta.enter="enterUnlessIme($event, submitManual)"
          @keydown.ctrl.enter="enterUnlessIme($event, submitManual)"
        />
        <Button variant="primary" class="w-full" @click="submitManual">
          <Link2 class="h-4 w-4" /> {{ t('controller.link.continue') }}
        </Button>
        <p v-if="error" role="alert" class="text-sm text-destructive text-center">{{ error }}</p>
      </div>

      <div class="space-y-3 border-t border-border pt-6">
        <label class="block text-xs font-medium uppercase tracking-wider text-muted-foreground">
          {{ t('controller.link.passwordLabel') }}
        </label>
        <form class="space-y-3" @submit.prevent="submitPassword">
          <Input
            v-model="device"
            autocomplete="off"
            autocapitalize="none"
            spellcheck="false"
            :aria-label="t('controller.link.deviceLabel')"
            :placeholder="t('controller.link.devicePlaceholder')"
            :disabled="loggingIn"
          />
          <Input
            v-model="password"
            type="password"
            autocomplete="current-password"
            :aria-label="t('controller.link.passwordLabel')"
            :placeholder="t('controller.link.passwordPlaceholder')"
            :disabled="loggingIn"
          />
          <Button type="submit" variant="outline" class="w-full" :disabled="loggingIn">
            <Spinner v-if="loggingIn" size="md" />
            <KeyRound v-else class="h-4 w-4" />
            {{ loggingIn ? t('controller.link.passwordWorking') : t('controller.link.passwordLogin') }}
          </Button>
        </form>
        <p v-if="loginError" role="alert" class="text-sm text-destructive text-center">{{ loginError }}</p>
        <p class="text-2xs leading-relaxed text-muted-foreground text-center">
          {{ t('controller.link.passwordHint') }}
        </p>
      </div>

      <p class="text-2xs leading-relaxed text-muted-foreground text-center">
        {{ t('controller.link.e2eNote') }}
      </p>
    </div>
  </div>
</template>
