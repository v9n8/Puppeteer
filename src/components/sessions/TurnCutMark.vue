<script setup lang="ts">
// The one-line mark at the end of a turn that was cut short (V3-29). Not a
// message: no buttons, and not part of the ⌘F text (`search-skip`). `stats`:
// the turn's failed result, whose numbers the mark shows in place of a box.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { CircleStop } from 'lucide-vue-next'
import { turnCutLabel, turnCutTooltip, type TurnCut } from '@/lib/turnCut'
import { resultStatParts, type ResultStatsLike } from '@/lib/turnFailureRows'

const props = defineProps<{ cut: TurnCut; stats?: ResultStatsLike | null }>()
const { t } = useI18n()

const label = computed(() =>
  [turnCutLabel(props.cut, new Date(), t), ...(props.stats ? resultStatParts(props.stats, t) : [])].join(' · '),
)
const tooltip = computed(() => turnCutTooltip(props.cut, t))
</script>

<template>
  <div
    role="note"
    class="turn-cut-mark search-skip my-2 flex min-w-0 items-center gap-1.5 text-[13px] text-muted-foreground"
    :title="tooltip || undefined"
  >
    <CircleStop class="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
    <span class="min-w-0 break-words">{{ label }}</span>
  </div>
</template>
