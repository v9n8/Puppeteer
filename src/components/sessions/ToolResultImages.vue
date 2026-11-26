<script setup lang="ts">
// The images of a tool result (CA-24): a thumbnail each, a click toggles full
// width. An inline base64 image (old logs) is shown from a data URL; one the app
// saved in the run folder is read through the asset protocol. Where that file
// cannot be shown (the phone has no local files; the file is gone or refused) a
// tile says so instead of a broken picture or an empty box.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ImageOff, Monitor } from 'lucide-vue-next'
import { convertFileSrc } from '@tauri-apps/api/core'
import type { ToolResultImage } from '@/lib/toolResultImages'
import { imageDataUrl } from '@/lib/promptImages'
import { assetPath, cachedLogPath, canShowLocalFiles } from '@/lib/runAssets'
import { useRunsStore } from '@/stores/runs'

const props = defineProps<{ images: ToolResultImage[]; runId?: string | null }>()

const { t } = useI18n()

// Only the desktop webview has a store and local files; the phone mounts the
// log without either.
const local = canShowLocalFiles()
const runsStore = local ? useRunsStore() : null

/** The run's log path; `undefined` while it is being looked up. */
const logPath = ref<string | null | undefined>(undefined)
/** Images whose file failed to load (deleted, or not served). */
const broken = ref<number[]>([])
const enlarged = ref<number[]>([])

watch(
  () => props.runId,
  async (id) => {
    broken.value = []
    if (!id || !runsStore || !props.images.some((img) => img.path)) {
      logPath.value = null
      return
    }
    logPath.value = undefined
    let path: string | null = null
    try {
      path = await cachedLogPath(id, runsStore.getRunLogPath)
    } catch (e) {
      console.warn('[tool-result-images] log path lookup failed', id, e)
    }
    if (props.runId === id) logPath.value = path
  },
  { immediate: true },
)

type Tile = { kind: 'image'; src: string } | { kind: 'pending' } | { kind: 'computer' } | { kind: 'missing' }

function tile(img: ToolResultImage, i: number): Tile {
  if (broken.value.includes(i)) return { kind: 'missing' }
  if (img.data) return { kind: 'image', src: imageDataUrl({ media_type: img.media_type, data: img.data }) }
  if (!local || !props.runId) return { kind: 'computer' }
  if (logPath.value === undefined) return { kind: 'pending' }
  const abs = logPath.value && img.path ? assetPath(logPath.value, props.runId, img.path) : null
  return abs ? { kind: 'image', src: convertFileSrc(abs) } : { kind: 'missing' }
}

const tiles = computed(() => props.images.map(tile))

function toggle(i: number) {
  enlarged.value = enlarged.value.includes(i) ? enlarged.value.filter((x) => x !== i) : [...enlarged.value, i]
}

function onError(i: number) {
  if (!broken.value.includes(i)) broken.value = [...broken.value, i]
}
</script>

<template>
  <div class="flex flex-wrap gap-1.5">
    <template v-for="(tl, ii) in tiles" :key="ii">
      <button
        v-if="tl.kind === 'image'"
        type="button"
        class="rounded-md focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :class="enlarged.includes(ii) ? 'basis-full cursor-zoom-out' : 'cursor-zoom-in'"
        :title="t(enlarged.includes(ii) ? 'streamLog.resultImages.shrink' : 'streamLog.resultImages.enlarge')"
        :aria-label="t(enlarged.includes(ii) ? 'streamLog.resultImages.shrink' : 'streamLog.resultImages.enlarge')"
        @click="toggle(ii)"
      >
        <img
          :src="tl.src"
          class="rounded-md border border-border object-contain"
          :class="enlarged.includes(ii) ? 'max-w-full' : 'max-h-40 max-w-48'"
          :alt="t('streamLog.resultImages.alt')"
          @error="onError(ii)"
        />
      </button>
      <div
        v-else-if="tl.kind === 'pending'"
        class="h-16 w-24 rounded-md border border-border bg-foreground/5 animate-pulse"
        role="img"
        :aria-label="t('streamLog.resultImages.alt')"
      />
      <div
        v-else
        class="flex h-16 max-w-48 items-center gap-1.5 rounded-md border border-dashed border-border bg-foreground/5 px-2.5 text-2xs text-foreground/55"
        role="img"
        :aria-label="t('streamLog.resultImages.alt')"
      >
        <Monitor v-if="tl.kind === 'computer'" class="h-3.5 w-3.5 shrink-0" :stroke-width="1.75" />
        <ImageOff v-else class="h-3.5 w-3.5 shrink-0" :stroke-width="1.75" />
        <span>{{ tl.kind === 'computer' ? t('streamLog.resultImages.onComputer') : t('streamLog.resultImages.notFound') }}</span>
      </div>
    </template>
  </div>
</template>
