<script setup lang="ts">
// On-brand time picker (hours + minutes only), the partner of DatePicker. v-model is a
// local `HH:mm` string, '' = no time. The field masks digits as they are typed (`2001` →
// `20:01`) and commits on blur or Enter; an impossible time stays in the field with an
// error, the value is kept and `invalidChange` tells the caller. The clock opens two
// scrolling columns, 00–23 and 00–59, whose pick is applied by OK and dropped by Esc or a
// click outside.
import { computed, nextTick, onBeforeUnmount, ref, useAttrs, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PopoverRoot, PopoverTrigger, PopoverPortal, PopoverContent } from 'radix-vue'
import { Clock, X } from 'lucide-vue-next'
import { cn } from '@/lib/utils'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { normalizeTime } from '@/lib/noteWork'
import { backspaceMasked, commitTime, maskTime } from '@/lib/datePickerInput'
import { useFormFieldControl } from '@/composables/useFormFieldControl'
import Button from './Button.vue'
import { controlHeight, controlSize, fieldBase, type ControlSize } from './controlStyles'
import * as s from './calendarStyles'

defineOptions({ inheritAttrs: false })

const props = withDefaults(defineProps<{
  modelValue: string
  disabled?: boolean
  size?: ControlSize
  /** Show a × that sets the value to `''` while a time is set. */
  clearable?: boolean
}>(), {
  disabled: false,
  size: 'sm',
  clearable: true,
})

const emit = defineEmits<{ 'update:modelValue': [value: string]; invalidChange: [invalid: boolean] }>()

const { t } = useI18n()
const attrs = useAttrs()
const id = useId()
// Inside a FormField the text input (not the clock button) takes the label, description and state.
const { fieldAttrs, fieldInvalid } = useFormFieldControl(attrs)

const HOURS = Array.from({ length: 24 }, (_, i) => i)
const MINUTES = Array.from({ length: 60 }, (_, i) => i)
const two = (n: number) => String(n).padStart(2, '0')

/** What the field shows while typing; committed on blur / Enter. */
const draft = ref(props.modelValue)
const invalid = ref(false)
// A form gates its submit on this; sync, so it lands inside the blur that failed the commit.
watch(invalid, (v) => emit('invalidChange', v), { flush: 'sync' })
onBeforeUnmount(() => {
  if (invalid.value) emit('invalidChange', false)
})
watch(() => props.modelValue, (v) => {
  draft.value = v
  invalid.value = false
})

// Tabbing back to a flagged field then reads why, not only "invalid". Appended to the caller's /
// FormField's description, and only while shown: no id points at the empty line.
const errorId = useId()
const describedBy = computed(() => {
  const own = (fieldAttrs.value['aria-describedby'] ?? attrs['aria-describedby']) as string | undefined
  if (!invalid.value) return own
  return own ? `${own} ${errorId}` : errorId
})

const showClear = computed(() => props.clearable && !!props.modelValue && !props.disabled)

function set(value: string) {
  draft.value = value
  invalid.value = false
  if (value !== props.modelValue) emit('update:modelValue', value)
}

function commitDraft() {
  const typed = commitTime(draft.value)
  if (!typed.ok) invalid.value = true
  else if (typed.value || props.clearable) set(typed.value)
  else set(props.modelValue)
}

function onInput(e: Event) {
  const el = e.target as HTMLInputElement
  const masked = maskTime(el.value)
  el.value = masked
  draft.value = masked
  invalid.value = false
}

// ── Popover: the two columns hold a pending pick until OK ────────────────
const open = ref(false)
useEscapeClose(open)
const pendingH = ref(0)
const pendingM = ref(0)
const hourCol = ref<HTMLElement | null>(null)
const minuteCol = ref<HTMLElement | null>(null)

function fillNow() {
  const now = new Date()
  pendingH.value = now.getHours()
  pendingM.value = now.getMinutes()
  void nextTick(() => centerSelected())
}

/** Scroll a column so cell `index` shows: centred on open, just into view while moving. */
function reveal(col: HTMLElement | null, index: number, center: boolean) {
  const cell = col?.children[index] as HTMLElement | undefined
  if (!col || !cell) return
  if (center) col.scrollTop = cell.offsetTop - (col.clientHeight - cell.offsetHeight) / 2
  else if (cell.offsetTop < col.scrollTop) col.scrollTop = cell.offsetTop
  else if (cell.offsetTop + cell.offsetHeight > col.scrollTop + col.clientHeight) {
    col.scrollTop = cell.offsetTop + cell.offsetHeight - col.clientHeight
  }
}

function centerSelected() {
  reveal(hourCol.value, pendingH.value, true)
  reveal(minuteCol.value, pendingM.value, true)
}

watch(open, (isOpen) => {
  if (!isOpen) return
  commitDraft()
  // `draft` holds the committed value at once; the prop only updates after the parent re-renders.
  const current = normalizeTime(draft.value)
  if (!current) return fillNow()
  pendingH.value = Number(current.slice(0, 2))
  pendingM.value = Number(current.slice(3))
  void nextTick(() => centerSelected())
})

function commitPending() {
  set(`${two(pendingH.value)}:${two(pendingM.value)}`)
  open.value = false
}

function onColumnKey(e: KeyboardEvent, column: 'h' | 'm') {
  const value = column === 'h' ? pendingH : pendingM
  const count = column === 'h' ? 24 : 60
  switch (e.key) {
    case 'ArrowUp': value.value = (value.value + count - 1) % count; break
    case 'ArrowDown': value.value = (value.value + 1) % count; break
    case 'Home': value.value = 0; break
    case 'End': value.value = count - 1; break
    case 'ArrowRight': if (column === 'h') minuteCol.value?.focus(); break
    case 'ArrowLeft': if (column === 'm') hourCol.value?.focus(); break
    case 'Enter': commitPending(); break
    default: return
  }
  e.preventDefault()
  reveal(column === 'h' ? hourCol.value : minuteCol.value, value.value, false)
}

function onInputKey(e: KeyboardEvent) {
  const el = e.target as HTMLInputElement
  const caretAtEnd = el.selectionStart === el.value.length && el.selectionEnd === el.selectionStart
  if (e.key === 'Backspace' && caretAtEnd && el.value.endsWith(':')) {
    // The auto-inserted `:` goes with the digit before it.
    e.preventDefault()
    draft.value = backspaceMasked(el.value, ':')
  } else if (e.key === 'Enter') {
    e.preventDefault()
    commitDraft()
  } else if (e.key === 'ArrowDown' && !open.value) {
    e.preventDefault()
    open.value = true
  }
}

const inputClass = computed(() =>
  cn(
    fieldBase, controlSize[props.size], controlHeight[props.size], 'pl-8 tabular-nums', showClear.value && 'pr-7',
    invalid.value && s.fieldError,
  ),
)
const columnClass =
  'relative h-48 w-12 overflow-y-auto rounded-md p-0.5 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'
const cellClass = (selected: boolean) => cn(
  'flex h-7 cursor-pointer items-center justify-center rounded-md text-xs tabular-nums transition-colors',
  selected ? 'bg-primary text-primary-foreground' : 'text-foreground hover:bg-accent',
)
</script>

<template>
  <PopoverRoot v-model:open="open">
    <span :class="cn('inline-flex w-28 flex-col', attrs.class as string | undefined)">
      <span class="relative inline-flex w-full">
        <PopoverTrigger as-child>
          <button
            type="button"
            :disabled="disabled"
            class="absolute left-1.5 top-1/2 inline-flex h-5 w-5 -translate-y-1/2 cursor-pointer items-center justify-center rounded-sm text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
            :title="t('dateTimePicker.chooseTime')"
            :aria-label="t('dateTimePicker.chooseTime')"
          >
            <Clock class="h-3.5 w-3.5" />
          </button>
        </PopoverTrigger>
        <input
          v-bind="{ ...attrs, class: undefined, ...fieldAttrs }"
          :value="draft"
          type="text"
          inputmode="numeric"
          autocomplete="off"
          maxlength="5"
          :disabled="disabled"
          :placeholder="t('dateTimePicker.timePlaceholder')"
          :aria-invalid="invalid || fieldInvalid || undefined"
          :aria-describedby="describedBy"
          :class="inputClass"
          @input="onInput"
          @blur="commitDraft"
          @keydown="onInputKey"
        />
        <button
          v-if="showClear"
          type="button"
          :class="s.clearButton"
          :title="t('dateTimePicker.clear')"
          :aria-label="t('dateTimePicker.clear')"
          @click="set('')"
        >
          <X class="h-3.5 w-3.5" />
        </button>
      </span>
      <!-- Always rendered (empty, no height): a live region inserted with its text is often not announced. -->
      <span :id="errorId" aria-live="polite" :class="cn(s.fieldErrorText, invalid && 'mt-1')">{{ invalid ? t('dateTimePicker.timeInvalid') : '' }}</span>
    </span>
    <PopoverPortal>
      <PopoverContent align="start" :side-offset="6" :class="s.popoverContent">
        <div class="flex gap-2">
          <div class="flex flex-col items-center gap-1">
            <span class="text-2xs text-muted-foreground">{{ t('dateTimePicker.hours') }}</span>
            <div
              ref="hourCol"
              role="listbox"
              tabindex="0"
              :aria-label="t('dateTimePicker.hours')"
              :aria-activedescendant="`${id}-h${pendingH}`"
              :class="columnClass"
              @keydown="onColumnKey($event, 'h')"
            >
              <div
                v-for="h in HOURS"
                :id="`${id}-h${h}`"
                :key="h"
                role="option"
                :aria-selected="h === pendingH"
                :class="cellClass(h === pendingH)"
                @click="pendingH = h"
              >{{ two(h) }}</div>
            </div>
          </div>
          <div class="flex flex-col items-center gap-1">
            <span class="text-2xs text-muted-foreground">{{ t('dateTimePicker.minutes') }}</span>
            <div
              ref="minuteCol"
              role="listbox"
              tabindex="0"
              :aria-label="t('dateTimePicker.minutes')"
              :aria-activedescendant="`${id}-m${pendingM}`"
              :class="columnClass"
              @keydown="onColumnKey($event, 'm')"
            >
              <div
                v-for="m in MINUTES"
                :id="`${id}-m${m}`"
                :key="m"
                role="option"
                :aria-selected="m === pendingM"
                :class="cellClass(m === pendingM)"
                @click="pendingM = m"
              >{{ two(m) }}</div>
            </div>
          </div>
        </div>
        <div class="mt-2 flex items-center justify-between gap-2 border-t border-border/60 pt-2">
          <button
            type="button"
            class="rounded-md px-2 py-1 text-xs text-primary transition-colors cursor-pointer hover:bg-accent focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
            @click="fillNow"
          >{{ t('dateTimePicker.now') }}</button>
          <Button size="xs" @click="commitPending">{{ t('dateTimePicker.ok') }}</Button>
        </div>
      </PopoverContent>
    </PopoverPortal>
  </PopoverRoot>
</template>
