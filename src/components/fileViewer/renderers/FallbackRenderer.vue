<script setup lang="ts">
// Non-previewable files (office docs, archives, binaries): open them elsewhere.
import { useI18n } from 'vue-i18n'
import { ExternalLink, FileQuestion, FolderOpen } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { useFileViewer } from '../context'

const { t } = useI18n()
const { openInApp, revealInFolder } = useFileViewer()
</script>

<template>
  <div class="p-10 flex flex-col items-center gap-3 text-center">
    <FileQuestion class="h-12 w-12 text-foreground/30" />
    <div>
      <p class="text-sm font-medium text-foreground/80 mb-1">{{ t('files.viewer.previewNotAvailable') }}</p>
      <p class="text-xs text-muted-foreground">{{ t('files.viewer.previewNotAvailableHint') }}</p>
    </div>
    <div class="flex gap-2">
      <Button size="sm" @click="openInApp">
        <ExternalLink class="h-3.5 w-3.5" /> {{ t('files.viewer.openInDefaultApp') }}
      </Button>
      <Button size="sm" variant="outline" @click="revealInFolder">
        <FolderOpen class="h-3.5 w-3.5" /> {{ t('files.viewer.revealInFolder') }}
      </Button>
    </div>
  </div>
</template>
