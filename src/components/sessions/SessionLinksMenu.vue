<script setup lang="ts">
// "Links" button of the session info bar (V3-16): a link icon with the number of
// notes tied to this session, and a menu with those notes plus "New note" (the
// capture window filed under this session). With Notes off the button is not
// drawn. Rows open as the old header menus did.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Link2, Plus, StickyNote } from 'lucide-vue-next'
import { DropdownMenu, DropdownItem, DropdownSeparator } from '@/components/ui'
import { openNotesFromPopout } from '@/lib/secretNotesWindow'
import { firstLine } from '@/lib/itemText'
import { linkSummary } from '@/lib/sessionInfoBar'
import type { RunLinkedItem } from '@/lib/sessionLinks'
import { INFO_CHIP } from './infoBarStyle'
import { useRunSession } from './useRunSession'

const { t } = useI18n()
const { features, linked, openQuickCapture } = useRunSession()

const enabled = computed(() => ({ notes: features.allows('run.linkedNotes') }))

const summary = computed(() => linkSummary({ notes: linked.notes.value.length }, enabled.value))

const title = computed(() =>
  summary.value.total
    ? t('run.infoBar.links.title', {
        parts: summary.value.parts.map((p) => t(`run.infoBar.links.parts.${p.kind}`, p.count)).join(', '),
      })
    : t('run.infoBar.links.titleNone'),
)

/** A note's title, else its first line. */
function itemLabel(it: RunLinkedItem): string {
  return it.title.trim() || firstLine(it.text) || t('item.untitled')
}

function openNote(id: string) {
  openNotesFromPopout({ id }).catch((err) => console.error('[SessionLinksMenu] cannot open Notes', err))
}
</script>

<template>
  <DropdownMenu v-if="enabled.notes" align="right" prefer="above">
    <template #trigger="{ open }">
      <button type="button" :class="INFO_CHIP" :title="title" :aria-label="title" aria-haspopup="menu" :aria-expanded="open">
        <Link2 class="h-3.5 w-3.5 shrink-0" />
        <span v-if="summary.total" class="tabular-nums @max-[13rem]/infobar:hidden">{{ summary.total }}</span>
      </button>
    </template>
    <div class="w-[22rem]">
      <div class="max-h-[24rem] overflow-y-auto">
        <!-- Notes -->
        <template v-if="enabled.notes">
          <div class="px-2.5 pb-0.5 pt-1.5 text-2xs font-medium text-muted-foreground">
            {{ t('run.infoBar.links.noteGroup', { n: linked.notes.value.length }) }}
          </div>
          <p v-if="!linked.notes.value.length" class="px-2.5 py-1.5 text-2xs text-muted-foreground" @click.stop>
            {{ t('sessionLink.emptyNotes') }}
          </p>
          <DropdownItem
            v-for="n in linked.notes.value"
            :key="n.id"
            :title="t('sessionLink.openNote')"
            @click="openNote(n.id)"
          >
            <StickyNote class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
            <span class="min-w-0 flex-1 truncate">{{ itemLabel(n) }}</span>
          </DropdownItem>
        </template>
      </div>

      <!-- Capture a new one, filed under this session (comes back linked). -->
      <template v-if="enabled.notes">
        <DropdownSeparator />
        <DropdownItem variant="primary" @click="openQuickCapture">
          <Plus class="h-3.5 w-3.5" />
          {{ t('item.newNote') }}
        </DropdownItem>
      </template>
    </div>
  </DropdownMenu>
</template>
