<script setup lang="ts">
// The Calendar screen's first-run wizard, in place of the old "connect in
// Settings" empty state: Google app (the OAuth client, only while none is saved)
// → sign in with a consent that asks for Calendar + email only → choose
// calendars. Settings keeps asking for everything. It runs in the main window
// only: the detached window shows one button that moves the Calendar back there.
// Which step opens, the step bar and "Back": lib/calendarOnboarding.ts.
import { computed, nextTick, onMounted, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Banner, Button, Checkbox, FormField, Input, Spinner } from '@/components/ui'
import GoogleOauthPanel from '@/components/settings/GoogleOauthPanel.vue'
import { useGoogleOauth } from '@/components/settings/useGoogleOauth'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useOpenExternal } from '@/composables/useOpenExternal'
import { useOpenFeatures } from '@/composables/useOpenFeatures'
import { isCalendarShown, withCalendar } from '@/lib/calendarPicker'
import { CALENDAR_PATH } from '@/lib/calendarWindow'
import { mergeScreen } from '@/lib/detachedScreens'
import { enterUnlessIme } from '@/lib/imeKey'
import { googleSignInErrorText, isGoogleOauthCancelled } from '@/lib/googleOauth'
import {
  GOOGLE_CLOUD_CONSOLE_URL, isSignInDisabled, onboardingBack, onboardingBar, onboardingStart, type OnboardingStep,
} from '@/lib/calendarOnboarding'
import { useFeaturesStore } from '@/stores/features'
import { useGoogleAccountsStore } from '@/stores/googleAccounts'
import { useGoogleCalendarStore, type CalendarMeta } from '@/stores/googleCalendar'

const props = defineProps<{
  /** In the detached Calendar window. */
  standalone: boolean
  /** Opened by the screen (no account yet) or by "+ Add Google account". */
  entry: 'screen' | 'add'
}>()
const emit = defineEmits<{
  /** A sign-in succeeded: the view keeps the wizard while its account list goes 0 → 1. */
  signedIn: []
  /** Back to the grid; `reload` when the events must be read again. */
  close: [reload: boolean]
}>()

const { t } = useI18n()
const store = useGoogleCalendarStore()
const googleAccounts = useGoogleAccountsStore()
const features = useFeaturesStore()
const oauth = useGoogleOauth()
const { openLink } = useOpenExternal()
const openFeatures = useOpenFeatures()
const { toastError } = useFeatureErrorToast()
// Ties each calendar's <label> to its box (as in CalendarPicker).
const uid = useId()

const GOOGLE_FEATURE = 'integrations.google'

/** null until the first screen is known (no flash of a wrong step). */
const step = ref<OnboardingStep | 'detached' | null>(null)
const first = ref<OnboardingStep | 'detached'>('signin')
const clientId = ref('')
const clientSecret = ref('')
const label = ref('')
/** A failed sign-in (backend text); field mistakes go on their field. */
const error = ref<string | null>(null)
const labelError = ref<string | null>(null)
const clientIdError = ref<string | null>(null)
const clientSecretError = ref<string | null>(null)
const busy = ref(false)
const signedIn = ref(false)
const heading = ref<HTMLElement | null>(null)
/** Step 3: the choice being edited (null = Google's choice), saved only on "Done" and only when changed. */
const draft = ref<string[] | null>(null)
const touched = ref(false)
const saving = ref(false)

// Reactive, unlike the start state: turning Google on while the wizard shows enables sign-in.
const signInDisabled = computed(() => isSignInDisabled(features.isOn(GOOGLE_FEATURE)))
const back = computed(() => (step.value ? onboardingBack(step.value, first.value, store.accounts.length) : null))

const STEP_TITLES: Record<OnboardingStep, string> = {
  client: 'calendarOnboarding.steps.client',
  signin: 'calendarOnboarding.steps.signIn',
  pick: 'calendarOnboarding.steps.pick',
}
const bar = computed(() => {
  const current = step.value
  if (!current || current === 'detached') return []
  const states = onboardingBar(current)
  return (Object.keys(STEP_TITLES) as OnboardingStep[]).map((key, i) => ({ key, state: states[i], title: t(STEP_TITLES[key]) }))
})

onMounted(async () => {
  await features.start()
  let hasClient = false
  if (!props.standalone) {
    try {
      hasClient = await googleAccounts.hasClient()
    } catch (e) {
      // Step 1 still works: the pair entered there is sent with the sign-in.
      console.warn('[CalendarOnboarding] cannot read the Google client status; showing step 1', e)
    }
  }
  const start = onboardingStart({
    googleOn: features.isOn(GOOGLE_FEATURE),
    hasClient,
    accountCount: store.accounts.length,
    entry: props.entry,
    standalone: props.standalone,
  })
  if (start.step === 'grid') {
    emit('close', false)
    return
  }
  first.value = start.step
  step.value = start.step
})

// The new step's heading takes the focus, so a keyboard or screen reader user lands on it.
watch(step, () => {
  clearErrors()
  void nextTick(() => heading.value?.focus())
})

function clearErrors() {
  error.value = null
  labelError.value = null
  clientIdError.value = null
  clientSecretError.value = null
}

function goBack() {
  const to = back.value
  if (to === 'close') emit('close', signedIn.value)
  else if (to) step.value = to
}

function next() {
  clearErrors()
  // The message names both fields; it goes on the first empty one.
  if (!clientId.value.trim()) clientIdError.value = t('cloudAccounts.google.enterBothCreds')
  else if (!clientSecret.value.trim()) clientSecretError.value = t('cloudAccounts.google.enterBothCreds')
  else step.value = 'signin'
}

async function signIn() {
  if (busy.value || signInDisabled.value) return
  clearErrors()
  const name = label.value.trim()
  if (!name) {
    labelError.value = t('cloudAccounts.google.enterLabel')
    return
  }
  busy.value = true
  const attempt = oauth.newAttempt()
  try {
    await googleAccounts.add({
      label: name,
      attempt,
      scopeSet: 'calendar',
      // The pair typed in step 1 (also saved for later accounts); else the saved client.
      ...(first.value === 'client' ? { clientId: clientId.value.trim(), clientSecret: clientSecret.value.trim() } : {}),
    })
    signedIn.value = true
    emit('signedIn')
    // The client is saved now: a further account signs in with it, and its "Back" closes the wizard.
    first.value = 'signin'
    label.value = ''
    clientSecret.value = ''
    await store.fetchAccounts()
    await store.fetchCalendars()
    // A further account keeps the ticks changed so far; its own calendars start as Google has them.
    if (!touched.value) draft.value = store.shownCalendars
    step.value = 'pick'
  } catch (e) {
    if (!isGoogleOauthCancelled(e)) error.value = googleSignInErrorText(e, (k, p) => t(k, p))
  } finally {
    oauth.end(attempt)
    busy.value = false
  }
}

// Accounts in the header's order; one whose calendar list failed has no rows.
const pickGroups = computed(() =>
  store.accounts
    .map(account => ({ account, calendars: store.calendars.filter(c => c.account_id === account.id) }))
    .filter(g => g.calendars.length > 0),
)

function toggleCalendar(cal: CalendarMeta, on: boolean) {
  draft.value = withCalendar(store.calendars, draft.value, cal, on)
  touched.value = true
}

async function finish() {
  if (saving.value) return
  if (touched.value && draft.value) {
    saving.value = true
    try {
      await store.setShownCalendars(draft.value)
    } catch (e) {
      toastError(e, { summary: t('errors.settings.saveFailed') })
      return
    } finally {
      saving.value = false
    }
  }
  store.today()
  emit('close', true)
}

async function connectInMain() {
  try {
    await mergeScreen({ screen: 'calendar', path: CALENDAR_PATH })
  } catch (e) {
    console.error('[CalendarOnboarding] cannot move the calendar to the main window', e)
  }
}
</script>

<template>
  <div class="flex-1 min-h-0 overflow-y-auto px-6 py-9">
    <!-- No fetch runs without an account, so the screen's own load banner cannot say Google is off. -->
    <Banner
      v-if="step && step !== 'detached' && signInDisabled && !store.accounts.length"
      tone="destructive"
      class="mx-auto mb-4 w-full max-w-[580px]"
    >
      {{ t('calendarSync.googleOff') }}
      <template #actions>
        <Button variant="outline" size="xs" @click="openFeatures([GOOGLE_FEATURE])">{{ t('calendarSync.turnOn') }}</Button>
      </template>
    </Banner>
    <div
      v-if="step"
      class="mx-auto flex w-full max-w-[580px] flex-col gap-5 rounded-xl border border-border bg-card px-8 py-7 text-sm text-foreground"
    >
      <ol
        v-if="bar.length"
        :aria-label="t('calendarOnboarding.steps.label')"
        class="flex flex-wrap items-center gap-2 text-xs"
      >
        <li
          v-for="(s, i) in bar"
          :key="s.key"
          class="flex items-center gap-1.5"
          :class="s.state === 'current' ? 'font-semibold text-foreground' : 'text-muted-foreground'"
          :aria-current="s.state === 'current' ? 'step' : undefined"
        >
          <span
            aria-hidden="true"
            class="flex h-5 w-5 items-center justify-center rounded-full text-2xs font-semibold"
            :class="s.state === 'done'
              ? 'bg-success/15 text-success'
              : s.state === 'current' ? 'bg-primary text-primary-foreground' : 'border border-border'"
          >{{ s.state === 'done' ? '✓' : i + 1 }}</span>
          {{ s.title }}
          <span v-if="s.state === 'done'" class="sr-only">{{ t('calendarOnboarding.steps.done') }}</span>
          <span v-if="i < bar.length - 1" aria-hidden="true" class="ml-1 h-px w-7 bg-border" />
        </li>
      </ol>

      <!-- Detached window: the wizard lives in the main window. -->
      <template v-if="step === 'detached'">
        <Button size="sm" class="self-start" @click="connectInMain">{{ t('calendarOnboarding.connectInMain') }}</Button>
      </template>

      <template v-else-if="step === 'client'">
        <h2 ref="heading" tabindex="-1" class="text-xl font-semibold outline-none">{{ t('calendarOnboarding.steps.client') }}</h2>
        <ol class="list-decimal space-y-1 pl-5 leading-relaxed text-muted-foreground">
          <li>{{ t('calendarOnboarding.client.createProject') }}</li>
          <li>{{ t('calendarOnboarding.client.enableApi') }}</li>
          <li>{{ t('calendarOnboarding.client.createClient') }}</li>
          <li>{{ t('calendarOnboarding.client.paste') }}</li>
        </ol>
        <Button
          variant="outline"
          size="sm"
          class="self-start"
          @click="openLink(GOOGLE_CLOUD_CONSOLE_URL, 'calendarOnboarding.openConsole')"
        >
          {{ t('calendarOnboarding.client.openConsole') }}
        </Button>
        <FormField :label="t('cloudAccounts.google.clientId')" :error="clientIdError">
          <Input v-model="clientId" placeholder="xxxxx.apps.googleusercontent.com" />
        </FormField>
        <FormField :label="t('cloudAccounts.google.clientSecret')" :error="clientSecretError">
          <Input v-model="clientSecret" type="password" placeholder="GOCSPX-…" @keydown.enter="enterUnlessIme($event, next)" />
        </FormField>
      </template>

      <template v-else-if="step === 'signin'">
        <h2 ref="heading" tabindex="-1" class="text-xl font-semibold outline-none">{{ t('calendarOnboarding.steps.signIn') }}</h2>
        <FormField :label="t('cloudAccounts.google.accountLabel')" :error="labelError">
          <Input
            v-model="label"
            :placeholder="t('cloudAccounts.google.labelPlaceholder')"
            @keydown.enter="enterUnlessIme($event, signIn)"
          />
        </FormField>
        <GoogleOauthPanel v-if="busy" :oauth="oauth" />
      </template>

      <template v-else-if="step === 'pick'">
        <div>
          <h2 ref="heading" tabindex="-1" class="text-xl font-semibold outline-none">{{ t('calendarPicker.title') }}</h2>
          <p class="mt-1.5 leading-relaxed text-muted-foreground">{{ t('calendarOnboarding.pickHint') }}</p>
        </div>
        <div v-for="(g, gi) in pickGroups" :key="g.account.id">
          <div class="mb-1 flex items-center gap-1.5 font-semibold">
            <span class="h-2 w-2 shrink-0 rounded-full" aria-hidden="true" :style="{ backgroundColor: store.colorFor(g.account.id) }" />
            <span class="min-w-0 truncate">{{ g.account.email || g.account.label }}</span>
          </div>
          <div class="grid grid-cols-2 gap-x-4 pl-3.5">
            <label
              v-for="(c, ci) in g.calendars"
              :key="c.calendar_id"
              :for="`${uid}-${gi}-${ci}`"
              class="flex cursor-pointer items-center gap-2 py-1"
            >
              <Checkbox
                :id="`${uid}-${gi}-${ci}`"
                :label="c.summary"
                :model-value="isCalendarShown(c, draft)"
                @update:model-value="on => toggleCalendar(c, on)"
              />
              <span class="min-w-0 truncate" aria-hidden="true" :title="c.summary">{{ c.summary }}</span>
            </label>
          </div>
        </div>
        <Button variant="outline" size="sm" class="self-start" :disabled="saving" @click="step = 'signin'">
          {{ t('calendarOnboarding.addAnother') }}
        </Button>
      </template>

      <Banner v-if="error" tone="destructive" live>{{ error }}</Banner>

      <div v-if="step !== 'detached' || back" class="flex items-center gap-2.5">
        <Button v-if="back" variant="outline" :disabled="busy || saving" @click="goBack">{{ t('common.back') }}</Button>
        <div class="flex-1" />
        <Button v-if="step === 'client'" @click="next">{{ t('calendarOnboarding.next') }}</Button>
        <Button v-else-if="step === 'signin'" :disabled="busy || signInDisabled" @click="signIn">
          <Spinner v-if="busy" size="sm" />
          {{ busy ? t('cloudAccounts.google.waitingForGoogle') : t('cloudAccounts.google.login') }}
        </Button>
        <Button v-else-if="step === 'pick'" :disabled="saving" @click="finish">{{ t('calendarOnboarding.finish') }}</Button>
      </div>
    </div>
  </div>
</template>
