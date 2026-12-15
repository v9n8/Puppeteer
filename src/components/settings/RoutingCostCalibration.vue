<script setup lang="ts">
// Settings → "Routing" → plan window calibration (QO-08 cost): per account, how
// many list-price dollars move its 5-hour and weekly windows by 1 %
// (`get_routing_costs`, src-tauri/src/runs/routing/calibration.rs). The parent
// loads the costs; this card only shows them.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Gauge } from 'lucide-vue-next'
import { Badge, Card, InfoTip } from '@/components/ui'
import { usdText, windowK, type RoutingAccountK } from '@/lib/routing'

const props = defineProps<{ calibration: RoutingAccountK[] }>()

const { t } = useI18n()

const cyclesOf = (a: RoutingAccountK, window: string) => a.windows.find((w) => w.window === window)?.cycles ?? 0

const lines = computed(() =>
  props.calibration.map((a) => ({
    key: `${a.engine}|${a.account_id ?? ''}`,
    engine: a.engine,
    // The engine's shared / legacy login has no label of its own.
    label: a.label || t('routing.cost.calibration.sharedLogin'),
    isDefault: a.is_default,
    values: t('routing.cost.calibration.line', {
      fiveHour: usdText(windowK(a, 'five_hour')),
      week: usdText(windowK(a, 'seven_day')),
    }),
    cycles: t('routing.cost.calibration.cycles', { fiveHour: cyclesOf(a, 'five_hour'), week: cyclesOf(a, 'seven_day') }),
    // Only the two windows shown here: the per-family weekly windows are not on this card.
    uncertain: a.windows.some((w) => (w.window === 'five_hour' || w.window === 'seven_day') && w.uncertain),
  })),
)
</script>

<template>
  <Card body-class="p-4 space-y-2">
    <template #header>
      <Gauge class="h-3.5 w-3.5 text-muted-foreground" />
      <span class="text-xs font-semibold">{{ t('routing.cost.calibration.title') }}</span>
      <InfoTip :text="t('routing.cost.calibration.hint')" />
    </template>
    <ul v-if="lines.length" class="divide-y divide-border/40 text-xs">
      <li v-for="l in lines" :key="l.key" class="flex flex-wrap items-center gap-2 py-1.5 first:pt-0 last:pb-0">
        <span class="font-mono">{{ l.engine }}</span>
        <span class="font-medium">{{ l.label }}</span>
        <Badge v-if="l.isDefault" tone="primary">{{ t('common.default') }}</Badge>
        <span class="tabular-nums">{{ l.values }}</span>
        <span class="text-2xs text-muted-foreground tabular-nums">{{ l.cycles }}</span>
        <Badge v-if="l.uncertain" tone="warning">{{ t('routing.cost.calibration.uncertain') }}</Badge>
      </li>
    </ul>
    <p v-else class="text-2xs text-muted-foreground">{{ t('routing.cost.calibration.empty') }}</p>
    <p class="text-2xs text-muted-foreground leading-relaxed">{{ t('routing.cost.calibration.outside') }}</p>
  </Card>
</template>
