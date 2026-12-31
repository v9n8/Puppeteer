<script setup lang="ts">
// An agent's proposal in "Needs your attention": where it came from (a link to the Session),
// what it would do (timing, Project, mode, first run, prompt), and the three answers: switch it
// on as it is, open it in the drawer to change it first, or discard it (Trash, with Undo).
import { computed, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { Badge, Button, Spinner } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { formatDateTime } from '@/lib/dateFormat'
import { updatedAgo } from '@/lib/prInboxPoll'
import { timingText, type Schedule } from '@/lib/schedules'
import { previewFirstRun, proposalMeta, proposalSource } from '@/lib/scheduleProposal'

const props = defineProps<{
  schedule: Schedule
  projectName: string
  /** Open in the drawer. */
  selected: boolean
  /** Its "Switch this on" is waiting for the backend. */
  approving: boolean
  /** For "proposed 2 hours ago". */
  now: number
}>()
const emit = defineEmits<{
  approve: []
  review: []
  dismiss: []
}>()

const { t, locale } = useI18n()
const router = useRouter()
const nameId = useId()

const source = computed(() => proposalSource(props.schedule))
/** `preview_schedule`'s next slot; null until it answers (the first run stays hidden then). */
const preview = ref<string[] | null>(null)
const meta = computed(() => proposalMeta(props.schedule, preview.value))
const ago = computed(() => updatedAgo(props.schedule.created_at, props.now))
const summary = computed(() =>
  [timingText(props.schedule.timing, t, locale.value), props.projectName, `${t(meta.value.modeKey)} (${t(meta.value.riskKey)})`]
    .concat(meta.value.firstRun ? [t('schedules.proposal.firstRun', { at: meta.value.firstRun })] : [])
    .join(' · '),
)

watch(
  () => JSON.stringify(props.schedule.timing),
  async () => {
    const timing = props.schedule.timing
    preview.value = null
    if (!timing) return
    try {
      preview.value = await previewFirstRun({ invoke }, timing)
    } catch (e) {
      // Only the "first run" part is lost; the card and its actions still work.
      console.warn('[schedules] first-run preview failed', e)
    }
  },
  { immediate: true },
)

function openSource() {
  const s = source.value
  if (s?.kind === 'session') void router.push(s.route)
}
</script>

<template>
  <article
    :aria-labelledby="nameId"
    :aria-current="selected || undefined"
    class="space-y-1 rounded-card border bg-warning/10 px-3.5 py-3 text-xs"
    :class="selected ? 'border-warning' : 'border-warning/40'"
  >
    <p class="flex flex-wrap items-center gap-x-1.5 gap-y-1 text-2xs text-muted-foreground">
      <Badge tone="warning" size="xs">{{ t('schedules.proposed') }}</Badge>
      <button
        v-if="source?.kind === 'session'"
        type="button"
        class="min-w-0 max-w-full truncate rounded-sm underline hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
        :title="source.title ?? undefined"
        @click="openSource"
      >
        {{ source.title ? t('schedules.proposal.from', { session: source.title }) : t('schedules.proposal.fromUntitled') }}
      </button>
      <span v-else-if="source?.kind === 'gone'">{{ t('schedules.proposal.sessionGone') }}</span>
      <span :title="formatDateTime(schedule.created_at)">· {{ t(ago.key, ago.params) }}</span>
    </p>
    <h3 :id="nameId" class="truncate font-semibold">{{ schedule.name }}</h3>
    <p class="text-2xs text-muted-foreground">{{ summary }}</p>
    <p class="line-clamp-2 text-2xs italic text-muted-foreground">“{{ schedule.prompt }}”</p>
    <div class="flex flex-wrap items-center gap-2 pt-1.5">
      <Button size="xs" :disabled="approving" @click="emit('approve')">
        <Spinner v-if="approving" size="sm" />
        {{ t('schedules.proposal.approve') }}
      </Button>
      <!-- The row id: closing the drawer brings the focus back here. -->
      <Button :id="`schedule-row-${schedule.id}`" variant="outline" size="xs" :disabled="approving" @click="emit('review')">{{ t('schedules.proposal.review') }}</Button>
      <Button variant="destructive-ghost" size="xs" :disabled="approving" @click="emit('dismiss')">{{ t('schedules.proposal.dismiss') }}</Button>
    </div>
  </article>
</template>
