<script setup lang="ts">
// The vault's own settings in the Notes toolbar of scope Secret / All
// (components/secretNotes/SecretNotesPane): how long the vault stays open while idle,
// and Change password.
import { useI18n } from 'vue-i18n'
import { Check, ShieldCheck } from 'lucide-vue-next'
import { Button, DropdownItem, DropdownLabel, DropdownMenu, DropdownSeparator } from '@/components/ui'
import { AUTO_LOCK_CHOICES } from '@/lib/secretVaultTimers'

defineProps<{ autoLockMinutes: number }>()

const emit = defineEmits<{
  setAutoLock: [minutes: number]
  changePassword: []
}>()

const { t } = useI18n()

const choice = (m: number) => t('secretNotes.autoLockChoice', { n: m }, m)
</script>

<template>
  <DropdownMenu class="shrink-0">
    <template #trigger>
      <Button variant="outline" size="icon" :title="t('secretNotes.vaultMenu')" :aria-label="t('secretNotes.vaultMenu')">
        <ShieldCheck class="h-3.5 w-3.5" />
      </Button>
    </template>
    <p class="max-w-64 px-2.5 py-1.5 text-2xs text-muted-foreground">
      {{ t('secretNotes.autoLock', { choice: choice(autoLockMinutes) }) }}
    </p>
    <DropdownLabel class="px-2.5 pb-1">{{ t('secretNotes.autoLockLabel') }}</DropdownLabel>
    <DropdownItem v-for="m in AUTO_LOCK_CHOICES" :key="m" @click="emit('setAutoLock', m)">
      <span class="min-w-0 flex-1">{{ choice(m) }}</span>
      <Check v-if="m === autoLockMinutes" class="h-3.5 w-3.5 shrink-0 text-primary" />
    </DropdownItem>
    <DropdownSeparator />
    <DropdownItem @click="emit('changePassword')">{{ t('secretNotes.password.title') }}</DropdownItem>
  </DropdownMenu>
</template>
