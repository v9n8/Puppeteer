<script setup lang="ts">
// Before the first run of an engine: the login that run would use (its account,
// or the CLI's global login) is signed out, so a send would fail. Leads to
// Settings › Engines, or to another ready account of the engine for this
// session (the account menu's switch); Send stays on, since the user may sign
// in elsewhere first and a failed send still explains itself. Closed per engine
// and login source until the app restarts.
import { useI18n } from 'vue-i18n'
import { X } from 'lucide-vue-next'
import { Banner, Button } from '@/components/ui'
import OpenAccountsButton from './OpenAccountsButton.vue'
import { useRunSignInCheck } from './useRunSignInCheck'

const { t } = useI18n()
const { signedOutEngine, accountLabel, switchTarget, switchAccount, dismiss } = useRunSignInCheck()
</script>

<template>
  <Banner v-if="signedOutEngine" tone="warning" class="mb-2" data-run-sign-in>
    <template v-if="accountLabel">
      {{ signedOutEngine === 'codex'
        ? t('streamLog.signInCheck.codexAccount', { account: accountLabel })
        : t('streamLog.signInCheck.claudeAccount', { account: accountLabel }) }}
    </template>
    <template v-else>
      {{ signedOutEngine === 'codex' ? t('streamLog.signInCheck.codex') : t('streamLog.signInCheck.claude') }}
    </template>
    <template #actions>
      <Button v-if="switchTarget" variant="outline" size="xs" data-run-sign-in-switch @click="switchAccount">
        {{ t('streamLog.signInCheck.useAccount', { account: switchTarget.label }) }}
      </Button>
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
