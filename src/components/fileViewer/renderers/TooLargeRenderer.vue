<script setup lang="ts">
// Oversized text file: refuse to render a partial view, point the user at an
// external editor that can open the whole thing.
import { useI18n } from 'vue-i18n'
import { Code2, FileWarning, FolderOpen } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { useFileViewer } from '../context'

const { t } = useI18n()
const { openInVscode, revealInFolder } = useFileViewer()
</script>

<template>
  <div class="p-10 flex flex-col items-center gap-3 text-center">
    <FileWarning class="h-12 w-12 text-warning/70" />
    <div>
      <p class="text-sm font-medium text-foreground/80 mb-1">{{ t('files.viewer.tooLarge') }}</p>
      <p class="text-xs text-muted-foreground max-w-md">{{ t('files.viewer.tooLargeHint') }}</p>
    </div>
    <div class="flex gap-2">
      <Button size="sm" @click="openInVscode">
        <Code2 class="h-3.5 w-3.5" /> {{ t('files.viewer.openInVscode') }}
      </Button>
      <Button size="sm" variant="outline" @click="revealInFolder">
        <FolderOpen class="h-3.5 w-3.5" /> {{ t('files.viewer.revealInFolder') }}
      </Button>
    </div>
  </div>
</template>
