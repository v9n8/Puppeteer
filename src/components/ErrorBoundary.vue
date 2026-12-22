<script setup lang="ts">
// Keeps one broken pane from blanking the window: an error thrown while any
// component inside sets up or renders (or a lazy chunk fails to load) swaps the
// pane for a small card with "Try again", which mounts it afresh. The nearest
// boundary wins. Errors that leave the pane usable (a click handler, a
// watcher, a hook) pass on to the app's errorHandler, which only logs them
// (lib/globalErrors). See lib/errorBoundary.
//
// Healthy, it renders its slot as is: no wrapper element, so the pane's DOM
// and CSS are unchanged. The card replaces (unmounts) the slot, so clearing it
// mounts the content afresh.
//
// `resetKey`: what the slot shows (a route, a run, a file); the card clears
// when it changes. `name`: which pane, for the log.
import { onErrorCaptured, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlertTriangle, RotateCw } from 'lucide-vue-next'
import { Button, EmptyState } from '@/components/ui'
import { describeError, isFatalRenderError } from '@/lib/errorBoundary'
import { reportUiError } from '@/lib/globalErrors'

const props = defineProps<{ resetKey?: string; name?: string }>()

const { t } = useI18n()
const error = ref<string | null>(null)

onErrorCaptured((err, instance, info) => {
  if (!isFatalRenderError(info)) return
  reportUiError('render', err, { instance, info, boundary: props.name ?? null })
  error.value = describeError(err).slice(0, 300)
  return false
})

watch(
  () => props.resetKey,
  () => {
    error.value = null
  },
)
</script>

<template>
  <div v-if="error" role="alert" class="flex h-full min-h-0 flex-1 flex-col items-center justify-center p-2">
    <EmptyState :icon="AlertTriangle" :title="t('common.errorBoundary.title')" :hint="t('common.errorBoundary.body')">
      <p class="max-w-md break-words font-mono text-2xs text-muted-foreground">{{ error }}</p>
      <Button variant="outline" size="sm" class="mt-2" @click="error = null">
        <RotateCw class="h-3.5 w-3.5" aria-hidden="true" />
        {{ t('common.errorBoundary.retry') }}
      </Button>
    </EmptyState>
  </div>
  <slot v-else />
</template>
