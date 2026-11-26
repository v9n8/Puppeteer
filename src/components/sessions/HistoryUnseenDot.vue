<script setup lang="ts">
// The "done, not seen" dot on a History row (CA-40): the Session finished while
// the user looked elsewhere. Opening it clears the dot (liveRuns `markSeen`).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { unseenRunIds } from '@/lib/unseenRuns'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useRunsStore } from '@/stores/runs'

const props = defineProps<{ runId: string }>()
const { t } = useI18n()
const live = useLiveRunsStore()
const runsStore = useRunsStore()

// The whole live map, not just this run: a conductor waits on its workers.
const unseen = computed(
  () => live.sessions.get(props.runId)?.notifyDone === true &&
    unseenRunIds(live.sessions.values(), runsStore.runMeta).has(props.runId),
)
</script>

<template>
  <span
    v-if="unseen"
    class="h-1.5 w-1.5 shrink-0 rounded-full bg-primary"
    role="img"
    :aria-label="t('run.unseenDone')"
    :title="t('run.unseenDone')"
  />
</template>
