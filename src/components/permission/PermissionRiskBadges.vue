<script setup lang="ts">
// Read / Write / Delete / Network badges for a permission request. Icon + word,
// never colour alone. With `host`, the Network badge names where it goes. A
// command on a server with Production protection gets a solid red badge first,
// naming the server (`production`).
import { useI18n } from 'vue-i18n'
import { Eye, Pencil, Trash2, Globe, ShieldAlert } from 'lucide-vue-next'
import type { PermissionRisk } from '@/lib/permissionImpact'

defineProps<{ risks: PermissionRisk[]; host?: string | null; production?: string | null }>()
const { t } = useI18n()

const ICONS = { production: ShieldAlert, read: Eye, write: Pencil, delete: Trash2, network: Globe }
const TONES: Record<PermissionRisk, string> = {
  production: 'border-destructive bg-destructive text-destructive-foreground',
  read: 'border-border text-foreground/70',
  write: 'border-warning/40 bg-warning/15 text-warning',
  network: 'border-info/40 bg-info/15 text-info',
  delete: 'border-destructive/40 bg-destructive/15 text-destructive',
}
</script>

<template>
  <span v-for="r in risks" :key="r" class="inline-flex items-center gap-1 rounded border px-1.5 py-0.5 text-2xs font-medium" :class="TONES[r]">
    <component :is="ICONS[r]" class="h-3 w-3 shrink-0" />
    <span v-if="r === 'production'" class="max-w-64 truncate">{{ production ? t('servers.protection.riskLabelOn', { label: production }) : t('servers.protection.riskLabel') }}</span>
    <template v-else>{{ r === 'network' && host ? t('permission.risk.networkTo', { host }) : t(`permission.risk.${r}`) }}</template>
  </span>
</template>
