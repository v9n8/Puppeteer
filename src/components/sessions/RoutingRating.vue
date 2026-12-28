<script setup lang="ts">
// 👍 / 👎 on a sub-agent's or a worker's result (QO-08): the routing policy
// counts the rated work as accepted or failed, over every other signal. Shows
// nothing until the work has ended and was recorded (no row to rate yet).
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { ThumbsDown, ThumbsUp } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { nextRating, ratingOf, ratingTitleKey, type RatingButton, type RoutingRating } from '@/lib/routingFeedback'

// Exactly one of toolUseId (a sub-agent's Agent call) and workerRunId (a worker).
const props = defineProps<{ runId: string; toolUseId?: string; workerRunId?: string }>()

const { t } = useI18n()
const { toastError } = useFeatureErrorToast()

const rating = ref<RoutingRating | undefined>()
const busy = ref(false)

onMounted(async () => {
  try {
    const list = await invoke<RoutingRating[]>('get_routing_feedback', { runId: props.runId })
    rating.value = ratingOf(list, props.toolUseId ?? props.workerRunId ?? '')
  } catch (e) {
    // The result still shows, without the buttons.
    console.warn(`routing rating: could not read the ratings of run ${props.runId}`, e)
  }
})

async function rate(button: RatingButton) {
  const current = rating.value
  if (!current || busy.value) return
  const value = nextRating(current.value, button)
  busy.value = true
  try {
    await invoke('set_routing_feedback', {
      runId: props.runId,
      toolUseId: props.toolUseId ?? null,
      workerRunId: props.workerRunId ?? null,
      value,
    })
    rating.value = { ...current, value: value === 0 ? null : value }
  } catch (e) {
    toastError(e, { summary: t('errors.session.ratingFailed') })
  } finally {
    busy.value = false
  }
}

const BUTTONS = [
  { value: 1, icon: ThumbsUp, on: 'bg-primary/15 text-primary' },
  { value: -1, icon: ThumbsDown, on: 'bg-destructive/15 text-destructive' },
] as const
</script>

<template>
  <div v-if="rating" class="inline-flex items-center gap-0.5" role="group" :aria-label="t('routingFeedback.label')">
    <Button
      v-for="b in BUTTONS"
      :key="b.value"
      variant="ghost"
      size="icon-xs"
      :class="{ [b.on]: rating.value === b.value }"
      :disabled="busy"
      :title="t(ratingTitleKey(rating.value, b.value))"
      :aria-label="t(ratingTitleKey(rating.value, b.value))"
      :aria-pressed="rating.value === b.value"
      @click="rate(b.value)"
    >
      <component :is="b.icon" class="h-3.5 w-3.5" />
    </Button>
  </div>
</template>
