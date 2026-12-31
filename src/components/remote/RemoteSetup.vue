<script setup lang="ts">
// Remote control setup on the page, three steps: the relay (URL + token, checked before
// it is saved), this computer (name + optional master password), then turn on and pair
// a phone. Each step saves on its own, so leaving half-way keeps what was saved.
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Check } from 'lucide-vue-next'
import { Banner, Button, Spinner } from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useRemoteControlStore } from '@/stores/remoteControl'
import { setupBack, type SetupStep } from '@/lib/remoteSetup'
import { errorText } from '@/lib/featureGate'
import RemoteSetupRelay from './RemoteSetupRelay.vue'
import RemoteSetupComputer from './RemoteSetupComputer.vue'
import RemotePairingPanel from './RemotePairingPanel.vue'

const props = defineProps<{ step: SetupStep }>()
const emit = defineEmits<{ 'update:step': [SetupStep]; exit: []; done: []; openSettings: [] }>()

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const store = useRemoteControlStore()

const STEPS = [
  { n: 1, key: 'remote.setup.stepper.relay' },
  { n: 2, key: 'remote.setup.stepper.computer' },
  { n: 3, key: 'remote.setup.stepper.pair' },
] as const
const PAIR_STEPS = ['remote.overview.pair.step1', 'remote.overview.pair.step2', 'remote.overview.pair.step3']

// Step 3: the agent must run before the panel can make a pairing link.
const enabling = ref(false)
const enableError = ref('')
const ready = ref(false)
let finishing = false

async function turnOn() {
  if (enabling.value) return
  enableError.value = ''
  const s = store.status
  if (s?.enabled && s.running) {
    ready.value = true
    return
  }
  enabling.value = true
  try {
    await store.enable()
    ready.value = true
  } catch (e) {
    enableError.value = errorText(e, t)
  } finally {
    enabling.value = false
  }
}

watch(() => props.step, (step) => {
  if (step === 3) void turnOn()
  else ready.value = false
}, { immediate: true })

function back() {
  const prev = setupBack(props.step)
  if (prev === null) emit('exit')
  else emit('update:step', prev)
}

/** Read the paired phone before leaving setup, so the screen shows it instead of a new
 * pairing panel (a new link would sign that phone out). */
async function onPaired() {
  if (finishing) return
  finishing = true
  try {
    await store.refreshStatus()
  } catch (e) {
    toastError(e, { summary: t('errors.remote.loadFailed') })
  }
  toast.success(t('remote.page.toast.phonePaired'))
  emit('done')
}
</script>

<template>
  <div class="space-y-6">
    <ol class="flex flex-wrap items-center gap-x-4 gap-y-2 text-xs" :aria-label="t('remote.setup.stepper.label')">
      <li
        v-for="s in STEPS"
        :key="s.n"
        class="flex items-center gap-1.5"
        :class="s.n === step ? 'font-medium text-foreground' : 'text-muted-foreground'"
        :aria-current="s.n === step ? 'step' : undefined"
      >
        <span
          class="inline-flex h-5 w-5 items-center justify-center rounded-full tabular-nums"
          :class="s.n === step ? 'bg-primary text-primary-foreground' : s.n < step ? 'bg-success/15 text-success' : 'bg-muted text-muted-foreground'"
        >
          <Check v-if="s.n < step" aria-hidden="true" class="h-3 w-3" />
          <template v-else>{{ s.n }}</template>
        </span>
        {{ t(s.key) }}
        <span v-if="s.n < step" class="sr-only">({{ t('remote.setup.stepper.done') }})</span>
      </li>
    </ol>

    <RemoteSetupRelay v-if="step === 1" @next="emit('update:step', 2)" />
    <RemoteSetupComputer v-else-if="step === 2" @next="emit('update:step', 3)" />
    <section v-else class="space-y-4">
      <h2 class="text-base font-semibold text-foreground">{{ t('remote.setup.pair.title') }}</h2>
      <p v-if="enabling" role="status" class="flex items-center gap-2 text-xs text-muted-foreground">
        <Spinner /> {{ t('remote.setup.pair.enabling') }}
      </p>
      <div v-else-if="enableError" class="space-y-3">
        <Banner tone="destructive" live>{{ t('remote.setup.pair.enableFailed') }} {{ enableError }}</Banner>
        <Button variant="outline" @click="turnOn">{{ t('remote.page.retry') }}</Button>
      </div>
      <template v-else-if="ready">
        <ol class="list-decimal space-y-1 pl-5 text-sm text-foreground" :aria-label="t('remote.overview.pair.stepsLabel')">
          <li v-for="key in PAIR_STEPS" :key="key">{{ t(key) }}</li>
        </ol>
        <RemotePairingPanel @paired="onPaired" @open-settings="emit('openSettings')" />
      </template>
    </section>

    <div class="flex items-center gap-2 border-t border-border/60 pt-4">
      <Button v-if="step !== 1" variant="outline" @click="back">{{ t('remote.setup.back') }}</Button>
      <Button variant="ghost" @click="emit('exit')">{{ t('remote.setup.exit') }}</Button>
    </div>
  </div>
</template>
