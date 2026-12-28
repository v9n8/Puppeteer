<script setup lang="ts">
// The steps of one account sign-in (useAccountLogin), shown in the "Add
// account" dialog and under an account row: the sign-in page (opened by the
// CLI, or by hand), the wait, and "Sign in from another machine" — Codex's
// device code, or Claude's manual page link with a field for the code it shows.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { openUrl } from '@tauri-apps/plugin-opener'
import { Check, Circle, Copy } from 'lucide-vue-next'
import { Banner, Button, Input, Spinner } from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { backendErrorText } from '@/lib/backendError'
import {
  claudeManualLogin,
  deviceLoginDetails,
  loginMessages,
  loginSteps,
  offersAnotherMachine,
  type AccountKind,
} from '@/lib/engineAccounts'
import { enterUnlessIme } from '@/lib/imeKey'
import type { LoginRun } from './useAccountLogin'

const props = defineProps<{
  kind: AccountKind
  run: LoginRun
}>()
const emit = defineEmits<{
  submitCode: [code: string]
  useDeviceCode: []
  retry: []
}>()

const { t } = useI18n()
const { toast } = useToast()
const code = ref('')
const copied = ref<'url' | 'code' | null>(null)
// Claude: the user chose to sign in from another machine. Local, as the CLI
// does not change; a new sign-in (a new run) starts on the default path again.
const manual = ref(false)
watch(() => props.run, () => { manual.value = false })

const steps = computed(() => {
  const labels = {
    open: t('settings.accounts.login.openPage'),
    code: props.run.code ? t('settings.accounts.login.deviceCode') : t('settings.accounts.login.waitingCode'),
    wait: t('settings.claude.loginWaitingHint'),
  }
  return loginSteps(props.run).map((s) => ({ ...s, label: labels[s.key] }))
})
const device = computed(() => deviceLoginDetails(props.run))
const claudeManual = computed(() => (props.kind === 'claude' ? claudeManualLogin(props.run, manual.value) : null))
const anotherMachine = computed(() => offersAnotherMachine(props.kind, props.run, manual.value))
const messages = computed(() => loginMessages(props.run))

function signInFromAnotherMachine() {
  if (props.kind === 'codex') emit('useDeviceCode')
  else manual.value = true
}

async function openPage() {
  const url = props.run.url
  if (!url) return
  try {
    await openUrl(url)
  } catch (e) {
    toast.error(t('settings.accounts.login.openFailed', { url }), undefined, undefined, backendErrorText(e, t))
  }
}

function submit() {
  if (!code.value.trim()) return
  emit('submitCode', code.value)
  code.value = ''
}

async function copyText(which: 'url' | 'code', value: string | null) {
  if (!value) return
  try {
    await navigator.clipboard.writeText(value)
    copied.value = which
    setTimeout(() => { if (copied.value === which) copied.value = null }, 1500)
  } catch (e) {
    toast.error(t(which === 'url' ? 'accountLogin.copyLinkFailed' : 'settings.accounts.login.copyFailed'), undefined, undefined, backendErrorText(e, t))
  }
}
</script>

<template>
  <div class="space-y-2 text-2xs">
    <template v-if="run.state === 'running'">
      <ol class="space-y-1.5">
        <li v-for="s in steps" :key="s.key" class="flex items-center gap-2">
          <Check v-if="s.state === 'done'" class="h-3 w-3 shrink-0 text-success" />
          <Spinner v-else-if="s.state === 'active'" class="shrink-0 text-muted-foreground" size="xs" />
          <Circle v-else class="h-3 w-3 shrink-0 text-muted-foreground/50" />
          <span :class="s.state === 'pending' ? 'text-muted-foreground' : 'text-foreground'">{{ s.label }}</span>
          <button
            v-if="s.key === 'open' && run.url"
            type="button"
            class="text-primary hover:underline cursor-pointer"
            @click="openPage"
          >
            {{ t('settings.accounts.login.openAgain') }}
          </button>
        </li>
      </ol>

      <!-- Codex device flow: the page may be opened on another machine, so
           show its link as text too; the code is typed there, so show it big -->
      <div v-if="device?.url" class="flex items-center gap-2 pl-5">
        <code class="min-w-0 flex-1 break-all font-mono text-muted-foreground select-all">{{ device.url }}</code>
        <Button
          variant="ghost"
          size="icon-sm"
          :title="t('accountLogin.copyLink')"
          :aria-label="t('accountLogin.copyLink')"
          @click="copyText('url', device.url)"
        >
          <component :is="copied === 'url' ? Check : Copy" class="h-3.5 w-3.5" />
        </Button>
      </div>
      <div v-if="device?.code" class="flex items-center gap-2 pl-5">
        <code class="rounded-md border border-border bg-muted/40 px-2 py-1 font-mono text-sm tracking-wider select-all">{{ device.code }}</code>
        <Button
          variant="ghost"
          size="icon-sm"
          :title="t('settings.accounts.login.copyCode')"
          :aria-label="t('settings.accounts.login.copyCode')"
          @click="copyText('code', device.code)"
        >
          <component :is="copied === 'code' ? Check : Copy" class="h-3.5 w-3.5" />
        </Button>
      </div>

      <!-- Claude from another machine: open the manual page there, paste the
           code it shows; the browser there can't reach this machine's localhost -->
      <template v-if="claudeManual">
        <p class="pl-5 text-muted-foreground">{{ t('accountLogin.claudeManualHint') }}</p>
        <div class="flex items-center gap-2 pl-5">
          <code class="min-w-0 flex-1 break-all font-mono text-muted-foreground select-all">{{ claudeManual.url }}</code>
          <Button
            variant="ghost"
            size="icon-sm"
            :title="t('accountLogin.copyLink')"
            :aria-label="t('accountLogin.copyLink')"
            @click="copyText('url', claudeManual.url)"
          >
            <component :is="copied === 'url' ? Check : Copy" class="h-3.5 w-3.5" />
          </Button>
        </div>
        <div class="flex items-center gap-1.5 pl-5">
          <Input
            v-model="code"
            size="sm"
            class="flex-1"
            :placeholder="t('settings.accounts.login.pasteCode')"
            @keydown.enter="enterUnlessIme($event, submit)"
          />
          <Button variant="outline" size="sm" :disabled="!code.trim()" @click="submit">
            {{ t('settings.claude.loginSubmitCode') }}
          </Button>
        </div>
      </template>

      <button
        v-if="anotherMachine"
        type="button"
        class="pl-5 text-primary hover:underline cursor-pointer text-left"
        @click="signInFromAnotherMachine"
      >
        {{ t('accountLogin.fromAnotherMachine') }}
      </button>

      <p v-if="messages.note" class="pl-5 text-muted-foreground">{{ messages.note }}</p>
      <p v-if="messages.error" class="pl-5 text-destructive">{{ messages.error }}</p>
    </template>

    <Banner v-else-if="run.state === 'done'" tone="success" live>
      <span class="font-medium text-success">
        {{ run.email ? t('settings.accounts.login.signedInAs', { email: run.email }) : t('settings.accounts.login.signedIn') }}
      </span>
    </Banner>

    <Banner v-else-if="run.state === 'failed'" tone="destructive" live>
      <span class="break-words">{{ run.error }}</span>
      <template #actions>
        <Button size="xs" variant="outline" @click="emit('retry')">{{ t('settings.accounts.add.retry') }}</Button>
      </template>
    </Banner>
  </div>
</template>
