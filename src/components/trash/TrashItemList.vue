<script setup lang="ts">
// One Trash tab of other data kinds (notes, schedules, config): a flat
// list where each item is restored (no confirm: nothing is lost) or deleted
// permanently (confirm).
import { useI18n } from 'vue-i18n'
import { ArchiveRestore, Trash2 } from 'lucide-vue-next'
import { Badge, Button } from '@/components/ui'
import type { TrashActions } from '@/components/trash/useTrashActions'
import { invoke } from '@/lib/tauri'
import { backendErrorText } from '@/lib/backendError'
import { formatRunTimestamp } from '@/lib/runDisplay'
import { trashTimingText } from '@/lib/schedules'
import { TRASH_COMMANDS, type PurgeOutcome, type TrashItem, type TrashKindTab } from '@/lib/trashKinds'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'

const props = defineProps<{
  tab: TrashKindTab
  /** The tab's items, already searched and sorted. */
  items: TrashItem[]
  /** The applied search text. */
  query: string
  kindLabel: (kind: string) => string
  actions: TrashActions
}>()

const { t, locale } = useI18n()
const { confirm } = useConfirm()
const { toast } = useToast()

/** Project · detail · deleted time, skipping the parts an item does not have. */
function meta(item: TrashItem): string {
  // A schedule's detail is its timing as JSON, worded here in the UI language.
  const detail = item.kind === 'schedule' ? trashTimingText(item.detail, t, locale.value) : item.detail
  return [item.project_name, detail, t('trash.deletedAt', { at: formatRunTimestamp(item.deleted_at) })]
    .filter(Boolean)
    .join(' · ')
}

function restore(item: TrashItem) {
  void props.actions.act(async () => {
    try {
      await invoke(TRASH_COMMANDS.restore, { kind: item.kind, id: item.id })
    } catch (e) {
      // A coded error (e.g. the name is taken again) reads in the UI language.
      throw backendErrorText(e, t)
    }
    toast.success(t('trash.item.restored', { name: item.name }))
  })
}

function purge(item: TrashItem) {
  void props.actions.act(async () => {
    if (!(await confirm({
      title: t('trash.confirm.purgeTitle'),
      message: t('trash.item.purgeConfirm', { name: item.name }),
      confirmLabel: t('trash.purge'),
    }))) return
    const outcome = await invoke<PurgeOutcome>(TRASH_COMMANDS.purge, { kind: item.kind, id: item.id })
    props.actions.toastPurged(outcome.leftovers, t('trash.toast.purged'), true)
  })
}
</script>

<template>
  <p v-if="items.length === 0" class="text-sm text-muted-foreground" :role="query.trim() ? 'status' : undefined">
    {{ query.trim() ? t('trash.search.noneItems', { query: query.trim() }) : t(`trash.emptyTab.${tab}`) }}
  </p>
  <ul v-else class="divide-y divide-border/60 rounded-card border border-border bg-card">
    <li v-for="item in items" :key="`${item.kind}:${item.id}`" class="flex items-center gap-2.5 px-3 py-1.5 text-sm leading-[1.4]">
      <div class="min-w-0 flex-1 space-y-0.5">
        <div class="flex items-center gap-2">
          <span class="truncate font-medium" :title="item.name">{{ item.name }}</span>
          <Badge v-if="tab === 'config'" size="xs" class="shrink-0">{{ kindLabel(item.kind) }}</Badge>
        </div>
        <p class="truncate text-xs text-muted-foreground" :title="meta(item)">{{ meta(item) }}</p>
      </div>
      <Button variant="ghost" size="xs" :disabled="actions.busy.value" @click="restore(item)">
        <ArchiveRestore class="h-3 w-3" />
        {{ t('trash.restore') }}
      </Button>
      <Button variant="destructive-ghost" size="xs" :disabled="actions.busy.value" @click="purge(item)">
        <Trash2 class="h-3 w-3" />
        {{ t('trash.purge') }}
      </Button>
    </li>
  </ul>
</template>
