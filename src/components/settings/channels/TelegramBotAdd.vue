<script setup lang="ts">
// Settings › Channels › Add channel › Telegram Bot: paste a BotFather token. The token
// lives only in this component's ref (a password field), goes to `add_telegram_bot` once,
// and is cleared on success; the backend checks it with `getMe` and keeps it in the OS
// secret store. Nothing here stores, logs or echoes it.
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button, Input } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { errorCode } from '@/stores/slackThreads'
import { useSlackText } from '@/components/slack/useSlackText'

const emit = defineEmits<{ done: [] }>()

const { t } = useI18n()
const { errorText } = useSlackText()

const token = ref('')
const saving = ref(false)
const error = ref<string | null>(null)

async function submit() {
  if (!token.value.trim() || saving.value) return
  saving.value = true
  error.value = null
  try {
    await invoke('add_telegram_bot', { token: token.value })
    token.value = ''
    emit('done')
  } catch (e) {
    const { code, detail } = errorCode(e)
    error.value = errorText(code, detail)
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <form class="space-y-3 text-xs" @submit.prevent="submit">
    <p class="text-muted-foreground">{{ t('channels.telegramBot.privacyHint') }}</p>
    <div class="space-y-1">
      <p class="font-medium">{{ t('channels.telegramBot.tokenLabel') }}</p>
      <Input v-model="token" type="password" autocomplete="off" spellcheck="false" :aria-label="t('channels.telegramBot.tokenLabel')" :disabled="saving" />
    </div>
    <p v-if="error" class="text-destructive">{{ error }}</p>
    <div class="flex justify-end">
      <Button size="sm" type="submit" :disabled="!token.trim() || saving">{{ t('channels.telegramBot.add') }}</Button>
    </div>
  </form>
</template>
