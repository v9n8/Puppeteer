<script setup lang="ts">
// The app's only iframes: a page from disk over the asset protocol, for the file
// viewer's HTML preview and an answer's rendered ```html block. The flags live
// in these two tags (pinned by lib/__tests__/htmlPreviewSandbox.test.mjs); callers
// pass no attributes through, so none can add a flag or another page source.
// Two modes, chosen by the required `scripts` prop. Locked (no flag: no script, no
// form, no modal) is the file viewer's default: a file on disk has no CSP, and a
// cloned repo's page could draw a fake "session expired, type your password" form
// inside the app; a form posts without any script, so forms go too. Open (scripts,
// forms, modals) is for the answer preview, whose HTML carries its own CSP, and for a
// file after the user clicks "Run scripts". Two static tags rather than a bound flag
// list: a changed sandbox attribute only applies at the frame's next navigation,
// while switching tags creates a new frame that loads with its own flags.
defineOptions({ inheritAttrs: false })

defineProps<{ src: string; title: string; scripts: boolean; frameClass?: string }>()
</script>

<template>
  <!-- Sandboxed to keep the page out of the app window: no allow-same-origin (an
       opaque origin: the asset scope covers the projects, so a page sharing the
       asset origin could fetch() their files, and it cannot reach the app's
       storage or IPC), no allow-popups (no new windows), no top navigation. -->
  <iframe
    v-if="!scripts"
    :src="src"
    sandbox=""
    :class="frameClass"
    :title="title"
  />
  <iframe
    v-else
    :src="src"
    sandbox="allow-scripts allow-forms allow-modals"
    :class="frameClass"
    :title="title"
  />
</template>
