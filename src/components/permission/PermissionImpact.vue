<script setup lang="ts">
// "Details" block of a permission request (UX-129): folded at first; opened, it
// shows where the request runs, each shell command with its risks, and the raw
// input. The title, the tool row and the command above already say what it does.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronDown, ChevronRight } from 'lucide-vue-next'
import { type ImpactRequest } from '@/lib/permissionImpact'
import { usePermissionImpact } from '@/composables/usePermissionImpact'
import PermissionRiskBadges from './PermissionRiskBadges.vue'

const props = defineProps<{ request: ImpactRequest }>()
const { t } = useI18n()

const open = ref(false)
// The next request in the queue starts folded (RT-21).
watch(() => props.request, () => { open.value = false })
const { impact, lookupUnsure } = usePermissionImpact(() => props.request)

const inputPreview = computed(() => {
  const inp = props.request.tool_input
  if (inp == null) return ''
  if (typeof inp === 'string') return inp
  try {
    return JSON.stringify(inp, null, 2)
  } catch {
    return String(inp)
  }
})

interface Row {
  label: string
  value: string
  mono?: boolean
}
const rows = computed<Row[]>(() => {
  const i = impact.value
  const out: Row[] = []
  if (i.server) {
    const s = i.server
    let value = s.id
    if (s.found) value = `${s.label} (${s.username}@${s.host}:${s.port})`
    else if (!lookupUnsure.value) value = `${s.id} · ${t('permission.impact.serverMissing')}`
    out.push({ label: t('permission.impact.server'), value })
  }
  if (i.mcpServer !== undefined) {
    out.push({ label: t('permission.impact.mcpServer'), value: i.mcpServer })
    if (i.mcpTool) out.push({ label: t('permission.impact.mcpTool'), value: i.mcpTool, mono: true })
  }
  if (i.cwd) out.push({ label: t('permission.impact.cwd'), value: i.cwd, mono: true })
  return out
})
</script>

<template>
  <div class="rounded-md border border-border bg-foreground/[0.03]">
    <button
      type="button"
      class="flex min-h-9 w-full cursor-pointer items-center gap-2 rounded-md px-3 text-left text-xs focus:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      :aria-expanded="open"
      @click="open = !open"
    >
      <component :is="open ? ChevronDown : ChevronRight" class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      <span class="font-medium text-foreground">{{ t('permission.details') }}</span>
    </button>

    <div v-if="open" class="space-y-2.5 border-t border-border px-3 py-2.5 text-xs">
      <dl v-if="rows.length" class="grid grid-cols-[auto_minmax(0,1fr)] items-baseline gap-x-3 gap-y-1.5">
        <template v-for="r in rows" :key="r.label">
          <dt class="text-muted-foreground">{{ r.label }}</dt>
          <dd class="min-w-0" :class="r.mono ? 'truncate font-mono' : ''" :title="r.value">{{ r.value }}</dd>
        </template>
      </dl>

      <div v-if="impact.commands.length > 1" class="space-y-1">
        <p class="text-muted-foreground">{{ t('permission.impact.commands') }}</p>
        <div v-for="(c, ci) in impact.commands" :key="ci" class="flex flex-wrap items-center gap-x-2 gap-y-1">
          <code class="min-w-0 flex-1 basis-40 truncate font-mono text-foreground" :title="c.cmd">{{ c.cmd }}</code>
          <span class="flex shrink-0 items-center gap-1"><PermissionRiskBadges :risks="c.risks" /></span>
        </div>
      </div>

      <div class="space-y-1">
        <p class="text-muted-foreground">{{ t('permission.fullInput') }}</p>
        <pre class="max-h-80 overflow-auto whitespace-pre-wrap break-words rounded border border-border bg-card px-2.5 py-2 font-mono text-2xs text-foreground/70">{{ inputPreview }}</pre>
      </div>
    </div>
  </div>
</template>
