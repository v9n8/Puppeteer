<script setup lang="ts">
// Phone pairing panel. A small state machine that walks the Owner through:
// create link → phone scans → pairing code shown → connected. No dialog chrome
// (no close button, no focus trap), so it works inside RemoteSessionModal and
// straight on a page.
//
// Flow:
//   creating          → invoke createSessionLink(runId); spinner. Without a run
//                       the backend lands the controller on the latest run.
//                       The run is only where the phone lands first: a paired
//                       phone can drive any run, so a run change keeps the panel.
//   waiting-for-scan   → show QR + copy link; wait for the phone to join
//   controller-joined  → the phone requested a session; show the pairing code large
//   connected          → the phone finished the code handshake; live control
//   paired             → a phone is paired but not attached; a new link signs it out
//   auth-failed        → wrong code; show reason + attempts; allow regenerate
//   expired / error    → offer to create a fresh link
//
// Secrets: the controller link carries `link_secret` in the URL HASH so it
// never hits relay/server logs. The pairing code (OTP) is shown out-of-band on
// this screen: it lives only in a ref here, is cleared as soon as it is not
// shown, and is never logged, toasted or handed to the store.
import { ref, computed, onMounted, onBeforeUnmount, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { Button, Spinner } from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { useConfirm } from '@/composables/useConfirm'
import { backendErrorText } from '@/lib/backendError'
import { logIgnored } from '@/lib/globalErrors'
import { useRemoteControlStore, type SessionLink } from '@/stores/remoteControl'
import PairingQr from './PairingQr.vue'
import {
  Radio, Copy, Check, ShieldCheck, ShieldAlert, RotateCcw, Smartphone,
} from 'lucide-vue-next'
import { errorText } from '@/lib/featureGate'
import { visibleInterval } from '@/lib/visibleInterval'
import {
  authFailKey, formatCountdown, formatPairingCode, hasPairedPhone, idleLeft, needsRepairConfirm, pairingStep,
  secondsLeft, type PairedStatus, type PairingPhase,
} from '@/lib/remotePairing'

const props = defineProps<{
  runId?: string
}>()

const emit = defineEmits<{ paired: []; cancel: []; openSettings: [] }>()

const store = useRemoteControlStore()
const { t } = useI18n()
const { toast } = useToast()
const { confirm } = useConfirm()

const phase = ref<PairingPhase>('creating')
const link = ref<SessionLink | null>(null)
const linkUrl = ref('')
const errorMsg = ref('')
const copied = ref(false)
const enabling = ref(false)

// When Remote Control is off, the agent can only be started if a relay URL is
// already saved (mirrors the Settings `canToggle` guard). Otherwise we route the
// owner to Settings to configure the relay first.
const canEnableHere = computed(() => !!store.status?.relay_url?.trim())

// Auth state (from remote://controller-requested-session / auth-failed).
const otp = ref('')
const otpExpiresAt = ref(0)
const attemptsLeft = ref<number | null>(null)
const authReason = ref('')

// Clock driving the code countdown and the idle-expiry line.
const now = ref(Math.floor(Date.now() / 1000))
let stopClock: (() => void) | null = null

const codeSecs = computed(() => secondsLeft(otpExpiresAt.value, now.value))
// After a wrong code the phone stays in the same room and asks again, so the
// code stays on screen while it can still be used.
const codeUsable = computed(() => !!otp.value && codeSecs.value > 0 && attemptsLeft.value !== 0)
const codeDigits = computed(() => otp.value.split('').join(' '))

// The code is only kept while a view shows it: dropped on a phase change and
// as soon as it expires or runs out of attempts.
watch(phase, (p) => {
  if (p !== 'controller-joined' && p !== 'auth-failed') clearCode()
})
watch(codeUsable, (ok) => {
  if (!ok) clearCode()
})

function clearCode() {
  otp.value = ''
  otpExpiresAt.value = 0
}

// Idle expiry of the session token (unix secs), shown on the connected / paired views.
const sessionIdleExpiresAt = ref<number | null>(null)
const idleText = computed(() => {
  if (sessionIdleExpiresAt.value == null) return null
  const { key, params } = idleLeft(sessionIdleExpiresAt.value - now.value)
  return t(key, params)
})

// 0 = the guide is hidden.
const step = computed(() => pairingStep(phase.value) ?? 0)

// Short phase line for screen readers. Never the code or the ticking countdown.
const liveText = computed(() => {
  switch (phase.value) {
    case 'creating': return t('remote.session.creating')
    case 'waiting-for-scan': return t('remote.session.codeWillShow')
    case 'controller-joined': return codeUsable.value ? t('remote.session.live.codeShown') : t('remote.session.codeExpired')
    case 'connected': return t('remote.session.connectedLive')
    case 'paired': return t('remote.session.live.paired')
    case 'auth-failed': return t(authFailKey(authReason.value))
    case 'disabled': return t('remote.session.disabledTitle')
    case 'expired': return t('remote.session.expired')
    default: return t('remote.session.errorOccurred')
  }
})
const STEP_KEYS = ['remote.session.steps.scan', 'remote.session.steps.enter', 'remote.session.steps.done']

const unlisteners: UnlistenFn[] = []
let disposed = false
let copyTimer: ReturnType<typeof setTimeout> | null = null

// ── Controller link URL ────────────────────────────────────────────────────
// The controller web app is served at `controller.html` next to the relay
// endpoint. We derive its base from the relay URL (wss://host[:port]/...) by
// swapping the scheme to https and replacing the path with `/controller.html`.
// ALL link fields go into the URL HASH so the secrets never reach server logs.
//
//   https://<relay-host>[:port]/controller.html#relay_url=<enc>&host_fingerprint=<hex>
//     &rendezvous_code=<code>&run_id=<id>&link_secret=<hex>
//
// If the relay URL cannot be parsed we leave `linkUrl` empty and fall back to
// showing the raw fields for manual copy (see the template).
function buildLinkUrl(l: SessionLink): string {
  try {
    const u = new URL(l.relay_url)
    const scheme = u.protocol === 'ws:' ? 'http:' : 'https:'
    const base = `${scheme}//${u.host}/controller.html`
    const hash = new URLSearchParams({
      relay_url: l.relay_url,
      host_fingerprint: l.host_fingerprint,
      rendezvous_code: l.rendezvous_code,
      run_id: l.run_id,
      link_secret: l.link_secret,
    }).toString()
    return `${base}#${hash}`
  } catch {
    return ''
  }
}

async function copyLinkOrFields() {
  const payload = linkUrl.value || rawFields.value
  try {
    await navigator.clipboard.writeText(payload)
    copied.value = true
    if (copyTimer) clearTimeout(copyTimer)
    copyTimer = setTimeout(() => (copied.value = false), 2000)
  } catch (e) {
    toast.error(t('remote.session.copyFailed'), undefined, undefined, backendErrorText(e, t))
  }
}

// Raw fields fallback (when the base URL can't be derived). Same data as the
// hash, one field per line, so it can still be pasted into the controller.
const rawFields = computed(() => {
  const l = link.value
  if (!l) return ''
  return [
    `relay_url=${l.relay_url}`,
    `host_fingerprint=${l.host_fingerprint}`,
    `rendezvous_code=${l.rendezvous_code}`,
    `run_id=${l.run_id}`,
    `link_secret=${l.link_secret}`,
  ].join('\n')
})

// ── Session lifecycle ───────────────────────────────────────────────────────
async function createLink() {
  phase.value = 'creating'
  errorMsg.value = ''
  clearCode()
  attemptsLeft.value = null
  authReason.value = ''
  try {
    const l = await store.createSessionLink(props.runId ?? null)
    // Closed while minting: keep the link secret out of a dead panel.
    if (disposed) return
    link.value = l
    linkUrl.value = buildLinkUrl(l)
    phase.value = 'waiting-for-scan'
  } catch (e) {
    phase.value = 'error'
    errorMsg.value = errorText(e, t)
  }
}

/** A new link replaces the session and deletes the paired phone's credential,
 * so ask first while a phone is paired. */
async function pairAnother() {
  if (needsRepairConfirm(phase.value, store.status, now.value)) {
    const ok = await confirm({
      title: t('remote.session.confirmPairAnother.title'),
      message: t('remote.session.confirmPairAnother.message'),
      confirmLabel: t('remote.session.confirmPairAnother.confirmLabel'),
      variant: 'destructive',
    })
    if (!ok || disposed) return
  }
  await createLink()
}

/** Show a paired phone instead of minting a link, or mint one when none is paired. */
async function showPairedOrCreate(s: PairedStatus) {
  if (!hasPairedPhone(s, now.value)) return createLink()
  sessionIdleExpiresAt.value = s.session_idle_expires_at
  phase.value = 'paired'
}

/** Decide the initial screen. If a phone is signed in, show its status + a stop
 * control — it can drive THIS run too. If one is paired but away, show that, so
 * a new link (which signs it out) is only made after asking. Otherwise create a
 * fresh link, using this run as where the phone lands. */
async function openFlow() {
  try {
    const s = await store.refreshStatus()
    // Closed while waiting: a link made now would sign a phone out behind the owner's back.
    if (disposed) return
    if (s.session_authenticated) {
      sessionIdleExpiresAt.value = s.session_idle_expires_at
      phase.value = 'connected'
      return
    }
    // Feature off? Offer to turn it on right here instead of forcing a trip to
    // Settings — the backend would otherwise reject createLink with an error.
    if (!s.enabled) {
      phase.value = 'disabled'
      return
    }
    await showPairedOrCreate(s)
    return
  } catch (e) {
    // Status unavailable: log it and still try a fresh link, which shows its own error.
    logIgnored('remote.pairingStatus', e)
  }
  if (disposed) return
  await createLink()
}

/** Enable Remote Control from the panel, then mint the link (or show the paired
 * phone). Used by the 'disabled' view so the owner doesn't have to detour through
 * Settings when a relay is already configured. */
async function enableAndCreate() {
  if (enabling.value) return
  enabling.value = true
  try {
    await store.enable()
    if (disposed) return
    const s = store.status
    if (s) await showPairedOrCreate(s)
    else await createLink()
  } catch (e) {
    phase.value = 'error'
    errorMsg.value = errorText(e, t)
  } finally {
    enabling.value = false
  }
}

function goToSettings() {
  emit('openSettings')
}

async function stopControl() {
  try {
    await store.endSession()
  } catch (e) {
    // Best-effort: the panel closes either way.
    logIgnored('remote.pairingEnd', e)
  }
  emit('cancel')
}

/** The signed-in phone dropped. Its stored credential lets it come back without
 * a code, so show it as paired: the old QR re-minting itself would sign it out. */
async function onPhoneLeft() {
  try {
    const s = await store.refreshStatus()
    if (disposed) return
    if (hasPairedPhone(s, now.value)) {
      sessionIdleExpiresAt.value = s.session_idle_expires_at
      phase.value = 'paired'
      return
    }
  } catch (e) {
    phase.value = 'error'
    errorMsg.value = errorText(e, t)
    return
  }
  if (link.value) phase.value = 'waiting-for-scan'
  else await createLink()
}

/** Whether a lifecycle event concerns the session this panel is showing.
 *
 * There is one session at a time and it now spans every run, so any event is
 * ours EXCEPT while this panel is still minting its own link: until then a
 * stale event from the previous session would flip us out of the pairing flow.
 */
function matchesRun(payloadRunId: string): boolean {
  return phase.value !== 'creating' || (!!props.runId && payloadRunId === props.runId)
}

// `listen` resolves asynchronously: a listener that arrives after unmount is
// dropped at once, so no late event writes the code into a dead panel.
function keep(un: UnlistenFn) {
  if (disposed) un()
  else unlisteners.push(un)
}

async function subscribe() {
  keep(
    await listen<{ run_id: string; otp: string; otp_expires_at: number; attempts_left: number }>(
      'remote://controller-requested-session',
      (e) => {
        if (!matchesRun(e.payload.run_id)) return
        // A phone is connecting: show the code it has to type.
        otp.value = e.payload.otp
        otpExpiresAt.value = e.payload.otp_expires_at
        attemptsLeft.value = e.payload.attempts_left
        authReason.value = ''
        phase.value = 'controller-joined'
      },
    ),
  )
  keep(
    await listen<{ run_id: string }>('remote://connection-authenticated', (e) => {
      if (!matchesRun(e.payload.run_id)) return
      phase.value = 'connected'
      emit('paired')
      // Refresh so the connected view can show the idle expiry.
      store
        .refreshStatus()
        .then((s) => {
          sessionIdleExpiresAt.value = s.session_idle_expires_at
        })
        .catch((e) => logIgnored('remote.pairingIdle', e))
    }),
  )
  keep(
    await listen<{ run_id: string; attempts_left: number; reason: string }>(
      'remote://auth-failed',
      (e) => {
        if (!matchesRun(e.payload.run_id)) return
        attemptsLeft.value = e.payload.attempts_left
        authReason.value = e.payload.reason
        if (e.payload.reason === 'locked') clearCode()
        phase.value = 'auth-failed'
      },
    ),
  )
  keep(
    await listen<{ run_id: string }>('remote://disconnected', (e) => {
      if (!matchesRun(e.payload.run_id)) return
      if (phase.value === 'connected') {
        void onPhoneLeft()
      } else if (phase.value === 'controller-joined') {
        // Phone dropped mid-pairing — go back to waiting so a fresh join can happen.
        phase.value = 'waiting-for-scan'
      }
    }),
  )
  keep(
    await listen<{ run_id: string }>('remote://session-expired', (e) => {
      if (!matchesRun(e.payload.run_id)) return
      phase.value = 'expired'
    }),
  )
}

onMounted(async () => {
  stopClock = visibleInterval(() => {
    now.value = Math.floor(Date.now() / 1000)
  }, 1000)
  await subscribe()
  if (disposed) return
  await openFlow()
})

onBeforeUnmount(() => {
  disposed = true
  clearCode()
  stopClock?.()
  if (copyTimer) clearTimeout(copyTimer)
  for (const un of unlisteners) {
    try {
      un()
    } catch (e) {
      logIgnored('remote.pairingUnlisten', e)
    }
  }
})
</script>

<template>
  <div class="space-y-4">
    <p class="sr-only" aria-live="polite">{{ liveText }}</p>

    <!-- ① scan → ② enter code → ③ done -->
    <ol v-if="step" class="flex items-center justify-center gap-3 text-2xs" :aria-label="t('remote.session.steps.label')">
      <li
        v-for="(key, i) in STEP_KEYS"
        :key="key"
        class="flex items-center gap-1.5"
        :class="step === i + 1 ? 'font-medium text-foreground' : 'text-muted-foreground'"
        :aria-current="step === i + 1 ? 'step' : undefined"
      >
        <span
          class="inline-flex h-5 w-5 items-center justify-center rounded-full tabular-nums"
          :class="step === i + 1 ? 'bg-primary text-primary-foreground' : step > i + 1 ? 'bg-success/15 text-success' : 'bg-muted text-muted-foreground'"
        >
          <Check v-if="step > i + 1" class="h-3 w-3" />
          <template v-else>{{ i + 1 }}</template>
        </span>
        {{ t(key) }}
      </li>
    </ol>

    <!-- creating -->
    <div v-if="phase === 'creating'" class="flex flex-col items-center gap-3 py-8">
      <Spinner tone="primary" size="lg" />
      <p class="text-sm text-muted-foreground">{{ t('remote.session.creating') }}</p>
    </div>

    <!-- waiting-for-scan -->
    <div v-else-if="phase === 'waiting-for-scan'" class="space-y-4">
      <PairingQr
        v-if="linkUrl"
        :text="linkUrl"
        :ttl-seconds="120"
        :copy-label="t('remote.session.copyLink')"
        :caption="t('remote.session.scanCaption')"
        @expired="createLink"
      />
      <div v-else class="space-y-2">
        <p class="text-xs text-warning">
          {{ t('remote.session.cannotDeriveController') }}
        </p>
        <pre class="rounded-md bg-muted/40 p-2 text-2xs font-mono whitespace-pre-wrap break-all">{{ rawFields }}</pre>
        <Button variant="outline" size="sm" @click="copyLinkOrFields">
          <Check v-if="copied" class="h-3.5 w-3.5 text-success" />
          <Copy v-else class="h-3.5 w-3.5" />
          {{ copied ? t('remote.session.copied') : t('remote.session.copyFields') }}
        </Button>
      </div>

      <p class="text-center text-xs text-muted-foreground">
        {{ t('remote.session.codeWillShow') }}
      </p>
    </div>

    <!-- controller-joined: the phone waits for the pairing code -->
    <div v-else-if="phase === 'controller-joined'" class="flex flex-col items-center gap-3 py-4">
      <template v-if="codeUsable">
        <p class="text-xs text-muted-foreground" aria-hidden="true">{{ t('remote.session.pairingCode') }}</p>
        <p class="font-mono tabular-nums text-4xl font-semibold tracking-widest text-foreground">
          <span class="sr-only">{{ t('remote.session.codeAria', { digits: codeDigits }) }}</span>
          <span class="select-all" aria-hidden="true">{{ formatPairingCode(otp) }}</span>
        </p>
        <p class="text-xs text-muted-foreground tabular-nums">
          {{ t('remote.session.codeExpiresIn', { time: formatCountdown(codeSecs) }) }}
          <template v-if="attemptsLeft != null"> · {{ t('remote.session.attemptsLeft', { count: attemptsLeft }) }}</template>
        </p>
        <p v-if="store.status?.has_master_password" class="text-center text-2xs text-muted-foreground">
          {{ t('remote.session.orMasterPassword') }}
        </p>
      </template>
      <template v-else>
        <ShieldAlert class="h-8 w-8 text-warning" />
        <p class="text-center text-sm font-medium text-foreground">
          {{ attemptsLeft === 0 ? t('remote.session.reason.locked') : t('remote.session.codeExpired') }}
        </p>
        <Button variant="outline" @click="createLink">
          <RotateCcw class="h-3.5 w-3.5" /> {{ t('remote.session.createNewLink') }}
        </Button>
      </template>
    </div>

    <!-- connected -->
    <div v-else-if="phase === 'connected'" class="flex flex-col items-center gap-4 py-6">
      <span class="relative flex h-3 w-3">
        <span class="absolute inline-flex h-full w-full rounded-full bg-success opacity-75 animate-ping" />
        <span class="relative inline-flex h-3 w-3 rounded-full bg-success" />
      </span>
      <ShieldCheck class="h-8 w-8 text-success" />
      <p class="text-sm font-medium text-success">{{ t('remote.session.connectedLive') }}</p>
      <p class="text-center text-xs text-muted-foreground">
        {{ t('remote.session.phoneControlling') }}
      </p>
      <p v-if="idleText" class="text-center text-2xs text-muted-foreground">
        {{ t('remote.session.idleExpiry', { time: idleText }) }}
      </p>
      <div class="flex flex-wrap items-center justify-center gap-2">
        <Button variant="outline" @click="pairAnother">
          <Smartphone class="h-3.5 w-3.5" /> {{ t('remote.session.pairAnother') }}
        </Button>
        <Button variant="destructive" @click="stopControl">{{ t('remote.session.stopControl') }}</Button>
      </div>
    </div>

    <!-- paired: a phone can sign in again without a code -->
    <div v-else-if="phase === 'paired'" class="flex flex-col items-center gap-4 py-6">
      <ShieldCheck class="h-8 w-8 text-success" />
      <p class="text-center text-sm font-medium text-foreground">
        {{ t('remote.session.pairedIdle', { time: idleText ?? '' }) }}
      </p>
      <Button variant="outline" @click="pairAnother">
        <Smartphone class="h-3.5 w-3.5" /> {{ t('remote.session.pairAnother') }}
      </Button>
    </div>

    <!-- auth-failed -->
    <div v-else-if="phase === 'auth-failed'" class="flex flex-col items-center gap-4 py-6">
      <ShieldAlert class="h-8 w-8 text-destructive" />
      <p class="text-sm font-medium text-destructive">{{ t('remote.session.authFailed') }}</p>
      <div class="text-center text-xs text-muted-foreground space-y-0.5">
        <p>{{ t(authFailKey(authReason)) }}</p>
        <p v-if="attemptsLeft != null">{{ t('remote.session.attemptsLeft', { count: attemptsLeft }) }}</p>
      </div>
      <div v-if="codeUsable" class="flex flex-col items-center gap-1">
        <p class="text-xs text-muted-foreground" aria-hidden="true">{{ t('remote.session.pairingCode') }}</p>
        <p class="font-mono tabular-nums text-2xl font-semibold tracking-widest text-foreground">
          <span class="sr-only">{{ t('remote.session.codeAria', { digits: codeDigits }) }}</span>
          <span class="select-all" aria-hidden="true">{{ formatPairingCode(otp) }}</span>
        </p>
        <p class="text-xs text-muted-foreground tabular-nums">
          {{ t('remote.session.codeExpiresIn', { time: formatCountdown(codeSecs) }) }}
        </p>
      </div>
      <Button variant="outline" @click="createLink">
        <RotateCcw class="h-3.5 w-3.5" /> {{ t('remote.session.createNewLink') }}
      </Button>
    </div>

    <!-- disabled: Remote Control is off — offer to enable it here -->
    <div v-else-if="phase === 'disabled'" class="flex flex-col items-center gap-4 py-6">
      <ShieldAlert class="h-8 w-8 text-warning" />
      <p class="text-sm font-medium text-foreground">{{ t('remote.session.disabledTitle') }}</p>
      <p class="text-center text-xs text-muted-foreground">
        {{ canEnableHere ? t('remote.session.disabledDesc') : t('remote.session.disabledNoRelay') }}
      </p>
      <Button v-if="canEnableHere" :disabled="enabling" @click="enableAndCreate">
        <Spinner v-if="enabling" size="sm" />
        <Radio v-else class="h-3.5 w-3.5" />
        {{ t('remote.session.enableNow') }}
      </Button>
      <Button v-else variant="outline" @click="goToSettings">
        {{ t('remote.session.openSettings') }}
      </Button>
    </div>

    <!-- expired / error -->
    <div v-else class="flex flex-col items-center gap-4 py-6">
      <ShieldAlert class="h-8 w-8 text-warning" />
      <p class="text-sm font-medium text-foreground">
        {{ phase === 'expired' ? t('remote.session.expired') : t('remote.session.errorOccurred') }}
      </p>
      <p v-if="errorMsg" class="text-center text-xs text-destructive">{{ errorMsg }}</p>
      <Button variant="outline" @click="createLink">
        <RotateCcw class="h-3.5 w-3.5" /> {{ t('remote.session.createNewLink') }}
      </Button>
    </div>
  </div>
</template>
