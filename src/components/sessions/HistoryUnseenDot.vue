<script setup lang="ts">
// The "done, not read" dot on a History row (CA-40, UX-106): the Session finished
// while the user looked elsewhere. The row shows it for the runs of
// useUnseenRunIds; reading the run clears it. `info`, not the `primary` of the
// "waiting for you" marker beside it, so the two never read as one.
import { useI18n } from 'vue-i18n'

const { t } = useI18n()
</script>

<template>
  <span
    class="h-2 w-2 shrink-0 rounded-full bg-info"
    role="img"
    :aria-label="t('run.unseenDone')"
    :title="t('run.unseenDone')"
  />
</template>
