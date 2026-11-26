<script setup lang="ts">
// Engine icon for the composer badge. Claude shows its mark (assets/brand/claude.svg,
// from simple-icons, CC0-1.0), only to name the engine. Codex keeps a generic
// terminal glyph: no OpenAI / Codex mark with a clear license was found.
// Decorative: the badge button carries the name.
import { Terminal } from 'lucide-vue-next'
import claudeSvg from '@/assets/brand/claude.svg?raw'

defineProps<{ engine: string }>()

// The file's <title> would show as a tooltip over the badge's own title.
const CLAUDE = claudeSvg.replace(/<title>[\s\S]*?<\/title>/, '')
</script>

<template>
  <Terminal v-if="engine === 'codex'" />
  <!-- v-html of a bundled SVG file, never user content. -->
  <span v-else class="inline-flex [&>svg]:h-full [&>svg]:w-full [&>svg]:fill-current" aria-hidden="true" v-html="CLAUDE" />
</template>
