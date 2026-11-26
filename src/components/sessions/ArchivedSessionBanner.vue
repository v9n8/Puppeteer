<script setup lang="ts">
// A strip under the header of an archived session (CA-08): says so, with the way
// back. Sending a message brings it back too (the backend unarchives on activity).
import { useI18n } from 'vue-i18n'
import { Archive } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { useRunSession } from './useRunSession'

const { t } = useI18n()
const { currentRun, toggleArchive } = useRunSession()
</script>

<template>
  <div
    v-if="currentRun?.archived_at"
    class="flex h-8 shrink-0 items-center gap-2 border-b border-border bg-muted/40 px-3 text-xs text-muted-foreground"
  >
    <Archive class="h-3.5 w-3.5 shrink-0" />
    <span class="min-w-0 flex-1 truncate">{{ t('run.archive.banner') }}</span>
    <Button variant="ghost" size="sm" class="h-6 px-2 text-xs" @click="toggleArchive(currentRun)">
      {{ t('run.archive.unarchiveAction') }}
    </Button>
  </div>
</template>
