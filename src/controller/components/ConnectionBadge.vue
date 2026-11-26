<script setup lang="ts">
/**
 * Connection state next to a tab title: spinner / Wifi / WifiOff, plus a
 * shield once the Host's fingerprint is verified (the full fingerprint is in
 * its tooltip). The label only shows while something is off — a healthy link
 * is just the green icon, leaving the header room for its controls.
 */
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { ShieldCheck, Wifi, WifiOff } from 'lucide-vue-next'
import { Spinner } from '@/components/ui'
import type { ConnStatus } from '../connection'

const props = defineProps<{
  status: ConnStatus
  live: boolean
  statusLabel: string
  hostFingerprint: string | null
}>()

const { t } = useI18n()

const connected = computed(() => props.status === 'connected')
const busy = computed(() => ['joining', 'handshaking', 'reconnecting'].includes(props.status))
const healthy = computed(() => connected.value && props.live)
const tone = computed(() =>
  connected.value && props.live ? 'text-success' : props.status === 'error' ? 'text-destructive' : 'text-warning',
)
</script>

<template>
  <span class="inline-flex min-w-0 items-center gap-1 text-xs font-medium" :class="tone" :title="statusLabel">
    <Spinner v-if="busy" class="shrink-0" size="sm" />
    <Wifi v-else-if="connected" class="h-3.5 w-3.5 shrink-0" />
    <WifiOff v-else class="h-3.5 w-3.5 shrink-0" />
    <span v-if="!healthy" class="truncate">{{ statusLabel }}</span>
    <span
      v-if="hostFingerprint"
      class="inline-flex shrink-0 text-success"
      :title="t('controller.session.verifiedFingerprint', { fp: hostFingerprint })"
    >
      <ShieldCheck class="h-3.5 w-3.5" />
    </span>
  </span>
</template>
