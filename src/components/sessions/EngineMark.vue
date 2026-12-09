<script setup lang="ts">
// Engine icon: the Claude mark for Claude, the OpenAI mark for Codex
// (assets/brand/*.svg, from simple-icons, CC0-1.0), only to name the engine.
// Decorative: the surrounding control carries the name.
import { computed } from 'vue'
import claudeSvg from '@/assets/brand/claude.svg?raw'
import openaiSvg from '@/assets/brand/openai.svg?raw'

const props = defineProps<{ engine: string }>()

// The file's <title> would show as a tooltip over the control's own title.
const stripTitle = (svg: string) => svg.replace(/<title>[\s\S]*?<\/title>/, '')
const CLAUDE = stripTitle(claudeSvg)
const OPENAI = stripTitle(openaiSvg)
const mark = computed(() => (props.engine === 'codex' ? OPENAI : CLAUDE))
</script>

<template>
  <!-- v-html of a bundled SVG file, never user content. -->
  <span class="inline-flex [&>svg]:h-full [&>svg]:w-full [&>svg]:fill-current" aria-hidden="true" v-html="mark" />
</template>
