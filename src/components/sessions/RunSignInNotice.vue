<script setup lang="ts">
// Before the first run of an engine: the login that run would use (its account,
// or the CLI's global login) is signed out, so a send would fail. Leads to
// Settings › Engines; Send stays on, since the user may sign in elsewhere first
// and a failed send still explains itself. Closed per engine and login source
// until the app restarts.
import { useI18n } from 'vue-i18n'
import { X } from 'lucide-vue-next'
import { Banner } from '@/components/ui'
import OpenAccountsButton from './OpenAccountsButton.vue'
import { useRunSignInCheck } from './useRunSignInCheck'

const { t } = useI18n()
const { signedOutEngine, dismiss } = useRunSignInCheck()
</script>

<template>
  <Banner v-if="signedOutEngine" tone="warning" class="mb-2" data-run-sign-in>
    {{ signedOutEngine === 'codex' ? t('streamLog.signInCheck.codex') : t('streamLog.signInCheck.claude') }}
    <template #actions>
      <OpenAccountsButton />
      <button
        type="button"
        class="h-5 w-5 shrink-0 rounded flex items-center justify-center hover:bg-foreground/10 cursor-pointer"
        :title="t('common.close')"
        :aria-label="t('common.close')"
        @click="dismiss"
      >
        <X class="h-3 w-3" />
      </button>
    </template>
  </Banner>
</template>
