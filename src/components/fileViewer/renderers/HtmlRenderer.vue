<script setup lang="ts">
// Rendered HTML preview over the file on disk.
import { useI18n } from 'vue-i18n'
import { useFileViewer } from '../context'

const { t } = useI18n()
const { assetUrl } = useFileViewer()
</script>

<template>
  <!-- Rendered HTML preview: an iframe over the real file on disk, so its
       own styles, scripts and relative assets load like in a browser.
       Sandboxed to keep the page out of the app window: no allow-popups (no new
       windows) and no allow-same-origin (the asset scope covers the projects, so
       a page sharing the asset origin could fetch() their files). -->
  <iframe
    :src="assetUrl"
    sandbox="allow-scripts allow-forms allow-modals"
    class="w-full h-full min-h-[400px] bg-white"
    :title="t('files.viewer.htmlPreview')"
  />
</template>
