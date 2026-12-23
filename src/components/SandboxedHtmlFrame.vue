<script setup lang="ts">
// The app's only iframe: a page from disk over the asset protocol, for the file
// viewer's HTML preview and an answer's rendered ```html block. The flags live
// in this one tag (pinned by lib/__tests__/htmlPreviewSandbox.test.mjs); callers
// pass no attributes through, so none can add a flag or another page source.
defineOptions({ inheritAttrs: false })

defineProps<{ src: string; title: string; frameClass?: string }>()
</script>

<template>
  <!-- Sandboxed to keep the page out of the app window: no allow-same-origin (an
       opaque origin: the asset scope covers the projects, so a page sharing the
       asset origin could fetch() their files, and it cannot reach the app's
       storage or IPC), no allow-popups (no new windows), no top navigation. -->
  <iframe
    :src="src"
    sandbox="allow-scripts allow-forms allow-modals"
    :class="frameClass"
    :title="title"
  />
</template>
