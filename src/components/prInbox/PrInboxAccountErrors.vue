<script setup lang="ts">
// Body of the PR Inbox partial-failure banners (review list, My PRs): each
// failed account with GitHub's reason, so a cause such as a token missing a
// scope is visible instead of only the account name.
import { useI18n } from 'vue-i18n'
import type { PrInboxAccountError } from '@/stores/prInbox'

defineProps<{
  errors: PrInboxAccountError[]
}>()

const { t } = useI18n()
</script>

<template>
  <ul class="mt-0.5 text-muted-foreground">
    <li v-for="w in errors" :key="w.account_id" class="truncate" :title="`${w.account_label}: ${w.message}`">
      <span class="font-medium">{{ w.account_label }}</span>: {{ w.message }}
    </li>
  </ul>
  <p class="mt-0.5 text-muted-foreground">{{ t('prInbox.partialFailBody') }}</p>
</template>
