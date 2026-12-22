<script setup lang="ts">
// Shows the renderer the shell picked. A renderer that cannot render (it throws
// while setting up or rendering, or its chunk fails to load) is swapped for the
// next one of its chain (lib/fileKind nextRenderer: a rendered view falls back
// to the source, anything else to the "open externally" screen) and logged once.
// The last link's failure goes on to the pane's ErrorBoundary. Only this
// subtree is covered: the toolbar, find bar and compare view are not.
import { computed, onErrorCaptured, shallowRef, watch } from 'vue'
import { nextRenderer, resolveRenderer, type RendererId } from '@/lib/fileKind'
import { isFatalRenderError } from '@/lib/errorBoundary'
import { reportUiError } from '@/lib/globalErrors'
import { RENDERERS } from './registry'

const props = defineProps<{ id: RendererId; resetKey: number }>()
const emit = defineEmits<{ rendered: [] }>()

const failed = shallowRef<ReadonlySet<RendererId>>(new Set())
// A new file gets every renderer back.
watch(() => props.resetKey, () => { failed.value = new Set() })

const current = computed(() => resolveRenderer(props.id, failed.value))

onErrorCaptured((err, instance, info) => {
  if (!isFatalRenderError(info)) return
  const id = current.value
  if (!id || !nextRenderer(id)) return
  reportUiError('render', err, { instance, info, boundary: 'file-renderer' })
  failed.value = new Set([...failed.value, id])
  return false
})
</script>

<template>
  <component :is="RENDERERS[current].component" v-if="current" @vue:mounted="emit('rendered')" />
</template>
