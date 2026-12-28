<script setup lang="ts">
// "Open Accounts" of a not-signed-in turn failure (TurnFailureCard) and of the
// composer's sign-in check (RunSignInNotice): the Claude and Codex accounts live
// in Settings › Engines. A desktop part of the run log
// (streamLogDesktop.ts): the phone controller has no router, so it never gets it.
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { LogIn } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { settingsLocation } from '@/lib/settingsSections'

const { t } = useI18n()
const router = useRouter()

// The router guard opens Settings here or in its own window, per the user's choice.
function openAccounts() {
  router
    .push(settingsLocation({ section: 'engines' }))
    .catch((e) => console.error('[openAccounts] cannot open Settings › Engines', e))
}
</script>

<template>
  <Button variant="outline" size="xs" @click="openAccounts">
    <LogIn class="h-3.5 w-3.5" aria-hidden="true" />
    {{ t('streamLog.failure.openAccounts') }}
  </Button>
</template>
