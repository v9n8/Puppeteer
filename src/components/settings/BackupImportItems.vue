<script setup lang="ts">
// The backup's entries in the import dialog, by section: each one new / will overwrite / identical
// (keeps the local copy for an older note). New and overwriting entries can be unticked; the
// dialog sends the unticked keys as `skipItems`. MCP servers and worktree scripts show what they
// launch, with a warning while one is ticked.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlertTriangle, ChevronRight, KeyRound, MonitorSmartphone } from 'lucide-vue-next'
import { Badge, Checkbox } from '@/components/ui'
import {
  groupItems,
  isSelectable,
  itemStateKey,
  runsCommands,
  startsCollapsed,
  summaryCounts,
  type ItemGroup,
  type ItemPreview,
  type ItemState,
} from '@/lib/settingsBackup'

const props = defineProps<{ items: ItemPreview[] }>()
const ticks = defineModel<Record<string, boolean>>({ required: true })
const { t } = useI18n()

const groups = computed(() => groupItems(props.items))
const summary = computed(() => summaryCounts(props.items))
const warnRuns = computed(() => runsCommands(props.items, ticks.value))

// Sections the user opened or closed; the rest follow `startsCollapsed`.
const toggled = ref<Record<string, boolean>>({})
function isOpen(group: ItemGroup) {
  return toggled.value[group.section] ?? !startsCollapsed(group)
}
function toggle(group: ItemGroup) {
  toggled.value = { ...toggled.value, [group.section]: !isOpen(group) }
}

function setSection(group: ItemGroup, on: boolean) {
  const next = { ...ticks.value }
  for (const item of group.items) if (isSelectable(item.state)) next[item.key] = on
  ticks.value = next
}
function setOne(item: ItemPreview, on: boolean) {
  ticks.value = { ...ticks.value, [item.key]: on }
}
const hasSelectable = (group: ItemGroup) => group.counts.new + group.counts.overwrite > 0

const STATE_TONE: Record<ItemState, 'primary' | 'warning' | 'neutral' | 'info'> = {
  new: 'primary',
  overwrite: 'warning',
  identical: 'neutral',
  keepLocal: 'info',
}
</script>

<template>
  <div class="space-y-1.5">
    <div class="flex items-baseline justify-between gap-2">
      <p class="text-xs font-medium">{{ t('backupImport.items.title') }}</p>
      <p class="text-2xs text-muted-foreground tabular-nums">
        {{ t('backupImport.items.summary', { new: summary.new, overwrite: summary.overwrite, identical: summary.identical }) }}
      </p>
    </div>
    <p v-if="warnRuns" class="flex items-start gap-1.5 text-2xs text-warning">
      <AlertTriangle class="mt-px h-3 w-3 shrink-0" />
      {{ t('backupImport.items.runsCommands') }}
    </p>
    <div class="max-h-72 overflow-y-auto rounded-md border border-border/60 divide-y divide-border/60">
      <section v-for="group in groups" :key="group.section" class="px-2 py-1.5">
        <div class="flex items-center gap-2">
          <button
            type="button"
            class="flex min-w-0 flex-1 items-center gap-1 text-left text-xs"
            :aria-expanded="isOpen(group)"
            @click="toggle(group)"
          >
            <ChevronRight class="h-3 w-3 shrink-0 transition-transform" :class="{ 'rotate-90': isOpen(group) }" />
            <span class="truncate font-medium">{{ t(`settings.backup.sections.${group.section}`) }}</span>
            <span class="text-2xs text-muted-foreground tabular-nums">{{ group.items.length }}</span>
          </button>
          <template v-if="hasSelectable(group)">
            <button type="button" class="text-2xs text-primary hover:underline" @click="setSection(group, true)">
              {{ t('backupImport.items.selectAll') }}
            </button>
            <button type="button" class="text-2xs text-primary hover:underline" @click="setSection(group, false)">
              {{ t('backupImport.items.selectNone') }}
            </button>
          </template>
        </div>
        <ul v-if="isOpen(group)" class="mt-1 space-y-0.5 pl-4">
          <li v-for="(item, i) in group.items" :key="`${item.key}#${i}`" class="flex items-center gap-2 text-xs">
            <Checkbox
              v-if="isSelectable(item.state)"
              :model-value="ticks[item.key] !== false"
              :label="item.label"
              @update:model-value="setOne(item, $event)"
            />
            <span v-else class="inline-block w-4" />
            <span class="min-w-0 flex-1">
              <span class="block truncate" :title="item.label">{{ item.label }}</span>
              <span v-if="item.detail" class="block truncate font-mono text-2xs text-muted-foreground" :title="item.detail">
                {{ item.detail }}
              </span>
            </span>
            <span
              v-if="item.foreignPath"
              class="flex shrink-0 items-center gap-0.5 text-2xs text-warning"
              :title="item.foreignPathText"
            >
              <MonitorSmartphone class="h-3 w-3" />
              {{ t('backupImport.items.foreignPath') }}
            </span>
            <span v-if="item.hasSecret" class="flex shrink-0 items-center gap-0.5 text-2xs text-muted-foreground">
              <KeyRound class="h-3 w-3" />
              {{ t('backupImport.items.hasSecret') }}
            </span>
            <Badge :tone="STATE_TONE[item.state]" size="xs" class="shrink-0">{{ t(itemStateKey(item)) }}</Badge>
          </li>
        </ul>
      </section>
    </div>
  </div>
</template>
