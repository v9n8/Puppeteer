<script setup lang="ts">
// Warnings above the grid: accounts without calendar write scope, and one row
// per account whose fetch failed. "Retry" re-fetches only that account;
// "Reconnect" is offered only when the error is a sign-in or permission one.
// The sentence comes from the backend's `code`; the raw English / HTTP text
// stays behind the ⓘ (hover or keyboard focus) for diagnosis.
import { useI18n } from 'vue-i18n'
import { Banner, Button, InfoTip, Spinner } from '@/components/ui'
import { useGoogleCalendarStore, type AccountErrorCode } from '@/stores/googleCalendar'

defineEmits<{ reconnect: [] }>()

const { t } = useI18n()
const store = useGoogleCalendarStore()

function errorText(code: AccountErrorCode): string {
  switch (code) {
    case 'auth': return t('calendar.accountError.auth')
    case 'scope': return t('calendar.accountError.scope')
    case 'network': return t('calendar.accountError.network')
    default: return t('calendar.accountError.other')
  }
}

const needsReconnect = (code: AccountErrorCode) => code === 'auth' || code === 'scope'
</script>

<template>
  <div
    v-if="store.accountsMissingWrite.length || store.errors.length"
    class="flex flex-col gap-1.5 px-6 py-2 border-b border-border/60 shrink-0"
  >
    <Banner v-if="store.accountsMissingWrite.length" tone="warning">
      {{ t('calendar.missingWriteWarning') }}
      <b>{{ store.accountsMissingWrite.map(a => a.label).join(', ') }}</b>.
      {{ t('calendar.missingWriteHint') }}
      <template #actions>
        <Button variant="outline" size="xs" @click="$emit('reconnect')">{{ t('calendar.reconnect') }}</Button>
      </template>
    </Banner>
    <Banner v-for="err in store.errors" :key="err.account_id" tone="warning">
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
        <Button v-if="needsReconnect(err.code)" variant="outline" size="xs" @click="$emit('reconnect')">
          {{ t('calendar.reconnect') }}
        </Button>
      </template>
    </Banner>
  </div>
</template>
