<script setup lang="ts">
// The rendered page of an answer's ```html block, mounted by vInlineHtml when
// the user clicks Render (never before: the write is this component's mount).
// Fixed height, full column width: the page scrolls inside its frame and never
// widens the run log. Open goes through StreamLog's prose click
// (`.file-link[data-file-path]` → open-file), so the file viewer previews it.
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { convertFileSrc } from '@tauri-apps/api/core'
import SandboxedHtmlFrame from '@/components/SandboxedHtmlFrame.vue'
import { inlineHtmlErrorKey } from '@/lib/htmlFence'
import { writeInlineHtml } from './inlineHtmlApi'

const props = defineProps<{ runId: string; source: string }>()
const emit = defineEmits<{ hide: [] }>()
const { t } = useI18n()

const path = ref<string | null>(null)
const errorKey = ref<string | null>(null)

onMounted(async () => {
  try {
    path.value = await writeInlineHtml(props.runId, props.source)
  } catch (e) {
    console.warn('write_inline_html', e)
    errorKey.value = inlineHtmlErrorKey(e)
  }
})
</script>

<template>
  <div class="html-fence-preview w-full max-w-full overflow-hidden rounded border border-border">
    <div class="flex items-center gap-3 border-b border-border px-2 py-1 text-xs text-muted-foreground">
      <span class="min-w-0 flex-1 truncate">{{ t('streamLog.inlineHtml.label') }}</span>
      <button v-if="path" type="button" class="file-link" :data-file-path="path">{{ t('streamLog.inlineHtml.openInViewer') }}</button>
      <button type="button" class="hover:text-foreground" @click.stop="emit('hide')">{{ t('streamLog.inlineHtml.hide') }}</button>
    </div>
    <p v-if="errorKey" class="px-2 py-2 text-xs text-destructive">{{ t(errorKey) }}</p>
    <p v-else-if="!path" class="px-2 py-2 text-xs text-muted-foreground">{{ t('streamLog.inlineHtml.rendering') }}</p>
    <SandboxedHtmlFrame v-else :src="convertFileSrc(path)" :scripts="true" :title="t('streamLog.inlineHtml.frameTitle')" frame-class="block w-full h-[480px] bg-white" />
  </div>
</template>
