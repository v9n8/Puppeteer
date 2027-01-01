<script setup lang="ts">
// One composer button for model, effort, account and permission mode. It opens
// a popover teleported to <body> (a narrow Session column or the Side chat would
// clip it): engine rail · model list · effort column, with the account and the
// permission mode in its footer. Display only: each composer passes rows it
// computed and acts on the emits, so the main composer and the Side chat share
// it and keep their own default logic. `open(section)` lets /model and /effort
// land on the current row.
import { computed, nextTick, onBeforeUnmount, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronDown } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { engineLabel } from '@/lib/skillRows'
import {
  filterPickerModels, modelLabels, moveFocusOut, permissionTone, pickerRail, pickerTriggerName, placeModelPicker,
  type PickerAccountRow, type PickerClosed, type PickerEffortRow, type PickerEngine, type PickerModeRow,
  type PickerModelRow, type PickerSection,
} from '@/lib/modelPicker'
import EngineMark from '../EngineMark.vue'
import { useRunSettingsPanel } from '../useRunSettingsPanel'
import ModelPickerAccount from './ModelPickerAccount.vue'
import ModelPickerEffort from './ModelPickerEffort.vue'
import ModelPickerList from './ModelPickerList.vue'
import ModelPickerPermission from './ModelPickerPermission.vue'
import ModelPickerRail from './ModelPickerRail.vue'
import { modeIcon, toneClass } from './modeIcons'

const props = withDefaults(defineProps<{
  engine: PickerEngine
  /** '' = no model yet. */
  model: string
  models: readonly PickerModelRow[]
  /** Engines with a model to offer. */
  engines: readonly PickerEngine[]
  /** The Session already ran: the other engine shows disabled. */
  locked?: boolean
  /** Side chat: only `engine` is on the rail. */
  sideChat?: boolean
  align?: 'left' | 'right'
  compact?: boolean
  disabled?: boolean
  modelsDisabled?: boolean
  nextMessageHint?: boolean
  selectionHint?: string
  /** Why an engine's list is empty, per engine ('' / missing = the list's own text only). */
  emptyReasons?: Partial<Record<PickerEngine, string>>
  efforts: readonly PickerEffortRow[]
  /** '' = the engine decides. */
  effort: string
  accounts: Partial<Record<PickerEngine, readonly PickerAccountRow[]>>
  accountsDisabled?: boolean
  modes: readonly PickerModeRow[]
  mode: string
}>(), {
  locked: false,
  sideChat: false,
  align: 'left',
  compact: false,
  disabled: false,
  modelsDisabled: false,
  nextMessageHint: false,
  selectionHint: '',
  emptyReasons: () => ({}),
  accountsDisabled: false,
})

const emit = defineEmits<{
  'select-model': [pick: { engine: PickerEngine; model: string }]
  'select-effort': [level: string]
  'select-account': [pick: { engine: PickerEngine; pick: string }]
  'select-mode': [mode: string]
  closed: [info: PickerClosed]
}>()

const { t } = useI18n()

const isOpen = ref(false)
const via = ref<PickerClosed['via']>('trigger')
const view = ref<PickerEngine>(props.engine)
const query = ref('')
const sub = ref<'account' | 'mode' | null>(null)
const root = ref<HTMLElement | null>(null)
const panelId = useId()
const { panel, pos } = useRunSettingsPanel(root, (a, p, v) => placeModelPicker(a, p, v, props.align))

const tabs = computed(() => pickerRail({ engines: props.engines, engine: props.engine, locked: props.locked, sideChat: props.sideChat }))
// Props can take the viewed tab away (a run starts and locks the engine).
watch(tabs, (list) => {
  if (!list.some((tab) => tab.engine === view.value && !tab.disabled)) view.value = props.engine
})
const viewRows = computed(() => filterPickerModels(props.models.filter((row) => row.engine === view.value), query.value))
const viewAccounts = computed(() => props.accounts[view.value] ?? [])

// ── The button ──
const currentRow = computed(() => props.models.find((row) => row.engine === props.engine && row.id === props.model))
const shortLabel = computed(() =>
  (props.model ? modelLabels(currentRow.value ?? { id: props.model }).short : engineLabel(props.engine)))
const effortLabel = computed(() => (props.effort ? props.efforts.find((row) => row.value === props.effort)?.label ?? '' : ''))
const tone = computed(() => permissionTone(props.mode))
const modeLabel = computed(() => props.modes.find((m) => m.value === props.mode)?.label ?? t(`run.chipModeShort.${props.mode}`))
const triggerTitle = computed(() => {
  const account = props.accounts[props.engine]?.find((a) => a.isCurrent)?.label
  return [
    account ? t('modelPicker.title.account', { value: account }) : '',
    t('modelPicker.title.model', { value: props.model || '—' }),
    t('modelPicker.title.effort', { value: effortLabel.value || t('modelPicker.title.noEffort') }),
    t('modelPicker.title.mode', { value: modeLabel.value }),
  ].filter(Boolean).join(' · ')
})
const triggerName = computed(() =>
  pickerTriggerName([shortLabel.value, props.compact ? '' : effortLabel.value], [triggerTitle.value]))
const triggerButton = () => root.value?.querySelector('button') ?? null

// ── Open / close ──
function reset(how: PickerClosed['via']) {
  view.value = props.engine
  query.value = ''
  sub.value = null
  via.value = how
  isOpen.value = true
}

function hide(reason: PickerClosed['reason']) {
  if (!isOpen.value) return
  // The leaving panel would hold focus until it is removed (moveFocusOut): back to
  // the button when it opened the picker or was just pressed, else to the host.
  // An outside press leaves focus to what was pressed.
  const toButton = via.value === 'trigger' || reason === 'toggle'
  if (reason !== 'outside') moveFocusOut(panel.value, toButton ? triggerButton : null)
  isOpen.value = false
  sub.value = null
  emit('closed', { reason, via: via.value })
}

function focusIn(selector: string): boolean {
  const el = panel.value?.querySelector<HTMLElement>(selector)
  el?.focus()
  return !!el
}

/** Open (or re-aim) the picker and focus the current row of `section`; the host returns focus on `closed`. */
async function open(section: PickerSection = 'model') {
  if (props.disabled) return
  reset('api')
  await nextTick()
  // A disabled row cannot take focus, so it falls through to the next target.
  const current = (s: string) => `[data-picker-section="${s}"] [aria-current="true"]:not(:disabled)`
  if (section === 'effort' && focusIn(current('effort'))) return
  if (focusIn(current('model'))) return
  focusIn('[data-model-picker-search]')
}

function close() {
  hide('api')
}

function onTrigger() {
  if (isOpen.value) {
    hide('toggle')
    return
  }
  reset('trigger')
  void nextTick(() => focusIn('[data-model-picker-search]'))
}

function onEsc() {
  if (sub.value) {
    closeSub()
    return
  }
  hide('esc')
}

function setView(engine: PickerEngine) {
  view.value = engine
  query.value = ''
  sub.value = null
}

// A footer menu also leaves with a transition: its button stays, so it takes the focus.
function closeSub() {
  const which = sub.value
  sub.value = null
  if (which) focusIn(`[data-picker-sub-trigger="${which}"]`)
}

function toggleSub(which: 'account' | 'mode') {
  if (sub.value === which) closeSub()
  else sub.value = which
}

function pickEffort(level: string) {
  emit('select-effort', level)
  hide('effort')
}

function pickAccount(pick: string) {
  emit('select-account', { engine: view.value, pick })
  closeSub()
}

// ── Outside press ──
// Bound after the render that opened the picker, so the click that opened it
// is over; capture phase, so a control that stops the event still closes it.
function onPointerDown(e: PointerEvent) {
  const target = e.target
  if (!(target instanceof Node)) return
  if (root.value?.contains(target) || panel.value?.contains(target)) return
  hide('outside')
}
function unbind() {
  document.removeEventListener('pointerdown', onPointerDown, true)
}
watch(isOpen, (on) => {
  unbind()
  if (on) document.addEventListener('pointerdown', onPointerDown, true)
}, { flush: 'post' })
onBeforeUnmount(unbind)

defineExpose({ open, close })
</script>

<template>
  <div ref="root" class="relative inline-flex min-w-0" data-model-picker-root>
    <!-- The panel is teleported out of this root, so it handles its own Esc too. -->
    <Button
      variant="outline"
      :size="compact ? 'chip-compact' : 'chip'"
      class="min-w-0"
      :disabled="disabled"
      :title="triggerTitle"
      :aria-label="triggerName"
      aria-haspopup="dialog"
      :aria-expanded="isOpen"
      :aria-controls="isOpen ? panelId : undefined"
      @click="onTrigger"
      @keydown.esc.stop="onEsc"
    >
      <EngineMark :engine="engine" class="h-3.5 w-3.5 shrink-0" />
      <span class="max-w-[10rem] truncate font-medium">{{ shortLabel }}</span>
      <span v-if="!compact && effortLabel" class="shrink-0 text-muted-foreground">{{ effortLabel }}</span>
      <component :is="modeIcon(mode)" v-if="!compact && tone" class="h-3 w-3 shrink-0" :class="toneClass(tone)" />
      <ChevronDown
        class="h-3 w-3 shrink-0 text-muted-foreground transition-transform duration-200"
        :class="{ 'rotate-180': isOpen }"
      />
    </Button>
    <Teleport to="body">
      <transition
        enter-active-class="transition duration-150 ease-out"
        enter-from-class="opacity-0 translate-y-1"
        leave-active-class="transition duration-100 ease-in"
        leave-to-class="opacity-0 translate-y-1"
      >
        <!-- eslint-disable-next-line vuejs-accessibility/no-static-element-interactions -- a dialog closes on Esc from wherever focus sits inside it; the rule does not count role="dialog" as interactive -->
        <div
          v-if="isOpen"
          :id="panelId"
          ref="panel"
          data-model-picker-panel
          role="dialog"
          :aria-label="t('modelPicker.dialog')"
          class="fixed z-50 grid h-[340px] max-h-[calc(100vh-1rem)] w-[400px] max-w-[calc(100vw-1rem)] grid-rows-[minmax(0,1fr)_auto] rounded-md border border-popover-border bg-popover text-xs text-popover-foreground shadow-lg shadow-black/20"
          :style="{ left: `${pos.left}px`, top: `${pos.top}px` }"
          @keydown.esc.stop="onEsc"
        >
          <div class="grid min-h-0 grid-cols-[44px_minmax(0,1fr)_136px]">
            <ModelPickerRail :tabs="tabs" :view="view" :engine="engine" @view="setView" />
            <ModelPickerList
              v-model:query="query"
              :rows="viewRows"
              :engine="engine"
              :model="model"
              :disabled="modelsDisabled"
              :next-message-hint="nextMessageHint"
              :selection-hint="selectionHint"
              :empty-reason="emptyReasons[view] ?? ''"
              @select="(row) => emit('select-model', { engine: row.engine, model: row.id })"
            />
            <ModelPickerEffort :efforts="efforts" :effort="effort" :view="view" :engine="engine" @select="pickEffort" />
          </div>
          <div class="relative flex items-center gap-2 rounded-b-md border-t border-border bg-muted px-2 py-1.5">
            <ModelPickerAccount
              v-if="viewAccounts.length"
              :rows="viewAccounts"
              :engine="view"
              :model="model"
              :open="sub === 'account'"
              :disabled="accountsDisabled"
              @toggle="toggleSub('account')"
              @select="pickAccount"
            />
            <span class="flex-1" />
            <ModelPickerPermission
              :modes="modes"
              :mode="mode"
              :open="sub === 'mode'"
              @toggle="toggleSub('mode')"
              @select="(m) => emit('select-mode', m)"
            />
          </div>
        </div>
      </transition>
    </Teleport>
  </div>
</template>
