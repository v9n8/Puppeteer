<script setup lang="ts">
// Rendered HTML preview over the file on disk.
import { useI18n } from 'vue-i18n'
import SandboxedHtmlFrame from '@/components/SandboxedHtmlFrame.vue'
import { useFileViewer } from '../context'

const { t } = useI18n()
const { assetUrl } = useFileViewer()
</script>

<template>
  <!-- Rendered HTML preview: the real file on disk in the shared sandboxed frame,
       so its own styles, scripts and relative assets load like in a browser. -->
  <SandboxedHtmlFrame
    :src="assetUrl"
    frame-class="w-full h-full min-h-[400px] bg-white"
    :title="t('files.viewer.htmlPreview')"
  />
</template>
