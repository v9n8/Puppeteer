<script setup lang="ts">
// Office, iWork, Photoshop… files on macOS: the image Quick Look makes of the
// first page / slide (`quicklook_preview`, cached by the backend), with the
// buttons of the fallback screen, there while the image is made too (it can
// take up to the backend's 15 s timeout). A file Quick Look cannot render shows
// a note above the fallback screen. The file is watched (`file_viewer:changed`)
// so an edit on disk renders again. The shell only picks this renderer on
// macOS with the switch on (lib/fileKind quickLookOn).
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ExternalLink, FolderOpen } from 'lucide-vue-next'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { Button, Spinner } from '@/components/ui'
import { convertFileSrc, invoke } from '@/lib/tauri'
import { quickLookPx } from '@/lib/fileKind'
import { FILE_VIEWER_CHANGED_EVENT } from '@/lib/diskChange'
import { useFileViewer } from '../context'
import FallbackRenderer from './FallbackRenderer.vue'
import { logIgnored } from '@/lib/globalErrors'

const { t } = useI18n()
const ctx = useFileViewer()
const { curPath, openInApp, revealInFolder } = ctx

const src = ref<string | null>(null)
const failed = ref(false)
const loading = ref(true)
const fileName = computed(() => curPath.value.split(/[\\/]/).pop() ?? '')
// A reply for a file the viewer has since left is dropped.
let gen = 0

/** `refresh`: the file changed on disk; the old image stays until the new one is there. */
async function render(refresh = false) {
  const g = ++gen
  if (!refresh) {
    src.value = null
    failed.value = false
    loading.value = true
  }
  const maxPx = quickLookPx(ctx.viewerBodyEl.value?.clientWidth || 800, window.devicePixelRatio || 1)
  try {
    const r = await invoke<{ path: string }>('quicklook_preview', { projectPath: ctx.projectPath.value, filePath: curPath.value, maxPx })
    if (g !== gen) return
    src.value = convertFileSrc(r.path)
    failed.value = false
  } catch (e) {
    if (g !== gen) return
    console.warn('quicklook_preview', e)
    failed.value = true
  } finally {
    if (g === gen) loading.value = false
  }
}

function onImageError() {
  console.warn('quicklook_preview: the image did not load', src.value)
  failed.value = true
}

// ── Disk watch: one per shown file, counted by the backend per canonical path ──
let watchGen = 0
let watchedPath: string | null = null
let unlisten: UnlistenFn | null = null
let disposed = false

function stopWatch() {
  if (watchedPath) void invoke('stop_file_viewer_watch', { path: watchedPath }).catch((err) => logIgnored('quickLook.stopWatch', err))
  watchedPath = null
}

async function startWatch() {
  const g = ++watchGen
  stopWatch()
  try {
    const path = await invoke<string>('start_file_viewer_watch', { projectPath: ctx.projectPath.value, filePath: curPath.value })
    if (g === watchGen && !disposed) watchedPath = path
    else void invoke('stop_file_viewer_watch', { path }).catch((err) => logIgnored('quickLook.stopStaleWatch', err))
  } catch (e) {
    // Cannot be watched (gone, refused): the image just does not follow edits.
    console.warn('start_file_viewer_watch', e)
  }
}

listen<{ path: string }>(FILE_VIEWER_CHANGED_EVENT, (e) => {
  if (watchedPath && e.payload?.path === watchedPath) void render(true)
})
  .then((off) => {
    if (disposed) off()
    else unlisten = off
  })
  .catch(() => { /* outside the Tauri shell */ })

function open() {
  void render()
  void startWatch()
}

onMounted(open)
watch(ctx.loadSeq, open)
onUnmounted(() => {
  disposed = true
  gen++
  watchGen++
  unlisten?.()
  stopWatch()
})
</script>

<template>
  <div v-if="failed">
    <p class="px-4 pt-4 text-xs text-center text-muted-foreground">{{ t('files.viewer.quicklookFailed') }}</p>
    <FallbackRenderer />
  </div>
  <div v-else class="flex flex-col items-center gap-3 p-4">
    <div class="flex gap-2">
      <Button size="sm" @click="openInApp">
        <ExternalLink class="h-3.5 w-3.5" /> {{ t('files.viewer.openInDefaultApp') }}
      </Button>
      <Button size="sm" variant="outline" @click="revealInFolder">
        <FolderOpen class="h-3.5 w-3.5" /> {{ t('files.viewer.revealInFolder') }}
      </Button>
    </div>
    <div v-if="loading" class="flex items-center gap-2 text-xs text-muted-foreground" aria-live="polite">
      <Spinner /> {{ t('files.viewer.quicklookLoading') }}
    </div>
    <img v-else-if="src" :src="src" :alt="fileName" class="max-w-full object-contain" draggable="false" @error="onImageError" />
  </div>
</template>
