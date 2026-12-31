<script setup lang="ts">
// Warnings above the grid: accounts without calendar write scope, and one row
// per account whose fetch failed. Each row is one sentence and one button: a
// sign-in or permission error offers "Sign in" (in place in the main window,
// Settings › Connections › Google from the detached window), a rate limit
// counts down to an automatic retry with "Retry now", anything else "Retry".
// The sentence comes from the backend's `code`; the raw English / HTTP text
// stays behind the ⓘ (hover or keyboard focus) for diagnosis.
import { computed, onBeforeUnmount, ref, shallowRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { emit } from '@tauri-apps/api/event'
import { Banner, Button, InfoTip, Spinner } from '@/components/ui'
import GoogleOauthPanel from '@/components/settings/GoogleOauthPanel.vue'
import { useGoogleOauth } from '@/components/settings/useGoogleOauth'
import { useToast } from '@/composables/useToast'
import { CALENDAR_WINDOW_OPEN_ROUTE, type CalendarWindowOpenRoute } from '@/lib/calendarWindow'
import { settingsHref, settingsLocation } from '@/lib/settingsSections'
import { googleSignInErrorText, isGoogleOauthCancelled } from '@/lib/googleOauth'
import { accountDisplayName, reloginTarget, secondsLeft, tickRateLimit } from '@/lib/calendarAccountErrors'
import {
  useGoogleCalendarStore,
  type AccountError,
  type AccountErrorCode,
} from '@/stores/googleCalendar'

const props = defineProps<{
  /** In the detached Calendar window: sign-in goes to Settings in the main window. */
  standalone: boolean
}>()

const { t } = useI18n()
const store = useGoogleCalendarStore()
const router = useRouter()
const { toast } = useToast()
const oauth = useGoogleOauth()

const needsSignIn = (code: AccountErrorCode) => code === 'auth' || code === 'scope'

// While the grid shows kept data, the single offline row above stands for every
// account that failed on the network; repeating it per account adds nothing.
const shownErrors = computed(() =>
  store.staleAt === null ? store.errors : store.errors.filter(e => e.code !== 'network'),
)

function errorText(code: AccountErrorCode): string {
  return code === 'network' ? t('calendar.accountError.network') : t('calendar.accountError.other')
}

// ---- Rate limit: count down, then retry that account by itself ----

// Not deep-reactive: the keys must stay the store's own error objects.
const deadlines = shallowRef(new Map<AccountError, number>())
const now = ref(Date.now())
let timer: ReturnType<typeof setInterval> | null = null

function stopTimer() {
  if (timer) clearInterval(timer)
  timer = null
}

function tick() {
  const nowMs = Date.now()
  const { deadlines: next, due } = tickRateLimit(deadlines.value, store.errors, nowMs)
  deadlines.value = next
  now.value = nowMs
  for (const err of due) void store.retryAccount(err.account_id)
  if (!next.size) stopTimer()
  else if (!timer) timer = setInterval(tick, 1000)
}

function waitSecs(err: AccountError): number {
  return secondsLeft(deadlines.value.get(err) ?? now.value, now.value)
}

watch(() => store.errors, tick, { immediate: true })
onBeforeUnmount(stopTimer)

// ---- Sign in again ----

/** The sign-in in flight and the row that started it ('write' or an account id). */
const signingIn = ref<{ id: string; row: string } | null>(null)

function openGoogleSettings() {
  const loc = settingsLocation({ section: 'connections', connectionsFilter: 'google' })
  if (!props.standalone) {
    void router.push(loc)
    return
  }
  emit(CALENDAR_WINDOW_OPEN_ROUTE, { path: settingsHref(loc) } satisfies CalendarWindowOpenRoute)
    .catch((e: unknown) => console.warn('[calendar] opening Settings from the Calendar window failed', e))
}

async function signIn(accountIds: string[], row: string) {
  const target = reloginTarget(props.standalone, accountIds)
  if (target.kind === 'settings') {
    openGoogleSettings()
    return
  }
  if (signingIn.value) return
  const id = target.accountId
  signingIn.value = { id, row }
  const attempt = oauth.newAttempt()
  try {
    await store.reauthAccount(id, attempt)
  } catch (e) {
    if (!isGoogleOauthCancelled(e)) toast.error(googleSignInErrorText(e, (k, p) => t(k, p)))
  } finally {
    oauth.end(attempt)
    signingIn.value = null
  }
}
</script>

<template>
  <div
    v-if="store.accountsMissingWrite.length || shownErrors.length"
    class="flex flex-col gap-1.5 px-6 py-2 border-b border-border/60 shrink-0"
  >
    <Banner v-if="store.accountsMissingWrite.length" tone="warning">
      {{ t('calendar.missingWriteWarning') }}
      <b>{{ store.accountsMissingWrite.map(a => a.label).join(', ') }}</b>.
      {{ t('calendarErrors.missingWriteHint') }}
      <template #actions>
        <Button
          variant="outline"
          size="xs"
          :disabled="signingIn !== null"
          @click="signIn(store.accountsMissingWrite.map(a => a.id), 'write')"
        >
          <Spinner v-if="signingIn?.row === 'write'" size="xs" />
          {{ t('calendar.reconnect') }}
        </Button>
      </template>
    </Banner>
    <GoogleOauthPanel v-if="signingIn?.row === 'write' && oauth.state.attempt" :oauth="oauth" />
    <template v-for="err in shownErrors" :key="err.account_id">
      <Banner v-if="needsSignIn(err.code)" tone="warning">
        {{ t('calendarErrors.relogin', { email: accountDisplayName(store.accounts, err) }) }}
        <span class="ml-1 inline-flex align-middle"><InfoTip :text="err.message" /></span>
        <template #actions>
          <Button
            variant="outline"
            size="xs"
            :disabled="signingIn !== null"
            @click="signIn([err.account_id], err.account_id)"
          >
            <Spinner v-if="signingIn?.row === err.account_id" size="xs" />
            {{ t('calendarErrors.signIn') }}
          </Button>
        </template>
      </Banner>
      <Banner v-else-if="err.code === 'rate_limit'" tone="warning">
        {{ t('calendarErrors.rateLimit', waitSecs(err)) }}
        <span class="ml-1 inline-flex align-middle"><InfoTip :text="err.message" /></span>
        <template #actions>
          <Button
            variant="outline"
            size="xs"
            :disabled="store.retrying.has(err.account_id)"
            @click="store.retryAccount(err.account_id)"
          >
            <Spinner v-if="store.retrying.has(err.account_id)" size="xs" />
            {{ t('calendarErrors.retryNow') }}
          </Button>
        </template>
      </Banner>
      <Banner v-else tone="warning">
        <b>{{ err.account_label }}</b>: {{ errorText(err.code) }}
        <span class="ml-1 inline-flex align-middle"><InfoTip :text="err.message" /></span>
        <template #actions>
          <Button
            variant="outline"
            size="xs"
            :disabled="store.retrying.has(err.account_id)"
            @click="store.retryAccount(err.account_id)"
          >
            <Spinner v-if="store.retrying.has(err.account_id)" size="xs" />
            {{ t('calendar.view.retry') }}
          </Button>
        </template>
      </Banner>
      <GoogleOauthPanel v-if="signingIn?.row === err.account_id && oauth.state.attempt" :oauth="oauth" />
    </template>
  </div>
</template>
