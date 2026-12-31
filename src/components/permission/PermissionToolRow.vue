<script setup lang="ts">
// "Tool: gh api [Write] [Network → api.github.com] +3 −1": what runs and what it
// touches, on one line under a permission prompt's title (UX-129).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { brokerToolLabel, isBrokerRequest } from '@/lib/brokerCommand'
import { impactHosts, impactLineCounts, type ImpactRequest } from '@/lib/permissionImpact'
import { usePermissionImpact } from '@/composables/usePermissionImpact'
import PermissionRiskBadges from './PermissionRiskBadges.vue'

const props = defineProps<{ request: ImpactRequest & { display_name?: string | null } }>()
const { t } = useI18n()

const { impact } = usePermissionImpact(() => props.request)
const tool = computed(() =>
  isBrokerRequest(props.request) ? brokerToolLabel(props.request) : props.request.display_name || props.request.tool_name,
)
const host = computed(() => impactHosts(impact.value).join(', ') || null)
const counts = computed(() => impactLineCounts(impact.value))
</script>

<template>
  <div class="flex min-w-0 flex-wrap items-center gap-1.5 text-xs">
    <span class="text-muted-foreground">{{ t('permission.tool') }}:</span>
    <span class="mr-0.5 min-w-0 break-all font-mono text-primary">{{ tool }}</span>
    <PermissionRiskBadges :risks="impact.risks" :host="host" :production="impact.production?.label ?? null" />
    <template v-if="counts">
      <span class="font-mono text-success">+{{ counts.added }}</span>
      <span class="font-mono text-destructive">−{{ counts.removed }}</span>
    </template>
  </div>
</template>
