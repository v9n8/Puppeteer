<script setup lang="ts">
// Setup step 1: the relay URL and token. "Check and continue" tries them first
// (lib/remoteSetup relayDecision) and saves only what may be used. The token lives in
// this field until it is saved, then the field is emptied.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button, FormField, Input } from '@/components/ui'
import { useRemoteControlStore } from '@/stores/remoteControl'
import { relayDecision, relayErrorDecision, relayErrorField, relayFieldsError, type RelayVerdict } from '@/lib/remoteSetup'
import { errorText } from '@/lib/featureGate'
import { enterUnlessIme } from '@/lib/imeKey'

const emit = defineEmits<{ next: [] }>()

const { t } = useI18n()
const store = useRemoteControlStore()

const url = ref(store.status?.relay_url ?? '')
const token = ref('')
const urlError = ref('')
const tokenError = ref('')
const checking = ref(false)
const saving = ref(false)
// A check that may be overridden ("Continue anyway"): it belongs to the values it checked.
const pending = ref<RelayVerdict | null>(null)

const hasSavedToken = computed(() => store.status?.has_auth_token ?? false)
const busy = computed(() => checking.value || saving.value)

watch([url, token], () => {
  pending.value = null
  urlError.value = ''
  tokenError.value = ''
})

async function check() {
  if (busy.value) return
  const missing = relayFieldsError(url.value, token.value, hasSavedToken.value)
  if (missing === 'urlRequired') urlError.value = t('remote.setup.relay.urlRequired')
  if (missing === 'tokenRequired') tokenError.value = t('remote.setup.relay.tokenRequired')
  if (missing) return
  checking.value = true
  let decision: RelayVerdict
  try {
    decision = relayDecision(await store.checkRelay(url.value.trim(), token.value), t)
  } catch (e) {
    decision = relayErrorDecision(e, t)
  } finally {
    checking.value = false
  }
  if (decision.go === 'next') await save()
  else if (decision.go === 'override') pending.value = decision
  else if (decision.field === 'token') tokenError.value = decision.line
  else urlError.value = decision.line
}

async function save() {
  if (saving.value) return
  saving.value = true
  try {
    await store.setConfig(url.value.trim(), token.value)
    token.value = ''
    emit('next')
  } catch (e) {
    // Under the field, not only a toast: the user fixes the value right there.
    if (relayErrorField(e) === 'token') tokenError.value = errorText(e, t)
    else urlError.value = errorText(e, t)
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <section class="space-y-4">
    <h2 class="text-base font-semibold text-foreground">{{ t('remote.setup.relay.title') }}</h2>

    <FormField :label="t('remote.setup.relay.url')" :error="urlError" required>
      <Input
        v-model="url"
        mono
        autocomplete="off"
        spellcheck="false"
        :placeholder="t('remote.setup.relay.urlPlaceholder')"
        :disabled="busy"
        @keydown.enter="enterUnlessIme($event, check)"
      />
    </FormField>

    <FormField :label="t('remote.setup.relay.token')" :error="tokenError" :required="!hasSavedToken">
      <Input
        v-model="token"
        type="password"
        autocomplete="off"
        :placeholder="hasSavedToken ? t('remote.setup.relay.tokenSavedPlaceholder') : t('remote.setup.relay.tokenPlaceholder')"
        :disabled="busy"
        @keydown.enter="enterUnlessIme($event, check)"
      />
    </FormField>

    <div class="space-y-2 rounded-lg border border-border/60 bg-muted/20 p-3 text-xs">
      <h3 class="font-medium text-foreground">{{ t('remote.setup.relay.help.title') }}</h3>
      <p class="text-muted-foreground">{{ t('remote.setup.relay.help.intro') }}</p>
      <pre class="overflow-x-auto rounded-md bg-card px-2.5 py-2 font-mono text-2xs text-foreground">{{ t('remote.setup.relay.help.urlLine') }}
{{ t('remote.setup.relay.help.tokenLine') }}</pre>
      <p class="text-muted-foreground">{{ t('remote.setup.relay.help.mistakes') }}</p>
      <ul class="list-disc space-y-0.5 pl-5 text-muted-foreground">
        <li>{{ t('remote.setup.relay.help.notWss') }}</li>
        <li>{{ t('remote.setup.relay.help.wrongToken') }}</li>
        <li>{{ t('remote.setup.relay.help.notRunning') }}</li>
      </ul>
    </div>

    <p aria-live="polite" class="text-xs text-warning">{{ pending?.line ?? '' }}</p>

    <div class="flex flex-wrap items-center gap-2">
      <Button :disabled="busy" @click="check">
        {{ checking ? t('remote.setup.relay.checking') : t('remote.setup.relay.check') }}
      </Button>
      <Button v-if="pending" variant="outline" :disabled="busy" @click="save">
        {{ t('remote.setup.relay.continueAnyway') }}
      </Button>
    </div>
  </section>
</template>
