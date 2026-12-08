<script setup lang="ts">
// A Google sign-in waiting for its redirect (useGoogleOauth): Cancel, and
// "Sign in from another machine" — the consent link to open there, and a field
// for the address the other browser's redirect lands on (it can't reach this
// machine's 127.0.0.1). Opened by itself when no browser opened here.
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Check, Copy } from 'lucide-vue-next'
import { Button, Input } from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { canSubmitPaste } from '@/lib/googleOauth'
import { isRemoteMode } from '@/lib/ipc/remote'
import { enterUnlessIme } from '@/lib/imeKey'
import type { GoogleOauth } from './useGoogleOauth'

const props = defineProps<{ oauth: GoogleOauth }>()

const { t } = useI18n()
const { toast } = useToast()
// Paste and cancel are this machine's own (local-only commands): a Remote
// Control window would only get refusals, so it shows nothing here.
const remote = isRemoteMode()
const pasted = ref('')
const copied = ref(false)
const expanded = ref(false)
watch(() => props.oauth.state.attempt, () => { expanded.value = false; pasted.value = '' })
watch(() => props.oauth.state.browserOpened, (opened) => { if (!opened) expanded.value = true })

async function copyLink() {
  const url = props.oauth.state.url
  if (!url) return
  try {
    await navigator.clipboard.writeText(url)
    copied.value = true
    setTimeout(() => { copied.value = false }, 1500)
  } catch {
    toast.error(t('accountLogin.copyLinkFailed'))
  }
}

async function submit() {
  if (!canSubmitPaste(pasted.value)) return
  await props.oauth.submit(pasted.value)
  if (!props.oauth.state.error) pasted.value = ''
}
</script>

<template>
  <div v-if="oauth.state.url && !remote" class="space-y-2 text-2xs">
    <div class="flex items-center gap-3">
      <button
        v-if="!expanded"
        type="button"
        class="text-primary hover:underline cursor-pointer text-left"
        @click="expanded = true"
      >
        {{ t('accountLogin.fromAnotherMachine') }}
      </button>
      <!-- Once a paste is accepted the code is being exchanged: too late to cancel -->
      <Button v-if="!oauth.state.finishing" size="xs" variant="ghost" class="ml-auto" @click="oauth.cancel()">{{ t('common.cancel') }}</Button>
    </div>

    <template v-if="expanded">
      <p v-if="!oauth.state.browserOpened" class="text-muted-foreground">{{ t('accountLogin.googleBrowserFailed') }}</p>
      <p class="text-muted-foreground">{{ t('accountLogin.googleHint') }}</p>
      <div class="flex items-center gap-2">
        <code class="min-w-0 flex-1 break-all font-mono text-muted-foreground select-all">{{ oauth.state.url }}</code>
        <Button
          variant="ghost"
          size="icon-sm"
          :title="t('accountLogin.copyLink')"
          :aria-label="t('accountLogin.copyLink')"
          @click="copyLink"
        >
          <component :is="copied ? Check : Copy" class="h-3.5 w-3.5" />
        </Button>
      </div>
      <div class="flex items-center gap-1.5">
        <Input
          v-model="pasted"
          size="sm"
          class="flex-1"
          :placeholder="t('accountLogin.googlePastePlaceholder')"
          :disabled="oauth.state.finishing"
          @keydown.enter="enterUnlessIme($event, submit)"
        />
        <Button
          variant="outline"
          size="sm"
          :disabled="!canSubmitPaste(pasted) || oauth.state.submitting || oauth.state.finishing"
          @click="submit"
        >
          {{ t('accountLogin.googleSubmit') }}
        </Button>
      </div>
      <p v-if="oauth.state.finishing" class="text-muted-foreground">{{ t('accountLogin.googleFinishing') }}</p>
      <p v-if="oauth.state.error" class="text-destructive">{{ oauth.state.error }}</p>
    </template>
  </div>
</template>
