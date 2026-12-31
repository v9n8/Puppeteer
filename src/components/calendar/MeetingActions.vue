<script setup lang="ts">
// The meeting's own actions at the foot of the event panel: "Meeting notes" opens the note
// of this occurrence (made from a template the first time), "Open session…" opens a new
// session in a picked project with the composer prefilled with that note, never sent.
// Hidden while Notes is off (both commands refuse then). The popover sits in the panel's
// flow, not floating: the row is the last thing of a scrolling column, which would clip it.
import { computed, onBeforeUnmount, onMounted, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { onClickOutside } from '@vueuse/core'
import { emit as emitEvent, listen, type UnlistenFn } from '@tauri-apps/api/event'
import { AppSelect, Button, Checkbox } from '@/components/ui'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { usePopoverFocus } from '@/composables/usePopoverFocus'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { ITEM_CHANGED } from '@/lib/itemWindow'
import { WINDOW_NEW_SESSION, linkReference, type WindowNewSession } from '@/lib/sessionLinks'
import { openNotes, openNotesFromPopout } from '@/lib/secretNotesWindow'
import { IS_POPOUT_WINDOW } from '@/lib/windowMode'
import { previousProject } from '@/lib/projectSwitcher'
import { meetingDateText, meetingGuests, meetingNoteDraft, meetingSessionText } from '@/lib/calendarMeeting'
import { calendarEventNotes, ensureCalendarEventNote, type LinkedNote } from '@/lib/calendarMeetingApi'
import { useFeaturesStore } from '@/stores/features'
import { useProjectsStore } from '@/stores/projects'
import { useWorkspaceTabsStore } from '@/stores/workspaceTabs'
import type { CalEvent } from '@/stores/googleCalendar'

const props = defineProps<{
  event: CalEvent
  /** The date / time line the panel shows, so the note and the composer say the same. */
  whenText: string
}>()

const { t } = useI18n()
const router = useRouter()
const { toastError } = useFeatureErrorToast()
const features = useFeaturesStore()
const projects = useProjectsStore()
const tabs = useWorkspaceTabsStore()

const note = ref<LinkedNote | null>(null)
const busy = ref(false)

// ── The "· 1": the live note of this occurrence, if any ──
let loadSeq = 0
async function load() {
  const ev = props.event
  const seq = ++loadSeq
  try {
    const map = await calendarEventNotes(ev.account_id, ev.calendar_id, [ev.id])
    if (seq === loadSeq) note.value = map[ev.id] ?? null
  } catch (e) {
    // Only the "· 1" is missing; a click still finds or makes the note.
    console.warn('[MeetingActions] meeting note not read', e)
  }
}
watch(
  () => (features.isOn('productivity.notes') ? [props.event.account_id, props.event.calendar_id, props.event.id] : null),
  (key) => {
    note.value = null
    if (key) void load()
  },
  { immediate: true },
)

// A note trashed or restored in another window drops or brings back the "· 1".
let unlisten: UnlistenFn | null = null
let unmounted = false
onMounted(async () => {
  try {
    const off = await listen<{ kind?: string }>(ITEM_CHANGED, (e) => {
      if ((!e.payload?.kind || e.payload.kind === 'note') && features.isOn('productivity.notes')) void load()
    })
    if (unmounted) off()
    else unlisten = off
  } catch (e) {
    console.warn('[MeetingActions] note changes not followed', e)
  }
})
onBeforeUnmount(() => {
  unmounted = true
  unlisten?.()
})

// ── Find or make the note ──
async function ensureNote(): Promise<LinkedNote> {
  const ev = props.event
  const draft = meetingNoteDraft(
    {
      title: ev.title,
      dateText: meetingDateText(ev),
      whenText: props.whenText,
      guests: meetingGuests(ev.attendees),
      meetLink: ev.meet_link,
      description: ev.description,
    },
    {
      noTitle: t('calendar.noTitle'),
      time: t('calendarMeeting.noteTime'),
      guests: t('calendarMeeting.noteGuests'),
      meet: t('calendarMeeting.noteMeet'),
    },
  )
  const res = await ensureCalendarEventNote(ev.account_id, ev.calendar_id, ev.id, draft.title, draft.content)
  const linked = { note_id: res.note_id, title: res.title || draft.title }
  if (props.event.id === ev.id) note.value = linked
  if (res.created) {
    // The note exists either way; an open Notes screen only shows it on its next reload.
    emitEvent(ITEM_CHANGED, { kind: 'note' }).catch((e) => console.warn('[MeetingActions] new note not broadcast', e))
  }
  return linked
}

async function openMeetingNotes() {
  if (busy.value) return
  open.value = false
  busy.value = true
  try {
    const { note_id: id } = await ensureNote()
    if (IS_POPOUT_WINDOW) await openNotesFromPopout({ id })
    else await openNotes(router, { id })
  } catch (e) {
    toastError(e, { summary: t('calendarMeeting.notesFailed') })
  } finally {
    busy.value = false
  }
}

// ── "Open session…" popover ──
const uid = useId()
const open = ref(false)
const wrap = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
const projectId = ref('')
const prepare = ref(false)
onClickOutside(wrap, () => { open.value = false }, { ignore: ['[data-app-select-dropdown]'] })
useEscapeClose(open)
usePopoverFocus(open, wrap, panel)

const visibleProjects = computed(() => projects.projects.filter((p) => !p.hidden))
const projectOptions = computed(() => visibleProjects.value.map((p) => ({ value: p.id, label: p.name })))
const eventTitle = computed(() => props.event.title || t('calendar.noTitle'))

async function togglePopover() {
  if (open.value) {
    open.value = false
    return
  }
  prepare.value = false
  projectId.value = ''
  open.value = true
  // The Calendar window loads no projects of its own.
  if (!projects.projects.length) await projects.fetchProjects()
  projectId.value = previousProject(tabs.recent, null, visibleProjects.value) ?? ''
}
// Another event: the popover was for the previous one.
watch(() => props.event.id, () => { open.value = false })

async function openSession() {
  if (busy.value || !projectId.value) return
  busy.value = true
  try {
    const linked = await ensureNote()
    const text = meetingSessionText({
      reference: linkReference('note', linked.note_id, linked.title),
      context: t('calendarMeeting.sessionContext', { title: eventTitle.value, when: props.whenText }),
      prepare: prepare.value,
      prepareRequest: t('calendarMeeting.prepareRequest'),
    })
    await emitEvent(WINDOW_NEW_SESSION, {
      projectId: projectId.value,
      text,
      target: { kind: 'note', id: linked.note_id },
    } satisfies WindowNewSession)
    open.value = false
  } catch (e) {
    toastError(e, { summary: t('calendarMeeting.sessionFailed') })
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <div v-if="features.isOn('productivity.notes')" ref="wrap" class="flex flex-col gap-2 border-t border-border pt-3">
    <div class="flex gap-2">
      <Button
        variant="outline"
        size="sm"
        class="flex-1"
        :disabled="busy"
        :title="t('calendarMeeting.notesTip')"
        @click="openMeetingNotes"
      >
        {{ t('calendarMeeting.notes') }}<span v-if="note" class="text-muted-foreground">&nbsp;· 1</span>
      </Button>
      <Button
        variant="outline"
        size="sm"
        class="flex-1"
        :class="open ? 'bg-accent text-foreground' : ''"
        aria-haspopup="dialog"
        :aria-expanded="open"
        :title="t('calendarMeeting.openSessionTip')"
        @click="togglePopover"
      >
        {{ t('calendarMeeting.openSession') }}
      </Button>
    </div>

    <div
      v-if="open"
      ref="panel"
      role="dialog"
      :aria-labelledby="`${uid}-title`"
      class="flex flex-col gap-3 rounded-lg border border-popover-border bg-popover p-3 shadow-xl shadow-black/30"
    >
      <h3 :id="`${uid}-title`" class="break-words text-sm font-semibold text-foreground">
        {{ t('calendarMeeting.popoverTitle', { title: eventTitle }) }}
      </h3>
      <div class="flex flex-col gap-1">
        <span class="text-2xs text-muted-foreground" aria-hidden="true">{{ t('calendarMeeting.project') }}</span>
        <AppSelect
          v-model="projectId"
          :options="projectOptions"
          size="sm"
          :aria-label="t('calendarMeeting.project')"
        />
      </div>
      <label :for="`${uid}-prepare`" class="flex cursor-pointer items-start gap-2">
        <Checkbox
          :id="`${uid}-prepare`"
          v-model="prepare"
          :label="t('calendarMeeting.prepare')"
          :aria-describedby="`${uid}-hint`"
          class="mt-0.5"
        />
        <span class="flex flex-col text-sm leading-snug text-foreground" aria-hidden="true">
          {{ t('calendarMeeting.prepare') }}
          <span :id="`${uid}-hint`" class="text-xs text-muted-foreground">{{ t('calendarMeeting.prepareHint') }}</span>
        </span>
      </label>
      <div class="flex justify-end gap-1.5">
        <Button variant="ghost" size="sm" @click="open = false">{{ t('calendarMeeting.cancel') }}</Button>
        <Button variant="primary" size="sm" :disabled="!projectId || busy" @click="openSession">
          {{ t('calendarMeeting.submit') }}
        </Button>
      </div>
    </div>
  </div>
</template>
