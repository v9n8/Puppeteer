<script setup lang="ts">
// The typewriter of the text entry being streamed. It lives here, not in
// StreamLog: a frame's reveal re-renders this entry only, and StreamLog's
// per-entry v-memo is not re-checked every frame. Partial deltas land in bursts
// (a frame's flush can carry several), so each frame shows a share of what is
// still hidden and never trails far behind. Settled entries (and reduced
// motion) show their whole text. Renderless: the host markup stays in StreamLog,
// which owns its directives; `live` is passed through so the slot does not read
// the entry list.
import { computed, onBeforeUnmount, ref, watch } from 'vue'

const props = defineProps<{ entry: { text: string }; active: boolean; live: boolean }>()

const reduceMotion = typeof window !== 'undefined'
  && window.matchMedia?.('(prefers-reduced-motion: reduce)').matches
// From the length on mount: a remount (unfold, question card) does not retype.
const shownLength = ref(props.entry.text.length)
let frame = 0

function revealTick() {
  frame = 0
  const hidden = props.entry.text.length - shownLength.value
  if (hidden <= 0) return
  shownLength.value += Math.max(2, Math.ceil(hidden / 8))
  if (shownLength.value < props.entry.text.length) frame = requestAnimationFrame(revealTick)
}

watch(() => props.entry.text.length, (len) => {
  if (!props.active || reduceMotion || len < shownLength.value) shownLength.value = len
  else if (!frame) frame = requestAnimationFrame(revealTick)
})

const shown = computed(() => (props.active && !reduceMotion ? props.entry.text.slice(0, shownLength.value) : props.entry.text))

onBeforeUnmount(() => cancelAnimationFrame(frame))
</script>

<template>
  <slot :shown="shown" :live="live" />
</template>
