<script setup lang="ts">
// Rendered HTML preview over the file on disk.
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import SandboxedHtmlFrame from '@/components/SandboxedHtmlFrame.vue'
import { useFileViewer } from '../context'

const { t } = useI18n()
const { assetUrl } = useFileViewer()

const scriptsAllowed = ref(false)
// A new file, a reload or a save gives a new URL: lock again (the content may have changed).
watch(assetUrl, () => { scriptsAllowed.value = false })
</script>

<template>
  <!-- Rendered HTML preview: the real file on disk in the shared sandboxed frame,
       so its own styles and relative assets load like in a browser. Its scripts
       and forms run only after "Run scripts", for this file. -->
  <div class="flex h-full min-h-[400px] flex-col">
    <div v-if="!scriptsAllowed" class="flex items-center gap-3 border-b border-border px-2 py-1 text-xs text-muted-foreground">
      <span class="min-w-0 flex-1 truncate">{{ t('files.viewer.scriptsOff') }}</span>
      <button type="button" class="hover:text-foreground" @click="scriptsAllowed = true">{{ t('files.viewer.runScripts') }}</button>
    </div>
    <SandboxedHtmlFrame
      :src="assetUrl"
      :scripts="scriptsAllowed"
      frame-class="min-h-0 w-full flex-1 bg-white"
      :title="t('files.viewer.htmlPreview')"
    />
  </div>
</template>
