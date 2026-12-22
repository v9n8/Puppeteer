<script setup lang="ts">
// One Session on the board: status dot, name (two lines at most), when it was last
// worked on and how many workers it has. Pressing it opens the Session; dragging it
// to another column changes its flag (BoardView owns both). A box drawn on the board
// can mark it, so it travels with the other marked cards.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { openUrl } from '@tauri-apps/plugin-opener'
import { Clock, GitPullRequest, Network, Pin } from 'lucide-vue-next'
import { Spinner } from '@/components/ui'
import { relativeAge } from '@/lib/runDisplay'
import { runActivityAt } from '@/stores/runs'
import { runStatusKey } from '@/lib/interruptedRuns'
import { cardStatus, cardTitle, type CardStatus } from '@/lib/flagBoard'
import type { BoardRun } from '@/stores/flagBoard'
import SnoozeDueMark from '@/components/sessions/SnoozeDueMark.vue'

const props = defineProps<{
  run: BoardRun
  /** The Session waits for the user's permission (from the live store). */
  waiting: boolean
  /** Spinner: its flag is being saved. */
  saving: boolean
  /** Show the Project's name (All projects board). */
  showProject: boolean
  /** Lifted with the keyboard, or being dragged: drawn raised / faded. */
  state: 'idle' | 'lifted' | 'dragging'
  /** Selected by the box: drawn with a primary border and tint. */
  marked?: boolean
}>()

const emit = defineEmits<{
  open: []
  menu: [x: number, y: number]
  press: [event: PointerEvent]
}>()

const { t } = useI18n()
const title = computed(() => cardTitle(props.run, t))
const status = computed<CardStatus>(() => cardStatus(props.run, props.waiting))
const statusTitle = computed(() =>
  status.value === 'waiting' ? t('board.card.waiting') : status.value === 'running' ? t('common.status.running') : t(runStatusKey(props.run)),
)
const DOT: Record<CardStatus, string> = {
  running: 'bg-info',
  waiting: 'bg-warning',
  done: 'bg-success',
  failed: 'bg-destructive',
  cancelled: 'bg-warning/60',
  draft: 'bg-muted-foreground/50',
}
const age = computed(() => relativeAge(runActivityAt(props.run), t('run.relNow')))

function openPr() {
  if (props.run.pr_url) openUrl(props.run.pr_url).catch((e) => console.warn('[board] open PR failed', e))
}

function onContextMenu(ev: MouseEvent) {
  ev.preventDefault()
  emit('menu', ev.clientX, ev.clientY)
}

// Shift+F10 / the Menu key opens the same menu beside the card.
function onKeydown(ev: KeyboardEvent) {
  if (ev.key !== 'ContextMenu' && !(ev.shiftKey && ev.key === 'F10')) return
  ev.preventDefault()
  ev.stopPropagation()
  const rect = (ev.currentTarget as HTMLElement).getBoundingClientRect()
  emit('menu', rect.left + 24, rect.bottom - 8)
}
</script>

<template>
  <button
    type="button"
    :data-card-id="run.id"
    :data-marked="marked || undefined"
    class="flex min-h-[2.75rem] w-full cursor-pointer flex-col gap-1.5 rounded-md border px-2.5 py-2 text-left transition-colors hover:bg-accent focus:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    :class="[
      state === 'lifted' ? 'border-primary shadow-md ring-2 ring-primary/40' : marked ? 'border-primary ring-1 ring-primary/40' : 'border-border',
      // One background at a time, so the tint does not hang on the order of two bg-* rules.
      marked && state !== 'lifted' ? 'bg-primary/5' : 'bg-card',
      state === 'dragging' ? 'opacity-40' : '',
    ]"
    :title="t('board.card.open')"
    :aria-label="`${title} · ${statusTitle}`"
    @click="emit('open')"
    @pointerdown="emit('press', $event)"
    @contextmenu="onContextMenu"
    @keydown="onKeydown"
  >
    <span class="flex items-start gap-2">
      <Spinner v-if="saving" class="mt-0.5 shrink-0 text-muted-foreground" :title="t('board.card.busy')" size="sm" />
      <span
        v-else
        class="mt-1.5 h-2 w-2 shrink-0 rounded-full"
        :class="[DOT[status], { 'animate-pulse': status === 'running' || status === 'waiting' }]"
        :title="statusTitle"
        role="img"
        :aria-label="statusTitle"
      />
      <Pin v-if="run.pinned" class="mt-0.5 h-3 w-3 shrink-0 text-primary" />
      <span class="line-clamp-2 min-w-0 flex-1 break-words text-sm font-medium leading-5">{{ title }}</span>
    </span>
    <span v-if="showProject" class="truncate pl-4 text-2xs text-muted-foreground">{{ run.project_name }}</span>
    <span class="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-2xs leading-[1.4] text-muted-foreground">
      <span class="flex items-center gap-1" :title="t('board.card.updated', { age })">
        <Clock class="h-3 w-3" />{{ age }}
      </span>
      <SnoozeDueMark :run-id="run.id" />
      <!-- Mouse-only shortcut inside the card's button (no nested control): keyboard and
           screen-reader users open the PR from the card menu's "Open on GitHub". The press
           is stopped so a click opens the PR, not the Session or a drag. -->
      <span
        v-if="run.pr_url"
        aria-hidden="true"
        class="flex items-center gap-1 rounded hover:text-foreground hover:underline"
        :title="t('board.card.openPr')"
        @click.stop="openPr"
        @pointerdown.stop
      >
        <GitPullRequest class="h-3 w-3" />{{ run.pr_number != null ? `#${run.pr_number}` : 'PR' }}
      </span>
      <span v-if="run.worker_count > 0" class="flex items-center gap-1" :title="t('board.card.workers', { n: run.worker_count })">
        <Network class="h-3 w-3" />{{ t('board.card.workers', { n: run.worker_count }) }}
      </span>
    </span>
  </button>
</template>
