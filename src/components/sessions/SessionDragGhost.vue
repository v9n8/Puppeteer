<script setup lang="ts">
// The label following the pointer while History sessions are dragged to the
// composer (lib/sessionContextDrag): the first title, "+N" for the rest.
import { useI18n } from 'vue-i18n'
import { MessageSquare } from 'lucide-vue-next'
import { sessionDrag } from '@/lib/sessionContextDrag'

const { t } = useI18n()
</script>

<template>
  <Teleport to="body">
    <div
      v-if="sessionDrag"
      class="fixed z-[95] pointer-events-none flex items-center gap-1.5 rounded-md border border-popover-border bg-popover px-2 py-1 text-xs text-foreground shadow-lg"
      :style="{ left: `${sessionDrag.x + 12}px`, top: `${sessionDrag.y + 8}px` }"
    >
      <MessageSquare class="h-3.5 w-3.5 opacity-70" />
      <span class="max-w-[240px] truncate">{{ sessionDrag.title }}</span>
      <span v-if="sessionDrag.more > 0" class="shrink-0 rounded-sm bg-primary/15 px-1 text-primary">
        {{ t('run.sessionDrop.more', { n: sessionDrag.more }) }}
      </span>
    </div>
  </Teleport>
</template>
