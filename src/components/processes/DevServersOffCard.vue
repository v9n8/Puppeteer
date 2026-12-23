<script setup lang="ts">
// Stands in for DevServersCard while `orchestration.dev_servers` is off (it is
// opt-in), so the user learns the card exists and where its switch is instead
// of finding nothing. Dashed border: present but not active.
import { useI18n } from 'vue-i18n'
import { Server } from 'lucide-vue-next'
import FeatureOffHint from '@/components/FeatureOffHint.vue'
import { DEV_SERVERS_FEATURE } from '@/lib/devServers'

const { t } = useI18n()
</script>

<template>
  <section class="space-y-2 rounded-lg border border-dashed border-border bg-card px-4 py-3">
    <div class="flex items-center gap-2">
      <Server class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      <h3 class="text-xs font-semibold">{{ t('processes.devServers.off.title') }}</h3>
    </div>
    <p class="text-xs text-muted-foreground">{{ t('processes.devServers.off.body') }}</p>
    <FeatureOffHint :features="[DEV_SERVERS_FEATURE]" />
  </section>
</template>
