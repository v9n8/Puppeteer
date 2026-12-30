<script setup lang="ts">
// Live output of a running Bash command, in its expanded card: the last lines
// while it runs, all of them on a click. Gone when the real result comes (a
// background command keeps it until it ends). Follows the newest line unless
// the user scrolled up to read.
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { SectionLabel } from '@/components/ui'
import { COMPACT_LINES, SKIPPED_MARK, allLines, lastLines } from '@/lib/taskOutputBuffer'
import { useRunTaskOutputStore } from '@/stores/runTaskOutput'

const props = defineProps<{ runId: string; toolUseId: string }>()
const { t } = useI18n()
const store = useRunTaskOutputStore()

const showAll = ref(false)
const pre = ref<HTMLElement | null>(null)
const stickToBottom = ref(true)

const buffer = computed(() => store.liveOf(props.runId, props.toolUseId))
const canExpand = computed(() => !!buffer.value && allLines(buffer.value).length > COMPACT_LINES)
const text = computed(() => {
  if (!buffer.value) return ''
  const lines = showAll.value ? allLines(buffer.value) : lastLines(buffer.value)
  return lines.map((l) => (l === SKIPPED_MARK ? t('streamLog.liveSkipped') : l)).join('\n')
})

function onScroll() {
  const el = pre.value
  if (el) stickToBottom.value = el.scrollTop + el.clientHeight >= el.scrollHeight - 4
}

watch(text, async () => {
  if (!stickToBottom.value) return
  await nextTick()
  if (pre.value) pre.value.scrollTop = pre.value.scrollHeight
})
</script>

<template>
  <div v-if="buffer" class="px-3 py-2 border-t border-border">
    <SectionLabel as="div" class="mb-1">
      {{ t('streamLog.liveOutput') }}
      <template #actions>
        <button
          v-if="canExpand"
          type="button"
          class="text-2xs text-muted-foreground hover:text-foreground cursor-pointer"
          @click.stop="showAll = !showAll"
        >{{ showAll ? t('streamLog.liveShowLess') : t('streamLog.liveShowAll') }}</button>
      </template>
    </SectionLabel>
    <pre
      ref="pre"
      class="text-2xs font-mono whitespace-pre-wrap break-words max-h-96 overflow-auto text-foreground/70"
      @scroll="onScroll"
    >{{ text }}</pre>
  </div>
</template>
