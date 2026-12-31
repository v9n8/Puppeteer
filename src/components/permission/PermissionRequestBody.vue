<script setup lang="ts">
// Body of a tool-permission request: command / diff / URL → folded Details.
// The title, the tool and its risks sit in the header above (UX-129). Shared by
// the permission window and the in-conversation prompt (V3-32). Questions and
// plans don't use it.
import { computed, onBeforeUnmount, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronsUpDown, Copy, Check } from 'lucide-vue-next'
import { DIFF_ADD_BLOCK, DIFF_ADD_GUTTER, DIFF_ADD_TEXT, DIFF_DEL_BLOCK, DIFF_DEL_GUTTER, DIFF_DEL_TEXT } from '@/lib/diffTone'
import { permissionDiffParts, type ImpactRequest } from '@/lib/permissionImpact'
import { usePermissionImpact } from '@/composables/usePermissionImpact'
import PermissionImpact from './PermissionImpact.vue'

const props = defineProps<{ request: ImpactRequest }>()
const { t } = useI18n()

const MAX_LINES = 12
const { impact, lookupUnsure } = usePermissionImpact(() => props.request)

function asObject(v: unknown): Record<string, unknown> {
  return v && typeof v === 'object' ? (v as Record<string, unknown>) : {}
}
const input = computed(() => asObject(props.request.tool_input))
// `vps_run` only: which server the command runs on, above the command.
const server = computed(() => impact.value.server ?? null)
// Unknown id: "not found" only once the list loaded; while loading or after a load error, the id alone.
const serverNote = computed(() => {
  const s = server.value
  if (!s) return ''
  if (s.found) return `${s.username}@${s.host}:${s.port}`
  return lookupUnsure.value ? '' : t('permission.impact.serverMissing')
})

const filePath = computed(() => {
  const p = input.value['file_path'] ?? input.value['path']
  return typeof p === 'string' ? p : ''
})
const diffParts = computed(() => permissionDiffParts(props.request))
const hasDiff = computed(() => diffParts.value.length > 0)

const commandPreview = computed(() => {
  for (const k of ['command', 'url', 'pattern', 'query']) {
    if (typeof input.value[k] === 'string') return input.value[k] as string
  }
  return ''
})
const commandLines = computed(() => commandPreview.value.split('\n'))
const showAll = ref(false)
const shownCommand = computed(() =>
  showAll.value || commandLines.value.length <= MAX_LINES
    ? commandPreview.value
    : commandLines.value.slice(0, MAX_LINES).join('\n'),
)

const copied = ref(false)
let copiedTimer: ReturnType<typeof setTimeout> | null = null
async function copyCommand() {
  try {
    await navigator.clipboard.writeText(commandPreview.value)
  } catch {
    return
  }
  copied.value = true
  if (copiedTimer) clearTimeout(copiedTimer)
  copiedTimer = setTimeout(() => (copied.value = false), 1500)
}
onBeforeUnmount(() => {
  if (copiedTimer) clearTimeout(copiedTimer)
})

function splitLines(s: string): string[] {
  return s.length ? s.split('\n') : []
}
</script>

<template>
  <div class="space-y-3">
    <!-- The address sits outside the message: a literal `@` breaks vue-i18n. -->
    <!-- Wraps instead of shrinking, so a long address never hides the summary. -->
    <p v-if="server" class="flex min-w-0 flex-wrap items-baseline gap-x-1.5 text-xs text-foreground">
      <i18n-t keypath="permission.impact.serverSummary" tag="span" class="min-w-0 max-w-full truncate" :title="server.found ? server.label : server.id">
        <template #label>
          <strong v-if="server.found" class="font-semibold">{{ server.label }}</strong>
          <span v-else class="font-mono">{{ server.id }}</span>
        </template>
      </i18n-t>
      <span v-if="serverNote" class="min-w-0 [overflow-wrap:anywhere] text-muted-foreground" :class="server.found ? 'font-mono' : ''" :title="serverNote">{{ serverNote }}</span>
    </p>

    <!-- Diff view for Edit / MultiEdit / Write -->
    <div v-if="hasDiff" class="space-y-2">
      <p v-if="filePath" class="truncate font-mono text-xs text-muted-foreground" :title="filePath">{{ filePath }}</p>
      <div
        v-for="(part, i) in diffParts"
        :key="i"
        class="overflow-hidden rounded-md border border-border font-mono text-2xs leading-relaxed"
      >
        <div v-if="part.before" :class="DIFF_DEL_BLOCK">
          <div v-for="(ln, li) in splitLines(part.before)" :key="'b' + li" class="flex">
            <span class="w-5 shrink-0 select-none text-center" :class="DIFF_DEL_GUTTER">-</span>
            <span class="min-w-0 whitespace-pre-wrap break-words [overflow-wrap:anywhere] px-2" :class="DIFF_DEL_TEXT">{{ ln || ' ' }}</span>
          </div>
        </div>
        <div v-if="part.after" :class="DIFF_ADD_BLOCK">
          <div v-for="(ln, li) in splitLines(part.after)" :key="'a' + li" class="flex">
            <span class="w-5 shrink-0 select-none text-center" :class="DIFF_ADD_GUTTER">+</span>
            <span class="min-w-0 whitespace-pre-wrap break-words [overflow-wrap:anywhere] px-2" :class="DIFF_ADD_TEXT">{{ ln || ' ' }}</span>
          </div>
        </div>
      </div>
    </div>

    <!-- Command / target for bash, web, etc. -->
    <div v-else-if="commandPreview" class="flex items-start gap-2 rounded-md border border-border bg-foreground/5 py-2 pl-3 pr-1.5">
      <div class="min-w-0 flex-1 pt-1">
        <pre class="whitespace-pre-wrap break-words [overflow-wrap:anywhere] font-mono text-xs text-foreground">{{ shownCommand }}</pre>
        <button
          v-if="commandLines.length > MAX_LINES && !showAll"
          type="button"
          class="mt-1 inline-flex h-7 cursor-pointer items-center gap-1 rounded px-2 text-2xs text-muted-foreground hover:bg-accent hover:text-foreground focus:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="showAll = true"
        >
          <ChevronsUpDown class="h-3 w-3" />
          {{ t('permission.showAllLines', { n: commandLines.length }) }}
        </button>
      </div>
      <!-- After "show all" in the DOM so Tab goes Show all → Copy. -->
      <button
        type="button"
        class="inline-flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded text-muted-foreground hover:bg-accent hover:text-foreground focus:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :title="copied ? t('common.copied') : t('permission.copy')"
        :aria-label="copied ? t('common.copied') : t('permission.copy')"
        @click="copyCommand"
      >
        <component :is="copied ? Check : Copy" class="h-3.5 w-3.5" />
      </button>
    </div>

    <PermissionImpact :request="request" />
  </div>
</template>
